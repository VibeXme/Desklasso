import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { GuestTelemetry } from "../types";
import {
  FriendsError,
  ensureProfile,
  fetchAdminRole,
  fetchAnnouncement,
  fetchBadge,
  fetchBlocked,
  fetchProfile,
  loadFriends,
  loadKnocks,
  publishComputer,
  publishPresence,
  sameGuestName,
  type AdminRole,
  type Friend,
  type GlobalAnnouncement,
  type Knock,
  type MyComputer,
  type Profile,
} from "./friends";

export interface SlotPermissions {
  keyboard: boolean;
  mouse: boolean;
  controller: boolean;
}

interface Options {
  signedIn: boolean;
  email: string | null;
  canHost: boolean;
  /** This PC as friends should see it, or null on a phone or when it can't host. */
  computer: MyComputer | null;
  /** Load more often while the Friends page is open. */
  visible: boolean;
  /** Guests on this PC while hosting, to give friends their own permissions. */
  guests: GuestTelemetry[] | undefined;
  /** Guests only watch until the host allows more, friends too. */
  watchFirst: boolean;
  /** The voice chat friends may join. */
  voice: string | null;
}

/**
 * Keeps the friends list, presence and this PC's share up to date while signed in.
 * Reads are spaced out (presence 2 min, list 1 min or 20 s while visible, knocks 10 s while
 * hosting-capable, 20 s on a phone in use) to stay inside Firebase's free daily quota.
 */
/** Plain data from the server: equal JSON means nothing changed. */
export const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);

const sameProfile = (a: Profile, b: Profile) =>
  a.name === b.name && a.code === b.code && a.avatar === b.avatar && same(a.badge ?? null, b.badge ?? null);

export function useFriends({ signedIn, email, canHost, computer, visible, guests, watchFirst, voice }: Options) {
  const [profile, setProfile] = useState<Profile | null>(null);
  const [friends, setFriends] = useState<Friend[]>([]);
  const [knocks, setKnocks] = useState<Knock[]>([]);
  const [adminRole, setAdminRole] = useState<AdminRole | null>(null);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [announcement, setAnnouncement] = useState<GlobalAnnouncement | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const friendsRef = useRef<Friend[]>([]);
  friendsRef.current = friends;

  useEffect(() => {
    setProfile(null);
    setFriends([]);
    setKnocks([]);
    setAdminRole(null);
    setBlocked(null);
    setAnnouncement(null);
    setError(null);
    if (!signedIn) return;
    let cancelled = false;
    let retry: number | undefined;
    const start = () => void ensureProfile(email).then((made) => { if (!cancelled) { setProfile(made); setError(null); } })
      .catch((err: unknown) => {
        if (cancelled) return;
        setError(err instanceof Error ? err.message : String(err));
        if (!(err instanceof FriendsError && err.status === 403)) retry = window.setTimeout(start, 60_000);
      });
    start();
    return () => { cancelled = true; window.clearTimeout(retry); };
  }, [signedIn, email]);

  const profileUid = profile?.uid ?? null;
  useEffect(() => {
    if (!profileUid) {
      setAdminRole(null);
      setBlocked(null);
      setAnnouncement(null);
      return;
    }
    let cancelled = false;
    void fetchAdminRole(profileUid).then((role) => { if (!cancelled) setAdminRole(role); });
    void fetchBlocked(profileUid).then((reason) => { if (!cancelled) setBlocked(reason); });
    void fetchAnnouncement().then((next) => { if (!cancelled) setAnnouncement((prev) => same(prev, next) ? prev : next); }).catch(() => {});
    return () => { cancelled = true; };
  }, [profileUid]);

  // Every state change here redraws the whole app, stream included, so a check that finds
  // nothing new must leave state alone. A redraw every 10 s showed up as late frames.
  async function refresh(quiet = false) {
    if (!profile) return;
    if (!quiet) setLoading(true);
    try {
      const [next, mine, myBadge, nextAnnouncement] = await Promise.all([
        loadFriends(profile),
        fetchProfile(profile.uid).catch(() => null),
        fetchBadge(profile.uid),
        fetchAnnouncement(),
      ]);
      setFriends((previous) => same(previous, next) ? previous : next);
      // Another device may have changed the name or picture. Skipped when this one changed it meanwhile.
      const latest = { ...(mine ?? profile), badge: myBadge };
      setProfile((previous) => previous !== profile || sameProfile(previous, latest) ? previous : latest);
      setAnnouncement((previous) => same(previous, nextAnnouncement) ? previous : nextAnnouncement);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (!quiet) setLoading(false);
    }
  }

  useEffect(() => {
    if (!profile) return;
    void refresh();
    const timer = window.setInterval(() => void refresh(true), visible ? 20_000 : 60_000);
    // A phone pauses timers in the background: catch up as soon as the app is opened again.
    const onShow = () => { if (document.visibilityState === "visible") void refresh(true); };
    document.addEventListener("visibilitychange", onShow);
    return () => { window.clearInterval(timer); document.removeEventListener("visibilitychange", onShow); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [profile, visible]);

  // Presence: online while Desklasso is open, and whether this PC is hosting.
  const hosting = !!computer?.hosting;
  useEffect(() => {
    if (!profile) return;
    const beat = () => void publishPresence(profile, hosting, voice).catch(() => {});
    beat();
    const timer = window.setInterval(beat, 2 * 60_000);
    return () => window.clearInterval(timer);
  }, [profile, hosting, voice]);

  // This PC on each friend's list. Re-sent when something friends see changes, and as a heartbeat.
  const shareKey = computer ? JSON.stringify([computer.name, computer.hosting, computer.players, computer.invite,
    friends.filter((friend) => friend.status === "accepted").map((friend) => [friend.uid, friend.permissions.autoJoin])]) : "";
  useEffect(() => {
    if (!profile || !computer || !canHost) return;
    const send = () => void publishComputer(profile, friendsRef.current, computer).catch(() => {});
    const timer = window.setTimeout(send, 800);
    const heartbeat = window.setInterval(send, 5 * 60_000);
    return () => { window.clearTimeout(timer); window.clearInterval(heartbeat); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [profile, canHost, shareKey]);

  // Friends asking to connect to this PC, or calling to a voice chat.
  useEffect(() => {
    if (!profile) return;
    const check = () => (canHost || document.visibilityState === "visible") && void loadKnocks(profile).then((next) => setKnocks((previous) => same(previous, next) ? previous : next)).catch(() => {});
    check();
    const timer = window.setInterval(check, canHost ? 10_000 : 20_000);
    return () => window.clearInterval(timer);
  }, [profile, canHost]);

  // Each friend who joins gets the permissions set for them (Parsec's per-friend permissions).
  const applied = useRef(new Map<number, string>());
  const [slotPermissions, setSlotPermissions] = useState<Record<number, SlotPermissions>>({});
  const [friendSlots, setFriendSlots] = useState<Record<number, string>>({});
  useEffect(() => {
    const names: Record<number, string> = {};
    const seen = new Set<number>();
    for (const guest of guests ?? []) {
      seen.add(guest.slot);
      const friend = friendsRef.current.find((item) => item.status === "accepted" && sameGuestName(guest.name, item.name));
      if (!friend) continue;
      names[guest.slot] = friend.name;
      // A name proves nothing: whoever came with a one-time link keeps that link's limits.
      if (guest.limits || watchFirst) continue;
      const key = `${friend.uid}:${JSON.stringify(friend.permissions)}`;
      if (applied.current.get(guest.slot) === key) continue;
      applied.current.set(guest.slot, key);
      const { keyboard, mouse, controller } = friend.permissions;
      const slot = guest.slot;
      void invoke("set_guest_slot_permissions", { slot, keyboard, mouse, controller })
        .then(() => setSlotPermissions((current) => ({ ...current, [slot]: { keyboard, mouse, controller } })))
        .catch(() => applied.current.delete(slot));
    }
    for (const slot of [...applied.current.keys()]) if (!seen.has(slot)) applied.current.delete(slot);
    setFriendSlots((current) => JSON.stringify(current) === JSON.stringify(names) ? current : names);
    setSlotPermissions((current) => {
      const kept = Object.fromEntries(Object.entries(current).filter(([slot]) => seen.has(Number(slot))));
      return Object.keys(kept).length === Object.keys(current).length ? current : kept;
    });
  }, [guests, friends, watchFirst]);

  return {
    profile,
    setProfile,
    friends,
    setFriends,
    knocks,
    setKnocks,
    adminRole,
    isAdmin: adminRole !== null,
    blocked,
    announcement,
    setAnnouncement,
    error,
    loading,
    refresh,
    slotPermissions,
    setSlotPermissions,
    friendSlots,
  };
}
