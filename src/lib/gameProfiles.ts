import { readControllerLayout, type ControllerLayout } from "../config/touchController.ts";

/** What this device uses while one game is played. */
export interface GameProfile {
  layout: ControllerLayout;
  /** The most the host may send; null is the host's own limit. */
  mbps: number | null;
  /** 0 is as fast as the screen. */
  fps: number;
}

export type GameProfiles = Readonly<Record<string, GameProfile>>;

export const FPS_PICKS = [0, 30, 60, 90, 120];
const KEY = "vmax.gameProfiles";
const MAX_GAMES = 100;

/** Saved profiles, with anything unusable replaced by the usual settings. */
export function readProfiles(saved: string | null): GameProfiles {
  try {
    const entries = Object.entries(JSON.parse(saved ?? "{}") as Record<string, Partial<GameProfile> | null>);
    return Object.fromEntries(entries.slice(0, MAX_GAMES).map(([name, profile]) => [name, {
      layout: readControllerLayout(profile?.layout),
      mbps: Number(profile?.mbps) >= 1 ? Math.round(Number(profile?.mbps)) : null,
      fps: FPS_PICKS.includes(Number(profile?.fps)) ? Number(profile?.fps) : 0,
    }]));
  } catch {
    return {};
  }
}

export function loadProfiles(): GameProfiles {
  try { return readProfiles(localStorage.getItem(KEY)); } catch { return {}; }
}

export function storeProfiles(profiles: GameProfiles) {
  try { localStorage.setItem(KEY, JSON.stringify(profiles)); } catch { /* It still works until Desklasso closes. */ }
}

/** The saved name for a game the host started; launchers don't always spell it the same way. */
export function profileFor(profiles: GameProfiles, game: string): string | null {
  const plain = (name: string) => name.normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
  const wanted = plain(game);
  return Object.keys(profiles).find((name) => plain(name) === wanted) ?? null;
}
