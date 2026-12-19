import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ClipboardCopy, Download } from "lucide-react";
import { copyDiagnostics } from "../lib/diagnostics";

/** Copies a plain-text report about this session, or saves it in Downloads. */
export function DiagnosticsButtons({ build }: { build: () => Promise<string> }) {
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);

  async function run(use: (report: string) => Promise<string>) {
    setBusy(true);
    setNote("Checking the network…");
    try {
      setNote(await use(await build()));
    } catch (error) {
      setNote(String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="vmax-chip-row">
        <button type="button" className="vmax-secondary" disabled={busy}
          onClick={() => void run(async (report) => await copyDiagnostics(report) ? "Copied." : "Couldn’t copy. Save it instead.")}>
          <ClipboardCopy size={15} /> Copy diagnostics
        </button>
        <button type="button" className="vmax-secondary" disabled={busy}
          onClick={() => void run(async (report) => `Saved as ${await invoke<string>("save_diagnostics", { report })}`)}>
          <Download size={15} /> Save as file
        </button>
      </div>
      {note && <p role="status" className="vmax-status break-words">{note}</p>}
    </>
  );
}
