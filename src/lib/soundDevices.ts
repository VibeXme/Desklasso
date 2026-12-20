import { invoke } from "@tauri-apps/api/core";

export interface SoundDevice { id: string; name: string }
/** The microphone and speaker used in Desklasso; "" follows the system. */
export interface SoundChoice { input: string; output: string }

const KEY = "vmax.sound-devices";

export function loadSoundChoice(): SoundChoice {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Record<keyof SoundChoice, unknown>> | null;
    const text = (value: unknown) => typeof value === "string" ? value : "";
    return { input: text(saved?.input), output: text(saved?.output) };
  } catch {
    return { input: "", output: "" };
  }
}

/** Switches running voice and stream sound at once. */
export function applySoundChoice({ input, output }: SoundChoice): Promise<void> {
  return invoke("set_sound_devices", { input: input || null, output: output || null });
}

export function saveSoundChoice(choice: SoundChoice): Promise<void> {
  localStorage.setItem(KEY, JSON.stringify(choice));
  return applySoundChoice(choice);
}
