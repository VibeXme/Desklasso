import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/** What `qos.rs` says about marking packets. */
export interface QosStatus {
  enabled: boolean;
  state: "off" | "checking" | "ready" | "active" | "unavailable" | "fallback";
  backend: string;
  dscp_class: string | null;
  reason: string | null;
  /** The connection got worse after marking began. */
  warning: boolean;
}

/** "ACTIVE · DSCP EF (qWave)", or null while QoS is off. */
export function qosLabel(status: QosStatus | null): string | null {
  switch (status?.state) {
    case "active": return `ACTIVE · DSCP ${status.dscp_class} (${status.backend})`;
    case "checking": return "CHECKING · measuring the connection first";
    case "ready": return `READY · ${status.backend}`;
    case "unavailable": return `UNAVAILABLE · ${status.reason}`;
    case "fallback": return "FALLBACK · packets not marked";
    default: return null;
  }
}

/** Applies the saved setting, also to open connections, and follows what becomes of it. */
export function useQos(enabled: boolean, autoFallback: boolean): QosStatus | null {
  const [status, setStatus] = useState<QosStatus | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let gone = false;
    const ask = (command: string, args?: Record<string, unknown>) =>
      void invoke<QosStatus>(command, args).then((next) => { if (!gone) setStatus(next); }).catch(() => undefined);
    ask("set_qos", { enabled, autoFallback });
    const timer = enabled ? window.setInterval(() => ask("qos_status"), 2_000) : undefined;
    return () => { gone = true; window.clearInterval(timer); };
  }, [enabled, autoFallback]);
  return status;
}
