/*
 * Appearance Studio: base surface, accent, glass and backdrop, applied as CSS variables on <html>.
 * Saved on this device only. While a stream is on screen, `vmax-streaming` on <html> turns every
 * blur and backdrop off (see App.css), so the look never costs a frame.
 */

export type BaseTheme = "obsidian" | "midnight" | "graphite" | "frost" | "paper" | "retro" | "ink" | "evergreen" | "plum" | "umber" | "blueprint" | "pocket"
  | "black" | "abyss" | "cinder" | "phosphor" | "chalk" | "stone" | "rose" | "mint";
export type AccentMode = "auto" | "swatch" | "custom";
export type BackdropKind =
  | "aurora"
  | "cobalt"
  | "amber"
  | "sunset"
  | "sakura"
  | "forest"
  | "nebula"
  | "ocean"
  | "ember"
  | "cyber"
  | "paper"
  | "halftone"
  | "manga"
  | "blueprint"
  | "lcd"
  | "bokeh"
  | "carbon"
  | "horizon"
  | "prism"
  | "scanlines"
  | "chalk"
  | "rain"
  | "waves"
  | "contours"
  | "terrazzo"
  | "plain"
  | "wallpaper";
export type EffectsLevel = "auto" | "full" | "reduced";
export type WallpaperFit = "cover" | "contain";
export type FontChoice = "default" | "rounded" | "serif" | "mono" | "condensed" | "handwritten";

export interface Appearance {
  preset: string | null;
  base: BaseTheme;
  accentMode: AccentMode;
  accent: string;
  /** Where Auto-Grab takes its colours from. */
  sampleFrom: "backdrop" | "stream";
  /** Glass blur in px, 0 to 40. */
  blur: number;
  /** Glass surface opacity in %, 40 to 100. */
  opacity: number;
  /** Backdrop saturation behind glass in %, 100 to 200. */
  saturation: number;
  /** Card corner radius in px. */
  radius: number;
  backdrop: BackdropKind;
  /** Wallpaper dark scrim in %, 0 to 75. */
  wallpaperDim: number;
  /** Wallpaper softness blur in px, 0 to 24. */
  wallpaperBlur: number;
  wallpaperFit: WallpaperFit;
  effects: EffectsLevel;
  /** Size of everything outside the stream in %, 85 to 130. */
  scale: number;
  font: FontChoice;
  compact: boolean;
  /** How strongly the backdrop shows in %, 0 to 100. */
  backdropStrength: number;
  /** How far buttons stand out. */
  keys: KeyDepth;
  /** Stronger text, lines and edges. */
  contrast: boolean;
  /** The corner the stream's stats bar sits in; chat takes the other one. */
  overlaySide: OverlaySide;
  customCss: string;
  customCssOn: boolean;
}

export type KeyDepth = "flat" | "normal" | "deep";
export type OverlaySide = "left" | "right";

export const BASE_THEMES: { id: BaseTheme; name: string; light: boolean; colors: Record<string, string> }[] = [
  { id: "obsidian", name: "Obsidian", light: false, colors: { base: "#0a0e11", surface: "#10171b", card: "#19242a", line: "#2a3a43", text: "#eaf0f2", muted: "#b1bcc2", soft: "#c0cacf", softer: "#d0d8dc" } },
  { id: "midnight", name: "Midnight", light: false, colors: { base: "#080d1a", surface: "#0e1629", card: "#17233b", line: "#2a3a58", text: "#e8eefa", muted: "#b0bcd4", soft: "#c0cadf", softer: "#d0d9ea" } },
  { id: "graphite", name: "Graphite", light: false, colors: { base: "#0f0f11", surface: "#17171a", card: "#222226", line: "#36363c", text: "#f0f0f2", muted: "#b9b9c0", soft: "#c8c8ce", softer: "#d6d6db" } },
  { id: "umber", name: "Umber", light: false, colors: { base: "#130e0a", surface: "#1c1510", card: "#2a2019", line: "#463529", text: "#f7eee5", muted: "#cbbbaa", soft: "#d8caba", softer: "#e4d8ca" } },
  { id: "evergreen", name: "Evergreen", light: false, colors: { base: "#07120e", surface: "#0d1d17", card: "#152f25", line: "#284b3c", text: "#e9f5ef", muted: "#adc9bc", soft: "#bdd6ca", softer: "#cde3d9" } },
  { id: "plum", name: "Plum", light: false, colors: { base: "#140c17", surface: "#1d1323", card: "#2c1d34", line: "#4a3155", text: "#f9eef6", muted: "#cfb9d5", soft: "#dbc8e0", softer: "#e7d8eb" } },
  { id: "retro", name: "Violet Night", light: false, colors: { base: "#110a2a", surface: "#1a113e", card: "#281b58", line: "#463486", text: "#f7efff", muted: "#cbbeea", soft: "#d8ccf2", softer: "#e4daf9" } },
  { id: "blueprint", name: "Blueprint", light: false, colors: { base: "#0d2c5c", surface: "#113567", card: "#17407a", line: "#5f8bc9", text: "#f2f7ff", muted: "#c6d8f3", soft: "#d3e1f6", softer: "#e0eafa" } },
  { id: "black", name: "True Black", light: false, colors: { base: "#000000", surface: "#070708", card: "#111113", line: "#2c2c31", text: "#f4f4f6", muted: "#b4b4bc", soft: "#c4c4ca", softer: "#d4d4d9" } },
  { id: "abyss", name: "Abyss", light: false, colors: { base: "#04141c", surface: "#08202b", card: "#0f303d", line: "#22505f", text: "#e6f7fa", muted: "#a5c9d2", soft: "#b7d6dd", softer: "#c9e2e8" } },
  { id: "cinder", name: "Cinder", light: false, colors: { base: "#150a08", surface: "#200f0c", card: "#301814", line: "#553028", text: "#fbece7", muted: "#d6b7ae", soft: "#e0c7bf", softer: "#ead6d0" } },
  { id: "phosphor", name: "Phosphor", light: false, colors: { base: "#030b06", surface: "#06140b", card: "#0b2113", line: "#1f5232", text: "#d6ffe3", muted: "#8fcfa5", soft: "#a4dab6", softer: "#b9e5c7" } },
  { id: "chalk", name: "Chalkboard", light: false, colors: { base: "#1d2f2a", surface: "#233832", card: "#2b443c", line: "#5d7a70", text: "#f6f5ea", muted: "#c9d5cc", soft: "#d5ded6", softer: "#e1e7e0" } },
  { id: "frost", name: "Frost", light: true, colors: { base: "#e8eef3", surface: "#f5f8fa", card: "#ffffff", line: "#cdd8e0", text: "#12181c", muted: "#3d4951", soft: "#364248", softer: "#293238" } },
  { id: "paper", name: "Paper", light: true, colors: { base: "#efe6d4", surface: "#f8f1e4", card: "#fffaf0", line: "#d5c6ab", text: "#2a2116", muted: "#594c3a", soft: "#4a3e2f", softer: "#3b3124" } },
  { id: "ink", name: "Ink", light: true, colors: { base: "#e9dfc8", surface: "#f6efdd", card: "#fdf8ea", line: "#8d8470", text: "#15120d", muted: "#453e32", soft: "#383227", softer: "#28231b" } },
  { id: "pocket", name: "Pocket", light: true, colors: { base: "#a9b673", surface: "#c0cb90", card: "#ced8a5", line: "#66763f", text: "#13200c", muted: "#2d401d", soft: "#263718", softer: "#1c2b12" } },
  { id: "stone", name: "Stone", light: true, colors: { base: "#e6e3dd", surface: "#f1efea", card: "#fbfaf7", line: "#c9c3b8", text: "#1d1b18", muted: "#4b4740", soft: "#403c36", softer: "#33302b" } },
  { id: "rose", name: "Rosewater", light: true, colors: { base: "#f7e4e8", surface: "#fdf1f3", card: "#fffafb", line: "#e3c1ca", text: "#2b1219", muted: "#623d48", soft: "#53323c", softer: "#432730" } },
  { id: "mint", name: "Meadow", light: true, colors: { base: "#dfe9d8", surface: "#edf4e8", card: "#fafdf7", line: "#b7c9ab", text: "#14200f", muted: "#3f5236", soft: "#35462d", softer: "#293822" } },
];

export const ACCENT_SWATCHES = ["#2ad3e0", "#4c8dff", "#8b7bff", "#ff6fae", "#f2a541", "#5fd38d", "#ff6b5e", "#c79bff", "#c6e04a", "#e6e7ea"];

export const DEFAULT_APPEARANCE: Appearance = {
  preset: "plain-gray",
  base: "graphite",
  accentMode: "swatch",
  accent: "#e6e7ea",
  sampleFrom: "backdrop",
  blur: 0,
  opacity: 100,
  saturation: 100,
  radius: 8,
  backdrop: "plain",
  wallpaperDim: 24,
  wallpaperBlur: 0,
  wallpaperFit: "cover",
  effects: "auto",
  scale: 100,
  font: "default",
  compact: false,
  backdropStrength: 100,
  keys: "normal",
  contrast: false,
  overlaySide: "left",
  customCss: "",
  customCssOn: false,
};

export const PRESETS: { id: string; name: string; note: string; values: Partial<Appearance> }[] = [
  { id: "plain-gray", name: "Plain Gray", note: "Dark and quiet, no colours", values: { base: "graphite", accentMode: "swatch", accent: "#e6e7ea", blur: 0, opacity: 100, saturation: 100, radius: 8, backdrop: "plain" } },
  { id: "frosted-obsidian", name: "Frosted Obsidian", note: "Teal on deep glass", values: { base: "obsidian", accentMode: "swatch", accent: "#2ad3e0", blur: 20, opacity: 74, saturation: 140, radius: 12, backdrop: "aurora" } },
  { id: "cobalt-glass", name: "Cobalt Glass", note: "Cool blue, more blur", values: { base: "midnight", accentMode: "swatch", accent: "#4c8dff", blur: 26, opacity: 68, saturation: 150, radius: 14, backdrop: "cobalt" } },
  { id: "amber-dusk", name: "Amber Dusk", note: "Warm and low light", values: { base: "umber", accentMode: "swatch", accent: "#f2a541", blur: 18, opacity: 76, saturation: 130, radius: 12, backdrop: "amber" } },
  { id: "zero-blur", name: "Zero-Blur Crisp", note: "No blur, lightest on the GPU", values: { base: "graphite", accentMode: "swatch", accent: "#2ad3e0", blur: 0, opacity: 100, saturation: 100, radius: 10, backdrop: "plain" } },
  { id: "daylight-frost", name: "Daylight Frost", note: "Light surfaces for bright rooms", values: { base: "frost", accentMode: "swatch", accent: "#0b6f78", blur: 18, opacity: 78, saturation: 120, radius: 12, backdrop: "aurora" } },
  { id: "paper", name: "Paper", note: "Warm cream, ink text, no blur", values: { base: "paper", accentMode: "swatch", accent: "#9a4a2e", blur: 0, opacity: 100, saturation: 100, radius: 10, backdrop: "paper" } },
  { id: "retro-anime", name: "Retro Anime", note: "90s sunset, neon pink", values: { base: "retro", accentMode: "swatch", accent: "#ff5fa2", blur: 14, opacity: 82, saturation: 152, radius: 16, backdrop: "sunset" } },
  { id: "manga-ink", name: "Manga Ink", note: "A printed 80s manga page", values: { base: "ink", accentMode: "swatch", accent: "#15120d", blur: 0, opacity: 100, saturation: 100, radius: 4, backdrop: "manga" } },
  { id: "pocket-89", name: "Pocket ’89", note: "Four greens on an old handheld", values: { base: "pocket", accentMode: "swatch", accent: "#2a441b", blur: 0, opacity: 100, saturation: 100, radius: 4, backdrop: "lcd" } },
  { id: "blueprint", name: "Blueprint", note: "White lines, yellow pencil", values: { base: "blueprint", accentMode: "swatch", accent: "#ffd84d", blur: 0, opacity: 96, saturation: 100, radius: 4, backdrop: "blueprint" } },
  { id: "sakura-glass", name: "Sakura Glass", note: "Warm plum, soft blossom glow", values: { base: "plum", accentMode: "swatch", accent: "#ff86bf", blur: 20, opacity: 74, saturation: 145, radius: 14, backdrop: "sakura" } },
  { id: "forest-mist", name: "Forest Mist", note: "Evergreen slate, calm emerald", values: { base: "evergreen", accentMode: "swatch", accent: "#45d694", blur: 18, opacity: 76, saturation: 138, radius: 12, backdrop: "forest" } },
  { id: "city-lights", name: "City Lights", note: "Soft bokeh, warm gold", values: { base: "graphite", accentMode: "swatch", accent: "#ffc46b", blur: 24, opacity: 70, saturation: 150, radius: 16, backdrop: "bokeh" } },
  { id: "carbon", name: "Carbon", note: "Woven black, racing red", values: { base: "graphite", accentMode: "swatch", accent: "#ff6b5e", blur: 0, opacity: 94, saturation: 100, radius: 6, backdrop: "carbon" } },
  { id: "first-light", name: "First Light", note: "Calm dawn over blue hills", values: { base: "midnight", accentMode: "swatch", accent: "#ffb08a", blur: 20, opacity: 74, saturation: 135, radius: 14, backdrop: "horizon" } },
  { id: "prism-day", name: "Prism", note: "Light, with a touch of colour", values: { base: "frost", accentMode: "swatch", accent: "#6a3fd0", blur: 22, opacity: 74, saturation: 140, radius: 16, backdrop: "prism" } },
  { id: "cyber-noir", name: "Cyber Noir", note: "Clean gridlines, electric cyan", values: { base: "midnight", accentMode: "swatch", accent: "#35d0ff", blur: 16, opacity: 78, saturation: 155, radius: 8, backdrop: "cyber" } },
  { id: "true-black", name: "True Black", note: "Pure black, easy on OLED screens", values: { base: "black", accentMode: "swatch", accent: "#8ab4ff", blur: 0, opacity: 100, saturation: 100, radius: 12, backdrop: "plain" } },
  { id: "deep-sea", name: "Deep Sea", note: "Far down, with light from above", values: { base: "abyss", accentMode: "swatch", accent: "#3ee0c8", blur: 20, opacity: 74, saturation: 140, radius: 18, backdrop: "ocean" } },
  { id: "hot-coals", name: "Hot Coals", note: "Glowing embers in the dark", values: { base: "cinder", accentMode: "swatch", accent: "#ff8a4c", blur: 14, opacity: 78, saturation: 140, radius: 8, backdrop: "ember" } },
  { id: "terminal", name: "Terminal", note: "Green phosphor and scanlines", values: { base: "phosphor", accentMode: "swatch", accent: "#5dff9b", blur: 0, opacity: 94, saturation: 100, radius: 4, backdrop: "scanlines" } },
  { id: "chalkboard", name: "Chalkboard", note: "Drawn by hand, yellow chalk", values: { base: "chalk", accentMode: "swatch", accent: "#ffe08a", blur: 0, opacity: 90, saturation: 100, radius: 10, backdrop: "chalk" } },
  { id: "deep-space", name: "Deep Space", note: "Stars and violet clouds", values: { base: "black", accentMode: "swatch", accent: "#c79bff", blur: 22, opacity: 66, saturation: 160, radius: 16, backdrop: "nebula" } },
  { id: "rainy-night", name: "Rainy Night", note: "Rain on a dark window", values: { base: "graphite", accentMode: "swatch", accent: "#8fd0ff", blur: 16, opacity: 74, saturation: 130, radius: 12, backdrop: "rain" } },
  { id: "indigo-waves", name: "Indigo Waves", note: "Woodblock waves, vermilion seal", values: { base: "midnight", accentMode: "swatch", accent: "#ff7a66", blur: 0, opacity: 92, saturation: 100, radius: 6, backdrop: "waves" } },
  { id: "terrazzo", name: "Terrazzo", note: "Polished stone with brass", values: { base: "stone", accentMode: "swatch", accent: "#9c3f22", blur: 0, opacity: 96, saturation: 100, radius: 10, backdrop: "terrazzo" } },
  { id: "rosewater", name: "Rosewater", note: "Soft pink, berry buttons", values: { base: "rose", accentMode: "swatch", accent: "#a8285f", blur: 18, opacity: 78, saturation: 130, radius: 20, backdrop: "sakura" } },
  { id: "trail-map", name: "Trail Map", note: "Contour lines and forest green", values: { base: "mint", accentMode: "swatch", accent: "#1d6b45", blur: 0, opacity: 94, saturation: 100, radius: 8, backdrop: "contours" } },
];

/** Fonts that come with the system, so nothing is downloaded. */
export const FONTS: { id: FontChoice; name: string; stack: string }[] = [
  { id: "default", name: "Default", stack: "" },
  { id: "rounded", name: "Rounded", stack: 'ui-rounded, "SF Pro Rounded", "Arial Rounded MT Bold", "Nunito", "Trebuchet MS", system-ui, sans-serif' },
  { id: "serif", name: "Serif", stack: 'ui-serif, Georgia, Cambria, "Noto Serif", serif' },
  { id: "mono", name: "Mono", stack: 'ui-monospace, "Cascadia Mono", Consolas, "Roboto Mono", monospace' },
  { id: "condensed", name: "Narrow", stack: '"Bahnschrift Condensed", "Arial Narrow", sans-serif-condensed, "Roboto Condensed", "Liberation Sans Narrow", "DejaVu Sans Condensed", sans-serif' },
  { id: "handwritten", name: "Handwritten", stack: '"Segoe Print", "Ink Free", casual, "Comic Neue", "Comic Sans MS", cursive' },
];

const STORAGE_KEY = "vmax.appearance";
const MY_LOOKS_KEY = "vmax.looks";
const MAX_MY_LOOKS = 12;
const LOOK_CODE = "DESKLASSO-";
/** How codes started up to 8.1. */
const OLD_LOOK_CODE = "VMAX-";
const WALLPAPER_KEY = "vmax.wallpaper";
const CUSTOM_STYLE_ID = "vmax-custom-css";

const HEX = /^#[0-9a-f]{6}$/i;
const clamp = (value: unknown, min: number, max: number, fallback: number) =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(max, Math.max(min, Math.round(value))) : fallback;
const oneOf = <T extends string>(value: unknown, options: readonly T[], fallback: T): T =>
  options.includes(value as T) ? (value as T) : fallback;

export function parseAppearance(raw: unknown): Appearance {
  const value = (raw && typeof raw === "object" ? raw : {}) as Partial<Record<keyof Appearance, unknown>>;
  const d = DEFAULT_APPEARANCE;
  // Manga Ink was redrawn in 7.8; the preset goes away as soon as its backdrop is changed.
  if (value.preset === "manga-ink" && value.backdrop === "halftone") {
    return parseAppearance({ ...value, ...PRESETS.find((preset) => preset.id === "manga-ink")?.values });
  }
  return {
    preset: typeof value.preset === "string" && PRESETS.some((preset) => preset.id === value.preset) ? value.preset : null,
    base: oneOf(value.base, BASE_THEMES.map((theme) => theme.id), d.base),
    accentMode: oneOf(value.accentMode, ["auto", "swatch", "custom"] as const, d.accentMode),
    accent: typeof value.accent === "string" && HEX.test(value.accent) ? value.accent.toLowerCase() : d.accent,
    sampleFrom: oneOf(value.sampleFrom, ["backdrop", "stream"] as const, d.sampleFrom),
    blur: clamp(value.blur, 0, 40, d.blur),
    opacity: clamp(value.opacity, 40, 100, d.opacity),
    saturation: clamp(value.saturation, 100, 200, d.saturation),
    radius: clamp(value.radius, 4, 20, d.radius),
    backdrop: oneOf(value.backdrop, [...BACKDROPS.map((backdrop) => backdrop.id), "wallpaper"], d.backdrop),
    wallpaperDim: clamp(value.wallpaperDim, 0, 75, d.wallpaperDim),
    wallpaperBlur: clamp(value.wallpaperBlur, 0, 24, d.wallpaperBlur),
    wallpaperFit: oneOf(value.wallpaperFit, ["cover", "contain"] as const, d.wallpaperFit),
    effects: oneOf(value.effects, ["auto", "full", "reduced"] as const, d.effects),
    scale: clamp(value.scale, 85, 130, d.scale),
    font: oneOf(value.font, FONTS.map((font) => font.id), d.font),
    compact: value.compact === true,
    backdropStrength: clamp(value.backdropStrength, 0, 100, d.backdropStrength),
    keys: oneOf(value.keys, ["flat", "normal", "deep"] as const, d.keys),
    contrast: value.contrast === true,
    overlaySide: oneOf(value.overlaySide, ["left", "right"] as const, d.overlaySide),
    customCss: typeof value.customCss === "string" ? value.customCss.slice(0, 20_000) : "",
    customCssOn: value.customCssOn === true,
  };
}

export function loadAppearance(): Appearance {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    // The first start: the original dark look, also marked as chosen in the studio.
    return saved ? parseAppearance(JSON.parse(saved)) : DEFAULT_APPEARANCE;
  } catch {
    return DEFAULT_APPEARANCE;
  }
}

export function saveAppearance(appearance: Appearance) {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(appearance)); } catch { /* Private mode: applies for this run. */ }
}

export interface MyLook {
  name: string;
  look: Appearance;
}

export function loadMyLooks(): MyLook[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(MY_LOOKS_KEY) ?? "[]");
    return Array.isArray(saved) ? saved.slice(0, MAX_MY_LOOKS)
      .filter((item) => typeof item?.name === "string")
      .map((item) => ({ name: item.name.slice(0, 24), look: parseAppearance(item.look) })) : [];
  } catch {
    return [];
  }
}

/** Adds a look, or replaces the one with the same name; the oldest goes when there are too many. */
export function withMyLook(looks: MyLook[], name: string, look: Appearance): MyLook[] {
  return [...looks.filter((item) => item.name !== name), { name, look }].slice(-MAX_MY_LOOKS);
}

export function saveMyLooks(looks: MyLook[]) {
  try { localStorage.setItem(MY_LOOKS_KEY, JSON.stringify(looks)); } catch { /* Kept for this run. */ }
}

/** A look as text to send to a friend. Custom CSS and the picture stay on this device. */
export function lookCode(look: Appearance): string {
  const { customCss: _css, customCssOn: _on, ...shared } = look;
  return LOOK_CODE + btoa(JSON.stringify({ ...shared, backdrop: look.backdrop === "wallpaper" ? "aurora" : look.backdrop }));
}

/** The look in a pasted code, or null when it isn't one. Keeps this device's own custom CSS. */
export function lookFromCode(code: string, current: Appearance): Appearance | null {
  const text = code.trim();
  const start = [LOOK_CODE, OLD_LOOK_CODE].find((prefix) => text.startsWith(prefix));
  if (!start || text.length > 4000) return null;
  try {
    const value: unknown = JSON.parse(atob(text.slice(start.length)));
    if (!value || typeof value !== "object") return null;
    return { ...parseAppearance(value), customCss: current.customCss, customCssOn: current.customCssOn };
  } catch {
    return null;
  }
}

export function loadWallpaper(): string | null {
  try { return localStorage.getItem(WALLPAPER_KEY); } catch { return null; }
}

/** Saves a downscaled wallpaper (a data URL). Returns false when storage is full. */
export function saveWallpaper(dataUrl: string | null): boolean {
  try {
    if (dataUrl) localStorage.setItem(WALLPAPER_KEY, dataUrl);
    else localStorage.removeItem(WALLPAPER_KEY);
    return true;
  } catch {
    return false;
  }
}

// ------------------------------------------------------------------ colour ---

export function hexToRgb(hex: string): [number, number, number] {
  const n = Number.parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

export function rgbToHex([r, g, b]: [number, number, number]): string {
  return "#" + [r, g, b].map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
}

function luminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio between two colours, 1 to 21. */
export function contrastRatio(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Dark or light text, whichever reads better on the accent. */
export function textOn(accent: string): string {
  return contrastRatio(accent, "#06181b") >= contrastRatio(accent, "#ffffff") ? "#06181b" : "#ffffff";
}

function rgbToHsl([r, g, b]: [number, number, number]): [number, number, number] {
  const [rn, gn, bn] = [r / 255, g / 255, b / 255];
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === rn ? (gn - bn) / d + (gn < bn ? 6 : 0) : max === gn ? (bn - rn) / d + 2 : (rn - gn) / d + 4;
  return [h * 60, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const k = (n: number) => (n + h / 30) % 12;
  const a = s * Math.min(l, 1 - l);
  const f = (n: number) => l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return [f(0) * 255, f(8) * 255, f(4) * 255];
}

/**
 * The most common vivid colours in a set of RGBA pixels, made readable as accents
 * (lightened or darkened until they reach 4.5:1 against the base surface).
 */
export function paletteFromPixels(pixels: Uint8ClampedArray, base: string, count = 5): string[] {
  const buckets = new Map<number, { n: number; r: number; g: number; b: number }>();
  for (let i = 0; i + 3 < pixels.length; i += 4) {
    if (pixels[i + 3] < 128) continue;
    const rgb: [number, number, number] = [pixels[i], pixels[i + 1], pixels[i + 2]];
    const [h, s, l] = rgbToHsl(rgb);
    if (s < 0.25 || l < 0.12 || l > 0.92) continue;
    const key = Math.round(h / 20) % 18;
    const bucket = buckets.get(key) ?? { n: 0, r: 0, g: 0, b: 0 };
    bucket.n += 1; bucket.r += rgb[0]; bucket.g += rgb[1]; bucket.b += rgb[2];
    buckets.set(key, bucket);
  }
  return [...buckets.values()]
    .sort((a, b) => b.n - a.n)
    .slice(0, count)
    .map(({ n, r, g, b }) => readableAccent(rgbToHex([r / n, g / n, b / n]), base));
}

/** Moves a colour's lightness until it stands out from the base surface (4.5:1). */
export function readableAccent(hex: string, base: string): string {
  const [h, s, l0] = rgbToHsl(hexToRgb(hex));
  const lighten = luminance(base) < 0.2;
  let l = l0;
  let out = hex;
  for (let i = 0; i < 20 && contrastRatio(out, base) < 4.5; i++) {
    l = Math.min(0.95, Math.max(0.05, l + (lighten ? 0.04 : -0.04)));
    out = rgbToHex(hslToRgb(h, Math.max(s, 0.45), l));
  }
  return out;
}

/** Samples a canvas or image into a small pixel grid for paletteFromPixels. */
export function samplePixels(source: CanvasImageSource, width: number, height: number): Uint8ClampedArray | null {
  if (!width || !height) return null;
  const canvas = document.createElement("canvas");
  canvas.width = 48;
  canvas.height = Math.max(1, Math.round(48 * (height / width)));
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  try {
    context.drawImage(source, 0, 0, canvas.width, canvas.height);
    return context.getImageData(0, 0, canvas.width, canvas.height).data;
  } catch {
    return null; // A tainted or empty source.
  }
}

/** A soft light: centre x/y and size in %, strength in %. */
const glow = (x: number, y: number, width: number, height: number, color: string, strength: number) =>
  `radial-gradient(${width}% ${height}% at ${x}% ${y}%, color-mix(in srgb, ${color} ${strength}%, transparent), color-mix(in srgb, ${color} ${Math.round(strength * 0.35)}%, transparent) 45%, transparent 75%)`;
/** A solid rounded shape, such as a hill or a wave. */
const shape = (x: number, y: number, width: number, height: number, color: string, strength: number) =>
  `radial-gradient(${width}% ${height}% at ${x}% ${y}%, color-mix(in srgb, ${color} ${strength}%, transparent) 99%, transparent 100%)`;
const dots = (color: string, strength: number, radius: number) =>
  `radial-gradient(circle at 50% 50%, color-mix(in srgb, ${color} ${strength}%, transparent) ${radius}px, transparent ${radius + 0.6}px)`;
const line = (direction: string, color: string, strength: number) =>
  `linear-gradient(${direction}, color-mix(in srgb, ${color} ${strength}%, transparent) 1px, transparent 1px)`;

/**
 * A manga page: speed lines racing out of the top right, and screentone dots that shrink as
 * they rise from the bottom. Drawn in INK, which becomes the theme's text colour.
 */
function mangaPage(): string {
  const at = (angle: number, radius: number) => `${Math.round(1180 + Math.cos(angle) * radius)} ${Math.round(230 + Math.sin(angle) * radius)}`;
  let rays = "";
  for (let i = 0; i < 110; i++) {
    const angle = ((i + random(i)) / 110) * Math.PI * 2;
    const half = 0.003 + random(i + 200) * 0.011;
    rays += `M${at(angle - half, 1700)}L${at(angle, 360 + random(i + 400) * 420)}L${at(angle + half, 1700)}Z`;
  }
  let tone = "";
  for (let row = 0; row < 26; row++) {
    // A round-capped line of zero-length dashes is a row of dots.
    tone += `<path d="M${row % 2 ? 8 : 0} ${900 - row * 9}H1600" stroke-width="${(12 * (1 - row / 26)).toFixed(1)}"/>`;
  }
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 900" preserveAspectRatio="xMaxYMax slice"><path d="${rays}" fill="INK" opacity=".5"/><g stroke="INK" stroke-linecap="round" stroke-dasharray="0 16" opacity=".55">${tone}</g></svg>`;
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
}

const random = (seed: number) => Math.abs(Math.sin(seed * 12.9898) * 43758.5453) % 1;
/** A drawing as a background layer. INK in it becomes the theme's text colour. */
const drawing = (box: string, body: string) =>
  `url("data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="${box}" preserveAspectRatio="xMidYMid slice">${body}</svg>`)}")`;

/** Overlapping fans, as on Japanese prints. One 80 x 40 tile; each fan stops where the next row covers it. */
function waveTile(): string {
  let path = "";
  for (let row = -1; row < 4; row++) {
    for (let column = -1; column < 3; column++) {
      const [cx, cy] = [column * 80 + (row % 2 ? 40 : 0), 40 + row * 20];
      const covered = [[cx - 40, cy + 20], [cx + 40, cy + 20], [cx, cy + 40]];
      for (const radius of [38, 28, 18, 8]) {
        let drawing = false;
        for (let angle = 180; angle <= 360; angle += 5) {
          const [x, y] = [cx + Math.cos(angle * Math.PI / 180) * radius, cy + Math.sin(angle * Math.PI / 180) * radius];
          const seen = covered.every(([a, b]) => Math.hypot(x - a, y - b) > 38);
          if (seen) path += `${drawing ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`;
          drawing = seen;
        }
      }
    }
  }
  return drawing("0 0 80 40", `<path d="${path}" fill="none" stroke="INK" stroke-width="1.2" opacity=".2"/>`);
}

/** Height lines around a few hilltops. */
function contourMap(): string {
  let path = "";
  for (const [index, [cx, cy, size]] of [[330, 330, 11], [1130, 560, 13], [1210, 90, 5], [420, 850, 5], [780, 60, 4]].entries()) {
    for (let ring = 1; ring <= size; ring++) {
      for (let step = 0; step < 72; step++) {
        const angle = step * Math.PI / 36;
        const radius = ring * 30 * (1 + 0.13 * Math.sin(angle * 2 + index) + 0.07 * Math.sin(angle * 3 + index * 2 + ring * 0.12));
        path += `${step ? "L" : "M"}${Math.round(cx + Math.cos(angle) * radius * 1.12)} ${Math.round(cy + Math.sin(angle) * radius * 0.86)}`;
      }
      path += "Z";
    }
  }
  return drawing("0 0 1600 900", `<path d="${path}" fill="none" stroke="INK" stroke-width="1.5" vector-effect="non-scaling-stroke" opacity=".2"/>`);
}

/** Chips of stone in a tile that repeats without a seam, since no chip crosses its edge. */
function stoneChips(): string {
  const colors = ["#b5563a", "#3f6f73", "#c9973f", "#6d6a63", "#8d9f86"];
  let chips = "";
  for (let i = 0; i < 49; i++) {
    const size = 4 + random(i + 120) ** 2 * 15;
    // Anywhere in its own square, so small chips wander and none overlap.
    const place = (square: number, seed: number) => square * 50 + size + random(seed) * (50 - 2 * size);
    const [cx, cy] = [place(i % 7, i + 300), place(Math.floor(i / 7), i + 600)];
    const points = Array.from({ length: 6 }, (_, k) => {
      const [angle, radius] = [(k + random(i * 7 + k) * 0.7) * Math.PI / 3, size * (0.65 + random(i * 11 + k) * 0.35)];
      return `${(cx + Math.cos(angle) * radius).toFixed(1)},${(cy + Math.sin(angle) * radius).toFixed(1)}`;
    });
    chips += `<polygon points="${points.join(" ")}" fill="${colors[i * 3 % colors.length]}"/>`;
  }
  return drawing("0 0 350 350", `<g opacity=".24">${chips}</g>`);
}

function rainfall(): string {
  let path = "";
  for (let i = 0; i < 46; i++) {
    const [x, y, length] = [20 + random(i) * 270, random(i + 90) * 230, 14 + random(i + 180) * 46];
    path += `M${x.toFixed(1)} ${y.toFixed(1)}l${(-length * 0.2).toFixed(1)} ${length.toFixed(1)}`;
  }
  return drawing("0 0 300 300", `<path d="${path}" stroke="INK" stroke-width="1" stroke-linecap="round" opacity=".15"/>`);
}

export interface Backdrop {
  id: Exclude<BackdropKind, "wallpaper">;
  name: string;
  /** For Match backdrop without a wallpaper. */
  colors: string[];
  /** Layers from front to back. They stay see-through, so each one works on dark and light themes. */
  layers: string[];
  /** Tile size per layer; layers without one fill the window. */
  sizes?: string[];
}

export const BACKDROPS: Backdrop[] = [
  { id: "aurora", name: "Aurora", colors: ["#2ad3e0", "#5a4bff", "#17a58c"], layers: [
    "linear-gradient(112deg, transparent 22%, color-mix(in srgb, #2ad3e0 13%, transparent) 36%, transparent 52%)",
    "linear-gradient(104deg, transparent 48%, color-mix(in srgb, #6a5bff 15%, transparent) 64%, transparent 82%)",
    glow(20, 0, 70, 55, "#17c8a4", 19), glow(92, 8, 55, 60, "#5a4bff", 20),
  ] },
  { id: "cobalt", name: "Cobalt", colors: ["#3f7bff", "#6a5cff", "#1fb6ff"], layers: [
    glow(50, -8, 85, 70, "#3f7bff", 46), glow(100, 60, 45, 60, "#6a5cff", 26), glow(0, 100, 60, 50, "#1fb6ff", 20),
  ] },
  { id: "amber", name: "Amber", colors: ["#f2a541", "#e3643b", "#b9476b"], layers: [
    glow(86, 104, 70, 80, "#f2a541", 34), glow(60, 110, 80, 50, "#e3643b", 27), glow(8, 0, 55, 55, "#b9476b", 17),
  ] },
  { id: "sunset", name: "Sunset", colors: ["#ff6fae", "#ff9a5a", "#7b4bff"], layers: [
    shape(50, 118, 90, 34, "#1a0b3d", 22),
    "radial-gradient(circle farthest-side at 74% 74%, color-mix(in srgb, #ffb469 23%, transparent) 21%, transparent 21.4%)",
    glow(74, 74, 60, 60, "#ff9a5a", 13),
    "linear-gradient(180deg, color-mix(in srgb, #5a35d6 10%, transparent), color-mix(in srgb, #ff5fa2 13%, transparent) 78%, color-mix(in srgb, #ff9a5a 13%, transparent))",
  ] },
  { id: "sakura", name: "Sakura", colors: ["#ffb7d5", "#ff8fb8", "#b98cff"], layers: [
    shape(84, 18, 9, 14, "#ffb7d5", 12), shape(92, 34, 5, 8, "#ffb7d5", 15), shape(72, 8, 4, 6, "#ff8fb8", 16), shape(96, 66, 7, 11, "#ff8fb8", 9),
    glow(88, 12, 70, 70, "#ff8fb8", 27), glow(6, 96, 65, 60, "#b98cff", 21),
  ] },
  { id: "forest", name: "Forest", colors: ["#2f9e6f", "#5fd38d", "#1d7a8c"], layers: [
    shape(14, 112, 60, 32, "#0f5c40", 58), shape(82, 116, 70, 42, "#17805a", 40), shape(48, 120, 90, 54, "#2f9e6f", 24),
    glow(72, 4, 70, 60, "#5fd3a0", 26),
  ] },
  { id: "nebula", name: "Nebula", colors: ["#a855f7", "#38bdf8", "#f472b6"], sizes: ["130px 130px", "190px 170px"], layers: [
    dots("#c9b6ff", 55, 0.8), dots("#9fdcff", 45, 0.6),
    glow(30, 30, 55, 60, "#a855f7", 36), glow(68, 52, 50, 55, "#f472b6", 26), glow(92, 88, 55, 60, "#38bdf8", 28),
  ] },
  { id: "ocean", name: "Ocean", colors: ["#0284c7", "#2dd4bf", "#1d4ed8"], layers: [
    shape(20, 116, 80, 34, "#0ea5b7", 34), shape(86, 120, 80, 48, "#0284c7", 32), shape(40, 128, 120, 72, "#1d4ed8", 26),
    glow(80, 0, 70, 55, "#2dd4bf", 24),
  ] },
  { id: "ember", name: "Ember", colors: ["#ef4444", "#f97316", "#eab308"], sizes: ["150px 120px", "110px 170px"], layers: [
    dots("#ffb35c", 45, 1), dots("#ff7a45", 40, 0.8),
    glow(50, 112, 95, 62, "#f97316", 46), glow(18, 108, 50, 55, "#ef4444", 36), glow(90, 100, 40, 40, "#eab308", 18),
  ] },
  { id: "cyber", name: "Grid", colors: ["#35d0ff", "#a855f7", "#22d3ee"], sizes: ["40px 40px", "40px 40px"], layers: [
    line("to right", "#35d0ff", 11), line("to bottom", "#35d0ff", 11),
    glow(0, 0, 60, 70, "#35d0ff", 28), glow(100, 100, 60, 70, "#a855f7", 30),
  ] },
  { id: "paper", name: "Paper", colors: ["#b08968", "#c97c5d"], sizes: ["100% 28px"], layers: [
    line("to bottom", "var(--vmax-text)", 7), glow(0, 0, 70, 70, "#c9a26b", 26), glow(100, 100, 70, 60, "#b5673f", 14),
  ] },
  { id: "halftone", name: "Halftone", colors: [], sizes: ["12px 12px"], layers: [
    dots("var(--vmax-text)", 17, 1.6), glow(100, 100, 80, 80, "var(--vmax-text)", 18),
  ] },
  { id: "manga", name: "Manga page", colors: [], layers: [mangaPage()] },
  { id: "blueprint", name: "Blueprint", colors: ["#ffd84d", "#8fb8f5"], sizes: ["120px 120px", "120px 120px", "24px 24px", "24px 24px"], layers: [
    line("to right", "var(--vmax-text)", 20), line("to bottom", "var(--vmax-text)", 20), line("to right", "var(--vmax-text)", 8), line("to bottom", "var(--vmax-text)", 8),
  ] },
  { id: "lcd", name: "LCD", colors: [], sizes: ["4px 4px", "4px 4px"], layers: [
    line("to right", "var(--vmax-text)", 9), line("to bottom", "var(--vmax-text)", 9), glow(100, 100, 90, 90, "var(--vmax-text)", 16),
  ] },
  { id: "bokeh", name: "City Lights", colors: ["#ffc46b", "#ff7f6b", "#6bb8ff"], layers: [
    shape(12, 78, 8, 13, "#ffc46b", 16), shape(26, 92, 11, 18, "#ff7f6b", 13), shape(84, 84, 10, 16, "#6bb8ff", 13), shape(70, 94, 7, 11, "#ffc46b", 18),
    shape(93, 62, 5, 8, "#ff7f6b", 17), shape(45, 88, 6, 10, "#6bb8ff", 12), glow(50, 108, 100, 60, "#ffc46b", 20),
  ] },
  { id: "carbon", name: "Carbon", colors: ["#ff6b5e"], sizes: ["8px 8px", "8px 8px"], layers: [
    "linear-gradient(45deg, color-mix(in srgb, var(--vmax-text) 7%, transparent) 25%, transparent 25%, transparent 75%, color-mix(in srgb, var(--vmax-text) 7%, transparent) 75%)",
    "linear-gradient(-45deg, color-mix(in srgb, var(--vmax-text) 4%, transparent) 25%, transparent 25%, transparent 75%, color-mix(in srgb, var(--vmax-text) 4%, transparent) 75%)",
    glow(50, 0, 90, 60, "#ff6b5e", 12),
  ] },
  { id: "horizon", name: "First Light", colors: ["#ffb08a", "#7aa2ff", "#4a5fc1"], layers: [
    shape(18, 122, 70, 46, "#22306b", 55), shape(80, 124, 80, 54, "#3a4c99", 40), shape(50, 128, 120, 70, "#4a5fc1", 24),
    glow(50, 62, 80, 45, "#ffb08a", 26), glow(50, 0, 100, 60, "#7aa2ff", 14),
  ] },
  { id: "prism", name: "Prism", colors: ["#6a3fd0", "#ff7ab8", "#2fb9d6"], layers: [
    "linear-gradient(118deg, color-mix(in srgb, #ff7ab8 20%, transparent), transparent 34%, color-mix(in srgb, #ffd166 16%, transparent) 50%, transparent 66%, color-mix(in srgb, #2fb9d6 22%, transparent))",
    glow(88, 4, 60, 70, "#6a3fd0", 22), glow(4, 100, 60, 60, "#2fb9d6", 20),
  ] },
  { id: "scanlines", name: "Scanlines", colors: ["#5dff9b"], sizes: ["100% 4px"], layers: [
    "linear-gradient(to bottom, color-mix(in srgb, var(--vmax-text) 9%, transparent) 2px, transparent 2px)", glow(50, 40, 90, 90, "#5dff9b", 15),
  ] },
  { id: "chalk", name: "Chalk dust", colors: ["#ffe08a", "#f4a9b8", "#9fd3e8"], sizes: ["90px 110px", "130px 70px"], layers: [
    dots("var(--vmax-text)", 16, 0.7), dots("var(--vmax-text)", 12, 0.5),
    "linear-gradient(97deg, transparent 12%, color-mix(in srgb, var(--vmax-text) 6%, transparent) 20%, transparent 31%, transparent 48%, color-mix(in srgb, var(--vmax-text) 7%, transparent) 60%, transparent 74%)",
    glow(80, 20, 60, 40, "var(--vmax-text)", 13), glow(20, 82, 70, 40, "var(--vmax-text)", 11),
  ] },
  { id: "rain", name: "Rain", colors: ["#8fd0ff", "#7f8dff", "#ffc46b"], sizes: ["300px 300px"], layers: [
    rainfall(), glow(84, 78, 22, 34, "#ffc46b", 26), glow(50, 104, 100, 60, "#5f8fd0", 24), glow(12, 0, 60, 60, "#7f8dff", 14),
  ] },
  { id: "waves", name: "Waves", colors: ["#ff7a66", "#3f7bff"], sizes: ["80px 40px"], layers: [
    waveTile(), glow(84, 8, 45, 50, "#ff7a66", 22), glow(20, 100, 90, 60, "#3f7bff", 24),
  ] },
  { id: "contours", name: "Contours", colors: ["#2f7d52", "#b5733a"], layers: [
    contourMap(), glow(20, 36, 45, 55, "#4f9f6a", 18), glow(72, 62, 50, 60, "#b98a4a", 16),
  ] },
  { id: "terrazzo", name: "Terrazzo", colors: ["#b5563a", "#3f6f73", "#c9973f"], sizes: ["270px 270px"], layers: [stoneChips()] },
  { id: "plain", name: "Plain", colors: [], layers: [] },
];

/** CSS background-image and background-size for a built-in backdrop, on a theme with this text colour. */
export function backdropStyle(id: BackdropKind, ink: string): { image: string; size: string } {
  const backdrop = BACKDROPS.find((item) => item.id === id);
  if (!backdrop?.layers.length) return { image: "none", size: "auto" };
  return {
    image: backdrop.layers.join(", ").replace(/INK/g, encodeURIComponent(ink)),
    size: backdrop.layers.map((_, index) => backdrop.sizes?.[index] ?? "100% 100%").join(", "),
  };
}

/** A theme, backdrop and accent picked by chance. The accent comes from the backdrop and is always readable. */
export function surpriseLook(current: Appearance, chance: () => number = Math.random): Appearance {
  const pick = <T>(items: readonly T[]) => items[Math.min(items.length - 1, Math.floor(chance() * items.length))];
  const theme = pick(BASE_THEMES.filter((item) => item.id !== current.base));
  const backdrop = pick(BACKDROPS.filter((item) => item.layers.length > 0));
  const accent = readableAccent(pick(backdrop.colors.length ? backdrop.colors : ACCENT_SWATCHES), theme.colors.base);
  return { ...current, preset: null, base: theme.id, backdrop: backdrop.id, accent, accentMode: "swatch", radius: 4 + 2 * Math.floor(chance() * 9) };
}

// ------------------------------------------------------------------ effects ---

/** True when this device should keep blur light: a phone, few CPU cores, or the OS asks for less. */
export function prefersReducedEffects(): boolean {
  if (typeof window === "undefined") return false;
  const media = (query: string) => window.matchMedia?.(query).matches ?? false;
  const cores = navigator.hardwareConcurrency ?? 8;
  const phone = /Android|iPhone|iPad/i.test(navigator.userAgent);
  return phone || media("(prefers-reduced-transparency: reduce)") || media("(prefers-reduced-motion: reduce)") || cores <= 4;
}

export function effectiveBlur(appearance: Appearance): number {
  if (appearance.effects === "reduced") return 0;
  if (appearance.effects === "auto" && prefersReducedEffects()) return Math.min(appearance.blur, 8);
  return appearance.blur;
}

/** Applies the look to <html>. Cheap: only CSS variables, one class and one <style>. */
export function applyAppearance(appearance: Appearance, wallpaper: string | null) {
  const root = document.documentElement;
  const theme = BASE_THEMES.find((item) => item.id === appearance.base) ?? BASE_THEMES[0];
  const c = theme.colors;
  const accent = appearance.accent;
  const vars: Record<string, string> = {
    "--vmax-accent": accent,
    "--vmax-accent-text": textOn(accent),
    "--vmax-base": c.base,
    "--vmax-surface": c.surface,
    "--vmax-card": c.card,
    "--vmax-line": appearance.contrast ? c.muted : c.line,
    "--vmax-text": c.text,
    "--vmax-muted": appearance.contrast ? c.softer : c.muted,
    "--color-zinc-400": c.soft,
    "--color-zinc-300": c.softer,
    "--color-zinc-200": c.text,
    "--color-zinc-100": c.text,
    "--vmax-glass-blur": `${effectiveBlur(appearance)}px`,
    "--vmax-glass-alpha": `${appearance.opacity}%`,
    "--vmax-glass-saturation": `${appearance.saturation}%`,
    "--vmax-radius-lg": `${appearance.radius}px`,
    "--vmax-radius": `${Math.max(4, Math.round(appearance.radius * 0.67))}px`,
    "--vmax-wallpaper-dim": `${appearance.wallpaperDim / 100}`,
    "--vmax-wallpaper-blur": `${appearance.effects === "reduced" ? 0 : appearance.wallpaperBlur}px`,
    "--vmax-wallpaper-fit": appearance.wallpaperFit,
    "--vmax-scale": `${appearance.scale / 100}`,
    "--vmax-backdrop-strength": `${appearance.backdropStrength / 100}`,
  };
  for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
  root.style.setProperty("--vmax-wallpaper", appearance.backdrop === "wallpaper" && wallpaper ? `url("${wallpaper}")` : "none");
  const backdrop = backdropStyle(appearance.backdrop, c.text);
  if (appearance.backdrop === "wallpaper") {
    // App.css draws the picture, its dimming and its framing.
    root.style.removeProperty("--vmax-backdrop-image");
    root.style.removeProperty("--vmax-backdrop-size");
  } else {
    root.style.setProperty("--vmax-backdrop-image", backdrop.image);
    root.style.setProperty("--vmax-backdrop-size", backdrop.size);
  }
  root.dataset.backdrop = appearance.backdrop === "wallpaper" && !wallpaper ? "plain" : appearance.backdrop;
  const font = FONTS.find((item) => item.id === appearance.font)?.stack;
  if (font) root.style.setProperty("--vmax-font", font);
  else root.style.removeProperty("--vmax-font");
  root.classList.toggle("vmax-compact", appearance.compact);
  root.dataset.keys = appearance.keys;
  root.dataset.overlaySide = appearance.overlaySide;
  root.dataset.base = theme.id;
  root.dataset.look = appearance.preset ?? "";
  root.dataset.surface = theme.light ? "light" : "dark";
  root.style.colorScheme = theme.light ? "light" : "dark";
  root.classList.toggle("vmax-no-blur", effectiveBlur(appearance) === 0);

  let style = document.getElementById(CUSTOM_STYLE_ID) as HTMLStyleElement | null;
  const css = appearance.customCssOn ? appearance.customCss : "";
  if (!css) {
    style?.remove();
    return;
  }
  if (!style) {
    style = document.createElement("style");
    style.id = CUSTOM_STYLE_ID;
    document.head.appendChild(style);
  }
  // Custom CSS stays styling only: nothing can load from outside the app.
  const safe = overrideTokens(safeCustomCss(css));
  if (style.textContent !== safe) style.textContent = safe;
}

/** Drops @import and url(...) so a pasted theme can't fetch anything from the internet. */
export function safeCustomCss(css: string): string {
  // Custom CSS stays on this device: nothing in it may load a file from the network.
  return css
    .replace(/\\/g, "")
    .replace(/@import[^;]*;?/gi, "/* @import removed */")
    .replace(/(?:-webkit-)?image-set\s*\([^)]*\)/gi, "none")
    .replace(/url\s*\([^)]*\)?/gi, "none");
}

/** The look sits on <html> as inline styles, which only win against `!important`. */
export function overrideTokens(css: string): string {
  return css.replace(/(--(?:vmax|color)-[\w-]+\s*:[^;{}!]+?)(\s*[;}])/g, "$1 !important$2");
}

/** Declarations in custom CSS, for the "N active declarations" counter. */
export function countDeclarations(css: string): number {
  return css
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split(/[;{}]/)
    .filter((part) => /^\s*[-a-z]+\s*:[^:]/i.test(part))
    .length;
}

export const CSS_TOKENS = [
  "--vmax-accent",
  "--vmax-accent-text",
  "--vmax-base",
  "--vmax-surface",
  "--vmax-card",
  "--vmax-line",
  "--vmax-text",
  "--vmax-muted",
  "--vmax-glass-blur",
  "--vmax-glass-alpha",
  "--vmax-glass-saturation",
  "--vmax-radius-lg",
  ".vmax-glass-card",
];

export const CSS_PRESETS: { id: string; name: string; css: string }[] = [
  {
    id: "starter",
    name: "Starter template",
    css: `:root {
  --vmax-accent: #2ad3e0;
  --vmax-glass-blur: 20px;
  --vmax-glass-alpha: 74%;
  --vmax-radius-lg: 14px;
}

.vmax-glass-card {
  border-color: color-mix(in srgb, var(--vmax-accent), transparent 80%);
}
`,
  },
  {
    id: "deep-frost",
    name: "Deep frosted glass",
    css: `:root {
  --vmax-glass-blur: 32px;
  --vmax-glass-alpha: 58%;
  --vmax-glass-saturation: 170%;
  --vmax-radius-lg: 18px;
}
`,
  },
  {
    id: "stealth-emerald",
    name: "Stealth emerald",
    css: `:root {
  --vmax-accent: #3ddc97;
  --vmax-base: #070b09;
  --vmax-surface: #0c120f;
  --vmax-card: #111a15;
  --vmax-line: #1d2b23;
  --vmax-glass-blur: 12px;
}
`,
  },
];
