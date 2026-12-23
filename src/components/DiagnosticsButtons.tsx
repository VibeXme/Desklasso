import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ClipboardCopy, Download } from "lucide-react";
import { buildAppReport, copyDiagnostics } from "../lib/diagnostics";

/** The report about the app itself, ready to paste into a GitHub issue. */
export async function appReport(problem?: string): Promise<string> {
  return buildAppReport(await invoke<string>("nat_type").catch(() => null), problem);
}

/** One button for an error message. */
export function CopyReportButton({ problem }: { problem: string }) {
  const [label, setLabel] = useState("Copy diagnostics");
  return (
    <button type="button" className="vmax-secondary" disabled={label === "Copying…"} onClick={() => {
      setLabel("Copying…");
      void appReport(problem)
        .then((report) => invoke<string>("finish_report", { report }))
        .then(copyDiagnostics)
        .catch(() => false)
        .then((copied) => setLabel(copied ? "Copied" : "Couldn’t copy"));
    }}>
      <ClipboardCopy size={15} /> {label}
    </button>
  );
}

/** Copies a report about this session, or saves it in Downloads. Both leave out addresses, invites and names. */
export function DiagnosticsButtons({ build }: { build: () => Promise<string> | string }) {
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);

  async function run(use: (report: string) => Promise<string>) {
    setBusy(true);
    setNote("Checking the network…");
    try {
      setNote(await use(await invoke<string>("finish_report", { report: await build() })));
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
