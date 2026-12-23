/** Chosen instead of one screen's id: all of them in one picture. */
export const ALL_SCREENS = "*all*";

/** One of the host's screens, as the host lists it. */
export interface HostScreen {
  id: string;
  width: number;
  height: number;
  main?: boolean;
  /** Its place on the host's desktop. Missing from hosts before 7.15. */
  x?: number;
  y?: number;
}

/** The host's screens and the one the stream shows. `current` null is Automatic. */
export interface HostScreens {
  displays: HostScreen[];
  current: string | null;
  can_switch: boolean;
  /** The host decides when this viewer picks a screen. False from hosts before 7.8. */
  can_ask: boolean;
  /** The host can show all of its screens at once. False from hosts before 7.15. */
  can_combine?: boolean;
}

export const isAllScreens = (menu: HostScreens | null) => menu?.current === ALL_SCREENS;

/** "Screen 2 · 2560×1440", numbered the way the host lists them, main screen first. */
export function screenLabel(screens: HostScreen[], screen: HostScreen): string {
  const number = screens.findIndex((item) => item.id === screen.id) + 1;
  const name = screen.main ? "Main screen" : `Screen ${number}`;
  return `${name} · ${screen.width}×${screen.height}`;
}

/** The choice after `current` for Ctrl+Shift+D: Automatic, each screen, all of them, then round again. */
export function nextScreen(menu: HostScreens): string | null {
  const ids: (string | null)[] = [null, ...menu.displays.map((screen) => screen.id), ...menu.can_combine ? [ALL_SCREENS] : []];
  const at = ids.indexOf(menu.current);
  return ids[(at + 1) % ids.length] ?? null;
}

/** Keeps a message from the host only when it has the expected shape. */
export function parseHostScreens(payload: unknown): HostScreens | null {
  if (!payload || typeof payload !== "object") return null;
  const value = payload as Record<string, unknown>;
  if (!Array.isArray(value.displays)) return null;
  const displays = value.displays.filter((item): item is HostScreen =>
    !!item && typeof item === "object"
    && typeof (item as HostScreen).id === "string"
    && Number.isFinite((item as HostScreen).width)
    && Number.isFinite((item as HostScreen).height));
  const choice = displays.length > 1;
  const canCombine = value.can_combine === true && choice;
  const known = displays.some((screen) => screen.id === value.current) || (canCombine && value.current === ALL_SCREENS);
  return {
    displays,
    current: typeof value.current === "string" && known ? value.current : null,
    can_switch: value.can_switch === true && choice,
    can_ask: value.can_ask === true && choice,
    can_combine: canCombine,
  };
}
