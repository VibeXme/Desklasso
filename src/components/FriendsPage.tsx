import { useRef, useState, type CSSProperties, type ReactNode } from "react";
import { ArrowRight, Camera, Check, ChevronDown, Copy, Gamepad2, Keyboard, Monitor, MonitorUp, MousePointer2, Pencil, PhoneCall, RefreshCw, Search, ShieldAlert, Star, UserMinus, UserPlus, X } from "lucide-react";
import { resizeAvatarFile } from "../lib/avatar";
import {
  FriendsError,
  acceptFriend,
  addFriend,
  cancelKnock,
  knock,
  removeFriend,
  renameProfile,
  saveFriendPermissions,
  setFavorite,
  updateProfileAvatar,
  waitForGrant,
  type Friend,
  type FriendComputer,
  type FriendPermissions,
  type Profile,
} from "../lib/friends";
import { personHue } from "../lib/voiceRoom";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";

interface FriendsPageProps {
  signedIn: boolean;
  /** This build can sign in at all. */
  accountsAvailable: boolean;
  profile: Profile | null;
  onProfile: (profile: Profile) => void;
  onAvatar?: (avatar: string | null) => void;
  friends: Friend[];
  onFriends: (friends: Friend[]) => void;
  error: string | null;
  loading: boolean;
  onRefresh: () => Promise<void>;
  canConnect: boolean;
  onSignIn: () => void;
  /** Asks a friend to come to this PC. Null where this device can't host now. */
  onInvite: ((friend: Friend) => void) | null;
  /** Calls a friend to a voice chat. */
  onCall: ((friend: Friend) => void) | null;
  /** Joins with an invite (wake links included), showing my friend name to the host. */
  onConnect: (invite: string, friend: Friend, computer: FriendComputer) => Promise<void>;
  /** Computers saved from earlier invite joins. */
  invites: ReactNode;
}

function ago(seconds: number): string {
  const s = Math.max(0, Math.floor(Date.now() / 1000) - seconds);
  if (!seconds) return "never";
  if (s < 90) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86_400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86_400)} d ago`;
}

function message(err: unknown): string {
  return err instanceof FriendsError || err instanceof Error ? err.message : String(err);
}

export function FriendsPage(props: FriendsPageProps) {
  const { signedIn, accountsAvailable, profile, friends, error, canConnect } = props;
  const [addInput, setAddInput] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [working, setWorking] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [waiting, setWaiting] = useState<{ friend: string; computer: string } | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [nameInput, setNameInput] = useState("");
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<"all" | "online" | "favorites">("all");
  const [copied, setCopied] = useState(false);
  const [confirmUnfriend, setConfirmUnfriend] = useState<string | null>(null);
  const avatarInputRef = useRef<HTMLInputElement>(null);
  const cancelWait = useRef(false);

  async function pickPhoto(file: File | undefined) {
    if (!file || !profile) return;
    await run("avatar", async () => {
      const next = await resizeAvatarFile(file);
      const updated = await updateProfileAvatar(profile, next);
      props.onProfile(updated);
      props.onAvatar?.(next);
      return "Profile picture updated.";
    });
  }

  async function run(key: string, action: () => Promise<string | void>) {
    setWorking(key);
    setNotice(null);
    try {
      const result = await action();
      if (result) setNotice(result);
      await props.onRefresh();
    } catch (err) {
      setNotice(message(err));
    } finally {
      setWorking(null);
    }
  }

  async function connect(friend: Friend, computer: FriendComputer) {
    if (!profile) return;
    setNotice(null);
    if (computer.invite) {
      await props.onConnect(computer.invite, friend, computer);
      return;
    }
    // Parsec's flow: ask, and the host's Allow sends a one-time invite.
    cancelWait.current = false;
    setWaiting({ friend: friend.uid, computer: computer.id });
    try {
      await knock(profile, friend, "connect", computer.id);
      const invite = await waitForGrant(profile, friend.uid, () => cancelWait.current);
      if (cancelWait.current) return;
      if (!invite) {
        setNotice(`${friend.name} didn't let you in this time.`);
        await cancelKnock(profile, friend.uid).catch(() => {});
        return;
      }
      await props.onConnect(invite, friend, computer);
    } catch (err) {
      setNotice(message(err));
    } finally {
      setWaiting(null);
    }
  }

  async function updatePermissions(friend: Friend, patch: Partial<FriendPermissions>) {
    if (!profile) return;
    const permissions = { ...friend.permissions, ...patch };
    props.onFriends(friends.map((item) => item.uid === friend.uid ? { ...item, permissions } : item));
    await saveFriendPermissions(profile, friend.uid, permissions).catch((err) => setNotice(message(err)));
  }

  if (!accountsAvailable) {
    return (
      <section className="vmax-empty vmax-glass-card" aria-label="Friends">
        <h2>Friends need a Desklasso account</h2>
        <p>This build has no account service set up. Invite links below still work.</p>
        {props.invites}
      </section>
    );
  }

  if (!signedIn) {
    return (
      <>
        <section className="vmax-empty vmax-glass-card" aria-label="Friends">
          <UserPlus size={22} aria-hidden="true" />
          <h2>Sign in to add friends</h2>
          <p>See who is online and connect in one click.</p>
          <button type="button" className="vmax-primary" onClick={props.onSignIn}>Sign in</button>
        </section>
        {props.invites}
      </>
    );
  }

  const incoming = friends.filter((friend) => friend.status === "incoming");
  const outgoing = friends.filter((friend) => friend.status === "outgoing");
  const accepted = friends.filter((friend) => friend.status === "accepted");
  const query = search.trim().toLowerCase();
  const shown = accepted.filter((friend) =>
    (!query || friend.name.toLowerCase().includes(query) || friend.code.toLowerCase().includes(query))
    && (filter === "all" || (filter === "online" ? friend.online : friend.favorite)));
  const onlineCount = accepted.filter((friend) => friend.online).length;

  return (
    <>
      <section className="vmax-glass-card vmax-friend-me" aria-label="Your friend ID">
        <UserAvatar name={profile?.name ?? "?"} avatar={profile?.avatar} size="lg" />
        <input
          ref={avatarInputRef}
          type="file"
          accept="image/*"
          hidden
          onChange={(event) => { void pickPhoto(event.target.files?.[0]); event.target.value = ""; }}
        />
        {renaming && profile ? (
          <form className="vmax-field-row" onSubmit={(event) => {
            event.preventDefault();
            void run("rename", async () => { props.onProfile(await renameProfile(profile, nameInput)); setRenaming(false); });
          }}>
            <input aria-label="Your name for friends" value={nameInput} maxLength={32} autoFocus onChange={(event) => setNameInput(event.target.value)} />
            <button type="submit" className="vmax-primary" disabled={working === "rename"}>Save</button>
            <button type="button" className="vmax-secondary" onClick={() => setRenaming(false)}>Cancel</button>
          </form>
        ) : (
          <div className="vmax-friend-me-text">
            <strong className="flex flex-wrap items-center gap-2">
              <span>{profile ? profile.name : "Setting up your friend ID…"}</span>
              <VipCrown badge={profile?.badge} />
            </strong>
            {profile && <small>Friend ID <b className="vmax-mono">{profile.code}</b></small>}
          </div>
        )}
        {profile && !renaming && (
          <div className="vmax-chip-row">
            <button type="button" className="vmax-secondary" onClick={() => {
              void navigator.clipboard.writeText(`${profile.name}#${profile.code}`).then(() => { setCopied(true); window.setTimeout(() => setCopied(false), 1500); }).catch(() => {});
            }}>{copied ? <Check size={15} /> : <Copy size={15} />}{copied ? "Copied" : "Copy ID"}</button>
            <button type="button" className="vmax-secondary" aria-label="Change your profile picture" title="Profile picture"
              disabled={working === "avatar"} onClick={() => avatarInputRef.current?.click()}><Camera size={15} /></button>
            <button type="button" className="vmax-secondary" aria-label="Change your name" onClick={() => { setNameInput(profile.name); setRenaming(true); }}><Pencil size={15} /></button>
          </div>
        )}
      </section>

      <form className="vmax-glass-card vmax-form" aria-label="Add a friend" onSubmit={(event) => {
        event.preventDefault();
        if (!profile || !addInput.trim()) return;
        void run("add", async () => { const result = await addFriend(profile, addInput); setAddInput(""); return result; });
      }}>
        <label htmlFor="vmax-add-friend">Add a friend by their friend ID</label>
        <div className="vmax-field-row">
          <input id="vmax-add-friend" value={addInput} onChange={(event) => setAddInput(event.target.value)} placeholder="Name#K7Q2MX or K7Q2MX"
            autoCapitalize="characters" autoCorrect="off" spellCheck={false} disabled={!profile} />
          <button type="submit" className="vmax-primary" disabled={!profile || !addInput.trim() || working === "add"}><UserPlus size={16} /> Add</button>
        </div>
      </form>

      {(notice || error) && <p className={error && !notice ? "vmax-error" : "vmax-status"} role="status">{notice ?? error}</p>}

      {incoming.length > 0 && (
        <section className="vmax-glass-card" aria-label="Friend requests">
          <h2 className="vmax-section-label">Friend requests <span className="vmax-badge">{incoming.length}</span></h2>
          <div className="vmax-list">
            {incoming.map((friend) => (
              <div className="vmax-computer" key={friend.uid}>
                <UserAvatar name={friend.name} avatar={friend.avatar} />
                <div>
                  <strong className="inline-flex flex-wrap items-center gap-2">
                    <span>{friend.name}</span>
                    <VipCrown badge={friend.badge} />
                  </strong>
                  <small>#{friend.code} wants to be friends</small>
                </div>
                <div className="vmax-chip-row">
                  <button type="button" className="vmax-primary" disabled={!!working} onClick={() => profile && void run(friend.uid, () => acceptFriend(profile, friend.uid))}>Accept</button>
                  <button type="button" className="vmax-secondary" disabled={!!working} onClick={() => profile && void run(friend.uid, () => removeFriend(profile, friend.uid))}>Decline</button>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      <section className="vmax-glass-card" aria-label="Friends">
        <div className="vmax-row-tight">
          <h2 className="vmax-section-label">Friends <span className="vmax-muted-count">{onlineCount} online</span></h2>
          <button type="button" className="vmax-secondary" aria-label="Refresh friends" disabled={props.loading} onClick={() => void props.onRefresh()}><RefreshCw size={15} /></button>
        </div>
        {accepted.length > 3 && (
          <div className="vmax-field-row vmax-friend-tools">
            <label className="vmax-search">
              <Search size={15} aria-hidden="true" />
              <input type="search" aria-label="Search friends" placeholder="Search" value={search} onChange={(event) => setSearch(event.target.value)} />
            </label>
            <div className="vmax-switch vmax-switch-small" aria-label="Filter friends">
              {(["all", "online", "favorites"] as const).map((value) => (
                <button key={value} type="button" aria-pressed={filter === value} onClick={() => setFilter(value)}>{value === "all" ? "All" : value === "online" ? "Online" : "Favorites"}</button>
              ))}
            </div>
          </div>
        )}
        {accepted.length === 0 && <p className="vmax-status">Add a friend with their ID.</p>}
        {accepted.length > 0 && shown.length === 0 && <p className="vmax-status">No friend matches.</p>}
        <div className="vmax-friend-list">
          {shown.map((friend) => (
            <div className="vmax-friend" key={friend.uid} data-online={friend.online} style={{ "--hue": personHue(friend.name) } as CSSProperties}>
              <div className="vmax-friend-head">
                <span className="vmax-avatar-wrap">
                  <UserAvatar name={friend.name} avatar={friend.avatar} />
                  <span className="vmax-presence" />
                </span>
                <div className="vmax-friend-text">
                  <strong className="inline-flex flex-wrap items-center gap-2">
                    <span>{friend.name}</span>
                    <VipCrown badge={friend.badge} />
                  </strong>
                  <small>{friend.hosting ? "Online · hosting" : friend.online ? "Online" : `Offline · seen ${ago(friend.lastSeen)}`}</small>
                </div>
                <button type="button" className="vmax-icon-button" aria-label={friend.favorite ? "Remove favorite" : "Add favorite"} aria-pressed={friend.favorite}
                  onClick={() => { setFavorite(friend.uid, !friend.favorite); props.onFriends(friends.map((item) => item.uid === friend.uid ? { ...item, favorite: !friend.favorite } : item)); }}>
                  <Star size={15} fill={friend.favorite ? "currentColor" : "none"} />
                </button>
                <button type="button" className="vmax-icon-button" aria-expanded={expanded === friend.uid} aria-label={`What ${friend.name} can do on your computers`}
                  onClick={() => setExpanded(expanded === friend.uid ? null : friend.uid)}><ChevronDown size={16} /></button>
              </div>

              {friend.online && friend.canVoice && (
                <div className="vmax-chip-row vmax-friend-actions">
                  <button type="button" className="vmax-secondary" disabled={!props.onCall} onClick={() => props.onCall?.(friend)}><PhoneCall size={15} /> Call</button>
                  {props.onInvite && <button type="button" className="vmax-secondary" title={`${friend.name} gets a notification and can join your PC`} onClick={() => props.onInvite?.(friend)}><MonitorUp size={15} /> Invite to my PC</button>}
                </div>
              )}
              {friend.computers.length > 0 && (
                <div className="vmax-friend-computers">
                  {friend.computers.map((computer) => {
                    const isWaiting = waiting?.friend === friend.uid && waiting.computer === computer.id;
                    return (
                      <div className="vmax-device-row" key={computer.id} data-state={computer.state}>
                        <Monitor size={18} aria-hidden="true" />
                        <span><b>{computer.name}</b><small>{computer.platform ? `${computer.platform[0].toUpperCase()}${computer.platform.slice(1)} · ` : ""}
                          {computer.state === "hosting" ? `Hosting · ${computer.players}/4 players` : computer.state === "ready" ? (computer.invite ? "Ready" : "Online") : `Offline · ${ago(computer.updated)}`}
                        </small></span>
                        {isWaiting ? (
                          <button type="button" className="vmax-secondary" onClick={() => { cancelWait.current = true; setWaiting(null); if (profile) void cancelKnock(profile, friend.uid).catch(() => {}); }}>
                            <X size={15} /> Waiting for {friend.name}…
                          </button>
                        ) : (
                          <button type="button" className="vmax-primary" disabled={!canConnect || computer.state === "offline" || !!waiting}
                            onClick={() => void connect(friend, computer)}>
                            {computer.invite || friend.theirPermissions?.autoJoin ? "Connect" : "Ask to connect"} <ArrowRight size={15} />
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
              {friend.computers.length === 0 && <p className="vmax-status">{friend.name} hasn't shared a computer yet.</p>}
              {friend.theirPermissions && friend.computers.length > 0 && (
                <p className="vmax-status">On their PC you can use {[
                  friend.theirPermissions.controller && "a controller",
                  friend.theirPermissions.keyboard && "the keyboard",
                  friend.theirPermissions.mouse && "the mouse",
                ].filter(Boolean).join(", ") || "nothing yet (watch only)"}{friend.theirPermissions.autoJoin ? ", without waiting for approval" : ""}.</p>
              )}

              {expanded === friend.uid && (
                <fieldset className="vmax-friend-perms" disabled={!profile}>
                  <legend>On your computers, {friend.name} can use</legend>
                  <label><input type="checkbox" checked={friend.permissions.controller} onChange={(event) => void updatePermissions(friend, { controller: event.target.checked })} /><Gamepad2 size={15} /> Controller</label>
                  <label><input type="checkbox" checked={friend.permissions.keyboard} onChange={(event) => void updatePermissions(friend, { keyboard: event.target.checked })} /><Keyboard size={15} /> Keyboard</label>
                  <label><input type="checkbox" checked={friend.permissions.mouse} onChange={(event) => void updatePermissions(friend, { mouse: event.target.checked })} /><MousePointer2 size={15} /> Mouse</label>
                  <label className="vmax-careful"><input type="checkbox" checked={friend.permissions.autoJoin} onChange={(event) => void updatePermissions(friend, { autoJoin: event.target.checked })} /><ShieldAlert size={15} /> Can connect without your approval (careful)</label>
                  <small className="vmax-status">Without approval, {friend.name} can also wake this PC when “Always available” is on.</small>
                  <button type="button" className="vmax-secondary vmax-danger-button" disabled={!!working}
                    onClick={() => {
                      if (confirmUnfriend !== friend.uid) { setConfirmUnfriend(friend.uid); return; }
                      setConfirmUnfriend(null);
                      if (profile) void run(friend.uid, () => removeFriend(profile, friend.uid));
                    }}>
                    <UserMinus size={15} /> {confirmUnfriend === friend.uid ? `Remove ${friend.name}? Press again` : "Unfriend"}
                  </button>
                </fieldset>
              )}
            </div>
          ))}
        </div>
      </section>

      {outgoing.length > 0 && (
        <section className="vmax-glass-card" aria-label="Sent requests">
          <h2 className="vmax-section-label">Sent requests</h2>
          <div className="vmax-list">
            {outgoing.map((friend) => (
              <div className="vmax-computer" key={friend.uid}>
                <UserAvatar name={friend.name} avatar={friend.avatar} />
                <div>
                  <strong className="inline-flex flex-wrap items-center gap-2">
                    <span>{friend.name}</span>
                    <VipCrown badge={friend.badge} />
                  </strong>
                  <small>#{friend.code} · pending</small>
                </div>
                <button type="button" className="vmax-secondary" disabled={!!working} onClick={() => profile && void run(friend.uid, () => removeFriend(profile, friend.uid))}>Cancel</button>
              </div>
            ))}
          </div>
        </section>
      )}

      {props.invites}
    </>
  );
}
