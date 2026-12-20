import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface UacServiceStatus {
  supported: boolean;
  installed: boolean;
  running: boolean;
  helperPresent: boolean;
  processElevated: boolean;
}

/**
 * Yes/No admin prompts and the lock screen, which Windows only opens to the Desklasso service.
 * `compact` (the Host page) shows nothing once it works.
 */
export function AdminPrompts({ compact, disabled, className = "vmax-glass-card" }: { compact?: boolean; disabled?: boolean; className?: string }) {
  const [status, setStatus] = useState<UacServiceStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    void invoke<UacServiceStatus>("uac_service_status").then(setStatus).catch(() => setStatus(null));
  }, []);

  if (!status?.supported) return null;
  const ready = status.running && status.processElevated;
  if (compact && ready) return null;

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }
  const service = async (action: "install" | "uninstall") => setStatus(await invoke<UacServiceStatus>("control_uac_service", { action }));
  // The service only answers a Desklasso that runs as administrator, so both go on together.
  const turnOn = () => run(async () => {
    if (!status.running) await service("install");
    if (status.processElevated) return;
    await invoke("set_run_as_admin", { enabled: true });
    await invoke("restart_as_administrator");
  });

  return (
    <section className={`${className} vmax-form`} aria-label="Admin prompts">
      <div className="vmax-row-tight">
        <span><strong>Click Yes/No prompts remotely</strong><small className="vmax-status">Also shows the lock screen</small></span>
        {ready ? <span className="vmax-chip vmax-chip-accent">On</span> : (
          <button type="button" className="vmax-secondary" disabled={busy || disabled || (!status.running && !status.helperPresent)} onClick={() => void turnOn()}>
            {busy ? "Working…" : "Turn on"}
          </button>
        )}
      </div>
      {!ready && <p className="vmax-warning-box">Anyone who controls this PC could then approve admin prompts. Desklasso restarts as administrator.</p>}
      {!status.installed && !status.helperPresent && <p className="vmax-status">Install Desklasso with Desklasso-Setup.exe to use this.</p>}
      {error && <p className="vmax-error" role="alert">{error}</p>}
      {!compact && status.installed && (
        <div className="vmax-chip-row">
          <button type="button" className="vmax-secondary" disabled={busy || !status.helperPresent} title="Use the service that came with this version" onClick={() => void run(() => service("install"))}>Update service</button>
          <button type="button" className="vmax-secondary vmax-danger-button" disabled={busy} onClick={() => void run(() => service("uninstall"))}>Remove service</button>
        </div>
      )}
    </section>
  );
}
