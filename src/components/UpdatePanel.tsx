import { openUrl } from "@tauri-apps/plugin-opener";

export const RELEASES_URL = "https://github.com/VibeXme/VmaX/releases/latest";

/** A newer release. `ready`: already in place (Windows), it starts after a restart. */
export interface AppUpdate { version: string; ready: boolean }

export interface UpdateState {
  update: AppUpdate | null;
  checking: boolean;
  checkedAt: Date | null;
  error: string | null;
  automatic: boolean;
  sessionActive: boolean;
  onCheck: () => void;
  onAutomatic: (on: boolean) => void;
  onRestart: () => void;
}

/** Settings → General: the installed version, the latest one, and how updates arrive. */
export function UpdatePanel({ version, state }: { version: string | null; state: UpdateState }) {
  const { update, checking, checkedAt, error, automatic, sessionActive } = state;
  const windows = /Windows/i.test(navigator.userAgent);
  const status = checking ? (windows ? "Checking, and downloading if there is a new version…" : "Checking for a new version…")
    : error ? `Couldn’t check for updates: ${error}`
      : update?.ready ? `Version ${update.version} is ready. It starts the next time you open VmaX.`
        : update ? `Version ${update.version} is available.`
          : checkedAt ? `You have the latest version. Checked at ${checkedAt.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}.`
            : "Not checked yet since VmaX started.";
  return (
    <section className="vmax-list" aria-label="Updates">
      <div className="vmax-row">
        <span><strong>VmaX {version ?? ""}</strong><small role="status">{status}</small></span>
        <div className="vmax-chip-row">
          {update?.ready ? <button type="button" className="vmax-primary" disabled={sessionActive} onClick={state.onRestart}>Restart now</button>
            : update ? <button type="button" className="vmax-primary" onClick={() => void openUrl(RELEASES_URL).catch(() => {})}>Download</button>
              : <button type="button" className="vmax-secondary" disabled={checking || sessionActive} onClick={state.onCheck}>{checking ? "Checking…" : "Check for updates"}</button>}
          <button type="button" className="vmax-secondary" onClick={() => void openUrl(RELEASES_URL).catch(() => {})}>What’s new</button>
        </div>
      </div>
      <label className="vmax-row">
        <span><strong>{windows ? "Update automatically" : "Check automatically"}</strong>
          <small>{windows ? "Checks at start and every 6 hours, never during a session" : "Tells you about new versions. You download and install them."}</small></span>
        <input type="checkbox" checked={automatic} onChange={(event) => state.onAutomatic(event.target.checked)} />
      </label>
    </section>
  );
}
