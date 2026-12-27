import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { askForMicrophone } from "./useSocial";
import { useSaved } from "./saved";
import { playSound } from "./callSounds";
import type { Preview } from "./streamPreview";
import { mySound, readVoiceOptions, roomName, roomNews, roomSound, type RoomView, type VoiceOptions } from "./voiceRoom";

const HERE = "__TAURI_INTERNALS__" in window;
/** Someone counts as talking until this long after their last sound. */
const SPEAKING_MS = 450;
/** How long someone has to send the link to their stream. */
const WATCH_MS = 12_000;
/** Whoever is there already is met one by one within this time, without a sound for each. */
const MEETING_MS = 3_000;

interface Options {
  name: string | null;
  avatar: string | null;
  /** This device shares a screen that others in the voice chat may watch. */
  streaming: boolean;
  onNotice: (text: string) => void;
  /** Runs before a voice chat starts: only one can use the microphone. */
  beforeJoin: () => Promise<void>;
  /** The link to a stream this person asked to watch. */
  onWatch: (link: string, name: string) => void;
}

/** The voice chat this device is in, which goes on whatever happens to streams. */
export function useVoiceRoom({ name, avatar, streaming, onNotice, beforeJoin, onWatch }: Options) {
  const [room, setRoom] = useState<RoomView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Kept for the next voice chat: whoever left muted does not want to be heard by surprise.
  const [me, saveMe] = useSaved("vmax.voiceMe", { muted: false, deafened: false });
  /** This device opened the voice chat, so it may show it to friends. */
  const [mine, setMine] = useState(false);
  /** When this device came in. */
  const [since, setSince] = useState(0);
  const cameIn = useRef(0);
  /** Who is talking; null is this device. */
  const [speaking, setSpeaking] = useState<ReadonlySet<number | null>>(new Set());
  const [volumes, setVolumes] = useState<Record<number, number>>({});
  /** The last look at each stream that others share here. */
  const [previews, setPreviews] = useState<Record<number, Preview>>({});
  const [asked, setAsked] = useState<number | null>(null);
  const [saved, setSaved] = useSaved<unknown>("vmax.voice", null);
  const options = readVoiceOptions(saved);
  const now = useRef({ room, me, asked, name, avatar, streaming, onNotice, beforeJoin, onWatch, tones: options.tones });
  now.current = { room, me, asked, name, avatar, streaming, onNotice, beforeJoin, onWatch, tones: options.tones };
  const change = (patch: Partial<VoiceOptions>) => setSaved({ ...options, ...patch });
  const key = JSON.stringify(options);
  useEffect(() => {
    if (!HERE) return;
    const { threshold, duckOn, duck, tones: _, previews: _previews, ...rest } = readVoiceOptions(JSON.parse(key));
    void invoke("set_voice_options", { options: { ...rest, threshold_db: threshold, duck: duckOn ? duck : 0 } }).catch(() => {});
  }, [key]);

  const show = useCallback((next: RoomView | null) => {
    const before = now.current.room;
    if (before && next) roomNews(before.people, next.people).forEach((text) => now.current.onNotice(text));
    const sound = roomSound(before, next, now.current.me.deafened);
    if (sound && now.current.tones && !(before && next && Date.now() - cameIn.current < MEETING_MS)) playSound(sound);
    if (!before && next) setSince(cameIn.current = Date.now());
    now.current.room = next;
    setRoom(next);
    if (next) return;
    setMine(false);
    setVolumes({});
    setPreviews({});
    setSpeaking(new Set());
    setAsked(null);
  }, []);

  useEffect(() => {
    if (!HERE) return;
    // The page was loaded again while the voice chat went on.
    void invoke<RoomView | null>("voice_room").then((room) => {
      if (!room || now.current.room) return;
      saveMe({ muted: room.me.muted, deafened: room.me.deafened });
      show(room);
    }).catch(() => {});
    const timers = new Map<number | null, number>();
    const listening = [
      listen<RoomView | null>("vmax://voice-room", ({ payload }) => show(payload)),
      listen<number | null>("vmax://voice-room-speaking", ({ payload: id }) => {
        window.clearTimeout(timers.get(id));
        timers.set(id, window.setTimeout(() => setSpeaking((all) => new Set([...all].filter((other) => other !== id))), SPEAKING_MS));
        setSpeaking((all) => all.has(id) ? all : new Set([...all, id]));
      }),
      listen<[number, Preview]>("vmax://voice-room-preview", ({ payload: [id, preview] }) => {
        setPreviews(({ [id]: _, ...rest }) => preview.width > 0 ? { ...rest, [id]: preview } : rest);
      }),
      listen<string | null>("vmax://voice-room-watch", ({ payload: link }) => {
        const { asked, room, onNotice, onWatch } = now.current;
        const person = room?.people.find((person) => person.id === asked);
        if (!person) return;
        setAsked(null);
        if (link) onWatch(link, roomName(person));
        else onNotice(`${roomName(person)} does not share a screen right now`);
      }),
    ];
    return () => {
      timers.forEach((timer) => window.clearTimeout(timer));
      listening.forEach((one) => void one.then((stop) => stop()));
    };
  }, [show]);

  // A picture of a stream that ended is no preview any more.
  useEffect(() => {
    const live = new Set(room?.people.filter((person) => person.streaming).map((person) => String(person.id)));
    setPreviews((all) => Object.keys(all).every((id) => live.has(id)) ? all : Object.fromEntries(Object.entries(all).filter(([id]) => live.has(id))));
  }, [room]);

  const setMe = (next: typeof me) => {
    const sound = mySound(me, next);
    if (sound && options.tones) playSound(sound);
    saveMe(next);
  };

  const wasStreaming = useRef(streaming);
  useEffect(() => {
    if (wasStreaming.current !== streaming && now.current.room && now.current.tones) playSound(streaming ? "live" : "live-off");
    wasStreaming.current = streaming;
  }, [streaming]);

  // The others see every change of name, picture, microphone and sharing.
  const inRoom = room !== null;
  useEffect(() => {
    if (inRoom) void invoke("voice_room_me", { me: { name, avatar, streaming, ...me } }).catch(() => {});
  }, [inRoom, name, avatar, streaming, me]);

  const join = useCallback(async (link?: string) => {
    setBusy(true);
    setError(null);
    try {
      if (!HERE) throw "Voice chat only works in the Desklasso app.";
      await now.current.beforeJoin();
      await askForMicrophone().catch(() => {});
      const { name, avatar, streaming, me } = now.current;
      const joined = await invoke<{ room: RoomView; problem: string | null }>("voice_room_join", { link: link ?? null, me: { name, avatar, streaming, ...me } });
      show(joined.room);
      setMine(!link);
      if (joined.problem) setError(`${joined.problem} You can still listen.`);
      return joined.room;
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      return null;
    } finally {
      setBusy(false);
    }
  }, [show]);

  const leave = useCallback(async () => {
    setBusy(true);
    setError(null);
    await invoke("voice_room_leave").catch((reason) => setError(String(reason)));
    setBusy(false);
  }, []);

  const setVolume = useCallback((who: number, percent: number) => {
    setVolumes((all) => ({ ...all, [who]: percent }));
    void invoke("voice_room_volume", { who, percent }).catch(() => {});
  }, []);

  const watch = useCallback(async (who: number) => {
    setError(null);
    setAsked(who);
    try {
      await invoke("voice_room_watch", { who });
    } catch (reason) {
      setAsked(null);
      setError(String(reason));
    }
  }, []);
  useEffect(() => {
    if (asked === null) return;
    const timer = window.setTimeout(() => {
      setAsked(null);
      setError("Their stream did not answer. Try again.");
    }, WATCH_MS);
    return () => window.clearTimeout(timer);
  }, [asked]);

  return { room, since, busy, error, me, setMe, mine, name, avatar, speaking, previews, volumes, setVolume, asked, join, leave, watch, options, change };
}

export type VoiceRoom = ReturnType<typeof useVoiceRoom>;
