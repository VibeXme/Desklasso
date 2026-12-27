import { invoke } from "@tauri-apps/api/core";
import type { CallSound } from "./voiceRoom";

/** Plays on the speaker picked in Desklasso. Without one, the screen says the same. */
export function playSound(name: CallSound) {
  if ("__TAURI_INTERNALS__" in window) void invoke("play_call_sound", { name }).catch(() => {});
}

/** Rings until this is called again, for half a minute at most. Null is silence. */
export function ring(kind: "incoming" | "outgoing" | null) {
  if ("__TAURI_INTERNALS__" in window) void invoke("ring_call", { name: kind }).catch(() => {});
}
