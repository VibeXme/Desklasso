import { openUrl } from "@tauri-apps/plugin-opener";

export const RELEASES_URL = "https://github.com/VibeXme/Desklasso/releases/latest";

/**
 * A newer release. `ready`: already in place, it starts after a restart.
 * `installable`: Desklasso can install it, but the system asks first (Android, .deb, .rpm),
 * or a Windows setup does (a copy still in the old VmaX folder).
 */
export interface AppUpdate { version: string; ready: boolean; installable: boolean }

export interface UpdateState {
  update: AppUpdate | null;
  checking: boolean;
  installing: boolean;
  checkedAt: Date | null;
  error: string | null;
  automatic: boolean;
  sessionActive: boolean;
  onCheck: () => void;
  onAutomatic: (on: boolean) => void;
  onInstall: () => void;
  onRestart: () => void;
}

const isAndroid = /Android/i.test(navigator.userAgent);
const isWindows = /Windows/i.test(navigator.userAgent);

/** What happens after "Update now", for copies that need the system's approval. */
export const INSTALL_NOTE = isAndroid
  ? "Android may ask you to allow it. Desklasso closes when the update is installed, then open it again."
  // Only a copy installed in the old VmaX folder gets here: the setup moves it and opens it again.
  : isWindows ? "Desklasso closes for a moment, moves to its new folder and opens again."
    : "Your system asks for your password to install it.";

/** The one button that gets this update running. */
export function UpdateButton({ update, installing, sessionActive, onInstall, onRestart }:
  Pick<UpdateState, "installing" | "sessionActive" | "onInstall" | "onRestart"> & { update: AppUpdate }) {
  if (update.ready) return <button type="button" className="vmax-primary" disabled={sessionActive} onClick={onRestart}>Restart now</button>;
  if (update.installable) {
    return <button type="button" className="vmax-primary" disabled={installing || sessionActive} onClick={onInstall}>{installing ? "Updating…" : "Update now"}</button>;
  }
  return <button type="button" className="vmax-primary" onClick={() => void openUrl(RELEASES_URL).catch(() => {})}>Download</button>;
}

/** Settings → General: the installed version, the latest one, and how updates arrive. */
export function UpdatePanel({ version, state }: { version: string | null; state: UpdateState }) {
  const { update, checking, installing, checkedAt, error, automatic, sessionActive } = state;
  const status = checking ? (isAndroid ? "Checking for a new version…" : "Checking, and downloading if there is a new version…")
    : installing ? `Downloading and installing ${update?.version}. ${INSTALL_NOTE}`
    : error ? (update ? error : `Couldn’t check for updates: ${error}`)
      : update?.ready ? `Version ${update.version} is ready. It starts the next time you open Desklasso.`
        : update ? `Version ${update.version} is available.${update.installable ? ` ${INSTALL_NOTE}` : ""}`
          : checkedAt ? `You have the latest version. Checked at ${checkedAt.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}.`
            : "Not checked yet since Desklasso started.";
  return (
    <section className="vmax-list" aria-label="Updates">
      <div className="vmax-row">
        <span><strong>Desklasso {version ?? ""}</strong><small role="status">{status}</small></span>
        <div className="vmax-chip-row">
          {update ? <UpdateButton {...state} update={update} />
            : <button type="button" className="vmax-secondary" disabled={checking || sessionActive} onClick={state.onCheck}>{checking ? "Checking…" : "Check for updates"}</button>}
          <button type="button" className="vmax-secondary" onClick={() => void openUrl(RELEASES_URL).catch(() => {})}>{error && update ? "Open download page" : "What’s new"}</button>
        </div>
      </div>
      <label className="vmax-row">
        <span><strong>Update automatically</strong>
          <small>Never during a session.{isWindows ? "" : isAndroid ? " You confirm each update." : " The .deb and .rpm versions ask before they install."}</small></span>
        <input type="checkbox" checked={automatic} onChange={(event) => state.onAutomatic(event.target.checked)} />
      </label>
    </section>
  );
}
