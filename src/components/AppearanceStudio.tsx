import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { Check, ClipboardCopy, ImagePlus, Pipette, RotateCcw, Trash2, Upload } from "lucide-react";
import { copyDiagnostics } from "../lib/diagnostics";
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
}

const BACKDROPS: { id: Exclude<BackdropKind, "wallpaper">; name: string }[] = [
  { id: "aurora", name: "Aurora" },
  { id: "cobalt", name: "Cobalt" },
  { id: "amber", name: "Amber" },
  { id: "sunset", name: "Sunset" },
  { id: "sakura", name: "Sakura" },
  { id: "forest", name: "Forest" },
  { id: "nebula", name: "Nebula" },
  { id: "ocean", name: "Ocean" },
  { id: "ember", name: "Ember" },
  { id: "cyber", name: "Cyber" },
  { id: "paper", name: "Paper" },
  { id: "halftone", name: "Halftone" },
  { id: "plain", name: "Plain" },
];

/** The file as a data: URL. VmaX's content policy allows data: pictures but not blob: ones. */
function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("unreadable"));
    reader.onerror = () => reject(reader.error ?? new Error("unreadable"));
    reader.readAsDataURL(file);
  });
}

/** Shrinks a picture to fit a 1920 px box so it fits in local storage. */
async function downscale(file: File): Promise<string> {
  const image = new Image();
  image.src = await readAsDataUrl(file);
  await image.decode();
  const scale = Math.min(1, 1920 / Math.max(image.naturalWidth, image.naturalHeight));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
  canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
  canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
  // Smaller steps until it fits comfortably in local storage (about 5 MB for the whole app).
  for (const quality of [0.85, 0.72, 0.6]) {
    const dataUrl = canvas.toDataURL("image/jpeg", quality);
    if (dataUrl.length < 2_500_000) return dataUrl;
  }
  return canvas.toDataURL("image/jpeg", 0.5);
}

async function wallpaperPalette(dataUrl: string, base: string): Promise<string[]> {
  const image = new Image();
  image.src = dataUrl;
  await image.decode();
  const pixels = samplePixels(image, image.naturalWidth, image.naturalHeight);
  return pixels ? paletteFromPixels(pixels, base) : [];
}

export function AppearanceStudio({ appearance, onChange, wallpaper, onWallpaper, streamPalette }: AppearanceStudioProps) {
  const [grabbed, setGrabbed] = useState<string[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const cssRef = useRef<HTMLTextAreaElement>(null);
  const importRef = useRef<HTMLInputElement>(null);
  const wallpaperRef = useRef<HTMLInputElement>(null);
  const base = BASE_THEMES.find((theme) => theme.id === appearance.base) ?? BASE_THEMES[0];
  const contrast = contrastRatio(appearance.accent, base.colors.base);
  const reduced = appearance.effects === "auto" && prefersReducedEffects();

  const latest = useRef(appearance);
  latest.current = appearance;
  const set = (patch: Partial<Appearance>, keepPreset = false) => onChange({ ...latest.current, ...patch, preset: keepPreset ? latest.current.preset : null });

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
    if (palette[0]) onChange({ ...latest.current, accentMode: "auto", sampleFrom: from, accent: palette[0], preset: null });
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

  const backdropTile = (id: BackdropKind, label: string, style?: CSSProperties) => (
    <button key={id} type="button" className="vmax-backdrop-choice" data-backdrop-choice={id} aria-pressed={appearance.backdrop === id}
      aria-label={label} title={label} style={style} onClick={() => set({ backdrop: id })}><span>{label}</span></button>
  );

  return (
    <div className="vmax-studio">
      <header className="vmax-page-head">
        <h1>Appearance</h1>
        <button type="button" className="vmax-icon-button" aria-label="Reset to default" title="Reset to default"
          onClick={() => { onWallpaper(null); onChange(DEFAULT_APPEARANCE); setGrabbed([]); }}>
          <RotateCcw size={16} />
        </button>
      </header>

      {note && <p className="vmax-error" role="status">{note}</p>}

      <section className="vmax-glass-card vmax-studio-preview" aria-label="Live theme preview">
        <div className="vmax-studio-preview-bg" aria-hidden="true" />
        <div className="vmax-glass-card vmax-studio-preview-card">
          <div className="vmax-row-tight">
            <span>
              <strong>{PRESETS.find((item) => item.id === appearance.preset)?.name ?? base.name}</strong>
              <small>
                {base.name} &middot; {contrast >= 4.5 ? `${contrast.toFixed(1)}:1 contrast` : `${contrast.toFixed(1)}:1 low contrast`}
              </small>
            </span>
            <span className="vmax-chip vmax-chip-accent">{base.light ? "Light" : "Dark"}</span>
          </div>
          <div className="vmax-chip-row">
            <span className="vmax-primary" style={{ minHeight: 30, paddingInline: 12, fontSize: 12.5, cursor: "default" }}>Primary action</span>
            <span className="vmax-secondary" style={{ minHeight: 30, paddingInline: 12, fontSize: 12.5, cursor: "default" }}>Glass surface</span>
          </div>
        </div>
      </section>

      <section aria-label="Looks">
        <div className="vmax-looks">
          {PRESETS.map((preset) => (
            <button key={preset.id} type="button" className="vmax-look" data-look={preset.id} aria-pressed={appearance.preset === preset.id}
              title={preset.note} onClick={() => onChange({ ...appearance, ...preset.values, preset: preset.id })}>
              <span
                className="vmax-look-swatch"
                aria-hidden="true"
                style={{
                  ["--look-accent" as string]: preset.values.accent,
                  ["--look-base" as string]: BASE_THEMES.find((t) => t.id === preset.values.base)?.colors.base,
                }}
              />
              <strong>{preset.name}</strong>
              <small>{preset.note}</small>
              {appearance.preset === preset.id && <Check size={15} className="vmax-look-check" aria-hidden="true" />}
            </button>
          ))}
        </div>
      </section>

      <section className="vmax-glass-card" aria-label="Backdrop">
        <h2 className="vmax-section-label">Backdrop</h2>
        <div className="vmax-backdrops">
          {BACKDROPS.map((backdrop) => backdropTile(backdrop.id, backdrop.name))}
          {wallpaper && backdropTile("wallpaper", "Wallpaper", { backgroundImage: `url("${wallpaper}")` })}
          <button type="button" className="vmax-backdrop-choice vmax-backdrop-add" aria-label={wallpaper ? "Change wallpaper" : "Add wallpaper"}
            title={wallpaper ? "Change wallpaper" : "Add wallpaper"} onClick={() => wallpaperRef.current?.click()}>
            <ImagePlus size={20} aria-hidden="true" />
          </button>
          <input ref={wallpaperRef} type="file" accept="image/png,image/jpeg,image/webp,image/gif,image/bmp" hidden
            onChange={(event) => { void pickWallpaper(event.target.files?.[0]); event.target.value = ""; }} />
        </div>
        {wallpaper && appearance.backdrop === "wallpaper" && (
          <div className="vmax-options" style={{ display: "grid", gap: 10 }}>
            <div className="vmax-row-tight">
              <span><strong>Wallpaper framing</strong></span>
              <div className="vmax-switch vmax-switch-small" aria-label="Wallpaper framing">
                {([["cover", "Fill"], ["contain", "Fit"]] as const).map(([fit, label]) => (
                  <button key={fit} type="button" aria-pressed={appearance.wallpaperFit === fit} onClick={() => set({ wallpaperFit: fit }, true)}>
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <label className="vmax-slider">
              <span>Backdrop dim<b>{appearance.wallpaperDim}%</b></span>
              <input type="range" min={0} max={75} value={appearance.wallpaperDim} onChange={(event) => set({ wallpaperDim: Number(event.target.value) }, true)} />
            </label>
            <label className="vmax-slider">
              <span>Wallpaper softness<b>{appearance.effects === "reduced" ? `0 of ${appearance.wallpaperBlur}` : appearance.wallpaperBlur}px</b></span>
              <input type="range" min={0} max={24} value={appearance.wallpaperBlur} onChange={(event) => set({ wallpaperBlur: Number(event.target.value) }, true)} />
            </label>
            <button type="button" className="vmax-text-button" onClick={() => { onWallpaper(null); set({ backdrop: "aurora" }); }}>
              <Trash2 size={14} /> Remove wallpaper
            </button>
          </div>
        )}
      </section>

      <section className="vmax-glass-card" aria-label="Colour">
        <h2 className="vmax-section-label">Colour</h2>
        <div className="vmax-chip-row" aria-label="Theme">
          {BASE_THEMES.map((theme) => (
            <button key={theme.id} type="button" className="vmax-theme-dot" aria-pressed={appearance.base === theme.id} title={theme.name} aria-label={theme.name}
              style={{ background: theme.colors.card, borderColor: theme.colors.line }} onClick={() => set({ base: theme.id })} />
          ))}
        </div>
        <div className="vmax-chip-row" aria-label="Accent">
          <button type="button" className="vmax-swatch vmax-swatch-auto" aria-pressed={appearance.accentMode === "auto"}
            title="Match the backdrop" aria-label="Match the backdrop" onClick={() => void regrab("backdrop")}>
            <Pipette size={14} aria-hidden="true" />
          </button>
          {(appearance.accentMode === "auto" && grabbed.length ? grabbed : ACCENT_SWATCHES).map((color) => (
            <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color}`} aria-pressed={appearance.accent === color}
              onClick={() => set({ accent: color, accentMode: appearance.accentMode === "auto" ? "auto" : "swatch" })} />
          ))}
          <label className="vmax-swatch vmax-swatch-custom" title="Any colour" aria-pressed={appearance.accentMode === "custom"}>
            <input type="color" aria-label="Any colour" value={appearance.accent} onChange={(event) => set({ accent: event.target.value, accentMode: "custom" })} />
          </label>
          {streamPalette && streamPalette.length > 0 && (
            <button type="button" className="vmax-text-button" aria-pressed={appearance.sampleFrom === "stream" && appearance.accentMode === "auto"}
              onClick={() => void regrab("stream")}>From last stream</button>
          )}
        </div>
        {contrast < 4.5 && <p className="vmax-error" role="status">Hard to read on this theme. Try a lighter colour.</p>}
      </section>

      <section className="vmax-glass-card" aria-label="Glass">
        <h2 className="vmax-section-label">Glass</h2>
        {([
          ["blur", "Blur", 0, 40, "px"],
          ["opacity", "Opacity", 40, 100, "%"],
        ] as const).map(([key, label, min, max, unit]) => (
          <label key={key} className="vmax-slider">
            <span>{label}<b>{key === "blur" && reduced ? `${effectiveBlur(appearance)} of ${appearance.blur}` : appearance[key]}{unit}</b></span>
            <input type="range" min={min} max={max} value={appearance[key]} onChange={(event) => set({ [key]: Number(event.target.value) })} />
          </label>
        ))}
        <details className="vmax-more">
          <summary>More</summary>
          {([
            ["saturation", "Saturation", 100, 200, "%"],
            ["radius", "Corners", 4, 20, "px"],
          ] as const).map(([key, label, min, max, unit]) => (
            <label key={key} className="vmax-slider">
              <span>{label}<b>{appearance[key]}{unit}</b></span>
              <input type="range" min={min} max={max} value={appearance[key]} onChange={(event) => set({ [key]: Number(event.target.value) })} />
            </label>
          ))}
          <div className="vmax-row-tight">
            <span>Effects</span>
            <div className="vmax-switch vmax-switch-small" aria-label="Effects">
              {(["auto", "full", "reduced"] as const).map((level) => (
                <button key={level} type="button" aria-pressed={appearance.effects === level} onClick={() => set({ effects: level }, true)}
                  title={level === "auto" ? "Lighter blur on phones and slower PCs" : undefined}>
                  {level === "auto" ? "Auto" : level === "full" ? "Full" : "Off"}
                </button>
              ))}
            </div>
          </div>
        </details>
      </section>

      <details className="vmax-glass-card vmax-css-editor" open={appearance.customCssOn || undefined}>
        <summary>
          <span className="vmax-section-label">Custom CSS</span>
          <small className="vmax-status">{appearance.customCssOn ? `${declarations} rule${declarations === 1 ? "" : "s"} on` : "Off"}</small>
        </summary>
        <label className="vmax-row-tight">
          <span>Use custom CSS</span>
          <input type="checkbox" role="switch" checked={appearance.customCssOn} onChange={(event) => set({ customCssOn: event.target.checked }, true)} />
        </label>
        <div className="vmax-chip-row" aria-label="CSS presets">
          {CSS_PRESETS.map((preset) => (
            <button key={preset.id} type="button" className="vmax-secondary" onClick={() => set({ customCss: preset.css, customCssOn: true }, true)}>{preset.name}</button>
          ))}
        </div>
        <textarea ref={cssRef} className="vmax-code" spellCheck={false} aria-label="Custom CSS" rows={10}
          placeholder={":root {\n  --vmax-accent: #2ad3e0;\n}"}
          value={appearance.customCss} onChange={(event) => set({ customCss: event.target.value.slice(0, 20_000) }, true)} />
        <div className="vmax-chip-row" aria-label="Tokens">
          {CSS_TOKENS.map((token) => <button key={token} type="button" className="vmax-token" onClick={() => insertToken(token)}>{token}</button>)}
        </div>
        <div className="vmax-chip-row">
          <button type="button" className="vmax-secondary" onClick={() => importRef.current?.click()}><Upload size={15} /> Import</button>
          <input ref={importRef} type="file" accept=".css,text/css,text/plain" hidden onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) void file.text().then((css) => set({ customCss: css.slice(0, 20_000), customCssOn: true }, true));
          }} />
          <button type="button" className="vmax-secondary" disabled={!appearance.customCss} onClick={() => {
            void copyDiagnostics(appearance.customCss).then((ok) => { if (ok) { setCopied(true); window.setTimeout(() => setCopied(false), 1500); } });
          }}><ClipboardCopy size={15} /> {copied ? "Copied" : "Copy"}</button>
          <button type="button" className="vmax-icon-button" aria-label="Clear custom CSS" title="Clear" disabled={!appearance.customCss} onClick={() => set({ customCss: "", customCssOn: false }, true)}><Trash2 size={15} /></button>
        </div>
      </details>
    </div>
  );
}
