/* A voice chat that needs no stream, as src-tauri/src/voice_room.rs reports it. */

export interface RoomPerson {
  id: number;
  /** False while their connection is being made again. */
  connected: boolean;
  name: string | null;
  avatar: string | null;
  muted: boolean;
  deafened: boolean;
  /** Shares a screen the others may watch. */
  streaming: boolean;
  /** Their Desklasso has text chat here; versions before 8.5 do not. */
  chat: boolean;
}

/** This device in the chat of a voice chat, where the others have numbers below 250. */
export const ROOM_ME = 250;

export interface RoomView {
  link: string;
  me: { muted: boolean; deafened: boolean };
  people: RoomPerson[];
}

export const MAX_ROOM = 8;

/** True for the link of a voice chat, not a stream. */
export function isRoomLink(link: string): boolean {
  return /^vmax:\/\/join\/voice\?/i.test(link.trim());
}

/** Everyone in a voice chat has a link of their own to it; the key in them is the same. */
export function sameRoom(one: string | null | undefined, other: string | null | undefined): boolean {
  const key = (link: string | null | undefined) => /[?&]key=([^&]+)/.exec(link ?? "")?.[1];
  return key(one) !== undefined && key(one) === key(other);
}

export function roomName(person: RoomPerson): string {
  return person.name ?? `Guest ${person.id + 1}`;
}

/** Everyone keeps their own colour, on every device. */
export function personHue(name: string): number {
  let sum = 0;
  for (const letter of name) sum = (sum * 31 + letter.codePointAt(0)!) % 9_973;
  return sum * 137 % 360;
}

/** 1 weak, 2 fair, 3 good. */
export function linkQuality(rttMs: number, lossPct: number): 1 | 2 | 3 {
  return rttMs > 250 || lossPct > 6 ? 1 : rttMs > 140 || lossPct > 2 ? 2 : 3;
}

export function callTime(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1_000));
  const two = (value: number) => String(value).padStart(2, "0");
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes}:${two(seconds % 60)}` : `${Math.floor(minutes / 60)}:${two(minutes % 60)}:${two(seconds % 60)}`;
}

/** What to say about who came, left or began to share since the last look. */
export function roomNews(before: readonly RoomPerson[], after: readonly RoomPerson[]): string[] {
  const was = new Map(before.map((person) => [person.id, person]));
  const here = new Set(after.map((person) => person.id));
  return [
    // Nobody has a name before the first connection.
    ...after.filter((person) => person.connected && !was.get(person.id)?.name && !(was.get(person.id)?.connected)).map((person) => `${roomName(person)} joined the voice chat`),
    ...after.filter((person) => person.streaming && !was.get(person.id)?.streaming).map((person) => `${roomName(person)} shares their screen`),
    ...before.filter((person) => !here.has(person.id) && person.name).map((person) => `${roomName(person)} left the voice chat`),
  ];
}

export type CallSound = "join" | "leave" | "mute" | "unmute" | "deafen" | "undeafen" | "live" | "live-off";

/** What a change in the voice chat sounds like. Coming in and leaving oneself is heard deafened too. */
export function roomSound(before: RoomView | null, after: RoomView | null, deafened: boolean): CallSound | null {
  if (!before || !after) return before === after ? null : after ? "join" : "leave";
  if (deafened) return null;
  // Nobody has a name before the first connection.
  const here = (room: RoomView) => room.people.filter((person) => person.name).length;
  const live = (room: RoomView) => room.people.filter((person) => person.streaming).length;
  if (here(after) !== here(before)) return here(after) > here(before) ? "join" : "leave";
  return live(after) === live(before) ? null : live(after) > live(before) ? "live" : "live-off";
}

/** What one's own buttons sound like. */
export function mySound(before: RoomView["me"], after: RoomView["me"]): CallSound | null {
  if (before.deafened !== after.deafened) return after.deafened ? "deafen" : "undeafen";
  return before.muted === after.muted ? null : after.muted ? "mute" : "unmute";
}

export interface VoiceOptions {
  echo: boolean;
  noise: boolean;
  gain: boolean;
  /** In dB, or null while Desklasso tells speech from noise by itself. */
  threshold: number | null;
  kbps: number;
  duckOn: boolean;
  /** How much quieter the stream gets while someone talks, in percent. */
  duck: number;
  /** Short sounds for coming, leaving, muting, sharing and calls. */
  tones: boolean;
  /** Others in the voice chat see a small picture of a shared screen before they watch it. */
  previews: boolean;
}

export const VOICE_KBPS = [32, 64, 96, 128] as const;
export const VOICE_QUALITY: Record<(typeof VOICE_KBPS)[number], string> = { 32: "Low data", 64: "Standard", 96: "High", 128: "Studio" };
const FIRST: VoiceOptions = { echo: true, noise: true, gain: true, threshold: null, kbps: 96, duckOn: true, duck: 70, tones: true, previews: true };

/** Saved options, with anything odd put back to normal. */
export function readVoiceOptions(saved: unknown): VoiceOptions {
  const value = (typeof saved === "object" && saved !== null ? saved : {}) as Partial<Record<keyof VoiceOptions, unknown>>;
  const within = (number: unknown, low: number, high: number) => typeof number === "number" && number >= low && number <= high ? number : null;
  return {
    echo: value.echo !== false,
    noise: value.noise !== false,
    gain: value.gain !== false,
    threshold: within(value.threshold, -80, 0),
    kbps: VOICE_KBPS.find((kbps) => kbps === value.kbps) ?? FIRST.kbps,
    duckOn: value.duckOn !== false,
    duck: within(value.duck, 50, 85) ?? FIRST.duck,
    tones: value.tones !== false,
    previews: value.previews !== false,
  };
}
