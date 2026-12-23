import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { explainNat } from "../lib/connectionCheck";

/** Whether this network lets others in directly, before a friend finds out the hard way. */
export function ConnectionCheck({ disabled }: { disabled: boolean }) {
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState("");
  async function check() {
    setChecking(true);
    setResult("");
    try {
      setResult(explainNat(await invoke<string>("nat_type")));
    } catch (error) {
      setResult(String(error));
    } finally {
      setChecking(false);
    }
  }
  return (
    <div className="vmax-row">
      <span><strong>Check this network</strong><small role="status">{result || "Shows whether others can reach you directly"}</small></span>
      <button type="button" className="vmax-secondary" disabled={disabled || checking} onClick={() => void check()}>{checking ? "Checking…" : "Check"}</button>
    </div>
  );
}
