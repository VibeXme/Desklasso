import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import appConfig from "../../src-tauri/tauri.conf.json";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CircleUser, Minimize2, Minus, Palette, PanelRight, Settings, Square, X } from "lucide-react";
import type { UserBadge } from "../lib/friends";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";
import { VmaXLogo } from "./VmaXLogo";

interface TitleBarProps {
  settingsOpen: boolean;
  onOpenSettings: () => void;
  /** Null hides the account button: this build has no accounts. */
  account: { email: string | null; signedIn: boolean; name?: string | null; avatar?: string | null; badge?: UserBadge | null } | null;
  onOpenAccount: () => void;
  /** Version waiting to be installed or downloaded. */
  updateVersion: string | null;
  onOpenUpdate: () => void;
  /** "Ready", "Hosting live", "Viewing a stream"… */
  status: string;
  live: boolean;
  onOpenAppearance: () => void;
  /** The people and connection panel on the right; null where there is nothing to show. */
  drawer: { open: boolean; toggle: () => void } | null;
}

function getTauriWindow() {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
    return null;
  }
  return getCurrentWindow();
}

function isMobileRuntime(): boolean {
  if (typeof navigator === "undefined") {
    return false;
  }
  return /Android|iPhone|iPad|Mobile/i.test(navigator.userAgent);
}

export function TitleBar({ settingsOpen, onOpenSettings, account, onOpenAccount, updateVersion, onOpenUpdate, status, live, onOpenAppearance, drawer }: TitleBarProps) {
  const [version, setVersion] = useState(appConfig.version);
  const [isMaximized, setIsMaximized] = useState(false);
  const mobile = isMobileRuntime();

  useEffect(() => {
    if (getTauriWindow()) void getVersion().then(setVersion).catch(() => {});
  }, []);
  useEffect(() => {
    const appWindow = getTauriWindow();
    if (!appWindow) {
      return;
    }

    let cancelled = false;
    appWindow
      .isMaximized()
      .then((max) => {
        if (!cancelled) {
          setIsMaximized(max);
        }
      })
      .catch(() => {});

    const unlistenPromise = appWindow.onResized(() => {
      appWindow
        .isMaximized()
        .then((max) => {
          if (!cancelled) {
            setIsMaximized(max);
          }
        })
        .catch(() => {});
    });

    return () => {
      cancelled = true;
      unlistenPromise.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  async function handleMinimize() {
    const appWindow = getTauriWindow();
    if (appWindow) {
      await appWindow.minimize().catch(() => {});
    }
  }

  async function handleToggleMaximize() {
    const appWindow = getTauriWindow();
    if (appWindow) {
      await appWindow.toggleMaximize().catch(() => {});
    }
  }

  async function handleClose() {
    const appWindow = getTauriWindow();
    if (appWindow) {
      await appWindow.close().catch(() => {});
    }
  }

  return (
    <div className={`vmax-titlebar sticky top-0 z-40 shrink-0 flex items-center justify-between pl-4 pr-2 select-none ${mobile ? "h-[calc(3rem+env(safe-area-inset-top))] pt-[env(safe-area-inset-top)]" : "h-10"}`}>
      {/* Draggable Title & Spacer Region */}
      <div
        data-tauri-drag-region
        className="flex-1 h-full flex items-center gap-2.5 min-w-0 cursor-default"
      >
        <span className="pointer-events-none flex items-center">
          <VmaXLogo size={18} />
        </span>
        <span className="pointer-events-none text-xs font-semibold tracking-wider text-[var(--vmax-text)]">
          Desklasso
        </span>
        <span className="vmax-titlebar-status pointer-events-none truncate" aria-label={`Version ${version}, ${status}`}>
          <span className="vmax-live-dot" data-live={live} aria-hidden="true" />v{version} · {status}
        </span>
      </div>

      {/* Right Action Strip: Settings Gear + Window Controls */}
      <div className="flex items-center gap-1 shrink-0">
        {updateVersion && (
          <button type="button" className="vmax-titlebar-update" onClick={onOpenUpdate}>Update to {updateVersion}</button>
        )}
        {drawer && (
          <button type="button" className="vmax-titlebar-button vmax-titlebar-drawer h-7 w-8 items-center justify-center rounded-md" aria-pressed={drawer.open} aria-label="People and connection" title="People and connection" onClick={drawer.toggle}><PanelRight className="h-3.5 w-3.5" /></button>
        )}
        <button
          type="button"
          onClick={onOpenAppearance}
          title="Appearance Studio"
          aria-label="Open Appearance Studio"
          className={`vmax-titlebar-button flex ${mobile ? "h-11 min-w-11" : "h-7"} items-center justify-center gap-1.5 rounded-md px-2 text-xs`}
        >
          <Palette className="h-3.5 w-3.5" />{!mobile && <span>Appearance</span>}
        </button>
        {account && (
          <button
            type="button"
            onClick={onOpenAccount}
            title={account.signedIn ? account.name ?? account.email ?? "Your account" : "Sign in"}
            aria-label={account.signedIn ? `Account: ${account.name ?? account.email ?? "signed in"}` : "Sign in to Desklasso"}
            className={`vmax-titlebar-button flex ${mobile ? "h-11 min-w-11" : "h-7 min-w-8"} items-center justify-center gap-1.5 rounded-md px-2 text-xs transition-colors cursor-pointer`}
          >
            {account.signedIn ? (
              <>
                <UserAvatar name={account.name ?? account.email ?? "V"} avatar={account.avatar} size="sm" />
                {account.badge?.vip && <VipCrown badge={account.badge} compact />}
                {!mobile && (account.name || account.email) && (
                  <span className="vmax-titlebar-email">{account.name || account.email}</span>
                )}
              </>
            ) : (
              <><CircleUser className="h-4 w-4" />{!mobile && "Sign in"}</>
            )}
          </button>
        )}
        <button
          type="button"
          onClick={onOpenSettings}
          title="Settings"
          aria-label="Open settings"
          className={`flex ${mobile ? "h-11 w-11" : "h-7 w-8"} items-center justify-center rounded-md transition-colors cursor-pointer ${
            settingsOpen
              ? "bg-[var(--vmax-card)] text-[var(--vmax-text)]"
              : "vmax-titlebar-button"
          }`}
        >
          <Settings className="h-3.5 w-3.5" />
        </button>

        {!mobile && (
          <>
            <div className="mx-1 h-4 w-px bg-[var(--vmax-line)]" aria-hidden="true" />

            <button
              type="button"
              onClick={handleMinimize}
              title="Minimize"
              aria-label="Minimize window"
              className="vmax-titlebar-button flex h-7 w-8 items-center justify-center rounded-md transition-colors cursor-pointer"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>

            <button
              type="button"
              onClick={handleToggleMaximize}
              title={isMaximized ? "Restore" : "Maximize"}
              aria-label={isMaximized ? "Restore window" : "Maximize window"}
              className="vmax-titlebar-button flex h-7 w-8 items-center justify-center rounded-md transition-colors cursor-pointer"
            >
              {isMaximized ? (
                <Minimize2 className="h-3.5 w-3.5" />
              ) : (
                <Square className="h-3 w-3" />
              )}
            </button>

            <button
              type="button"
              onClick={handleClose}
              title="Close"
              aria-label="Close window"
              className="vmax-titlebar-button flex h-7 w-8 items-center justify-center rounded-md transition-colors cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </>
        )}
      </div>
    </div>
  );
}
