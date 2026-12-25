import { useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronDown, Command, Crosshair, Gamepad2, Keyboard, LogOut, Monitor, MousePointer2, Pipette, Settings, Smartphone } from "lucide-react";
import type { CustomizationSettings } from "../types";
import { loadControllerLayout, saveControllerLayout } from "../config/touchController";
import type { OverlaySide } from "../lib/appearance";
import { diagnose, type StreamHealth } from "../lib/streamHealth";
import { PANEL_TABS, StatsStrip, type PanelTab, type StreamStats } from "./StatsStrip";
import { TouchGamepad } from "./TouchGamepad";
import { VmaXLogo } from "./VmaXLogo";

interface StreamPreviewProps {
  customization: CustomizationSettings;
  onUpdate: (patch: Partial<CustomizationSettings>) => void;
  framerate: number;
  bitrateMbps: number;
  /** Colours from the last stream's picture, or null before any stream. */
  streamPalette: string[] | null;
  onUseAccent: (color: string) => void;
  overlaySide: OverlaySide;
  onOverlaySide: (side: OverlaySide) => void;
}

type Device = "pc" | "phone";
type Signal = "good" | "fair" | "poor";

const SIGNALS: { id: Signal; label: string }[] = [
  { id: "good", label: "Good" },
  { id: "fair", label: "Fair" },
  { id: "poor", label: "Poor" },
];

/** Sample numbers that move a little, like a real stream, for the chosen signal. */
function useSampleStats(framerate: number, bitrateMbps: number, signal: Signal): { stats: StreamStats; health: StreamHealth } {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => { if (!document.hidden) setTick((value) => value + 1); }, 1000);
    return () => window.clearInterval(id);
  }, []);
  const wobble = (seed: number, span: number) => Math.round(Math.sin(tick * 1.7 + seed) * span);
  const scale = signal === "good" ? 1 : signal === "fair" ? 0.9 : 0.6;
  const fps = Math.max(1, Math.round(framerate * scale) + (signal === "good" ? 0 : wobble(1, 3)));
  const lossPct = signal === "good" ? 0 : signal === "fair" ? 2.4 : 5.1;
  const stats = {
    fps,
    rttMs: (signal === "good" ? 8 : signal === "fair" ? 34 : 92) + Math.abs(wobble(2, signal === "good" ? 2 : 9)),
    codec: "H.265",
    path: "DIRECT P2P",
    encodeMs: 4.2 + wobble(3, 2) * 0.3,
    decodeMs: 1.8 + wobble(5, 2) * 0.2,
    lossPct,
    mbps: Math.max(0.5, bitrateMbps * scale + wobble(4, 1) * 0.4),
  };
  // The same words a real stream would show for these numbers.
  const health = diagnose({
    captureFps: framerate, usualFps: framerate, receivedFps: fps, drawnFps: fps, lostFrames: signal === "poor" ? 2 : 0,
    lossPct, pingMs: stats.rttMs, jitterMs: 0, encodeMs: stats.encodeMs, relayed: false,
  });
  return { stats, health };
}

const row = (label: string, value: string) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>;
const tiles = (items: [string, ReactNode][]) => (
  <div className="stream-tile-grid">
    {items.map(([label, icon]) => <span key={label} className="vmax-secondary stream-tile">{icon}<span>{label}</span></span>)}
  </div>
);

/** The stream menu as it opens in a stream. Its tabs work; the rest is a picture. */
function SampleMenu({ phone, stats, health }: { phone: boolean; stats: StreamStats; health: StreamHealth }) {
  const [tab, setTab] = useState<PanelTab>(phone ? "controls" : "performance");
  return (
    <div className="stream-panel">
      <div className="stream-panel-tabs">
        <div className="vmax-switch" role="group" aria-label="Panel">
          {(phone ? [...PANEL_TABS].reverse() : PANEL_TABS).map((entry) => (
            <button key={entry.id} type="button" aria-pressed={tab === entry.id} onClick={() => setTab(entry.id)}>{entry.label}</button>
          ))}
        </div>
      </div>
      <div className="stream-panel-body" aria-hidden="true">
        <section className="stream-panel-section">
          {tab === "performance" && <>
            <div className="flex items-start gap-2.5">
              <span className="stream-health mt-1.5" data-level={health.level} />
              <div className="min-w-0 flex-1">
                <p className="text-sm text-zinc-100">{health.text}</p>
                {health.fix && <p className="mt-1 text-xs text-zinc-400">{health.fix}</p>}
              </div>
            </div>
            <dl className="stream-details">
              {row("Picture", stats.codec)}
              {row("Connection", stats.path)}
              {row("Bitrate", `${stats.mbps.toFixed(1)} Mbps`)}
            </dl>
          </>}
          {tab === "stream" && <>
            <div className="stream-setting"><span>Host screen</span></div>
            <div className="stream-chips stream-screen-chips">
              <button type="button" tabIndex={-1} aria-pressed="true">Automatic</button>
              <button type="button" tabIndex={-1} aria-pressed="false">All screens in one picture</button>
            </div>
          </>}
          {tab === "controls" && (phone ? tiles([
            ["Keyboard", <Keyboard size={20} />], ["Shortcut keys", <Command size={19} />], ["Direct touch", <MousePointer2 size={20} />],
            ["Game mouse", <Crosshair size={20} />], ["Controller", <Gamepad2 size={21} />],
          ]) : tiles([["Game mouse", <Crosshair size={20} />]]))}
        </section>
      </div>
      <div className="stream-panel-foot" aria-hidden="true">
        <span className="vmax-icon-button"><Settings size={16} /></span>
        <span className="vmax-secondary vmax-danger-button"><LogOut size={15} /> Disconnect</span>
      </div>
    </div>
  );
}

/** The stream overlay with moving sample numbers, to tune it without connecting. */
export function StreamPreview({ customization, onUpdate, framerate, bitrateMbps, streamPalette, onUseAccent, overlaySide, onOverlaySide }: StreamPreviewProps) {
  const [device, setDevice] = useState<Device>(() => (/Android|iPhone|iPad/i.test(navigator.userAgent) ? "phone" : "pc"));
  const [signal, setSignal] = useState<Signal>("good");
  const [open, setOpen] = useState(false);
  const [layout, setLayout] = useState(loadControllerLayout);
  const { stats, health } = useSampleStats(framerate, bitrateMbps, signal);
  const phone = device === "phone";
  // The preview is laid out at the size of a real screen and shrunk to its frame, so everything keeps its proportions.
  const frame = useRef<HTMLElement>(null);
  const [[width, height], setSize] = useState([760, 428]);
  useEffect(() => {
    if (!frame.current) return;
    const observer = new ResizeObserver(([entry]) => setSize([entry.contentRect.width, entry.contentRect.height]));
    observer.observe(frame.current);
    return () => observer.disconnect();
  }, []);
  const shrink = Math.max(0.1, width / (phone ? 844 : Math.max(760, width)));
  // A layout saved in the controller editor has its own opacity, which wins in a stream.
  const opacity = layout.opacity ?? customization.controllerOpacity;
  function changeOpacity(value: number) {
    onUpdate({ controllerOpacity: value });
    if (layout.opacity === undefined) return;
    const next = { ...layout, opacity: value };
    setLayout(next);
    saveControllerLayout(next);
  }

  return (
    <div className="vmax-preview-page">
      <header className="vmax-page-head">
        <h1>Stream preview</h1>
        <div className="vmax-seg" role="group" aria-label="Device">
          <button type="button" aria-pressed={device === "pc"} onClick={() => setDevice("pc")} title="PC"><Monitor size={16} /></button>
          <button type="button" aria-pressed={device === "phone"} onClick={() => setDevice("phone")} title="Phone"><Smartphone size={16} /></button>
        </div>
      </header>

      <section ref={frame} className="vmax-preview-frame" data-device={device} aria-label="Overlay preview">
        <div className="vmax-preview-screen" style={{ width: width / shrink, height: height / shrink, transform: `scale(${shrink})` }}>
        <div className="vmax-preview-scene" aria-hidden="true" />
        {phone && <div inert><TouchGamepad layout={layout} opacity={opacity} size={customization.controllerSize} still /></div>}
        <div className="vmax-preview-hud">
          <button type="button" className="stream-handle" data-compact={!customization.statsOverlay} aria-expanded={open} onClick={() => setOpen((value) => !value)}>
            {!customization.statsOverlay && <VmaXLogo size={22} className="stream-logo" />}
            {(customization.statsOverlay || health.level !== "good") && (
              <span className="stream-health" data-level={health.level} role="img" aria-label={`Stream: ${health.label}`} />
            )}
            {customization.statsOverlay && <>
              {health.level !== "good" && <span className="stream-cause" data-level={health.level}>{health.label}</span>}
              <StatsStrip stats={stats} />
            </>}
            <ChevronDown size={20} style={{ transform: open ? "rotate(180deg)" : undefined }} />
          </button>
          {open && <SampleMenu key={device} phone={phone} stats={stats} health={health} />}
        </div>
        <span className="vmax-preview-tag">Sample</span>
        </div>
      </section>

      <section className="vmax-glass-card vmax-form" aria-label="Overlay settings">
        <div className="vmax-row-tight">
          <span><strong>Signal</strong></span>
          <div className="vmax-seg" role="group" aria-label="Sample signal">
            {SIGNALS.map((entry) => (
              <button key={entry.id} type="button" aria-pressed={signal === entry.id} onClick={() => setSignal(entry.id)}>{entry.label}</button>
            ))}
          </div>
        </div>
        <div className="vmax-row-tight">
          <span><strong>Stream controls</strong></span>
          <div className="vmax-seg" role="group" aria-label="Side for the stream controls">
            {([["left", "Left"], ["right", "Right"]] as const).map(([side, label]) => (
              <button key={side} type="button" aria-pressed={overlaySide === side} onClick={() => onOverlaySide(side)}>{label}</button>
            ))}
          </div>
        </div>
        <label className="vmax-row-tight">
          <span><strong>Stats</strong></span>
          <input type="checkbox" role="switch" checked={customization.statsOverlay} onChange={(event) => onUpdate({ statsOverlay: event.target.checked })} />
        </label>
        <label className="vmax-row-tight">
          <span><strong>Vibration</strong></span>
          <input type="checkbox" role="switch" checked={customization.hapticsEnabled} onChange={(event) => onUpdate({ hapticsEnabled: event.target.checked })} />
        </label>
        {phone && (
          <>
            <label className="vmax-slider">
              <span>Touch opacity<b>{opacity}%</b></span>
              <input type="range" min={35} max={100} value={opacity} onChange={(event) => changeOpacity(Number(event.target.value))} />
            </label>
            <label className="vmax-slider">
              <span>Touch size<b>{customization.controllerSize}%</b></span>
              <input type="range" min={75} max={115} value={customization.controllerSize} onChange={(event) => onUpdate({ controllerSize: Number(event.target.value) })} />
            </label>
          </>
        )}
        {streamPalette?.length ? (
          <div className="vmax-row-tight">
            <span><strong><Pipette size={14} aria-hidden="true" /> Accent</strong></span>
            <div className="vmax-chip-row">
              {streamPalette.map((color) => (
                <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color} as the accent`} title="From your last stream" onClick={() => onUseAccent(color)} />
              ))}
            </div>
          </div>
        ) : null}
      </section>
    </div>
  );
}
