/* Chat, files and voice of one room, as src-tauri/src/social.rs reports them. */

/** The host in the people list; guests are 0 to 3, by player slot. */
export const HOST_ID = 0xfe;
export const MAX_FILE_BYTES = 1024 ** 3;

export interface Person {
  id: number;
  name: string | null;
  /** False when this guest's Desklasso is too old for chat. */
  social: boolean;
  voice: boolean;
  muted: boolean;
  /** What they sent about themselves; the roster never has it. */
  profile?: Profile;
}

export interface Profile { name: string | null; avatar: string | null }

/** Bytes that arrived, or how it ended. */
export type Transfer = number | "done" | "stopped";

export type ChatItem = { key: string; from: number; name: string; avatar?: string | null; mine: boolean; at: number; /** What answers and reactions point at; 0 from versions without them. */ id: number; /** Who put which sign on it. */ reactions?: Record<string, number[]> } & (
  | { kind: "text"; text: string; /** The id of the message this one answers. */ reply?: number | null }
  | {
    kind: "file"; file: string; size: number;
    /** A small picture, when the file is one. */
    preview?: string | null;
    /** For my own file: how far each person who took it is. */
    sent: Record<number, Transfer>;
    /** For somebody else's: null until I answer. */
    got: Transfer | null;
  }
);

export type SocialEvent =
  | { from: number; message:
    | { type: "roster"; you: number; people: Person[] }
    | { type: "chat"; text: string; id?: number; reply?: number | null }
    | { type: "react"; id: number; emoji: string; on: boolean }
    | { type: "typing" }
    | ({ type: "profile" } & Profile)
    | { type: "file_offer"; id: number; name: string; size: number; preview?: string | null }
    | { type: "games"; on: boolean; first: boolean; list: Game[] }
    | { type: "game_started"; name: string }
    | ({ type: "features" } & HostFeatures)
    | ({ type: "control" } & ControlRights)
    | { type: "ask_control" }
    | { type: "file_accept" | "file_cancel"; id: number }
    | { type: "voice" } }
  | { from: number; id: number; received: number; path: string | null };

export interface Game { id: number; name: string }
/** What this host takes from a guest besides mouse, keyboard and controller. */
export interface HostFeatures { pen: boolean; draw: boolean }

/** What the host lets this device use. All false means it can only watch. */
export interface ControlRights { keyboard: boolean; mouse: boolean; controller: boolean }

export interface SocialState {
  /** My own id, or null without a room that can chat. */
  me: number | null;
  people: Person[];
  items: ChatItem[];
  /** The host's games once asked for; `on` is false while the host does not share them. */
  games: { on: boolean; list: Game[] } | null;
  /** The game the host started last because someone here asked. */
  playing: string | null;
  features: HostFeatures;
  /** Null until the host says; versions before 8.3 never do, and decide without a word. */
  control: ControlRights | null;
  /** Guests that asked this host for control, the first one first. */
  wants: number[];
  /** Who writes right now, and since when. */
  typing: Record<number, number>;
}

/** The same list as in src-tauri/src/social.rs. */
export const REACTIONS = ["👍", "❤️", "😂", "😮", "😢", "🎉", "🔥", "👀"] as const;
/** Someone counts as writing until this long after their last sign of it. */
export const TYPING_MS = 4_000;

export const EMPTY_SOCIAL: SocialState = { me: null, people: [], items: [], games: null, playing: null, features: { pen: false, draw: false }, control: null, wants: [], typing: {} };
/** Old lines go first. */
const MAX_ITEMS = 300;

export function personName(people: readonly Person[], id: number): string {
  const person = people.find((person) => person.id === id);
  const name = person?.profile?.name || person?.name;
  return name || (id === HOST_ID ? "Host" : `Player ${id + 1}`);
}

export function addItem(state: SocialState, item: ChatItem): SocialState {
  return { ...state, items: [...state.items, item].slice(-MAX_ITEMS) };
}

/** Puts a sign on a message, or takes it away. */
export function react(state: SocialState, from: number, id: number, emoji: string, on: boolean): SocialState {
  if (!id) return state;
  return {
    ...state,
    items: state.items.map((item) => {
      if (item.id !== id) return item;
      const others = (item.reactions?.[emoji] ?? []).filter((who) => who !== from);
      const { [emoji]: _, ...rest } = item.reactions ?? {};
      const now = on ? [...others, from] : others;
      return { ...item, reactions: now.length ? { ...rest, [emoji]: now } : rest };
    }),
  };
}

/** Changes one file's progress: mine towards `peer`, or the one `peer` offered. */
export function setTransfer(state: SocialState, peer: number, id: number, next: Transfer): SocialState {
  return {
    ...state,
    items: state.items.map((item) => {
      if (item.kind !== "file" || item.id !== id) return item;
      const now = item.mine ? item.sent[peer] : item.from === peer ? item.got : "done";
      // Something that ended stays ended.
      if (now === "done" || now === "stopped") return item;
      return item.mine ? { ...item, sent: { ...item.sent, [peer]: next } } : { ...item, got: next };
    }),
  };
}

export function applySocial(state: SocialState, event: SocialEvent, key: string, at = Date.now()): SocialState {
  const { from } = event;
  if (!("message" in event)) return setTransfer(state, from, event.id, event.path ? "done" : event.received);
  const { message } = event;
  const about = { key, from, name: personName(state.people, from), avatar: state.people.find((person) => person.id === from)?.profile?.avatar, mine: false, at };
  switch (message.type) {
    case "roster": {
      const here = new Set(message.people.map((person) => person.id));
      const people = message.people.map((person) => {
        const profile = state.people.find((before) => before.id === person.id)?.profile;
        return profile && !person.profile ? { ...person, profile } : person;
      });
      let next: SocialState = { ...state, me: message.you, people, wants: state.wants.filter((id) => here.has(id)) };
      // A transfer with someone who left is over.
      for (const item of state.items) {
        if (item.kind !== "file") continue;
        for (const peer of item.mine ? Object.keys(item.sent).map(Number) : [item.from]) {
          if (!here.has(peer)) next = setTransfer(next, peer, item.id, "stopped");
        }
      }
      return next;
    }
    case "profile": {
      const profile = { name: message.name, avatar: message.avatar };
      return { ...state, people: state.people.map((person) => person.id === from ? { ...person, profile } : person) };
    }
    case "chat": {
      const { [from]: _, ...typing } = state.typing;
      const id = message.id ?? 0;
      // Sent again after a break in the connection.
      if (id && state.items.some((item) => item.id === id && item.from === from)) return state;
      return addItem({ ...state, typing }, { ...about, kind: "text", text: message.text, id, reply: message.reply ?? null });
    }
    case "react":
      return react(state, from, message.id, message.emoji, message.on);
    case "typing":
      return { ...state, typing: { ...state.typing, [from]: at } };
    case "file_offer":
      if (state.items.some((item) => item.kind === "file" && item.id === message.id && item.from === from)) return state;
      return addItem(state, { ...about, kind: "file", id: message.id, file: message.name, size: message.size, preview: message.preview, sent: {}, got: null });
    case "games":
      return { ...state, games: { on: message.on, list: message.first ? message.list : [...state.games?.list ?? [], ...message.list] } };
    case "game_started":
      return { ...addItem(state, { ...about, kind: "text", id: 0, text: `started ${message.name}` }), playing: message.name };
    case "features":
      return { ...state, features: { pen: message.pen === true, draw: message.draw === true } };
    case "control":
      return { ...state, control: { keyboard: message.keyboard === true, mouse: message.mouse === true, controller: message.controller === true } };
    case "ask_control":
      return state.wants.includes(from) ? state : { ...state, wants: [...state.wants, from] };
    case "file_cancel":
      return setTransfer(state, from, message.id, "stopped");
    default:
      return state;
  }
}

/** True while nothing this device sends would reach the host. */
export function onlyWatches(control: ControlRights | null): boolean {
  return !!control && !control.keyboard && !control.mouse && !control.controller;
}

/** Lines by the same person within this time share one name. */
const SAME_TURN_MS = 5 * 60_000;

export function startsTurn(items: readonly ChatItem[], index: number): boolean {
  const [before, item] = [items[index - 1], items[index]];
  // The next guest can get the same number, so the name counts too.
  return !before || before.from !== item.from || before.name !== item.name || item.at - before.at > SAME_TURN_MS;
}

export function fileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 ** 2) return `${Math.round(bytes / 1024)} KB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

/** "42%", "Done" or "Stopped". */
export function transferLabel(transfer: Transfer, size: number): string {
  if (transfer === "done") return "Done";
  if (transfer === "stopped") return "Stopped";
  return `${Math.min(99, Math.floor((transfer / size) * 100))}%`;
}
