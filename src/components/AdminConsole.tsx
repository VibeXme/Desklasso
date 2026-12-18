import { useEffect, useState } from "react";
import { Crown, Megaphone, RefreshCw, Search, Shield, Trash2, UserX } from "lucide-react";
import {
  adminClearUserAvatar,
  adminListUsers,
  adminLookupUser,
  adminSetAnnouncement,
  adminSetUserBadge,
  type AdminUserLookup,
  type GlobalAnnouncement,
  type UserBadge,
} from "../lib/friends";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";

interface AdminConsoleProps {
  myUid: string;
  announcement: GlobalAnnouncement | null;
  onAnnouncement: (next: GlobalAnnouncement | null) => void;
  onSelfBadge?: (badge: UserBadge | null) => void;
  onRefreshFriends?: () => Promise<void>;
}

export function AdminConsole({
  myUid,
  announcement,
  onAnnouncement,
  onSelfBadge,
  onRefreshFriends,
}: AdminConsoleProps) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<AdminUserLookup | null>(null);
  const [users, setUsers] = useState<AdminUserLookup[]>([]);
  const [badgeLabel, setBadgeLabel] = useState("VIP");
  const [annTitle, setAnnTitle] = useState(announcement?.title ?? "");
  const [annBody, setAnnBody] = useState(announcement?.body ?? "");
  const [annKind, setAnnKind] = useState<"info" | "warn">(announcement?.kind ?? "info");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    setAnnTitle(announcement?.title ?? "");
    setAnnBody(announcement?.body ?? "");
    setAnnKind(announcement?.kind ?? "info");
  }, [announcement]);

  useEffect(() => {
    setBadgeLabel(selected?.badge?.label ?? "VIP");
  }, [selected?.uid, selected?.badge?.label]);

  function applyUpdatedUser(next: AdminUserLookup) {
    setSelected(next);
    setUsers((prev) => {
      const idx = prev.findIndex((item) => item.uid === next.uid);
      if (idx === -1) return prev;
      const copy = [...prev];
      copy[idx] = next;
      return copy;
    });
  }

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <header className="vmax-home">
        <div>
          <p className="vmax-kicker"><Shield size={13} aria-hidden="true" /> Admin Console</p>
          <h1>Admin Console</h1>
          <p>Verified via Firestore <code>admins/&#123;uid&#125;</code>. Manage VIP crowns, profile avatars, and app-wide notices.</p>
        </div>
      </header>

      {error && <p className="vmax-error" role="alert">{error}</p>}
      {notice && <p className="vmax-status" role="status">{notice}</p>}

      <section className="vmax-glass-card vmax-form" aria-label="User lookup and VIP management">
        <div className="vmax-row-tight">
          <h2 className="vmax-section-label"><Crown size={14} aria-hidden="true" /> Accounts &amp; VIP Crowns</h2>
          <button
            type="button"
            className="vmax-secondary"
            disabled={busy}
            onClick={() => void run(async () => {
              const list = await adminListUsers(50);
              setUsers(list);
              setNotice(`Loaded ${list.length} profile${list.length === 1 ? "" : "s"}.`);
            })}
          >
            <RefreshCw size={14} /> Load users
          </button>
        </div>

        <form
          className="vmax-field-row"
          onSubmit={(event) => {
            event.preventDefault();
            if (!query.trim()) return;
            void run(async () => {
              const found = await adminLookupUser(query);
              setSelected(found);
              setNotice(`Loaded ${found.name}.`);
            });
          }}
        >
          <label className="vmax-search">
            <Search size={15} aria-hidden="true" />
            <input
              aria-label="Lookup by friend ID or UID"
              placeholder="Friend ID (e.g. K7Q2MX) or Firebase UID"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
          </label>
          <button type="submit" className="vmax-primary" disabled={busy || !query.trim()}>
            Find
          </button>
        </form>

        {selected && (
          <div className="vmax-glass-card" style={{ gap: 10 }}>
            <div className="vmax-row-tight">
              <span className="flex items-center gap-3 min-w-0">
                <UserAvatar name={selected.name} avatar={selected.avatar} size="lg" />
                <span className="min-w-0">
                  <strong className="flex flex-wrap items-center gap-2 text-sm">
                    {selected.name}
                    <VipCrown badge={selected.badge} />
                  </strong>
                  <small className="vmax-muted vmax-mono block">
                    {selected.code ? `#${selected.code} · ` : ""}{selected.uid}
                  </small>
                </span>
              </span>
            </div>

            <div className="vmax-field-row">
              <input
                aria-label="VIP badge label"
                placeholder="Badge label (e.g. VIP)"
                maxLength={24}
                value={badgeLabel}
                onChange={(event) => setBadgeLabel(event.target.value)}
              />
              <button
                type="button"
                className="vmax-primary"
                disabled={busy}
                onClick={() => void run(async () => {
                  const badge = await adminSetUserBadge(selected.uid, { vip: true, label: badgeLabel });
                  applyUpdatedUser({ ...selected, badge });
                  if (selected.uid === myUid) onSelfBadge?.(badge);
                  if (onRefreshFriends) await onRefreshFriends();
                  setNotice(`Granted VIP badge "${badge?.label ?? "VIP"}" to ${selected.name}.`);
                })}
              >
                <Crown size={15} /> {selected.badge?.vip ? "Update VIP" : "Grant VIP"}
              </button>
            </div>

            <div className="vmax-chip-row">
              {selected.badge?.vip && (
                <button
                  type="button"
                  className="vmax-secondary vmax-danger-button"
                  disabled={busy}
                  onClick={() => void run(async () => {
                    await adminSetUserBadge(selected.uid, { vip: false });
                    applyUpdatedUser({ ...selected, badge: null });
                    if (selected.uid === myUid) onSelfBadge?.(null);
                    if (onRefreshFriends) await onRefreshFriends();
                    setNotice(`Removed VIP crown from ${selected.name}.`);
                  })}
                >
                  Revoke VIP
                </button>
              )}
              <button
                type="button"
                className="vmax-secondary vmax-danger-button"
                disabled={busy || !selected.avatar}
                onClick={() => void run(async () => {
                  await adminClearUserAvatar(selected.uid);
                  applyUpdatedUser({ ...selected, avatar: null });
                  if (onRefreshFriends) await onRefreshFriends();
                  setNotice(`Cleared profile picture for ${selected.name}.`);
                })}
              >
                <UserX size={15} /> Remove profile picture
              </button>
            </div>
          </div>
        )}

        {users.length > 0 && (
          <div className="vmax-list" aria-label="User directory">
            {users.map((item) => (
              <button
                key={item.uid}
                type="button"
                className="vmax-device"
                onClick={() => setSelected(item)}
              >
                <UserAvatar name={item.name} avatar={item.avatar} />
                <span>
                  <strong className="inline-flex items-center gap-2">
                    {item.name}
                    <VipCrown badge={item.badge} />
                  </strong>
                  <small className="vmax-mono">
                    {item.code ? `#${item.code} · ` : ""}{item.uid}
                  </small>
                </span>
              </button>
            ))}
          </div>
        )}
      </section>

      <section className="vmax-glass-card vmax-form" aria-label="Global announcement">
        <h2 className="vmax-section-label"><Megaphone size={14} aria-hidden="true" /> Global Announcement</h2>
        <p className="vmax-status">Shown as a dismissible banner to signed-in users.</p>
        <input
          aria-label="Announcement title"
          placeholder="Title (e.g. VmaX Update)"
          maxLength={80}
          value={annTitle}
          onChange={(event) => setAnnTitle(event.target.value)}
        />
        <input
          aria-label="Announcement message"
          placeholder="Short message (max 280 chars)"
          maxLength={280}
          value={annBody}
          onChange={(event) => setAnnBody(event.target.value)}
        />
        <div className="vmax-row-tight">
          <div className="vmax-switch vmax-switch-small" aria-label="Announcement style">
            <button type="button" aria-pressed={annKind === "info"} onClick={() => setAnnKind("info")}>Info</button>
            <button type="button" aria-pressed={annKind === "warn"} onClick={() => setAnnKind("warn")}>Warning</button>
          </div>
          <div className="vmax-chip-row">
            {announcement && (
              <button
                type="button"
                className="vmax-secondary vmax-danger-button"
                disabled={busy}
                onClick={() => void run(async () => {
                  await adminSetAnnouncement(null);
                  onAnnouncement(null);
                  setAnnTitle("");
                  setAnnBody("");
                  setNotice("Announcement cleared.");
                })}
              >
                <Trash2 size={14} /> Clear
              </button>
            )}
            <button
              type="button"
              className="vmax-primary"
              disabled={busy || (!annTitle.trim() && !annBody.trim())}
              onClick={() => void run(async () => {
                const published = await adminSetAnnouncement({ title: annTitle, body: annBody, kind: annKind });
                onAnnouncement(published);
                setNotice("Global announcement published.");
              })}
            >
              Publish
            </button>
          </div>
        </div>
      </section>
    </>
  );
}
