import { invoke } from "@tauri-apps/api/core";
import type { CallSound } from "./voiceRoom";

/** Plays on the speaker picked in Desklasso. Without one, the screen says the same. */
export function playSound(name: CallSound) {
  if ("__TAURI_INTERNALS__" in window) void invoke("play_call_sound", { name }).catch(() => {});
}
