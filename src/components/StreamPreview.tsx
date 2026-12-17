import { useEffect, useState } from "react";
import { ChevronDown, Maximize2, Monitor, Pipette, Smartphone, X } from "lucide-react";
import type { CustomizationSettings } from "../types";
import { VmaXLogo } from "./VmaXLogo";

interface StreamPreviewProps {
  customization: CustomizationSettings;
  onUpdate: (patch: Partial<CustomizationSettings>) => void;
  resolutionLabel: string;
  framerate: number;
  bitrateMbps: number;
  /** Colours from the last stream's picture, or null before any stream. */
  streamPalette: string[] | null;
  onUseAccent: (color: string) => void;
}

type Device = "pc" | "phone";
type Signal = "good" | "fair" | "poor";

const SIGNALS: { id: Signal; label: string; cause?: string }[] = [
  { id: "good", label: "Good" },
  { id: "fair", label: "Fair", cause: "Catching up" },
  { id: "poor", label: "Poor", cause: "Weak network" },
];

/** Sample numbers that move a little, like a real stream, for the chosen signal. */
function useSampleStats(framerate: number, bitrateMbps: number, signal: Signal) {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => { if (!document.hidden) setTick((value) => value + 1); }, 1000);
    return () => window.clearInterval(id);
  }, []);
  const wobble = (seed: number, span: number) => Math.round(Math.sin(tick * 1.7 + seed) * span);
  const scale = signal === "good" ? 1 : signal === "fair" ? 0.9 : 0.6;
  return {
    fps: Math.max(1, Math.round(framerate * scale) + (signal === "good" ? 0 : wobble(1, 3))),
    ping: (signal === "good" ? 8 : signal === "fair" ? 34 : 92) + Math.abs(wobble(2, signal === "good" ? 2 : 9)),
    delay: (signal === "good" ? 14 : signal === "fair" ? 41 : 118) + Math.abs(wobble(3, signal === "good" ? 3 : 12)),
    mbps: Math.max(0.5, bitrateMbps * scale + wobble(4, 1) * 0.4),
  };
}

/** The stream overlay with moving sample numbers, to tune it without connecting. */
export function StreamPreview({ customization, onUpdate, resolutionLabel, framerate, bitrateMbps, streamPalette, onUseAccent }: StreamPreviewProps) {
  const [device, setDevice] = useState<Device>(() => (/Android|iPhone|iPad/i.test(navigator.userAgent) ? "phone" : "pc"));
  const [signal, setSignal] = useState<Signal>("good");
  const [open, setOpen] = useState(false);
  const stats = useSampleStats(framerate, bitrateMbps, signal);
  const cause = SIGNALS.find((entry) => entry.id === signal)?.cause;

  return (
    <div className="vmax-preview-page">
      <header className="vmax-page-head">
        <h1>Stream preview</h1>
        <div className="vmax-seg" role="group" aria-label="Device">
          <button type="button" aria-pressed={device === "pc"} onClick={() => setDevice("pc")} title="PC"><Monitor size={16} /></button>
          <button type="button" aria-pressed={device === "phone"} onClick={() => setDevice("phone")} title="Phone"><Smartphone size={16} /></button>
        </div>
      </header>

      <section className="vmax-preview-frame" data-device={device} aria-label="Overlay preview">
        <div className="vmax-preview-scene" aria-hidden="true" />
        <div className="vmax-preview-hud">
          <button type="button" className="stream-handle" data-compact={!customization.statsOverlay} aria-expanded={open} onClick={() => setOpen((value) => !value)}>
            {customization.statsOverlay ? (
              <>
                <span className="stream-health" data-level={signal} />
                {cause && <span className="stream-cause" data-level={signal}>{cause}</span>}
                <span className="stream-stat"><b>{stats.fps}</b>FPS</span>
                <span className="stream-stat"><b>{stats.ping}</b>ms ping</span>
                <span className="stream-stat"><b>{stats.delay}</b>ms delay</span>
                {device === "pc" && <span className="stream-stat stream-stat-extra"><b>{stats.mbps.toFixed(1)}</b>Mbps</span>}
                {device === "pc" && <span className="stream-stat stream-stat-extra">{resolutionLabel} · Direct</span>}
              </>
            ) : <VmaXLogo size={22} className="stream-logo" />}
            <ChevronDown size={20} style={{ transform: open ? "rotate(180deg)" : undefined }} />
          </button>
          {device === "pc" && <span className="vmax-preview-window" aria-hidden="true"><Maximize2 size={15} /><X size={15} /></span>}
        </div>
        {open && (
          <div className="vmax-preview-menu" aria-hidden="true">
            <span>Quality</span><span>Screens</span><span>Keyboard</span><span>Disconnect</span>
          </div>
        )}
        {device === "phone" && (
          <div className="vmax-preview-pad" aria-hidden="true"
            style={{ opacity: customization.controllerOpacity / 100, transform: `scale(${customization.controllerSize / 100})` }}>
            <span className="vmax-preview-stick" /><span className="vmax-preview-buttons"><i /><i /><i /><i /></span>
          </div>
        )}
        <span className="vmax-preview-tag">Sample</span>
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
        <label className="vmax-row-tight">
          <span><strong>Stats</strong></span>
          <input type="checkbox" role="switch" checked={customization.statsOverlay} onChange={(event) => onUpdate({ statsOverlay: event.target.checked })} />
        </label>
        <label className="vmax-row-tight">
          <span><strong>Vibration</strong></span>
          <input type="checkbox" role="switch" checked={customization.hapticsEnabled} onChange={(event) => onUpdate({ hapticsEnabled: event.target.checked })} />
        </label>
        {device === "phone" && (
          <>
            <label className="vmax-slider">
              <span>Touch opacity<b>{customization.controllerOpacity}%</b></span>
              <input type="range" min={35} max={100} value={customization.controllerOpacity} onChange={(event) => onUpdate({ controllerOpacity: Number(event.target.value) })} />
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
