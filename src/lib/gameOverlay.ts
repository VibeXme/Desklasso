import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { afterOverlayKey, type OverlayKey } from "./overlayKeys";
import { personName, type ChatItem } from "./social";
import type { Social } from "./useSocial";
import type { VoiceRoom } from "./useVoiceRoom";
import { roomName } from "./voiceRoom";

/* The window itself is made in src-tauri/src/game_overlay.rs and drawn by components/GameOverlay. */

export const OVERLAY_LABEL = "game-overlay";
const DATA = "vmax://game-overlay";
const READY = "vmax://game-overlay-ready";
const KEY = "vmax.gameOverlay";
/** A message leaves the overlay after this long. */
export const MESSAGE_MS = 12_000;
const MAX_LINES = 5;

const OPTIONS_KEY = "vmax.gameOverlayOptions";
export const CORNERS = [["top-left", "Top left"], ["top-right", "Top right"], ["bottom-left", "Bottom left"], ["bottom-right", "Bottom right"]] as const;
export interface OverlayOptions {
  corner: (typeof CORNERS)[number][0];
  /** In percent. */
  size: number;
  stats: boolean;
  voices: boolean;
  messages: boolean;
}

export function readOverlayOptions(saved: unknown): OverlayOptions {
  const value = (typeof saved === "object" && saved !== null ? saved : {}) as Partial<Record<keyof OverlayOptions, unknown>>;
  return {
    corner: CORNERS.find(([id]) => id === value.corner)?.[0] ?? "top-left",
    size: typeof value.size === "number" && value.size >= 70 && value.size <= 160 ? value.size : 100,
    stats: value.stats !== false,
    voices: value.voices !== false,
    messages: value.messages !== false,
  };
}

export interface OverlayLine { key: string; name: string; avatar: string | null; text: string; at: number }
export interface OverlayData {
  ping: number;
  fps: number;
  voices: { id: number; name: string; avatar: string | null; muted: boolean; speaking: boolean }[];
  lines: OverlayLine[];
  corner: OverlayOptions["corner"];
  size: number;
  showStats: boolean;
}

/** What others wrote lately. My own lines are no news to me. */
export function recentLines(items: readonly ChatItem[], now: number): OverlayLine[] {
  return items
    .filter((item) => !item.mine && now - item.at < MESSAGE_MS)
    .slice(-MAX_LINES)
    .map((item) => ({ key: item.key, name: item.name, avatar: item.avatar ?? null, at: item.at, text: item.kind === "text" ? item.text : `sent ${item.file}` }));
}

/** Keeps the overlay window open while `on`, and up to date. */
export function useGameOverlay(active: boolean, host: boolean, social: Social, room: VoiceRoom, ping: number, fps: number,
  bar: { shown: boolean; show: (shown: boolean) => void }, onError: (message: string) => void) {
  const [on, setOn] = useState(() => {
    try { return localStorage.getItem(KEY) === "1"; } catch { return false; }
  });
  const [ready, setReady] = useState(0);
  const [hidden, setHidden] = useState(false);
  useEffect(() => { if (!active) setHidden(false); }, [active]);
  const [options, setOptions] = useState(() => {
    try { return readOverlayOptions(JSON.parse(localStorage.getItem(OPTIONS_KEY) ?? "null")); } catch { return readOverlayOptions(null); }
  });
  const change = (patch: Partial<OverlayOptions>) => {
    const next = { ...options, ...patch };
    setOptions(next);
    try { localStorage.setItem(OPTIONS_KEY, JSON.stringify(next)); } catch { /* It still works until Desklasso closes. */ }
  };
  const press = (key: Exclude<OverlayKey, "mute">) => {
    const was = { on, hidden, stats: options.stats, voices: options.voices, bar: host ? null : bar.shown };
    const next = afterOverlayKey(key, was);
    setHidden(next.hidden);
    if (next.stats !== was.stats || next.voices !== was.voices) change({ stats: next.stats, voices: next.voices });
    if (next.bar !== null && next.bar !== was.bar) bar.show(next.bar);
    if (next.on === on) return;
    setOn(next.on);
    try { localStorage.setItem(KEY, next.on ? "1" : "0"); } catch { /* It still works until Desklasso closes. */ }
  };
  const { corner, size, stats, voices, messages } = options;
  const place = { corner, scale: size / 100 };
  const open = on && active && !hidden;
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window) || !open) return;
    const started = listen(READY, () => setReady((count) => count + 1));
    void started.then(() => invoke("set_game_overlay", { on: true, host, ...place })).catch((error) => {
      setOn(false);
      onError(`The game overlay did not open: ${String(error)}`);
    });
    return () => {
      void started.then((stop) => stop());
      void invoke("set_game_overlay", { on: false, host, ...place }).catch(() => {});
    };
  }, [open, host]);
  // Only once the window is there: this moves it.
  useEffect(() => {
    if (open && ready) void invoke("set_game_overlay", { on: true, host, ...place }).catch(() => {});
  }, [open, ready, host, corner, size]);
  const { people, speaking, items, me, myAvatar } = social;
  useEffect(() => {
    if (!open) return;
    const data: OverlayData = {
      ping: Math.round(ping),
      fps: Math.round(fps),
      voices: !voices ? [] : room.room ? [
        { id: -1, name: "You", avatar: room.avatar, muted: room.me.muted || room.me.deafened, speaking: room.speaking.has(null) },
        ...room.room.people.map((person) => ({ id: person.id, name: roomName(person), avatar: person.avatar, muted: person.muted || person.deafened, speaking: room.speaking.has(person.id) })),
      ] : people.filter((person) => person.voice).map((person) => ({
        id: person.id, name: person.id === me ? "You" : personName(people, person.id),
        avatar: (person.id === me ? myAvatar : person.profile?.avatar) ?? null,
        muted: person.muted, speaking: speaking.has(person.id),
      })),
      lines: messages ? recentLines(items, Date.now()) : [],
      corner, size, showStats: stats,
    };
    void emitTo(OVERLAY_LABEL, DATA, data).catch(() => {});
  }, [open, ready, room.room, room.me, room.speaking, room.avatar, people, speaking, items, me, myAvatar, Math.round(ping), Math.round(fps), corner, size, stats, voices, messages]);
  return { on, hidden, toggle: () => press("open"), press, options, change };
}

export type GameOverlayControl = ReturnType<typeof useGameOverlay>;

export function listenAsOverlay(show: (data: OverlayData) => void): () => void {
  const listening = listen<OverlayData>(DATA, ({ payload }) => show(payload));
  void listening.then(() => emitTo("main", READY)).catch(() => {});
  return () => void listening.then((stop) => stop());
}
