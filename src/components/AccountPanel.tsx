import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Camera, ChevronDown, Monitor, RefreshCw, Shield, Smartphone, Trash2 } from "lucide-react";
import { resizeAvatarFile } from "../lib/avatar";
import { updateProfileAvatar, type Profile, type UserBadge } from "../lib/friends";
import type { AccountDevice, NetworkSettings, SyncStatus } from "../types";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";

interface AccountPanelProps {
  /** Null while loading, or when the app could not read the account state. */
  account: SyncStatus | null;
  /** Re-reads the account after signing in or out. */
  onAccountChange: () => Promise<unknown>;
  profile?: Profile | null;
  onProfile?: (next: Profile) => void;
  avatar?: string | null;
  onAvatar?: (next: string | null) => void;
  badge?: UserBadge | null;
  isAdmin?: boolean;
  onOpenAdmin?: () => void;
  devices: readonly AccountDevice[];
  devicesError: string | null;
  thisDeviceId: string;
  isReady: (device: AccountDevice) => boolean;
  onRefreshDevices: () => void;
  /** Only Windows can host, so only there can a PC stay available. */
  canHost: boolean;
  alwaysAvailable: boolean;
  onAlwaysAvailable: (on: boolean) => void;
  network: NetworkSettings;
  onUpdateNetwork: (patch: Partial<NetworkSettings>) => void;
}

interface RestoredKeys {
  custom_relay_url: string | null;
  turn_server: string | null;
  turn_username: string | null;
  turn_password: string | null;
}

/** Settings → Account: sign-in, this account's devices and the encrypted relay key backup. */
export function AccountPanel({
  account, onAccountChange, profile, onProfile, avatar, onAvatar, badge, isAdmin, onOpenAdmin,
  devices, devicesError, thisDeviceId, isReady, onRefreshDevices,
  canHost, alwaysAvailable, onAlwaysAvailable, network, onUpdateNetwork,
}: AccountPanelProps) {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [pin, setPin] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const avatarInputRef = useRef<HTMLInputElement>(null);
  const signedIn = !!account?.signed_in;
  const shownAvatar = profile?.avatar ?? avatar ?? null;
  const shownBadge = profile?.badge ?? badge ?? null;

  async function pickAvatar(file: File | undefined) {
    if (!file) return;
    await run(async () => {
      const next = await resizeAvatarFile(file);
      onAvatar?.(next);
      if (profile) {
        const updated = await updateProfileAvatar(profile, next);
        onProfile?.(updated);
      }
    }, "Profile picture updated.");
  }

  async function clearAvatar() {
    await run(async () => {
      onAvatar?.(null);
      if (profile) {
        const updated = await updateProfileAvatar(profile, null);
        onProfile?.(updated);
      }
    }, "Profile picture removed.");
  }

  useEffect(() => { if (signedIn) onRefreshDevices(); }, [signedIn]);

  async function run(action: () => Promise<unknown>, done: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await action();
      setNotice(done);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  const signIn = (create: boolean) => run(async () => {
    await invoke("sync_email_sign_in", { email: email.trim(), password, create });
    setPassword("");
    await onAccountChange();
  }, create ? "Account created. You are signed in." : "Signed in.");

  const restoreKeys = () => run(async () => {
    const restored = await invoke<RestoredKeys>("sync_restore", { pin });
    onUpdateNetwork({
      ...(restored.custom_relay_url ? { customRelayUrl: restored.custom_relay_url } : {}),
      ...(restored.turn_server ? { turnServer: restored.turn_server, turnUsername: restored.turn_username ?? "", turnPassword: restored.turn_password ?? "" } : {}),
    });
  }, "Relay keys restored on this device.");

  const uploadKeys = () => run(() => invoke("sync_upload", {
    pin,
    customRelayUrl: network.customRelayUrl.trim() || null,
    turnServer: network.turnServer || null,
    turnUsername: network.turnUsername || null,
    turnPassword: network.turnPassword || null,
  }), "Relay keys backed up.");

  const messages = (
    <>
      {error && <p role="alert" className="vmax-error text-xs">{error}</p>}
      {notice && <p role="status" className="text-xs text-[var(--vmax-muted)]">{notice}</p>}
    </>
  );

  if (!account) return <p className="vmax-status">Couldn’t read the account status. Close Settings and open it again.</p>;
  if (!account.configured) return <p className="vmax-status">Accounts are turned off in this build. VmaX works fully without one.</p>;

  if (!signedIn) {
    const incomplete = busy || !email.trim() || password.length < 6;
    return (
      <form className="vmax-account-panel grid max-w-md gap-3" onSubmit={(event) => { event.preventDefault(); void signIn(false); }}>
        <div>
          <h3 className="text-base font-semibold text-[var(--vmax-text)]">Sign in to VmaX</h3>
          <p className="vmax-status">Your PCs and phone find each other without a code, and your settings follow you. An account is optional.</p>
        </div>
        {account.google && (
          <>
            <button type="button" className="vmax-primary" disabled={busy}
              onClick={() => void run(async () => { await invoke("sync_google_sign_in"); await onAccountChange(); }, "Signed in with Google.")}>
              {busy ? "Working… check your browser if it opened" : "Sign in with Google"}
            </button>
            <p className="text-center text-xs text-zinc-500">or use email</p>
          </>
        )}
        <input type="email" aria-label="Email" placeholder="Email" autoComplete="email" autoCapitalize="none" spellCheck={false}
          value={email} disabled={busy} onChange={(event) => setEmail(event.target.value)} />
        <input type="password" aria-label="Password" placeholder="Password (6+ characters)" autoComplete="current-password"
          value={password} disabled={busy} onChange={(event) => setPassword(event.target.value)} />
        <div className="vmax-chip-row">
          <button type="submit" className={account.google ? "vmax-secondary" : "vmax-primary"} disabled={incomplete}>Sign in</button>
          <button type="button" className="vmax-secondary" disabled={incomplete} onClick={() => void signIn(true)}>Create account</button>
          <button type="button" className="vmax-secondary" disabled={busy || !email.trim()}
            onClick={() => void run(() => invoke("sync_password_reset", { email: email.trim() }), "If that email has an account, a link to set a new password is on its way.")}>
            Forgot password
          </button>
        </div>
        {messages}
      </form>
    );
  }

  return (
    <div className="vmax-account-panel grid gap-5">
      <div className="vmax-list">
        <div className="vmax-row flex-wrap">
          <span className="flex items-center gap-3 min-w-0">
            <UserAvatar name={profile?.name ?? account.email ?? "V"} avatar={shownAvatar} size="lg" />
            <span className="min-w-0">
              <strong className="flex flex-wrap items-center gap-2 text-sm font-semibold text-[var(--vmax-text)]">
                <span>{profile?.name || account.email || "Your VmaX account"}</span>
                <VipCrown badge={shownBadge} />
                {isAdmin && <span className="vmax-chip vmax-chip-accent">Admin</span>}
              </strong>
              <small className="text-xs text-[var(--vmax-muted)]">
                {account.email || "Signed in"}. App settings sync automatically.
              </small>
            </span>
          </span>
          <div className="vmax-chip-row">
            <input
              ref={avatarInputRef}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              hidden
              onChange={(event) => { void pickAvatar(event.target.files?.[0]); event.target.value = ""; }}
            />
            <button type="button" className="vmax-secondary" disabled={busy} onClick={() => avatarInputRef.current?.click()}>
              <Camera size={14} /> {shownAvatar ? "Change photo" : "Add photo"}
            </button>
            {shownAvatar && (
              <button type="button" className="vmax-icon-button vmax-danger-button" aria-label="Remove profile picture" title="Remove photo" disabled={busy} onClick={() => void clearAvatar()}>
                <Trash2 size={14} />
              </button>
            )}
            {isAdmin && onOpenAdmin && (
              <button type="button" className="vmax-secondary" onClick={onOpenAdmin}>
                <Shield size={14} /> Admin Console
              </button>
            )}
            <button type="button" className="vmax-secondary" disabled={busy}
              onClick={() => void run(async () => { await invoke("sync_sign_out"); await onAccountChange(); }, "Signed out.")}>Sign out</button>
          </div>
        </div>
        {canHost && (
          <label className="vmax-row">
            <span><strong>Keep this PC available</strong><small>Your signed-in devices can start a session while VmaX is open here</small></span>
            <input type="checkbox" checked={alwaysAvailable} onChange={(event) => onAlwaysAvailable(event.target.checked)} />
          </label>
        )}
      </div>

      <section aria-label="Your devices">
        <div className="mb-2 flex items-center justify-between gap-3">
          <h3 className="text-sm font-semibold text-[var(--vmax-text)]">Your devices</h3>
          <button type="button" className="vmax-secondary" aria-label="Refresh devices" onClick={onRefreshDevices}><RefreshCw size={15} /></button>
        </div>
        {devicesError ? <p role="alert" className="vmax-error text-xs">{devicesError}</p>
          : devices.length === 0 ? <p className="vmax-status">No PCs yet. Sign in on a Windows or Linux PC and it appears here.</p>
            : (
              <div className="vmax-list">{devices.map((device) => (
                <div className="vmax-row" key={device.id}>
                  <span className="flex items-center gap-3">
                    {device.platform === "android" ? <Smartphone size={18} /> : <Monitor size={18} />}
                    <strong className="text-sm font-medium text-[var(--vmax-text)]">{device.name}</strong>
                  </span>
                  <small className="text-xs text-[var(--vmax-muted)]">{device.id === thisDeviceId ? "This device" : isReady(device) ? "Ready to connect" : "Offline"}</small>
                </div>
              ))}</div>
            )}
      </section>

      <details className="vmax-disclosure">
        <summary>Back up relay keys <ChevronDown size={15} /></summary>
        <div className="grid gap-3">
          <p className="vmax-status">Only needed if you added your own relay keys. They are encrypted on this device with a PIN you choose. If you lose the PIN, you enter the keys again.</p>
          <input type="password" aria-label="Sync PIN" autoComplete="off" placeholder="Sync PIN (6+ characters)" value={pin} onChange={(event) => setPin(event.target.value)} />
          <div className="vmax-chip-row">
            <button type="button" className="vmax-secondary" disabled={busy || pin.length < 6} onClick={() => void uploadKeys()}>Back up</button>
            <button type="button" className="vmax-secondary" disabled={busy || pin.length < 6} onClick={() => void restoreKeys()}>Restore</button>
          </div>
        </div>
      </details>
      {messages}
    </div>
  );
}
