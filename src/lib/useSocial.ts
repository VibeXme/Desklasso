import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  EMPTY_SOCIAL, HOST_ID, MAX_FILE_BYTES, addItem, applySocial, personName, setTransfer,
  type Game,
  type SocialEvent, type SocialState,
} from "./social";
import { asPicture, type FileSource } from "./pickFile";
import { chatAvatar, chatPreview } from "./avatar";

const PART_BYTES = 64 * 1024;
const VOICE_OFF = { joined: false, muted: false, deafened: false };

export function toBase64(part: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.onerror = () => reject(reader.error ?? new Error("The file can't be read."));
    reader.readAsDataURL(part);
  });
}

/** Android asks for the microphone through the page; on a computer Desklasso opens it itself. */
export async function askForMicrophone() {
  if (!/Android/i.test(navigator.userAgent)) return;
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  stream.getTracks().forEach((track) => track.stop());
}

/** Chat, files and voice with everyone in the current stream. */
export function useSocial(active: boolean, onNotice: (text: string) => void, myName: string | null, myAvatar: string | null) {
  const [state, setState] = useState<SocialState>(EMPTY_SOCIAL);
  const [voice, setVoiceState] = useState(VOICE_OFF);
  const [voiceBusy, setVoiceBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [unread, setUnread] = useState(0);
  /** This device asked the host for control and waits for the answer. */
  const [controlAsked, setControlAsked] = useState(false);
  /** How loud each person is here, in percent; missing means 100. */
  const [volumes, setVolumes] = useState<Record<number, number>>({});
  const [speaking, setSpeaking] = useState<ReadonlySet<number>>(new Set());
  const current = useRef(state);
  const visible = useRef(false);
  const voiceOn = useRef(false);
  voiceOn.current = voice.joined;
  const volumesNow = useRef(volumes);
  volumesNow.current = volumes;
  const notice = useRef(onNotice);
  notice.current = onNotice;
  const files = useRef(new Map<number, FileSource>());
  const nextKey = useRef(0);

  const update = useCallback((change: (state: SocialState) => SocialState) => {
    current.current = change(current.current);
    setState(current.current);
  }, []);

  const send = useCallback(async (peer: number, id: number) => {
    const file = files.current.get(id);
    if (!file) return;
    update((state) => setTransfer(state, peer, id, 0));
    try {
      for (let offset = 0; offset < file.size; offset += PART_BYTES) {
        const end = Math.min(file.size, offset + PART_BYTES);
        const data = await toBase64(await file.slice(offset, end));
        await invoke("send_file_part", { to: peer, id, offset, data, last: end === file.size });
        update((state) => setTransfer(state, peer, id, end === file.size ? "done" : end));
      }
    } catch {
      update((state) => setTransfer(state, peer, id, "stopped"));
      void invoke("cancel_file", { peer, id }).catch(() => {});
    }
  }, [update]);

  // Everyone who comes gets my name and picture once, and everyone again when they change.
  const [small, setSmall] = useState<string | null>(null);
  useEffect(() => {
    let stale = false;
    void chatAvatar(myAvatar).catch(() => null).then((avatar) => { if (!stale) setSmall(avatar); });
    return () => { stale = true; };
  }, [myAvatar]);
  const told = useRef({ profile: "", people: new Set<number>() });
  useEffect(() => {
    const profile = JSON.stringify([myName, small]);
    if (told.current.profile !== profile) told.current = { profile, people: new Set() };
    const here = state.people.filter((person) => person.social && person.id !== state.me).map((person) => person.id);
    const before = told.current.people;
    told.current.people = new Set(here);
    if (!myName && !small) return;
    for (const to of here.filter((id) => !before.has(id))) {
      void invoke("send_profile", { to, name: myName, avatar: small }).catch(() => told.current.people.delete(to));
    }
  }, [state.people, state.me, myName, small]);

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    const social = listen<SocialEvent>("vmax://social", ({ payload }) => {
      update((state) => applySocial(state, payload, String(nextKey.current++)));
      if (!("message" in payload)) return;
      const { message, from } = payload;
      if (message.type === "control") setControlAsked(false);
      if (message.type === "file_accept") void send(from, message.id);
      if ((message.type === "chat" || message.type === "file_offer") && !visible.current) {
        setUnread((count) => count + 1);
        const text = message.type === "chat" ? message.text : `sent ${message.name}`;
        notice.current(`${personName(current.current.people, from)}: ${text.length > 120 ? `${text.slice(0, 120)}…` : text}`);
      }
    });
    const timers = new Map<number, number>();
    const talking = listen<number | null>("vmax://speaking", ({ payload }) => {
      const id = payload ?? current.current.me;
      if (id === null) return;
      window.clearTimeout(timers.get(id));
      timers.set(id, window.setTimeout(() => setSpeaking((now) => new Set([...now].filter((other) => other !== id))), 450));
      setSpeaking((now) => now.has(id) ? now : new Set([...now, id]));
    });
    return () => {
      timers.forEach((timer) => window.clearTimeout(timer));
      void social.then((stop) => stop());
      void talking.then((stop) => stop());
    };
  }, [send, update]);

  // The stream ended, and with it everything the room shared. Voice never starts again by itself.
  useEffect(() => {
    if (active) return;
    // A host that only waits for the next guest keeps its session, and with it the microphone.
    if (voiceOn.current) void invoke("set_voice", VOICE_OFF).catch(() => {});
    files.current.forEach((file) => file.close?.());
    files.current.clear();
    update(() => EMPTY_SOCIAL);
    setVoiceState(VOICE_OFF);
    setUnread(0);
    setControlAsked(false);
    setError(null);
  }, [active, update]);

  const attempt = useCallback(async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
      return true;
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      return false;
    }
  }, []);

  const face = useRef<string | null>(null);
  face.current = small;
  const names = useRef<string | null>(null);
  names.current = myName;
  const mine = () => ({ key: String(nextKey.current++), from: current.current.me ?? 0, name: names.current ?? "You", avatar: face.current, mine: true, at: Date.now() });

  const say = useCallback((text: string) => attempt(async () => {
    const sent = await invoke<string>("send_chat", { text });
    update((state) => addItem(state, { ...mine(), kind: "text", text: sent }));
  }), [attempt, update]);

  const offer = useCallback((list: Iterable<FileSource> | null | Promise<FileSource[]>) => attempt(async () => {
    // One bad file must not hold back the others.
    let problem: unknown = null;
    for (const file of (list instanceof Promise ? await list : list) ?? []) {
      const id = crypto.getRandomValues(new Uint32Array(1))[0];
      try {
        if (file.size > MAX_FILE_BYTES) throw `${file.name} is over 1 GB.`;
        files.current.set(id, file);
        const preview = await asPicture(file).then((picture) => picture && chatPreview(picture)).catch(() => null);
        await invoke("offer_file", { id, name: file.name, size: file.size, preview });
        update((state) => addItem(state, { ...mine(), kind: "file", id, file: file.name, size: file.size, preview, sent: {}, got: null }));
      } catch (reason) {
        files.current.delete(id);
        file.close?.();
        problem ??= reason;
      }
    }
    if (problem) throw problem;
  }), [attempt, update]);

  /** True while files are dragged over the window. */
  const [dropping, setDropping] = useState(false);
  const canSend = state.people.some((person) => person.social && person.id !== state.me);
  useEffect(() => {
    let left: number | undefined;
    const hasFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;
    const over = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      // Always, or the window would open the file instead of Desklasso.
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = canSend ? "copy" : "none";
      if (!canSend) return;
      setDropping(true);
      // Leaving the window is not reported reliably; a drag over it repeats this all the time.
      window.clearTimeout(left);
      left = window.setTimeout(() => setDropping(false), 400);
    };
    const drop = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      window.clearTimeout(left);
      setDropping(false);
      const list = [...event.dataTransfer?.files ?? []];
      if (!canSend || !list.length) return;
      void offer(list).then((sent) => {
        if (sent && !visible.current) notice.current(`${list.length === 1 ? list[0].name : `${list.length} files`}: offered in the chat`);
      });
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => {
      window.clearTimeout(left);
      window.removeEventListener("dragover", over);
      window.removeEventListener("drop", drop);
    };
  }, [canSend, offer]);

  const askGames = useCallback(() => attempt(async () => {
    if (current.current.me !== HOST_ID) return invoke("ask_games");
    const list = await invoke<Game[]>("list_games");
    update((state) => ({ ...state, games: { on: true, list } }));
  }), [attempt, update]);
  const startGame = useCallback((game: Game) => attempt(async () => {
    await invoke(current.current.me === HOST_ID ? "start_game" : "ask_start_game", { id: game.id });
  }), [attempt]);

  const askControl = useCallback(() => attempt(async () => {
    await invoke("ask_control");
    setControlAsked(true);
  }), [attempt]);
  /** The host decided about this guest's wish. */
  const answered = useCallback((slot: number) => update((state) => ({ ...state, wants: state.wants.filter((id) => id !== slot) })), [update]);

  const answer = useCallback((from: number, id: number, accept: boolean) => attempt(async () => {
    await invoke("answer_file", { from, id, accept });
    update((state) => setTransfer(state, from, id, accept ? 0 : "stopped"));
  }), [attempt, update]);

  const cancel = useCallback((peer: number, id: number) => attempt(async () => {
    await invoke("cancel_file", { peer, id });
    update((state) => setTransfer(state, peer, id, "stopped"));
  }), [attempt, update]);

  const setVoice = useCallback(async (next: typeof VOICE_OFF) => {
    setVoiceBusy(true);
    await attempt(async () => {
      if (next.joined) await askForMicrophone().catch(() => {});
      const problem = await invoke<string | null>("set_voice", next);
      // Voice that just started has everyone at 100%.
      if (next.joined && !voiceOn.current) for (const [who, percent] of Object.entries(volumesNow.current)) {
        void invoke("set_person_volume", { who: Number(who), percent }).catch(() => {});
      }
      setVoiceState(next);
      if (problem) setError(`${problem} You can still listen.`);
    });
    setVoiceBusy(false);
  }, [attempt]);

  const setVolume = useCallback((who: number, percent: number) => {
    setVolumes((now) => ({ ...now, [who]: percent }));
    void invoke("set_person_volume", { who, percent }).catch(() => {});
  }, []);
  // The next guest with the same number starts at the usual loudness.
  useEffect(() => {
    for (const who of Object.keys(volumes).map(Number)) {
      if (state.people.some((person) => person.id === who)) continue;
      setVolumes(({ [who]: _, ...rest }) => rest);
      void invoke("set_person_volume", { who, percent: 100 }).catch(() => {});
    }
  }, [state.people, volumes]);

  const setVisible = useCallback((shown: boolean) => {
    visible.current = shown;
    if (shown) setUnread(0);
  }, []);

  return { ...state, myAvatar: small, voice, voiceBusy, error, unread, speaking, volumes, setVolume, dropping, controlAsked, askControl, answered, askGames, startGame, say, offer, answer, cancel, setVoice, setVisible };
}

export type Social = ReturnType<typeof useSocial>;
