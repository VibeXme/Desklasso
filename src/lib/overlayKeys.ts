/** F6, F7 and F8 as the app's own keys; "open" is Ctrl+Shift+O and "mute" Ctrl+Shift+F9. */
export type OverlayKey = "open" | "stats" | "voice" | "all" | "mute";
export const OVERLAY_KEYS: Readonly<Record<string, OverlayKey>> = { F6: "stats", F7: "voice", F8: "all" };

export interface OverlayState {
  on: boolean;
  /** F8, until it is pressed again or the stream ends. */
  hidden: boolean;
  stats: boolean;
  voices: boolean;
  /** The performance line in a viewer's own control bar, which F6 shows and hides too; null on a host. */
  bar: boolean | null;
}

/** What is shown after a key. One key never shows parts that were off and belong to another. */
export function afterOverlayKey(key: Exclude<OverlayKey, "mute">, was: OverlayState): OverlayState {
  const viewer = was.bar !== null;
  if (key === "open") return { ...was, on: !was.on || was.hidden, hidden: false };
  if (key === "all") return was.on || viewer ? { ...was, hidden: !was.hidden } : { ...was, on: true, hidden: false };
  if (key === "voice") return was.on ? { ...was, hidden: false, voices: was.hidden || !was.voices } : was;
  if (!was.on && !viewer) return was;
  const show = was.hidden || !(was.on ? was.stats : was.bar);
  return { ...was, hidden: false, stats: show, bar: viewer ? show : null };
}
