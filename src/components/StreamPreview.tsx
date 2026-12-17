import { ChevronDown, Gamepad2, Maximize2, Pipette, X } from "lucide-react";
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

/** The stream overlay with sample numbers, to tune it without connecting. */
export function StreamPreview({ customization, onUpdate, resolutionLabel, framerate, bitrateMbps, streamPalette, onUseAccent }: StreamPreviewProps) {
  return (
    <div className="vmax-preview-page">
      <header className="vmax-page-head">
        <div>
          <h1>Stream preview</h1>
          <p>How the overlay looks on a stream. The numbers are samples; nothing is streaming.</p>
        </div>
      </header>

      <section className="vmax-preview-frame" aria-label="Overlay preview">
        <div className="vmax-preview-scene" aria-hidden="true" />
        <div className="vmax-preview-hud">
          <span className="stream-handle" data-compact={!customization.statsOverlay}>
            {customization.statsOverlay ? (
              <>
                <span className="stream-health" data-level="good" />
                <span className="stream-stat"><b>{framerate}</b>FPS</span>
                <span className="stream-stat"><b>8</b>ms ping</span>
                <span className="stream-stat"><b>14</b>ms delay</span>
                <span className="stream-stat stream-stat-extra"><b>{bitrateMbps.toFixed(1)}</b>Mbps</span>
                <span className="stream-stat stream-stat-extra">{resolutionLabel} · Direct IPv6</span>
              </>
            ) : <VmaXLogo size={22} className="stream-logo" />}
            <ChevronDown size={20} />
          </span>
          <span className="vmax-preview-window" aria-hidden="true"><Maximize2 size={15} /><X size={15} /></span>
        </div>
        {(
          <div className="vmax-preview-pad" aria-hidden="true"
            style={{ opacity: customization.controllerOpacity / 100, transform: `scale(${customization.controllerSize / 100})` }}>
            <span className="vmax-preview-stick" /><span className="vmax-preview-buttons"><i /><i /><i /><i /></span>
          </div>
        )}
        <span className="vmax-preview-tag">Sample</span>
      </section>

      <section className="vmax-glass-card vmax-form" aria-label="Overlay settings">
        <h2 className="vmax-section-label">Tune HUD</h2>
        <label className="vmax-row-tight">
          <span><strong>Stream stats</strong><small className="vmax-status"> FPS, ping, delay, bitrate and path at the top</small></span>
          <input type="checkbox" role="switch" checked={customization.statsOverlay} onChange={(event) => onUpdate({ statsOverlay: event.target.checked })} />
        </label>
        <p className="vmax-field-label"><Gamepad2 size={15} aria-hidden="true" /> Touch controls on phones and tablets</p>
        <label className="vmax-slider">
          <span>Opacity<b>{customization.controllerOpacity}%</b></span>
          <input type="range" min={35} max={100} value={customization.controllerOpacity} onChange={(event) => onUpdate({ controllerOpacity: Number(event.target.value) })} />
        </label>
        <label className="vmax-slider">
          <span>Size<b>{customization.controllerSize}%</b></span>
          <input type="range" min={75} max={115} value={customization.controllerSize} onChange={(event) => onUpdate({ controllerSize: Number(event.target.value) })} />
        </label>
        <label className="vmax-row-tight">
          <span><strong>Controller vibration</strong></span>
          <input type="checkbox" role="switch" checked={customization.hapticsEnabled} onChange={(event) => onUpdate({ hapticsEnabled: event.target.checked })} />
        </label>
      </section>

      <section className="vmax-glass-card vmax-form" aria-label="Accent from stream">
        <h2 className="vmax-section-label">Grab accent from stream</h2>
        {streamPalette?.length ? (
          <div className="vmax-chip-row">
            {streamPalette.map((color) => (
              <button key={color} type="button" className="vmax-swatch" style={{ background: color }} aria-label={`Use ${color} as the accent`} onClick={() => onUseAccent(color)} />
            ))}
            <span className="vmax-status"><Pipette size={14} aria-hidden="true" /> From your last stream</span>
          </div>
        ) : (
          <p className="vmax-status">VmaX takes a few colours from the picture when a stream ends, without touching the stream itself. Stream once to pick from them here.</p>
        )}
      </section>
    </div>
  );
}
