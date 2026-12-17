import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ClipboardCopy, Download, ImagePlus, Paintbrush, Pipette, RefreshCw, RotateCcw, Trash2, Upload } from "lucide-react";
import {
  ACCENT_SWATCHES,
  BACKDROP_COLORS,
  BASE_THEMES,
  CSS_PRESETS,
  CSS_TOKENS,
  DEFAULT_APPEARANCE,
  PRESETS,
  contrastRatio,
  countDeclarations,
  effectiveBlur,
  paletteFromPixels,
  prefersReducedEffects,
  readableAccent,
  samplePixels,
  type Appearance,
  type BackdropKind,
} from "../lib/appearance";

interface AppearanceStudioProps {
  appearance: Appearance;
  onChange: (next: Appearance) => void;
  wallpaper: string | null;
  /** Returns false when the picture was too big to keep. */
  onWallpaper: (dataUrl: string | null) => boolean;
  /** Colours grabbed from the last stream's picture, if any. */
  streamPalette: string[] | null;
  /** The stream format, for the preview card. */
  streamLabel: string;
}

const BACKDROPS: { id: Exclude<BackdropKind, "wallpaper">; name: string }[] = [
  { id: "aurora", name: "Aurora" },
  { id: "cobalt", name: "Cobalt" },
  { id: "amber", name: "Amber" },
  { id: "plain", name: "Plain" },
];

/** Shrinks a picture to at most 1600 px wide so it fits in local storage. */
async function downscale(file: File): Promise<string> {
  const url = URL.createObjectURL(file);
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const scale = Math.min(1, 1600 / image.naturalWidth);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/jpeg", 0.82);
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function wallpaperPalette(dataUrl: string, base: string): Promise<string[]> {
  const image = new Image();
  image.src = dataUrl;
  await image.decode();
  const pixels = samplePixels(image, image.naturalWidth, image.naturalHeight);
  return pixels ? paletteFromPixels(pixels, base) : [];
}

export function AppearanceStudio({ appearance, onChange, wallpaper, onWallpaper, streamPalette, streamLabel }: AppearanceStudioProps) {
  const [tab, setTab] = useState<"visual" | "css">("visual");
  const [grabbed, setGrabbed] = useState<string[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const cssRef = useRef<HTMLTextAreaElement>(null);
  const importRef = useRef<HTMLInputElement>(null);
  const wallpaperRef = useRef<HTMLInputElement>(null);
  const base = BASE_THEMES.find((theme) => theme.id === appearance.base) ?? BASE_THEMES[0];
  const contrast = contrastRatio(appearance.accent, base.colors.base);
  const reduced = appearance.effects === "auto" && prefersReducedEffects();

  const set = (patch: Partial<Appearance>, keepPreset = false) => onChange({ ...appearance, ...patch, preset: keepPreset ? appearance.preset : null });

  async function regrab(from = appearance.sampleFrom) {
    setNote(null);
    let palette: string[] = [];
    if (from === "stream") {
      palette = streamPalette ?? [];
      if (!palette.length) setNote("No stream picture yet. Colours are taken when a stream ends.");
    } else if (appearance.backdrop === "wallpaper" && wallpaper) {
      palette = await wallpaperPalette(wallpaper, base.colors.base).catch(() => []);
    } else {
      palette = (BACKDROP_COLORS[appearance.backdrop === "wallpaper" ? "aurora" : appearance.backdrop] ?? [])
        .map((color) => readableAccent(color, base.colors.base));
    }
    if (!palette.length && from === "backdrop") setNote("The backdrop has no strong colours. Pick a swatch instead.");
    setGrabbed(palette);
    if (palette[0]) onChange({ ...appearance, accentMode: "auto", sampleFrom: from, accent: palette[0], preset: null });
  }

  // Auto-Grab follows the backdrop as it changes.
  useEffect(() => {
    if (appearance.accentMode === "auto") void regrab();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [appearance.backdrop, appearance.base, wallpaper]);

  async function pickWallpaper(file: File | undefined) {
    if (!file) return;
    setNote(null);
    try {
      const dataUrl = await downscale(file);
      if (!onWallpaper(dataUrl)) {
        setNote("That picture is too large to keep. Try a smaller one.");
        return;
      }
      set({ backdrop: "wallpaper" });
    } catch {
      setNote("That file isn't a picture VmaX can open.");
    }
  }

  const declarations = useMemo(() => countDeclarations(appearance.customCss), [appearance.customCss]);

  function insertToken(token: string) {
    const area = cssRef.current;
    const text = token.startsWith("--") ? `var(${token})` : token;
    if (!area) return set({ customCss: appearance.customCss + text }, true);
    const { selectionStart, selectionEnd } = area;
    const next = appearance.customCss.slice(0, selectionStart) + text + appearance.customCss.slice(selectionEnd);
    set({ customCss: next }, true);
    requestAnimationFrame(() => {
      area.focus();
      area.selectionStart = area.selectionEnd = selectionStart + text.length;
    });
  }

  function exportCss() {
    const blob = new Blob([appearance.customCss], { type: "text/css" });
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = "vmax-theme.css";
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  }

  return (
    <div className="vmax-studio">
      <header className="vmax-page-head">
        <div>
          <h1>Appearance Studio</h1>
          <p>Glass, colour and backdrop for this device. Blur switches off by itself while a stream is on screen.</p>
        </div>
        <button type="button" className="vmax-secondary" onClick={() => { onWallpaper(null); onChange(DEFAULT_APPEARANCE); setGrabbed([]); }}>
          <RotateCcw size={15} /> Reset defaults
        </button>
      </header>

      <div className="vmax-switch" role="tablist" aria-label="Appearance editor">
        <button type="button" role="tab" aria-selected={tab === "visual"} aria-pressed={tab === "visual"} onClick={() => setTab("visual")}><Paintbrush size={15} /> Visual controls</button>
        <button type="button" role="tab" aria-selected={tab === "css"} aria-pressed={tab === "css"} onClick={() => setTab("css")}><span aria-hidden="true">{"{ }"}</span> Custom CSS</button>
      </div>

      {note && <p className="vmax-status" role="status">{note}</p>}

      {tab === "visual" ? (
        <>
          <section className="vmax-glass-card vmax-studio-preview" aria-label="Preview">
            <div className="vmax-studio-preview-bg" aria-hidden="true" />
            <div className="vmax-studio-preview-card vmax-glass-card">
              <div className="vmax-row-tight">
                <strong>Frosted surface preview</strong>
                <span className="vmax-chip">{streamLabel}</span>
              </div>
              <small>Opacity {appearance.opacity}% · Blur {effectiveBlur(appearance)}px · Saturation {appearance.saturation}%{reduced ? " · reduced on this device" : ""}</small>
              <div className="vmax-row-tight">
                <span className="vmax-chip vmax-chip-accent"><span className="vmax-dot" style={{ background: appearance.accent }} />{appearance.accent.toUpperCase()}{appearance.accentMode === "auto" ? " · Auto-Grab" : ""}</span>
                <button type="button" className="vmax-primary" onClick={() => void regrab()}><Pipette size={15} /> Grab accent</button>
              </div>
            </div>
          </section>

          <section className="vmax-glass-card" aria-label="Glass">
            <h2 className="vmax-section-label">Glass</h2>
            {([
              ["blur", "Blur", 0, 40, "px"],
              ["opacity", "Surface opacity", 40, 100, "%"],
              ["saturation", "Backdrop saturation", 100, 200, "%"],
              ["radius", "Corner radius", 4, 20, "px"],
            ] as const).map(([key, label, min, max, unit]) => (
              <label key={key} className="vmax-slider">
                <span>{label}<b>{appearance[key]}{unit}</b></span>
                <input type="range" min={min} max={max} value={appearance[key]} onChange={(event) => set({ [key]: Number(event.target.value) })} />
              </label>
            ))}
            <div className="vmax-row-tight">
              <span>Effects<small className="vmax-status"> Auto lowers blur on phones and slower PCs</small></span>
              <div className="vmax-switch vmax-switch-small" aria-label="Effects">
                {(["auto", "full", "reduced"] as const).map((level) => (
                  <button key={level} type="button" aria-pressed={appearance.effects === level} onClick={() => set({ effects: level }, true)}>
                    {level === "auto" ? "Auto" : level === "full" ? "Full" : "Reduced"}
                  </button>
                ))}
              </div>
            </div>
          </section>

          <section aria-label="Quick looks">
            <h2 className="vmax-section-label">Quick looks</h2>
            <div className="vmax-looks">
              {PRESETS.map((preset) => (
                <button key={preset.id} type="button" className="vmax-look" data-look={preset.id} aria-pressed={appearance.preset === preset.id}
                  onClick={() => onChange({ ...appearance, ...preset.values, preset: preset.id })}>
                  <span className="vmax-look-swatch" aria-hidden="true" style={{ ["--look-accent" as string]: preset.values.accent }} />
                  <strong>{preset.name}</strong>
                  <small>{preset.note}</small>
                  {appearance.preset === preset.id && <Check size={15} className="vmax-look-check" aria-hidden="true" />}
                </button>
              ))}
            </div>
          </section>

          <section className="vmax-glass-card" aria-label="Theme and accent colour">
            <h2 className="vmax-section-label">Theme &amp; automatic accent colour</h2>
            <p className="vmax-field-label">Base surface theme</p>
            <div className="vmax-chip-row">
              {BASE_THEMES.map((theme) => (
                <button key={theme.id} type="button" className="vmax-secondary vmax-base-choice" aria-pressed={appearance.base === theme.id}
                  onClick={() => set({ base: theme.id })}>
                  <span className="vmax-dot" style={{ background: theme.colors.card, borderColor: theme.colors.line }} aria-hidden="true" />{theme.name}
                </button>
              ))}
            </div>
            <div className="vmax-switch" aria-label="Accent colour">
              <button type="button" aria-pressed={appearance.accentMode === "auto"} onClick={() => void regrab()}>Auto-Grab</button>
              <button type="button" aria-pressed={appearance.accentMode === "swatch"} onClick={() => set({ accentMode: "swatch" })}>Swatches</button>
              <button type="button" aria-pressed={appearance.accentMode === "custom"} onClick={() => set({ accentMode: "custom" })}>Custom</button>
            </div>
            {appearance.accentMode === "auto" && (
              <div className="vmax-form">
                <div className="vmax-row-tight">
                  <div className="vmax-switch vmax-switch-small" aria-label="Sample from">
                    <button type="button" aria-pressed={appearance.sampleFrom === "backdrop"} onClick={() => void regrab("backdrop")}>Sample from backdrop</button>
                    <button type="button" aria-pressed={appearance.sampleFrom === "stream"} onClick={() => void regrab("stream")}>Last stream frame</button>
                  </div>
                  <button type="button" className="vmax-secondary" onClick={() => void regrab()}><RefreshCw size={15} /> Re-sample</button>
                </div>
                {grabbed.length > 0 && (
                  <div className="vmax-chip-row" aria-label="Grabbed palette">
                    {grabbed.map((color) => (
                      <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color}`} aria-pressed={appearance.accent === color}
                        onClick={() => set({ accent: color, accentMode: "auto" })} />
                    ))}
                  </div>
                )}
              </div>
            )}
            {appearance.accentMode === "swatch" && (
              <div className="vmax-chip-row" aria-label="Swatches">
                {ACCENT_SWATCHES.map((color) => (
                  <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color}`} aria-pressed={appearance.accent === color}
                    onClick={() => set({ accent: color })} />
                ))}
              </div>
            )}
            {appearance.accentMode === "custom" && (
              <div className="vmax-field-row">
                <input type="color" aria-label="Accent colour" value={appearance.accent} onChange={(event) => set({ accent: event.target.value })} />
                <input aria-label="Accent hex" defaultValue={appearance.accent} key={appearance.accent} spellCheck={false}
                  onBlur={(event) => { const value = event.target.value.trim(); if (/^#[0-9a-f]{6}$/i.test(value)) set({ accent: value.toLowerCase() }); }} />
              </div>
            )}
            <p className={contrast >= 4.5 ? "vmax-status" : "vmax-error"} role="status">
              WCAG contrast {contrast.toFixed(1)}:1 {contrast >= 7 ? "· AAA" : contrast >= 4.5 ? "· AA" : "· too low for text, pick a lighter accent"}
            </p>
          </section>

          <section className="vmax-glass-card" aria-label="Backdrop and atmosphere">
            <div className="vmax-row-tight">
              <h2 className="vmax-section-label">Backdrop &amp; atmosphere</h2>
              <button type="button" className="vmax-secondary" onClick={() => wallpaperRef.current?.click()}><ImagePlus size={15} /> Upload wallpaper</button>
              <input ref={wallpaperRef} type="file" accept="image/*" hidden onChange={(event) => { void pickWallpaper(event.target.files?.[0]); event.target.value = ""; }} />
            </div>
            <div className="vmax-backdrops">
              {BACKDROPS.map((backdrop) => (
                <button key={backdrop.id} type="button" className="vmax-backdrop-choice" data-backdrop-choice={backdrop.id} aria-pressed={appearance.backdrop === backdrop.id}
                  onClick={() => set({ backdrop: backdrop.id })}><span>{backdrop.name}</span></button>
              ))}
              {wallpaper && (
                <button type="button" className="vmax-backdrop-choice" aria-pressed={appearance.backdrop === "wallpaper"} style={{ backgroundImage: `url("${wallpaper}")` }}
                  onClick={() => set({ backdrop: "wallpaper" })}><span>Your wallpaper</span></button>
              )}
            </div>
            {wallpaper && <button type="button" className="vmax-secondary" onClick={() => { onWallpaper(null); if (appearance.backdrop === "wallpaper") set({ backdrop: "aurora" }); }}><Trash2 size={15} /> Remove wallpaper</button>}
          </section>
        </>
      ) : (
        <section className="vmax-glass-card vmax-css-editor" aria-label="Custom CSS">
          <label className="vmax-row-tight">
            <span><strong>Live CSS theme override</strong><small className="vmax-status"> {declarations} active declaration{declarations === 1 ? "" : "s"}</small></span>
            <input type="checkbox" role="switch" checked={appearance.customCssOn} onChange={(event) => set({ customCssOn: event.target.checked }, true)} />
          </label>
          <div className="vmax-chip-row" aria-label="CSS presets">
            {CSS_PRESETS.map((preset) => (
              <button key={preset.id} type="button" className="vmax-secondary" onClick={() => set({ customCss: preset.css, customCssOn: true }, true)}>{preset.name}</button>
            ))}
          </div>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-secondary" onClick={() => importRef.current?.click()}><Upload size={15} /> Import .css</button>
            <input ref={importRef} type="file" accept=".css,text/css" hidden onChange={(event) => {
              const file = event.target.files?.[0];
              event.target.value = "";
              if (file) void file.text().then((css) => set({ customCss: css.slice(0, 20_000), customCssOn: true }, true));
            }} />
            <button type="button" className="vmax-secondary" disabled={!appearance.customCss} onClick={exportCss}><Download size={15} /> Export</button>
            <button type="button" className="vmax-secondary" disabled={!appearance.customCss} onClick={() => {
              void navigator.clipboard.writeText(appearance.customCss).then(() => { setCopied(true); window.setTimeout(() => setCopied(false), 1500); }).catch(() => {});
            }}><ClipboardCopy size={15} /> {copied ? "Copied" : "Copy"}</button>
            <button type="button" className="vmax-secondary" aria-label="Clear custom CSS" disabled={!appearance.customCss} onClick={() => set({ customCss: "", customCssOn: false }, true)}><Trash2 size={15} /></button>
          </div>
          <textarea ref={cssRef} className="vmax-code" spellCheck={false} aria-label="Custom CSS" rows={12}
            placeholder={":root {\n  --vmax-accent: #2ad3e0;\n}"}
            value={appearance.customCss} onChange={(event) => set({ customCss: event.target.value.slice(0, 20_000) }, true)} />
          <div className="vmax-chip-row" aria-label="Tokens">
            {CSS_TOKENS.map((token) => <button key={token} type="button" className="vmax-token" onClick={() => insertToken(token)}>{token}</button>)}
          </div>
          <p className="vmax-status">Web addresses and @import are ignored, so a theme can't load anything from the internet.</p>
        </section>
      )}
    </div>
  );
}
