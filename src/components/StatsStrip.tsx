export type PanelTab = "performance" | "stream" | "controls";
/** The stream menu's tabs, shared by the stream and its preview. */
export const PANEL_TABS: { id: PanelTab; label: string }[] = [
  { id: "performance", label: "Performance" },
  { id: "stream", label: "Stream" },
  { id: "controls", label: "Controls" },
];

/** One line of live numbers. `null` means not measured yet. */
export interface StreamStats {
  codec: string;
  path: string;
  pathWhy?: string;
  fps: number | null;
  encodeMs: number | null;
  rttMs: number | null;
  decodeMs: number | null;
  lossPct: number | null;
  mbps: number;
}

const digits = (value: number | null, places: number) => (value === null ? "–" : value.toFixed(places));

/** Codec | Path | FPS | Encode | RTT | Decode | Loss | Bitrate. A narrow screen keeps FPS, RTT and loss. */
export function StatsStrip({ stats }: { stats: StreamStats }) {
  return (
    <span className="stream-stats">
      <span className="stream-stat stream-stat-extra">{stats.codec}</span>
      <span className="stream-stat stream-stat-extra" title={stats.pathWhy}>{stats.path}</span>
      <span className="stream-stat"><b>{digits(stats.fps, 0)}</b>FPS</span>
      <span className="stream-stat stream-stat-extra" title="Time the host takes to encode a frame"><b>{digits(stats.encodeMs, 1)}</b>ms enc</span>
      <span className="stream-stat" title="Time to the host and back"><b>{digits(stats.rttMs, 0)}</b>ms RTT</span>
      <span className="stream-stat stream-stat-extra" title="Time this device takes to decode a frame"><b>{digits(stats.decodeMs, 1)}</b>ms dec</span>
      <span className="stream-stat stream-stat-loss" title="Packets lost on the way, including the ones Desklasso repaired"><b>{digits(stats.lossPct, 1)}</b>% loss</span>
      <span className="stream-stat stream-stat-extra"><b>{digits(stats.mbps, 1)}</b>Mbps</span>
    </span>
  );
}
