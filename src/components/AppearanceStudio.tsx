import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { Check, ClipboardCopy, ImagePlus, Pipette, RotateCcw, Shuffle, Trash2, Undo2, Upload, X } from "lucide-react";
import { copyDiagnostics } from "../lib/diagnostics";
import {
  ACCENT_SWATCHES,
  BACKDROPS,
  BASE_THEMES,
  CSS_PRESETS,
  CSS_TOKENS,
  DEFAULT_APPEARANCE,
  FONTS,
  PRESETS,
  backdropStyle,
  contrastRatio,
  countDeclarations,
  effectiveBlur,
  loadMyLooks,
  lookCode,
  lookFromCode,
  paletteFromPixels,
  prefersReducedEffects,
  readableAccent,
  samplePixels,
  surpriseLook,
  saveMyLooks,
  textOn,
  withMyLook,
  type Appearance,
  type BackdropKind,
  type BaseTheme,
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

/** A message in the studio, with a way back when a click replaced something. */
interface Note { text: string; bad?: boolean; undo?: () => void }

type Customize = "colour" | "backdrop" | "glass" | "layout" | "css";
const CUSTOMIZE: { id: Customize; label: string }[] = [
  { id: "colour", label: "Colours" },
  { id: "backdrop", label: "Backdrop" },
  { id: "glass", label: "Glass" },
  { id: "layout", label: "Text & size" },
  { id: "css", label: "CSS" },
];

const themeOf = (id?: BaseTheme) => BASE_THEMES.find((theme) => theme.id === id) ?? BASE_THEMES[0];

/** A small Desklasso window drawn in a look's own colours, so a tile shows what you get. */
function LookThumbnail({ base, accent, backdrop, radius }: { base: BaseTheme; accent: string; backdrop: BackdropKind; radius: number }) {
  const { colors } = themeOf(base);
  const { image, size } = backdropStyle(backdrop, colors.text);
  return (
    <span className="vmax-thumb" aria-hidden="true" style={{
      "--vmax-text": colors.text, "--vmax-muted": colors.muted, "--vmax-card": colors.card, "--vmax-surface": colors.surface,
      "--vmax-line": colors.line, "--vmax-accent": accent, "--vmax-accent-text": textOn(accent), "--thumb-radius": `${radius / 3}px`,
      backgroundColor: colors.base, backgroundImage: image, backgroundSize: size,
    } as CSSProperties}>
      <span className="vmax-thumb-nav"><i /><i /><i /></span>
      <span className="vmax-thumb-card"><b /><i /><em /></span>
    </span>
  );
}

/** Every ready-made look, dark or light ones. Used here and in Settings. */
export function LookPicker({ appearance, onChange }: Pick<AppearanceStudioProps, "appearance" | "onChange">) {
  const [light, setLight] = useState(themeOf(appearance.base).light);
  return (
        <section className="vmax-look-group" aria-label={light ? "Light looks" : "Dark looks"}>
          <div className="vmax-switch" role="group" aria-label="Looks to show">
            <button type="button" aria-pressed={!light} onClick={() => setLight(false)}>Dark</button>
            <button type="button" aria-pressed={light} onClick={() => setLight(true)}>Light</button>
          </div>
          <div className="vmax-looks">
            {PRESETS.filter((preset) => themeOf(preset.values.base).light === light).map((preset) => {
              const look = { ...DEFAULT_APPEARANCE, ...preset.values };
              return (
                <button key={preset.id} type="button" className="vmax-look" aria-pressed={appearance.preset === preset.id}
                  onClick={() => onChange({ ...appearance, ...preset.values, preset: preset.id })}>
                  <LookThumbnail base={look.base} accent={look.accent} backdrop={look.backdrop} radius={look.radius} />
                  <strong>{preset.name}{appearance.preset === preset.id && <Check size={15} aria-hidden="true" />}</strong>
                  <small>{preset.note}</small>
                </button>
              );
            })}
          </div>
        </section>
  );
}

/** Looks the user saved, and looks sent as text. */
function MyLooks({ appearance, onChange, onNote }: Pick<AppearanceStudioProps, "appearance" | "onChange"> & { onNote: (note: Note | null) => void }) {
  const [looks, setLooks] = useState(loadMyLooks);
  const [name, setName] = useState("");
  const [code, setCode] = useState("");
  const keep = (next: typeof looks) => { setLooks(next); saveMyLooks(next); };

  return (
    <section className="vmax-glass-card" aria-label="My looks">
      <div className="vmax-row-tight">
        <h2 className="vmax-section-label">My looks</h2>
        <button type="button" className="vmax-secondary" onClick={() => {
          void copyDiagnostics(lookCode(appearance)).then((ok) => onNote(ok ? { text: "Code copied. Send it to a friend." } : { text: "Couldn't copy the code.", bad: true }));
        }}><ClipboardCopy size={15} /> Copy look code</button>
      </div>
      {looks.length > 0 && (
        <div className="vmax-looks">
          {looks.map((item) => (
            <div key={item.name} className="vmax-my-look">
              <button type="button" className="vmax-look" onClick={() => onChange({ ...item.look, customCss: appearance.customCss, customCssOn: appearance.customCssOn })}>
                <LookThumbnail base={item.look.base} accent={item.look.accent} backdrop={item.look.backdrop} radius={item.look.radius} />
                <strong>{item.name}</strong>
              </button>
              <button type="button" className="vmax-icon-button" aria-label={`Delete ${item.name}`} title="Delete" onClick={() => {
                keep(looks.filter((look) => look !== item));
                onNote({ text: `${item.name} deleted.`, undo: () => keep(looks) });
              }}><Trash2 size={14} /></button>
            </div>
          ))}
        </div>
      )}
      <form className="vmax-field-row" onSubmit={(event) => {
        event.preventDefault();
        keep(withMyLook(looks, name.trim(), appearance));
        setName("");
      }}>
        <input aria-label="Name for this look" placeholder="Name this look" maxLength={24} value={name} onChange={(event) => setName(event.target.value)} />
        <button type="submit" className="vmax-secondary" disabled={!name.trim()}>Save</button>
      </form>
      <form className="vmax-field-row" onSubmit={(event) => {
        event.preventDefault();
        const look = lookFromCode(code, appearance);
        if (!look) return onNote({ text: "That isn't a Desklasso look code.", bad: true });
        onChange(look);
        setCode("");
      }}>
        <input aria-label="Look code from a friend" placeholder="Paste a look code" value={code} onChange={(event) => setCode(event.target.value)} />
        <button type="submit" className="vmax-secondary" disabled={!code.trim()}>Use</button>
      </form>
    </section>
  );
}

/** The file as a data: URL. Desklasso's content policy allows data: pictures but not blob: ones. */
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
  const [note, setNote] = useState<Note | null>(null);
  /** The look being tried, and yours from before you started trying. */
  const trying = useRef<{ look: Appearance; before: Appearance } | null>(null);
  const [copied, setCopied] = useState(false);
  const [customize, setCustomize] = useState<Customize>("colour");
  const cssRef = useRef<HTMLTextAreaElement>(null);
  const importRef = useRef<HTMLInputElement>(null);
  const wallpaperRef = useRef<HTMLInputElement>(null);
  const base = themeOf(appearance.base);
  const contrast = contrastRatio(appearance.accent, base.colors.base);
  const reduced = appearance.effects === "auto" && prefersReducedEffects();

  const latest = useRef(appearance);
  latest.current = appearance;
  const set = (patch: Partial<Appearance>, keepPreset = false) => onChange({ ...latest.current, ...patch, preset: keepPreset ? latest.current.preset : null });

  /** Puts on another whole look. Undo goes back past every look tried in a row. */
  function tryLook(next: Appearance) {
    const now = latest.current;
    // Anything changed since the last try makes the look yours again.
    const back = trying.current?.look === now ? trying.current.before : now;
    trying.current = { look: next, before: back };
    onChange(next);
    setGrabbed([]);
    setNote({ text: "Look changed.", undo: () => { trying.current = null; onChange(back); } });
  }

  function replaceCss(customCss: string, customCssOn: boolean) {
    const { customCss: css, customCssOn: on } = latest.current;
    set({ customCss, customCssOn }, true);
    setNote(css ? { text: "Your CSS was replaced.", undo: () => set({ customCss: css, customCssOn: on }, true) } : null);
  }

  async function regrab(from = appearance.sampleFrom) {
    setNote(null);
    let palette: string[] = [];
    if (from === "stream") {
      palette = streamPalette ?? [];
      if (!palette.length) setNote({ text: "No stream picture yet. Colours are taken when a stream ends." });
    } else if (appearance.backdrop === "wallpaper" && wallpaper) {
      palette = await wallpaperPalette(wallpaper, base.colors.base).catch(() => []);
    } else {
      palette = (BACKDROPS.find((item) => item.id === appearance.backdrop)?.colors ?? [])
        .map((color) => readableAccent(color, base.colors.base));
    }
    if (!palette.length && from === "backdrop") setNote({ text: "The backdrop has no strong colours. Pick a swatch instead." });
    setGrabbed(palette);
    if (!palette[0]) return;
    // Keeps the colour picked from this palette before, instead of going back to its first one.
    const accent = palette.includes(latest.current.accent) ? latest.current.accent : palette[0];
    onChange({ ...latest.current, accentMode: "auto", sampleFrom: from, accent, preset: null });
  }

  // Auto-Grab follows the backdrop as it changes.
  useEffect(() => {
    if (appearance.accentMode === "auto" && (appearance.sampleFrom === "backdrop" || streamPalette?.length)) void regrab();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [appearance.backdrop, appearance.base, wallpaper]);

  async function pickWallpaper(file: File | undefined) {
    if (!file) return;
    setNote(null);
    try {
      const dataUrl = await downscale(file);
      if (!onWallpaper(dataUrl)) {
        setNote({ text: "That picture is too large to keep. Try a smaller one.", bad: true });
        return;
      }
      set({ backdrop: "wallpaper" });
    } catch {
      setNote({ text: "That file isn't a picture Desklasso can open.", bad: true });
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

  const backdropTile = (id: BackdropKind, label: string) => {
    const { image, size } = backdropStyle(id, themeOf(appearance.base).colors.text);
    return (
      <button key={id} type="button" className="vmax-backdrop-choice" aria-pressed={appearance.backdrop === id} onClick={() => set({ backdrop: id })}>
        <span className="vmax-backdrop-swatch" aria-hidden="true" style={id === "wallpaper"
          ? { backgroundImage: `url("${wallpaper}")`, backgroundSize: "cover" } : { backgroundImage: image, backgroundSize: size }} />
        {label}
      </button>
    );
  };

  return (
    <div className="vmax-studio">
      <header className="vmax-page-head">
        <div>
          <h1>Appearance</h1>
        </div>
        <div className="vmax-chip-row">
        <button type="button" className="vmax-secondary" onClick={() => tryLook(surpriseLook(latest.current))}><Shuffle size={15} /> Surprise me</button>
        <button type="button" className="vmax-secondary"
          onClick={() => tryLook({ ...DEFAULT_APPEARANCE, customCss: appearance.customCss })}>
          <RotateCcw size={15} /> Default look
        </button>
        </div>
      </header>

      <LookPicker appearance={appearance} onChange={tryLook} />
      <MyLooks appearance={appearance} onChange={tryLook} onNote={setNote} />

      <div className="vmax-studio-customize">
        <h2 className="vmax-section-title">Customize{appearance.preset ? "" : " (your own look)"}</h2>
        <div className="vmax-switch" role="group" aria-label="What to customize">
          {CUSTOMIZE.map((item) => (
            <button key={item.id} type="button" aria-pressed={customize === item.id} onClick={() => setCustomize(item.id)}>{item.label}</button>
          ))}
        </div>
      </div>

      {customize === "colour" && (
      <section className="vmax-glass-card" aria-label="Colours">
        <h3 className="vmax-section-label">Theme</h3>
        <div className="vmax-themes">
          {BASE_THEMES.map((theme) => (
            <button key={theme.id} type="button" className="vmax-theme" aria-pressed={appearance.base === theme.id} onClick={() => set({ base: theme.id, accent: readableAccent(appearance.accent, theme.colors.base) })}>
              <span aria-hidden="true" style={{ borderColor: theme.colors.line }}>
                {[theme.colors.base, theme.colors.surface, theme.colors.card, theme.colors.text].map((color, index) => <i key={index} style={{ background: color }} />)}
              </span>
              {theme.name}
            </button>
          ))}
        </div>
        <h3 className="vmax-section-label">Accent</h3>
        <div className="vmax-chip-row" role="group" aria-label="Accent">
          {(appearance.accentMode === "auto" && grabbed.length ? grabbed : ACCENT_SWATCHES.map((color) => readableAccent(color, base.colors.base))).map((color) => (
            <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color}`} aria-pressed={appearance.accent === color}
              onClick={() => set({ accent: color, accentMode: appearance.accentMode === "auto" ? "auto" : "swatch" })} />
          ))}
          <label className="vmax-swatch vmax-swatch-custom" title="Any colour" data-active={appearance.accentMode === "custom"}>
            <input type="color" aria-label="Any colour" value={appearance.accent} onChange={(event) => set({ accent: event.target.value, accentMode: "custom" })} />
          </label>
        </div>
        <div className="vmax-chip-row">
          <button type="button" className="vmax-secondary" aria-pressed={appearance.accentMode === "auto" && appearance.sampleFrom === "backdrop"}
            onClick={() => appearance.accentMode === "auto" && appearance.sampleFrom === "backdrop" ? set({ accentMode: "swatch" }) : void regrab("backdrop")}>
            <Pipette size={15} /> Match the backdrop
          </button>
          {streamPalette && streamPalette.length > 0 && (
            <button type="button" className="vmax-secondary" aria-pressed={appearance.sampleFrom === "stream" && appearance.accentMode === "auto"}
              onClick={() => void regrab("stream")}>Match the last stream</button>
          )}
        </div>
        {contrast < 4.5 && (
          <div className="vmax-warning-box vmax-row-tight" role="status">
            <span>This accent is hard to read on {base.name}.</span>
            <button type="button" className="vmax-secondary" onClick={() => set({ accent: readableAccent(appearance.accent, base.colors.base), accentMode: "custom" })}>Fix it</button>
          </div>
        )}
      </section>
      )}

      {customize === "backdrop" && (
      <section className="vmax-glass-card" aria-label="Backdrop">
        <div className="vmax-backdrops">
          {BACKDROPS.map((backdrop) => backdropTile(backdrop.id, backdrop.name))}
          {wallpaper && backdropTile("wallpaper", "Your picture")}
          <button type="button" className="vmax-backdrop-choice" onClick={() => wallpaperRef.current?.click()}>
            <span className="vmax-backdrop-swatch vmax-backdrop-add" aria-hidden="true"><ImagePlus size={20} /></span>
            {wallpaper ? "Change picture" : "Add a picture"}
          </button>
          <input ref={wallpaperRef} type="file" accept="image/png,image/jpeg,image/webp,image/gif,image/bmp" hidden
            onChange={(event) => { void pickWallpaper(event.target.files?.[0]); event.target.value = ""; }} />
        </div>
        <label className="vmax-slider">
          <span>Strength<b>{appearance.backdropStrength}%</b></span>
          <input type="range" min={0} max={100} value={appearance.backdropStrength} onChange={(event) => set({ backdropStrength: Number(event.target.value) }, true)} />
        </label>
        {wallpaper && appearance.backdrop === "wallpaper" && (
          <div className="vmax-studio-controls">
            <div className="vmax-row-tight">
              <span><strong>Framing</strong></span>
              <div className="vmax-switch vmax-switch-small" role="group" aria-label="Picture framing">
                {([["cover", "Fill"], ["contain", "Fit"]] as const).map(([fit, label]) => (
                  <button key={fit} type="button" aria-pressed={appearance.wallpaperFit === fit} onClick={() => set({ wallpaperFit: fit }, true)}>
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <label className="vmax-slider">
              <span>Dim<b>{appearance.wallpaperDim}%</b></span>
              <input type="range" min={0} max={75} value={appearance.wallpaperDim} onChange={(event) => set({ wallpaperDim: Number(event.target.value) }, true)} />
            </label>
            <label className="vmax-slider">
              <span>Softness<b>{appearance.effects === "reduced" ? `0 of ${appearance.wallpaperBlur}` : appearance.wallpaperBlur}px</b></span>
              <input type="range" min={0} max={24} value={appearance.wallpaperBlur} onChange={(event) => set({ wallpaperBlur: Number(event.target.value) }, true)} />
            </label>
            <button type="button" className="vmax-text-button" onClick={() => {
              onWallpaper(null);
              set({ backdrop: "aurora" });
              setNote({ text: "Picture removed.", undo: () => { if (onWallpaper(wallpaper)) set({ backdrop: "wallpaper" }); } });
            }}>
              <Trash2 size={14} /> Remove picture
            </button>
          </div>
        )}
      </section>
      )}

      {customize === "glass" && (
      <section className="vmax-glass-card" aria-label="Glass">
        {([
          ["blur", "Blur", 0, 40, "px"],
          ["opacity", "Opacity", 40, 100, "%"],
          ["saturation", "Colour strength", 100, 200, "%"],
          ["radius", "Rounded corners", 4, 20, "px"],
        ] as const).map(([key, label, min, max, unit]) => (
          <label key={key} className="vmax-slider">
            <span>{label}<b>{key === "blur" && reduced ? `${effectiveBlur(appearance)} of ${appearance.blur}` : appearance[key]}{unit}</b></span>
            <input type="range" min={min} max={max} value={appearance[key]} onChange={(event) => set({ [key]: Number(event.target.value) })} />
          </label>
        ))}
        <div className="vmax-row-tight">
          <span><strong>Effects</strong><small className="vmax-status">Off is lightest on your graphics card</small></span>
          <div className="vmax-switch vmax-switch-small" role="group" aria-label="Effects">
            {(["auto", "full", "reduced"] as const).map((level) => (
              <button key={level} type="button" aria-pressed={appearance.effects === level} onClick={() => set({ effects: level }, true)}>
                {level === "auto" ? "Auto" : level === "full" ? "Full" : "Off"}
              </button>
            ))}
          </div>
        </div>
      </section>
      )}

      {customize === "layout" && (
      <section className="vmax-glass-card" aria-label="Text and size">
        <label className="vmax-slider">
          <span>Size<b>{appearance.scale}%</b></span>
          <input type="range" min={85} max={130} step={5} value={appearance.scale} onChange={(event) => set({ scale: Number(event.target.value) }, true)} />
        </label>
        <div className="vmax-row-tight">
          <span><strong>Font</strong></span>
          <div className="vmax-switch vmax-switch-small vmax-fonts" role="group" aria-label="Font">
            {FONTS.map((font) => (
              <button key={font.id} type="button" style={{ fontFamily: font.stack || undefined }} aria-pressed={appearance.font === font.id} onClick={() => set({ font: font.id }, true)}>{font.name}</button>
            ))}
          </div>
        </div>
        <label className="vmax-row-tight">
          <span><strong>Compact spacing</strong></span>
          <input type="checkbox" role="switch" checked={appearance.compact} onChange={(event) => set({ compact: event.target.checked }, true)} />
        </label>
        <label className="vmax-row-tight">
          <span><strong>Stronger contrast</strong></span>
          <input type="checkbox" role="switch" checked={appearance.contrast} onChange={(event) => set({ contrast: event.target.checked }, true)} />
        </label>
        <div className="vmax-row-tight">
          <span><strong>Buttons</strong></span>
          <div className="vmax-switch vmax-switch-small" role="group" aria-label="Buttons">
            {([["flat", "Flat"], ["normal", "Normal"], ["deep", "Deep"]] as const).map(([keys, label]) => (
              <button key={keys} type="button" aria-pressed={appearance.keys === keys} onClick={() => set({ keys }, true)}>{label}</button>
            ))}
          </div>
        </div>
        <div className="vmax-row-tight">
          <span><strong>Stream controls</strong></span>
          <div className="vmax-switch vmax-switch-small" role="group" aria-label="Side for the stream controls">
            {([["left", "Left"], ["right", "Right"]] as const).map(([overlaySide, label]) => (
              <button key={overlaySide} type="button" aria-pressed={appearance.overlaySide === overlaySide} onClick={() => set({ overlaySide }, true)}>{label}</button>
            ))}
          </div>
        </div>
      </section>
      )}

      {customize === "css" && (
      <section className="vmax-glass-card" aria-label="Custom CSS">
        <label className="vmax-row-tight">
          <span><strong>Use custom CSS</strong><small className="vmax-status">{appearance.customCssOn ? `${declarations} rule${declarations === 1 ? "" : "s"} on` : "Off"}</small></span>
          <input type="checkbox" role="switch" checked={appearance.customCssOn} onChange={(event) => set({ customCssOn: event.target.checked }, true)} />
        </label>
        <div className="vmax-chip-row" aria-label="CSS presets">
          {CSS_PRESETS.map((preset) => (
            <button key={preset.id} type="button" className="vmax-secondary" onClick={() => replaceCss(preset.css, true)}>{preset.name}</button>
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
            if (file) void file.text().then((css) => replaceCss(css.slice(0, 20_000), true));
          }} />
          <button type="button" className="vmax-secondary" disabled={!appearance.customCss} onClick={() => {
            void copyDiagnostics(appearance.customCss).then((ok) => { if (ok) { setCopied(true); window.setTimeout(() => setCopied(false), 1500); } });
          }}><ClipboardCopy size={15} /> {copied ? "Copied" : "Copy"}</button>
          <button type="button" className="vmax-icon-button" aria-label="Clear custom CSS" title="Clear" disabled={!appearance.customCss} onClick={() => replaceCss("", false)}><Trash2 size={15} /></button>
        </div>
      </section>
      )}

      <div className="vmax-studio-note" role="status">
        {note && (
          <div data-bad={note.bad}>
            <span>{note.text}</span>
            {note.undo && <button type="button" className="vmax-secondary" onClick={() => { note.undo?.(); setNote(null); }}><Undo2 size={15} /> Undo</button>}
            <button type="button" className="vmax-icon-button" aria-label="Close message" title="Close" onClick={() => setNote(null)}><X size={15} /></button>
          </div>
        )}
      </div>
    </div>
  );
}
