import { useState } from "react";
import type { SavedConnections, SavedConnectionUpdate } from "../types";

interface Props {
  saved: SavedConnections;
  endpoint: string;
  canConnect: boolean;
  onUpdate: (update: SavedConnectionUpdate) => Promise<void>;
  onSelect: (endpoint: string) => void;
}

const field = "min-w-0 rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-base)] px-3 py-2 text-sm text-[var(--vmax-text)]";
const action = "vmax-secondary min-h-0 px-3 py-2 text-xs";

function normalizeEndpoint(endpoint: string) {
  try {
    return new URL(endpoint).href;
  } catch {
    return endpoint;
  }
}

export function SavedConnectionsPanel({
  saved, endpoint, canConnect, onUpdate, onSelect,
}: Props) {
  const [networkName, setNetworkName] = useState("");
  const [newEndpoint, setNewEndpoint] = useState("");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const selected = normalizeEndpoint(endpoint);
  async function update(change: SavedConnectionUpdate) {
    setWorking(true);
    setError("");
    try {
      await onUpdate(change);
      if (change.kind === "save_network") {
        setNetworkName("");
        setNewEndpoint("");
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setWorking(false);
    }
  }

  return (
    <div className="flex flex-col gap-6 text-sm">
      <section className="space-y-3">
        <h3 className="font-semibold text-zinc-100">Saved networks</h3>
        <div className="grid gap-2 sm:grid-cols-[1fr_1.5fr_auto]">
          <input className={field} aria-label="Network name" placeholder="Network name" maxLength={80}
            value={networkName} onChange={(event) => setNetworkName(event.target.value)} />
          <input className={field} aria-label="Signaling endpoint to save" placeholder={endpoint}
            value={newEndpoint} onChange={(event) => setNewEndpoint(event.target.value)} />
          <button className={action} type="button" disabled={working || !networkName.trim()}
            onClick={() => void update({ kind: "save_network", name: networkName, endpoint: newEndpoint.trim() || endpoint })}>Save</button>
        </div>
        {saved.networks.map((network) => (
          <div key={network.endpoint} className="flex flex-wrap items-center gap-2 rounded-lg border border-[var(--vmax-glass-edge)] bg-[var(--vmax-surface)] p-3">
            <div className="min-w-0 flex-1">
              <div className="font-medium text-zinc-200">{network.name}</div>
              <div className="break-all text-xs text-zinc-400">{network.endpoint}</div>
            </div>
            <button className={action} type="button" disabled={!canConnect || network.endpoint === selected}
              onClick={() => onSelect(network.endpoint)}>{network.endpoint === selected ? "Selected" : "Use"}</button>
            <button className={action} type="button" disabled={working} aria-label={`Remove ${network.name}`}
              onClick={() => void update({ kind: "remove_network", endpoint: network.endpoint })}>Remove</button>
          </div>
        ))}
      </section>
      {error && <p role="alert" className="vmax-error text-xs">{error}</p>}
    </div>
  );
}
