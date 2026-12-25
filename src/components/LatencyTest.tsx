import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Gauge } from "lucide-react";
import { copyDiagnostics } from "../lib/diagnostics";

/** Runs capture, encoding, the encrypted link and decoding on this computer and shows how long each takes. */
export function LatencyTest() {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState("");
  const [copied, setCopied] = useState(false);
  return (
    <>
      <div className="vmax-chip-row">
        <button type="button" className="vmax-secondary" disabled={busy} onClick={() => {
          setBusy(true);
          setCopied(false);
          setResult("Testing for 12 seconds…");
          void invoke<string>("run_benchmark").catch(String).then(setResult).finally(() => setBusy(false));
        }}>
          <Gauge size={15} /> Latency self-test
        </button>
        {!busy && result && (
          <button type="button" className="vmax-secondary" onClick={() => void copyDiagnostics(result).then(setCopied)}>{copied ? "Copied" : "Copy result"}</button>
        )}
      </div>
      {result && <pre role="status" className="vmax-logs" style={{ maxHeight: "none", overflowX: "auto" }}>{result}</pre>}
    </>
  );
}
