import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronDown, Copy, Link2 } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { webInvite } from "../lib/inviteLink";
import type { GuestPermissions } from "./HostingDashboard";

const DEVICES = [["controller", "Controller"], ["keyboard", "Keyboard"], ["mouse", "Mouse"]] as const;
const DURATIONS = [[15, "15 minutes"], [60, "1 hour"], [24 * 60, "1 day"]] as const;

/** Makes a link for one person that expires and carries its own permissions. */
export function OneTimeInvite({ start }: { start: GuestPermissions }) {
  const [limits, setLimits] = useState(start);
  const [minutes, setMinutes] = useState(60);
  const [link, setLink] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [browser, setBrowser] = useState(false);
  const [busy, setBusy] = useState(false);
  const shown = link && !browser ? webInvite(link) : link ?? "";

  async function copy(value: string) {
    try {
      await navigator.clipboard.writeText(browser ? value : webInvite(value));
      setNote("Copied. It works for one person.");
    } catch {
      setNote("Select the link and copy it manually.");
    }
  }

  async function create() {
    setBusy(true);
    setNote(browser ? "Opening a public address. The first one takes up to a minute." : "");
    try {
      const made = await invoke<string>(browser ? "browser_invite" : "one_time_invite", { minutes, limits });
      setLink(made);
      await copy(made);
    } catch (error) {
      setNote(String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="vmax-disclosure vmax-one-time">
      <summary>One-time link, or join in a browser<ChevronDown size={15} /></summary>
      <div className="vmax-form">
        <div className="vmax-chip-row" role="group" aria-label="Where the link opens">
          {([[false, "Desklasso app"], [true, "Browser (no install)"]] as const).map(([value, label]) => (
            <button key={label} type="button" className="vmax-secondary" aria-pressed={browser === value} disabled={busy}
              onClick={() => { setLink(null); setNote(""); setBrowser(value); }}>{label}</button>
          ))}
        </div>
        {browser && <p className="vmax-status">Works on iPhone, iPad and Mac too. They can chat and ask you for control. While they watch, everyone gets H.264. Picture and input go directly to them; only the page itself comes through Cloudflare.</p>}
        <div className="vmax-chip-row" role="group" aria-label="What this guest can use">
          {DEVICES.map(([device, label]) => (
            <button key={device} type="button" className="vmax-secondary" aria-pressed={limits[device]}
              onClick={() => { setLink(null); setNote(""); setLimits({ ...limits, [device]: !limits[device] }); }}>{label}</button>
          ))}
        </div>
        {!DEVICES.some(([device]) => limits[device]) && <p className="vmax-status">They can only watch.</p>}
        <label className="vmax-row-tight">
          <span>Expires after</span>
          <select value={minutes} onChange={(event) => { setLink(null); setNote(""); setMinutes(Number(event.target.value)); }}>
            {DURATIONS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        {link ? <>
          <div className="vmax-qr"><QRCodeSVG value={link} size={124} level="M" /></div>
          <input aria-label="One-time link" readOnly value={shown} onFocus={(event) => event.currentTarget.select()} />
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => void copy(link)}><Copy size={16} /> Copy</button>
            <button type="button" className="vmax-secondary" disabled={busy} onClick={() => void create()}><Link2 size={16} /> New link</button>
          </div>
        </> : <button type="button" className="vmax-primary" disabled={busy} onClick={() => void create()}><Link2 size={16} /> {busy ? "Opening…" : "Create link"}</button>}
        {note && <p role="status" className="vmax-status">{note}</p>}
      </div>
    </details>
  );
}
