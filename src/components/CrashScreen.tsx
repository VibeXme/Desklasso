import { Component, type ReactNode } from "react";
import { CopyReportButton } from "./DiagnosticsButtons";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** Without this, one error while drawing a page leaves an empty window that can't even be closed. */
export class CrashScreen extends Component<{ children: ReactNode }, { error: unknown }> {
  state = { error: null as unknown };

  static getDerivedStateFromError(error: unknown) {
    return { error: error ?? "Unknown error" };
  }

  render() {
    if (this.state.error === null) return this.props.children;
    return (
      <main className="vmax-crash" role="alert" data-tauri-drag-region>
        <h1>Desklasso ran into a problem</h1>
        <p>Reload to carry on. If you are hosting, your guests stay connected.</p>
        <pre>{String(this.state.error)}</pre>
        <div className="vmax-chip-row">
          <button type="button" className="vmax-primary" onClick={() => window.location.reload()}>Reload</button>
          <CopyReportButton problem={String(this.state.error)} />
          {!/Android/i.test(navigator.userAgent) && (
            <button type="button" className="vmax-secondary" onClick={() => void getCurrentWindow().close().catch(() => {})}>Close window</button>
          )}
        </div>
      </main>
    );
  }
}
