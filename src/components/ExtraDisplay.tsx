import { invoke } from "@tauri-apps/api/core";
import { ChevronDown } from "lucide-react";

/** What `virtual_display` answers: no driver, only for administrators, or ready. */
export type DisplayDriver = "missing" | "locked" | "on" | "off";

const DRIVER_PAGE = "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/latest";

/** A guest's device as another screen of this PC, over a cable or Wi-Fi. */
export function ExtraDisplay({ driver, on, onChange, disabled, openUrl, onError }: {
  driver: DisplayDriver;
  on: boolean;
  onChange: (on: boolean) => void;
  disabled: boolean;
  openUrl: (url: string) => Promise<void>;
  onError: (error: string) => void;
}) {
  async function restartAsAdministrator() {
    await invoke("set_run_as_admin", { enabled: true });
    await invoke("restart_as_administrator");
  }
  return (
    <>
      {driver === "on" || driver === "off" ? (
        <label className="vmax-row">
          <span><strong>Extra display</strong><small>The viewer’s device becomes another screen of this PC while they watch</small></span>
          <input type="checkbox" checked={on} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
        </label>
      ) : (
        <div className="vmax-row">
          <span><strong>Extra display</strong><small>{driver === "locked"
            ? "Windows lets only administrators add a screen."
            : "Use a phone, tablet or laptop as another screen. Needs the free Virtual Display Driver. Refresh monitors after installing."}</small></span>
          {driver === "locked"
            ? <button type="button" className="vmax-secondary" disabled={disabled} onClick={() => void restartAsAdministrator().catch((error) => onError(String(error)))}>Restart as administrator</button>
            : <button type="button" className="vmax-secondary" onClick={() => void openUrl(DRIVER_PAGE).catch((error) => onError(String(error)))}>Get driver</button>}
        </div>
      )}
      <details className="vmax-disclosure vmax-row-details">
        <summary>Connect it with a cable<ChevronDown size={15} aria-hidden="true" /></summary>
        <ul className="list-disc space-y-1 text-xs text-[var(--vmax-muted)]">
          <li>Android phone or tablet: plug it into this PC by USB and turn on USB tethering in its hotspot settings. This PC may then use its mobile data.</li>
          <li>Another computer: join both with a LAN cable, or USB4 or Thunderbolt. An ordinary USB cable can’t join two computers.</li>
          <li>Start hosting, then join from that device as usual. The cable is used by itself, and Wi-Fi works too.</li>
          <li>Drag the new screen to its place in Windows Settings, System, Display.</li>
        </ul>
      </details>
    </>
  );
}
