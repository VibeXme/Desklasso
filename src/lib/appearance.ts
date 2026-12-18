/*
 * Appearance Studio: base surface, accent, glass and backdrop, applied as CSS variables on <html>.
 * Saved on this device only. While a stream is on screen, `vmax-streaming` on <html> turns every
 * blur and backdrop off (see App.css), so the look never costs a frame.
 */

export type BaseTheme = "obsidian" | "midnight" | "graphite" | "frost" | "paper" | "retro" | "ink" | "evergreen" | "plum";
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
  | "plain"
  | "wallpaper";
export type EffectsLevel = "auto" | "full" | "reduced";
export type WallpaperFit = "cover" | "contain";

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
  customCss: string;
  customCssOn: boolean;
}

export const BASE_THEMES: { id: BaseTheme; name: string; light: boolean; colors: Record<string, string> }[] = [
  { id: "obsidian", name: "Obsidian", light: false, colors: { base: "#0b0f12", surface: "#11171b", card: "#172025", line: "#26323a", text: "#e8ecee", muted: "#8d999f", soft: "#aeb7bc", softer: "#cdd3d6" } },
  { id: "midnight", name: "Midnight Blue", light: false, colors: { base: "#0a0f1c", surface: "#0f1626", card: "#152033", line: "#24314a", text: "#e6ebf5", muted: "#8c98b0", soft: "#adb7cb", softer: "#ccd4e3" } },
  { id: "graphite", name: "Graphite", light: false, colors: { base: "#111113", surface: "#17171a", card: "#1e1e22", line: "#2c2c31", text: "#ececef", muted: "#96969e", soft: "#b4b4bb", softer: "#d2d2d7" } },
  { id: "evergreen", name: "Evergreen", light: false, colors: { base: "#0a1612", surface: "#0f201a", card: "#152b23", line: "#234236", text: "#e7f3ed", muted: "#87a899", soft: "#a9c5b8", softer: "#cae0d6" } },
  { id: "plum", name: "Sakura Plum", light: false, colors: { base: "#171019", surface: "#201624", card: "#291c2e", line: "#402b47", text: "#f7ecf4", muted: "#b196b8", soft: "#cbb5d1", softer: "#e4d4e8" } },
  { id: "frost", name: "Frost Light", light: true, colors: { base: "#eef2f5", surface: "#f7f9fb", card: "#ffffff", line: "#d5dde3", text: "#14191d", muted: "#556068", soft: "#47525a", softer: "#2b3439" } },
  { id: "paper", name: "Paper", light: true, colors: { base: "#f1e9d8", surface: "#f8f2e6", card: "#fffaf0", line: "#d8cbb4", text: "#2c2418", muted: "#6c5f4c", soft: "#5c4f3e", softer: "#3d3326" } },
  { id: "retro", name: "Retro Anime", light: false, colors: { base: "#140f2b", surface: "#1c1540", card: "#241b4d", line: "#3b2d6e", text: "#f6ecff", muted: "#a99bc9", soft: "#c7b9e6", softer: "#e1d6f7" } },
  { id: "ink", name: "Manga Ink", light: true, colors: { base: "#f4f4f2", surface: "#fbfbfa", card: "#ffffff", line: "#c9c9c4", text: "#0e0e0e", muted: "#565654", soft: "#3f3f3d", softer: "#1f1f1e" } },
];

export const ACCENT_SWATCHES = ["#2ad3e0", "#4c8dff", "#8b7bff", "#ff6fae", "#f2a541", "#5fd38d", "#e6e7ea"];

export const DEFAULT_APPEARANCE: Appearance = {
  preset: "frosted-obsidian",
  base: "obsidian",
  accentMode: "swatch",
  accent: "#2ad3e0",
  sampleFrom: "backdrop",
  blur: 20,
  opacity: 74,
  saturation: 140,
  radius: 12,
  backdrop: "aurora",
  wallpaperDim: 24,
  wallpaperBlur: 0,
  wallpaperFit: "cover",
  effects: "auto",
  customCss: "",
  customCssOn: false,
};

export const PRESETS: { id: string; name: string; note: string; values: Partial<Appearance> }[] = [
  { id: "frosted-obsidian", name: "Frosted Obsidian", note: "Teal on deep glass", values: { base: "obsidian", accentMode: "swatch", accent: "#2ad3e0", blur: 20, opacity: 74, saturation: 140, radius: 12, backdrop: "aurora" } },
  { id: "cobalt-glass", name: "Cobalt Glass", note: "Cool blue, more blur", values: { base: "midnight", accentMode: "swatch", accent: "#4c8dff", blur: 26, opacity: 68, saturation: 150, radius: 14, backdrop: "cobalt" } },
  { id: "amber-dusk", name: "Amber Dusk", note: "Warm and low light", values: { base: "obsidian", accentMode: "swatch", accent: "#f2a541", blur: 18, opacity: 76, saturation: 130, radius: 12, backdrop: "amber" } },
  { id: "zero-blur", name: "Zero-Blur Crisp", note: "No blur, lightest on the GPU", values: { base: "graphite", accentMode: "swatch", accent: "#2ad3e0", blur: 0, opacity: 100, saturation: 100, radius: 10, backdrop: "plain" } },
  { id: "daylight-frost", name: "Daylight Frost", note: "Light surfaces for bright rooms", values: { base: "frost", accentMode: "swatch", accent: "#0b6f78", blur: 18, opacity: 78, saturation: 120, radius: 12, backdrop: "aurora" } },
  { id: "paper", name: "Paper", note: "Warm cream, ink text, no blur", values: { base: "paper", accentMode: "swatch", accent: "#9a4a2e", blur: 0, opacity: 100, saturation: 100, radius: 10, backdrop: "paper" } },
  { id: "retro-anime", name: "Retro Anime", note: "90s sunset, neon pink", values: { base: "retro", accentMode: "swatch", accent: "#ff5fa2", blur: 14, opacity: 82, saturation: 152, radius: 16, backdrop: "sunset" } },
  { id: "manga-ink", name: "Manga Ink", note: "Black and white, sharp corners", values: { base: "ink", accentMode: "swatch", accent: "#141414", blur: 0, opacity: 100, saturation: 100, radius: 4, backdrop: "halftone" } },
  { id: "sakura-glass", name: "Sakura Glass", note: "Warm plum, soft blossom glow", values: { base: "plum", accentMode: "swatch", accent: "#ff86bf", blur: 20, opacity: 74, saturation: 145, radius: 14, backdrop: "sakura" } },
  { id: "forest-mist", name: "Forest Mist", note: "Evergreen slate, calm emerald", values: { base: "evergreen", accentMode: "swatch", accent: "#45d694", blur: 18, opacity: 76, saturation: 138, radius: 12, backdrop: "forest" } },
  { id: "cyber-noir", name: "Cyber Noir", note: "Clean gridlines, electric cyan", values: { base: "midnight", accentMode: "swatch", accent: "#35d0ff", blur: 16, opacity: 78, saturation: 155, radius: 8, backdrop: "cyber" } },
];

const STORAGE_KEY = "vmax.appearance";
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
  return {
    preset: typeof value.preset === "string" && PRESETS.some((preset) => preset.id === value.preset) ? value.preset : null,
    base: oneOf(value.base, ["obsidian", "midnight", "graphite", "evergreen", "plum", "frost", "paper", "retro", "ink"] as const, d.base),
    accentMode: oneOf(value.accentMode, ["auto", "swatch", "custom"] as const, d.accentMode),
    accent: typeof value.accent === "string" && HEX.test(value.accent) ? value.accent.toLowerCase() : d.accent,
    sampleFrom: oneOf(value.sampleFrom, ["backdrop", "stream"] as const, d.sampleFrom),
    blur: clamp(value.blur, 0, 40, d.blur),
    opacity: clamp(value.opacity, 40, 100, d.opacity),
    saturation: clamp(value.saturation, 100, 200, d.saturation),
    radius: clamp(value.radius, 4, 20, d.radius),
    backdrop: oneOf(
      value.backdrop,
      ["aurora", "cobalt", "amber", "sunset", "sakura", "forest", "nebula", "ocean", "ember", "cyber", "paper", "halftone", "plain", "wallpaper"] as const,
      d.backdrop,
    ),
    wallpaperDim: clamp(value.wallpaperDim, 0, 75, d.wallpaperDim),
    wallpaperBlur: clamp(value.wallpaperBlur, 0, 24, d.wallpaperBlur),
    wallpaperFit: oneOf(value.wallpaperFit, ["cover", "contain"] as const, d.wallpaperFit),
    effects: oneOf(value.effects, ["auto", "full", "reduced"] as const, d.effects),
    customCss: typeof value.customCss === "string" ? value.customCss.slice(0, 20_000) : "",
    customCssOn: value.customCssOn === true,
  };
}

export function loadAppearance(): Appearance {
  try {
    return parseAppearance(JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null"));
  } catch {
    return DEFAULT_APPEARANCE;
  }
}

export function saveAppearance(appearance: Appearance) {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(appearance)); } catch { /* Private mode: applies for this run. */ }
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

/** Colours the built-in backdrops are drawn from, for Auto-Grab without a wallpaper. */
export const BACKDROP_COLORS: Record<Exclude<BackdropKind, "wallpaper">, string[]> = {
  aurora: ["#2ad3e0", "#5a4bff", "#17a58c"],
  cobalt: ["#3f7bff", "#6a5cff", "#1fb6ff"],
  amber: ["#f2a541", "#e3643b", "#b9476b"],
  sunset: ["#ff6fae", "#ff9a5a", "#7b4bff"],
  sakura: ["#ffb7d5", "#ff8fb8", "#b98cff"],
  forest: ["#2f9e6f", "#5fd38d", "#1d7a8c"],
  nebula: ["#a855f7", "#38bdf8", "#f472b6"],
  ocean: ["#0284c7", "#2dd4bf", "#1d4ed8"],
  ember: ["#ef4444", "#f97316", "#eab308"],
  cyber: ["#35d0ff", "#a855f7", "#22d3ee"],
  paper: ["#e6d5b8", "#b08968", "#c97c5d"],
  halftone: ["#3a3a3a", "#111111"],
  plain: [],
};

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
    "--vmax-line": c.line,
    "--vmax-text": c.text,
    "--vmax-muted": c.muted,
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
  };
  for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
  root.style.setProperty("--vmax-wallpaper", appearance.backdrop === "wallpaper" && wallpaper ? `url("${wallpaper}")` : "none");
  root.dataset.backdrop = appearance.backdrop === "wallpaper" && !wallpaper ? "plain" : appearance.backdrop;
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
  if (style.textContent !== safeCustomCss(css)) style.textContent = safeCustomCss(css);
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
