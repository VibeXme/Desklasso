/*
 * Friends, on the account's own Firebase project (see firebase/firestore.rules).
 *
 *   profiles/{uid}          name and friend ID, readable by any signed-in user
 *   friendCodes/{ID}        friend ID → uid, so a friend can be added by ID
 *   friendships/{a_b}       one request or friendship per pair (uids sorted)
 *   presence/{uid}          online / hosting / in a voice chat, readable by friends only
 *   shares/{host_friend}    what a host shows one friend: computers, permissions, a one-time grant
 *   knocks/{host_friend}    a friend asking to connect, or asking the host to start hosting
 *   admins/{uid}            who may use the Admin Console; the role is "owner" or "admin"
 *   blocked/{uid}           accounts an admin shut out of the friends features
 *
 * Like Parsec, a friend's Connect waits for the host's Allow unless the host ticked
 * "Can connect without approval" for that friend; only then does the share hold a live invite.
 */
import { invoke } from "@tauri-apps/api/core";
import { safeAvatarUrl } from "./avatar.ts";
import { isRoomLink } from "./voiceRoom.ts";

export interface FriendsCall {
  method: "GET" | "PATCH" | "DELETE" | "QUERY" | "COUNT";
  path?: string;
  updateMask?: string[];
  exists?: boolean;
  body?: unknown;
}

interface FriendsReply {
  uid: string;
  status: number;
  body: unknown;
}

export class FriendsError extends Error {
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.status = status;
  }
}

export const RULES_MESSAGE = "Friends need the new Firestore rules. Deploy firebase/firestore.rules to your Firebase project, then try again.";

type Plain = string | number | boolean | null | Plain[] | { [key: string]: Plain };

// ------------------------------------------------------- Firestore values ---

export function toValue(value: Plain): unknown {
  if (value === null) return { nullValue: null };
  if (typeof value === "string") return { stringValue: value };
  if (typeof value === "boolean") return { booleanValue: value };
  if (typeof value === "number") return Number.isInteger(value) ? { integerValue: String(value) } : { doubleValue: value };
  if (Array.isArray(value)) return { arrayValue: { values: value.map(toValue) } };
  return { mapValue: { fields: toFields(value) } };
}

export function toFields(object: { [key: string]: Plain }): Record<string, unknown> {
  return Object.fromEntries(Object.entries(object).map(([key, value]) => [key, toValue(value)]));
}

export function fromValue(value: unknown): Plain {
  const v = (value ?? {}) as Record<string, unknown>;
  if ("stringValue" in v) return String(v.stringValue);
  if ("booleanValue" in v) return v.booleanValue === true;
  if ("integerValue" in v) return Number(v.integerValue);
  if ("doubleValue" in v) return Number(v.doubleValue);
  if ("timestampValue" in v) return Date.parse(String(v.timestampValue)) / 1000;
  if ("arrayValue" in v) return (((v.arrayValue as { values?: unknown[] })?.values) ?? []).map(fromValue);
  if ("mapValue" in v) return fromFields(((v.mapValue as { fields?: Record<string, unknown> })?.fields) ?? {});
  return null;
}

export function fromFields(fields: Record<string, unknown> | undefined): { [key: string]: Plain } {
  return Object.fromEntries(Object.entries(fields ?? {}).map(([key, value]) => [key, fromValue(value)]));
}

function docData(body: unknown): { [key: string]: Plain } {
  return fromFields((body as { fields?: Record<string, unknown> } | null)?.fields);
}

function docId(body: unknown): string {
  const name = (body as { name?: string } | null)?.name ?? "";
  return name.slice(name.lastIndexOf("/") + 1);
}

// --------------------------------------------------------------- requests ---

let myUid: string | null = null;

async function call(request: FriendsCall): Promise<FriendsReply> {
  const reply = await invoke<FriendsReply>("account_friends", { call: { path: "", ...request } });
  myUid = reply.uid;
  if (reply.status === 403) throw new FriendsError(RULES_MESSAGE, 403);
  return reply;
}

function ok(reply: FriendsReply, what: string): FriendsReply {
  if (reply.status >= 200 && reply.status < 300) return reply;
  const message = (reply.body as { error?: { message?: string } } | null)?.error?.message;
  throw new FriendsError(`${what}: ${message ?? `error ${reply.status}`}`, reply.status);
}

async function getDoc(path: string): Promise<{ [key: string]: Plain } | null> {
  const reply = await call({ method: "GET", path });
  if (reply.status === 404) return null;
  return docData(ok(reply, "Couldn't read friends").body);
}

async function setDoc(path: string, data: { [key: string]: Plain }, options: { exists?: boolean; mask?: string[] } = {}) {
  const reply = await call({
    method: "PATCH",
    path,
    exists: options.exists,
    updateMask: options.mask ?? Object.keys(data).map(fieldPath),
    body: { fields: toFields(data) },
  });
  return ok(reply, "Couldn't save");
}

async function deleteDoc(path: string) {
  const reply = await call({ method: "DELETE", path });
  if (reply.status !== 404) ok(reply, "Couldn't remove");
}

async function query(collection: string, field: string, op: "EQUAL" | "ARRAY_CONTAINS", value: string) {
  const reply = ok(await call({
    method: "QUERY",
    body: { structuredQuery: {
      from: [{ collectionId: collection }],
      where: { fieldFilter: { field: { fieldPath: field }, op, value: toValue(value) } },
      limit: 200,
    } },
  }), "Couldn't load friends");
  return ((reply.body as { document?: unknown }[]) ?? [])
    .filter((row) => row.document)
    .map((row) => ({ id: docId(row.document), data: docData(row.document) }));
}

function fieldPath(key: string): string {
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(key) ? key : `\`${key}\``;
}

export function pairId(a: string, b: string): string {
  return a < b ? `${a}_${b}` : `${b}_${a}`;
}

const now = () => Math.floor(Date.now() / 1000);

// ---------------------------------------------------------------- profile ---

export interface UserBadge {
  vip: boolean;
  label: string | null;
  tier: string | null;
}

export interface GlobalAnnouncement {
  title: string;
  body: string;
  kind: "info" | "warn";
  updated: number;
}

export type AdminRole = "owner" | "admin";

export interface AdminUserLookup {
  uid: string;
  name: string;
  code: string;
  avatar: string | null;
  badge: UserBadge | null;
  role: AdminRole | null;
  /** Why the account is blocked ("" for no reason given), or null when it isn't. */
  blocked: string | null;
}

export interface AdminStats {
  accounts: number;
  vips: number;
  blocked: number;
  admins: number;
}

export interface Profile {
  uid: string;
  name: string;
  code: string;
  /** Missing when the account never saved a picture, null when it was removed. */
  avatar?: string | null;
  badge?: UserBadge | null;
}

/** The name, friend ID and picture saved on the account, or null when there is no usable profile. */
export function parseProfile(uid: string, data: { [key: string]: Plain } | null): Profile | null {
  if (typeof data?.name !== "string" || typeof data.code !== "string") return null;
  return { uid, name: data.name, code: data.code, ...("avatar" in data ? { avatar: safeAvatarUrl(data.avatar) } : {}) };
}

export async function fetchProfile(uid: string): Promise<Profile | null> {
  return parseProfile(uid, await getDoc(`profiles/${uid}`));
}

export function parseBadge(data: { [key: string]: Plain } | null | undefined): UserBadge | null {
  if (!data || data.vip !== true) return null;
  const label = typeof data.label === "string" && data.label.trim() ? data.label.trim().slice(0, 24) : null;
  const tier = typeof data.tier === "string" && data.tier.trim() ? data.tier.trim().slice(0, 24) : null;
  return { vip: true, label, tier };
}

export function parseAnnouncement(data: { [key: string]: Plain } | null | undefined): GlobalAnnouncement | null {
  if (!data) return null;
  const title = typeof data.title === "string" ? data.title.trim().slice(0, 80) : "";
  const body = typeof data.body === "string" ? data.body.trim().slice(0, 280) : "";
  if (!title && !body) return null;
  const kind = data.kind === "warn" ? "warn" : "info";
  const updated = typeof data.updated === "number" ? data.updated : 0;
  return { title, body, kind, updated };
}

/** Friend IDs: 6 letters and digits that can't be misread (no 0/O, 1/I/L). */
const ID_ALPHABET = "23456789ABCDEFGHJKMNPQRSTUVWXYZ";

export function newFriendCode(random: () => number = Math.random): string {
  return Array.from({ length: 6 }, () => ID_ALPHABET[Math.floor(random() * ID_ALPHABET.length)]).join("");
}

export function normalizeFriendCode(input: string): string | null {
  const code = input.trim().toUpperCase().replace(/^.*#/, "").replace(/[^0-9A-Z]/g, "");
  return code.length === 6 && [...code].every((ch) => ID_ALPHABET.includes(ch)) ? code : null;
}

export function cleanName(name: string): string {
  return name.replace(/[\u0000-\u001f#]/g, " ").replace(/\s+/g, " ").trim().slice(0, 32);
}

/** This account's friends profile, made on first use with a name taken from the email. */
export async function ensureProfile(email: string | null): Promise<Profile> {
  await call({ method: "GET", path: "profiles/_probe" }).catch(() => undefined);
  const uid = myUid;
  if (!uid) throw new FriendsError("Sign in to use friends.", 401);
  const existing = await fetchProfile(uid);
  if (existing) return { ...existing, badge: await fetchBadge(uid) };
  const name = cleanName(email?.split("@")[0] ?? "") || "Desklasso player";
  for (let attempt = 0; attempt < 5; attempt++) {
    const code = newFriendCode();
    const claim = await call({ method: "PATCH", path: `friendCodes/${code}`, exists: false, updateMask: ["uid"], body: { fields: toFields({ uid }) } });
    if (claim.status >= 300) continue; // Taken by someone else: try another.
    await setDoc(`profiles/${uid}`, { name, code, updated: now() });
    return { uid, name, code, badge: null };
  }
  throw new FriendsError("Couldn't make a friend ID. Try again.", 500);
}

export async function renameProfile(profile: Profile, name: string): Promise<Profile> {
  const clean = cleanName(name);
  if (!clean) throw new FriendsError("Enter a name.", 400);
  await setDoc(`profiles/${profile.uid}`, { name: clean, updated: now() });
  return { ...profile, name: clean };
}

export async function updateProfileAvatar(profile: Profile, avatar: string | null): Promise<Profile> {
  const nextAvatar = avatar ? safeAvatarUrl(avatar) : null;
  if (avatar && !nextAvatar) throw new FriendsError("Invalid profile picture format or size.", 400);
  await setDoc(
    `profiles/${profile.uid}`,
    { avatar: nextAvatar ?? "", updated: now() },
    { mask: ["avatar", "updated"] },
  );
  return { ...profile, avatar: nextAvatar };
}

// ------------------------------------------------------------ friendships ---

export interface FriendPermissions {
  keyboard: boolean;
  mouse: boolean;
  controller: boolean;
  /** "Can connect without your approval": the friend gets a live invite. */
  autoJoin: boolean;
}

/** Parsec's default: a new friend may use a controller and nothing else, and always asks. */
export const DEFAULT_FRIEND_PERMISSIONS: FriendPermissions = { keyboard: false, mouse: false, controller: true, autoJoin: false };

export interface FriendComputer {
  id: string;
  name: string;
  platform: string;
  /** "hosting" with live players, "ready" to connect or wake, or "offline". */
  state: "hosting" | "ready" | "offline";
  players: number;
  updated: number;
  /** A live or wake invite: only when this friend may connect without approval. */
  invite: string | null;
}

export interface Friend {
  uid: string;
  name: string;
  code: string;
  avatar?: string | null;
  badge?: UserBadge | null;
  status: "accepted" | "incoming" | "outgoing";
  online: boolean;
  hosting: boolean;
  /** The link of the voice chat they are in and show to friends. */
  voice: string | null;
  /** Their Desklasso can be called into a voice chat; older ones would take the call for something else. */
  canVoice: boolean;
  lastSeen: number;
  /** What I allow this friend on my computers. */
  permissions: FriendPermissions;
  /** What this friend shares with me. */
  computers: FriendComputer[];
  /** What this friend lets me do on their computers. */
  theirPermissions: FriendPermissions | null;
  /** A one-time invite the friend granted after I knocked. */
  grant: { invite: string; deviceId: string; until: number } | null;
  favorite: boolean;
}

export const ONLINE_SECONDS = 5 * 60;

export async function addFriend(me: Profile, input: string): Promise<string> {
  const code = normalizeFriendCode(input);
  if (!code) throw new FriendsError("A friend ID is 6 letters and numbers, like K7Q2MX.", 400);
  if (code === me.code) throw new FriendsError("That's your own friend ID.", 400);
  const owner = await getDoc(`friendCodes/${code}`);
  const uid = typeof owner?.uid === "string" ? owner.uid : null;
  if (!uid) throw new FriendsError("No one has that friend ID.", 404);
  const profile = await getDoc(`profiles/${uid}`);
  const name = typeof profile?.name === "string" ? profile.name : "Friend";
  const id = pairId(me.uid, uid);
  const existing = await getDoc(`friendships/${id}`);
  if (existing?.status === "accepted") return `${name} is already your friend.`;
  if (existing?.status === "pending" && existing.to === me.uid) {
    await acceptFriend(me, uid);
    return `You and ${name} are now friends.`;
  }
  if (existing) return `Your request to ${name} is waiting for them.`;
  const members = [me.uid, uid].sort();
  await setDoc(`friendships/${id}`, { members, from: me.uid, to: uid, status: "pending", created: now() }, { exists: false });
  return `Friend request sent to ${name}.`;
}

export async function acceptFriend(me: Profile, uid: string) {
  await setDoc(`friendships/${pairId(me.uid, uid)}`, { status: "accepted", updated: now() }, { exists: true });
  await saveFriendPermissions(me, uid, DEFAULT_FRIEND_PERMISSIONS);
}

/** Declines a request, cancels mine, or unfriends: the pair's record and both shares go. */
export async function removeFriend(me: Profile, uid: string) {
  await deleteDoc(`shares/${me.uid}_${uid}`).catch(() => undefined);
  await deleteDoc(`knocks/${me.uid}_${uid}`).catch(() => undefined);
  await deleteDoc(`knocks/${uid}_${me.uid}`).catch(() => undefined);
  await deleteDoc(`friendships/${pairId(me.uid, uid)}`);
}

export async function saveFriendPermissions(me: Profile, uid: string, permissions: FriendPermissions) {
  await setDoc(`shares/${me.uid}_${uid}`, {
    host: me.uid,
    friend: uid,
    keyboard: permissions.keyboard,
    mouse: permissions.mouse,
    controller: permissions.controller,
    autoJoin: permissions.autoJoin,
    updated: now(),
  });
}

function permissionsFrom(data: { [key: string]: Plain } | null): FriendPermissions | null {
  if (!data) return null;
  return {
    keyboard: data.keyboard === true,
    mouse: data.mouse === true,
    controller: data.controller !== false,
    autoJoin: data.autoJoin === true,
  };
}

function computersFrom(data: { [key: string]: Plain } | null): FriendComputer[] {
  const devices = (data?.devices ?? {}) as { [key: string]: Plain };
  return Object.entries(devices).flatMap(([key, raw]) => {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return [];
    const d = raw as { [key: string]: Plain };
    const updated = typeof d.updated === "number" ? d.updated : 0;
    const fresh = now() - updated < 15 * 60;
    const invite = typeof d.invite === "string" && d.invite.startsWith("vmax://") ? d.invite : null;
    const state = !fresh ? "offline" : d.hosting === true ? "hosting" : "ready";
    return [{
      id: key.replace(/^d_/, ""),
      name: typeof d.name === "string" ? d.name : "Computer",
      platform: typeof d.platform === "string" ? d.platform : "",
      state,
      players: typeof d.players === "number" ? d.players : 0,
      updated,
      invite: fresh ? invite : null,
    } satisfies FriendComputer];
  }).sort((a, b) => b.updated - a.updated);
}

function readFavorites(): string[] {
  try { return JSON.parse(localStorage.getItem("vmax.friendFavorites") ?? "[]") as string[]; } catch { return []; }
}

export function setFavorite(uid: string, on: boolean) {
  const next = new Set(readFavorites());
  if (on) next.add(uid); else next.delete(uid);
  try { localStorage.setItem("vmax.friendFavorites", JSON.stringify([...next])); } catch { /* Kept for this run only. */ }
}

/** Every request and friend, with presence and what each shares. One read per friend and doc. */
export async function loadFriends(me: Profile): Promise<Friend[]> {
  const rows = await query("friendships", "members", "ARRAY_CONTAINS", me.uid);
  const favorites = readFavorites();
  const friends = await Promise.all(rows.map(async ({ data }): Promise<Friend | null> => {
    const members = Array.isArray(data.members) ? data.members.map(String) : [];
    const uid = members.find((member) => member !== me.uid);
    if (!uid) return null;
    const accepted = data.status === "accepted";
    const status = accepted ? "accepted" : data.to === me.uid ? "incoming" : "outgoing";
    const [profile, badgeDoc] = await Promise.all([
      getDoc(`profiles/${uid}`).catch(() => null),
      getDoc(`badges/${uid}`).catch(() => null),
    ]);
    const base: Friend = {
      uid,
      name: typeof profile?.name === "string" ? profile.name : "Friend",
      code: typeof profile?.code === "string" ? profile.code : "",
      avatar: safeAvatarUrl(profile?.avatar),
      badge: parseBadge(badgeDoc),
      status,
      online: false,
      hosting: false,
      voice: null,
      canVoice: false,
      lastSeen: 0,
      permissions: DEFAULT_FRIEND_PERMISSIONS,
      computers: [],
      theirPermissions: null,
      grant: null,
      favorite: favorites.includes(uid),
    };
    if (!accepted) return base;
    const [presence, mine, theirs] = await Promise.all([
      getDoc(`presence/${uid}`).catch(() => null),
      getDoc(`shares/${me.uid}_${uid}`).catch(() => null),
      getDoc(`shares/${uid}_${me.uid}`).catch(() => null),
    ]);
    const seen = typeof presence?.updated === "number" ? presence.updated : 0;
    const grant = (theirs?.grant ?? null) as { [key: string]: Plain } | null;
    return {
      ...base,
      online: now() - seen < ONLINE_SECONDS,
      hosting: now() - seen < ONLINE_SECONDS && presence?.hosting === true,
      voice: now() - seen < ONLINE_SECONDS ? voiceLink(presence?.voice) : null,
      canVoice: typeof presence?.voice === "string",
      lastSeen: seen,
      permissions: permissionsFrom(mine) ?? DEFAULT_FRIEND_PERMISSIONS,
      computers: computersFrom(theirs),
      theirPermissions: permissionsFrom(theirs),
      grant: grant && typeof grant.invite === "string" && typeof grant.until === "number" && grant.until > now()
        ? { invite: grant.invite, deviceId: String(grant.deviceId ?? ""), until: grant.until }
        : null,
    };
  }));
  return friends.filter((friend): friend is Friend => !!friend).sort((a, b) =>
    Number(b.favorite) - Number(a.favorite) || Number(b.online) - Number(a.online) || a.name.localeCompare(b.name));
}

// ------------------------------------------------------ presence & sharing ---

export interface MyComputer {
  id: string;
  name: string;
  platform: string;
  hosting: boolean;
  players: number;
}

/** `voice` is the link of a voice chat friends may join. Empty still says that this app has voice chats. */
export async function publishPresence(me: Profile, hosting: boolean, voice: string | null) {
  await setDoc(`presence/${me.uid}`, { updated: now(), hosting, voice: voice ?? "" });
}

function voiceLink(value: unknown): string | null {
  return typeof value === "string" && value.length < 2_000 && isRoomLink(value) ? value : null;
}

/**
 * Shows this computer to every accepted friend. No link goes here: everyone asks, and this PC answers
 * a friend who needs no approval by itself, with a link that carries what that friend may use.
 */
export async function publishComputer(me: Profile, friends: Friend[], computer: MyComputer | null) {
  await Promise.all(friends.filter((friend) => friend.status === "accepted").map((friend) => {
    const field = `d_${computer?.id ?? "none"}`;
    if (!computer) return Promise.resolve();
    const entry: { [key: string]: Plain } = {
      name: computer.name,
      platform: computer.platform,
      hosting: computer.hosting,
      players: computer.players,
      updated: now(),
      invite: null, // Replaces the full link that versions before this one shared.
    };
    return setDoc(`shares/${me.uid}_${friend.uid}`, {
      host: me.uid,
      friend: friend.uid,
      devices: { [field]: entry },
    }, { mask: ["host", "friend", `devices.${fieldPath(field)}`] }).catch(() => undefined);
  }));
}

// ---------------------------------------------------------------- knocks ---

export interface Knock {
  friendUid: string;
  name: string;
  /** "connect": let me in now. "host": please start hosting so I can join. "voice": come to my voice chat. "invite": come to my PC. */
  kind: "connect" | "host" | "voice" | "invite";
  /** For "voice" and "invite": the way in. */
  link?: string;
  deviceId: string;
  at: number;
}

export const KNOCK_SECONDS = 90;

export async function knock(me: Profile, friend: Friend, kind: Knock["kind"], deviceId: string) {
  await setDoc(`knocks/${friend.uid}_${me.uid}`, { host: friend.uid, friend: me.uid, name: me.name, kind, deviceId, at: now() });
}

/**
 * Asks a friend to come: to a voice chat or to this PC, whichever the link opens. Only for friends with
 * `canVoice`. Both go out as "voice", because older versions take any other word for a wish to connect.
 */
export async function inviteFriend(me: Profile, friendUid: string, link: string) {
  await setDoc(`knocks/${friendUid}_${me.uid}`, { host: friendUid, friend: me.uid, name: me.name, kind: "voice", link, deviceId: "", at: now() });
}

export async function cancelKnock(me: Profile, friendUid: string) {
  await deleteDoc(`knocks/${friendUid}_${me.uid}`);
}

/** Where a friend's link leads, or null when it is not one of Desklasso's. */
export function readCome(link: unknown): { kind: "voice" | "invite"; link: string } | null {
  if (voiceLink(link)) return { kind: "voice", link: link as string };
  return typeof link === "string" && link.length < 2_000 && /^vmax:\/\/join\/[^\s<>"]+$/i.test(link) ? { kind: "invite", link } : null;
}

export async function loadKnocks(me: Profile): Promise<Knock[]> {
  const rows = await query("knocks", "host", "EQUAL", me.uid);
  return rows.flatMap(({ data }) => {
    const at = typeof data.at === "number" ? data.at : 0;
    if (now() - at > KNOCK_SECONDS || typeof data.friend !== "string") return [];
    const come = data.kind === "voice" ? readCome(data.link) : null;
    if (data.kind === "voice" && !come) return [];
    return [{
      friendUid: data.friend,
      name: cleanName(String(data.name ?? "")) || "A friend",
      ...come ?? { kind: data.kind === "host" ? "host" as const : "connect" as const },
      deviceId: String(data.deviceId ?? ""),
      at,
    } satisfies Knock];
  });
}

/** Lets one friend in once: they get this invite for a short time, then it's gone. */
export async function grantKnock(me: Profile, knockToAnswer: Knock, invite: string) {
  await setDoc(`shares/${me.uid}_${knockToAnswer.friendUid}`, {
    host: me.uid,
    friend: knockToAnswer.friendUid,
    grant: { invite, deviceId: knockToAnswer.deviceId, until: now() + KNOCK_SECONDS },
  }, { mask: ["host", "friend", "grant"] });
  await deleteDoc(`knocks/${me.uid}_${knockToAnswer.friendUid}`).catch(() => undefined);
}

/** What a friend's link allows: their own permissions, inside what this PC allows any guest now. */
export function friendLimits(permissions: FriendPermissions, watchFirst: boolean, controllerOnly: boolean) {
  return {
    keyboard: permissions.keyboard && !watchFirst && !controllerOnly,
    mouse: permissions.mouse && !watchFirst && !controllerOnly,
    controller: permissions.controller && !watchFirst,
  };
}

export async function declineKnock(me: Profile, friendUid: string) {
  await deleteDoc(`knocks/${me.uid}_${friendUid}`);
}

export async function clearGrant(me: Profile, friendUid: string) {
  await setDoc(`shares/${me.uid}_${friendUid}`, { host: me.uid, friend: friendUid, grant: null }, { mask: ["host", "friend", "grant"] }).catch(() => undefined);
}

/** Waits for the host's Allow. Resolves with the one-time invite, or null when declined or timed out. */
export async function waitForGrant(me: Profile, friendUid: string, cancelled: () => boolean): Promise<string | null> {
  const deadline = Date.now() + KNOCK_SECONDS * 1000;
  while (Date.now() < deadline && !cancelled()) {
    await new Promise((resolve) => window.setTimeout(resolve, 2500));
    const share = await getDoc(`shares/${friendUid}_${me.uid}`).catch(() => null);
    const grant = (share?.grant ?? null) as { [key: string]: Plain } | null;
    if (grant && typeof grant.invite === "string" && typeof grant.until === "number" && grant.until > now()) return grant.invite;
    // The knock is gone and nothing was granted: the host said no.
    const pending = await getDoc(`knocks/${friendUid}_${me.uid}`).catch(() => ({}));
    if (pending === null) return null;
  }
  return null;
}

/** Guest names hosts see come from Desklasso's own cleaning; match friends the same way. */
export function sameGuestName(guest: string | null | undefined, friend: string): boolean {
  const norm = (value: string) => value.replace(/\s+/g, " ").trim().toLowerCase();
  return !!guest && norm(guest) === norm(friend);
}

// ------------------------------------------------------ badges & admin ---

export function parseRole(data: { [key: string]: Plain } | null | undefined): AdminRole | null {
  if (!data) return null;
  return data.role === "owner" ? "owner" : "admin";
}

export function parseBlocked(data: { [key: string]: Plain } | null | undefined): string | null {
  if (!data) return null;
  return typeof data.reason === "string" ? data.reason.trim().slice(0, 140) : "";
}

export async function fetchAdminRole(uid: string): Promise<AdminRole | null> {
  if (!uid) return null;
  return parseRole(await getDoc(`admins/${uid}`).catch(() => null));
}

export async function fetchBlocked(uid: string): Promise<string | null> {
  if (!uid) return null;
  return parseBlocked(await getDoc(`blocked/${uid}`).catch(() => null));
}

export async function fetchBadge(uid: string): Promise<UserBadge | null> {
  if (!uid) return null;
  const doc = await getDoc(`badges/${uid}`).catch(() => null);
  return parseBadge(doc);
}

export async function fetchAnnouncement(): Promise<GlobalAnnouncement | null> {
  const doc = await getDoc("announcements/global").catch(() => null);
  return parseAnnouncement(doc);
}

async function listCollection(collection: string, limit = 50) {
  const reply = ok(await call({
    method: "QUERY",
    body: {
      structuredQuery: {
        from: [{ collectionId: collection }],
        limit,
      },
    },
  }), `Couldn't load ${collection}`);
  return ((reply.body as { document?: unknown }[]) ?? [])
    .filter((row) => row.document)
    .map((row) => ({ id: docId(row.document), data: docData(row.document) }));
}

export async function adminLookupUser(queryInput: string): Promise<AdminUserLookup> {
  const trimmed = queryInput.trim();
  const code = normalizeFriendCode(trimmed);
  let uid: string | null = null;
  if (code) {
    const owner = await getDoc(`friendCodes/${code}`);
    uid = typeof owner?.uid === "string" ? owner.uid : null;
    if (!uid) throw new FriendsError(`No account found for friend ID ${code}.`, 404);
  } else if (/^[A-Za-z0-9_-]{12,64}$/.test(trimmed)) {
    uid = trimmed;
  } else {
    throw new FriendsError("Enter a 6-character friend ID (e.g. K7Q2MX) or a valid user UID.", 400);
  }
  const [profile, badgeDoc, role, blocked] = await Promise.all([
    getDoc(`profiles/${uid}`),
    getDoc(`badges/${uid}`).catch(() => null),
    fetchAdminRole(uid),
    fetchBlocked(uid),
  ]);
  if (!profile) throw new FriendsError("Profile not found.", 404);
  return {
    uid,
    name: typeof profile.name === "string" ? profile.name : "Desklasso user",
    code: typeof profile.code === "string" ? profile.code : "",
    avatar: safeAvatarUrl(profile.avatar),
    badge: parseBadge(badgeDoc),
    role,
    blocked,
  };
}

export async function adminListUsers(limit = 50): Promise<AdminUserLookup[]> {
  const [profiles, badges, admins, blocks] = await Promise.all([
    listCollection("profiles", limit),
    listCollection("badges", 200).catch(() => []),
    listCollection("admins", 200).catch(() => []),
    listCollection("blocked", 200).catch(() => []),
  ]);
  const roles = new Map(admins.map((row) => [row.id, parseRole(row.data)]));
  const blocked = new Map(blocks.map((row) => [row.id, parseBlocked(row.data)]));
  const badgeMap = new Map<string, UserBadge | null>();
  for (const row of badges) {
    badgeMap.set(row.id, parseBadge(row.data));
  }
  return profiles
    .map((row) => ({
      uid: row.id,
      name: typeof row.data.name === "string" ? row.data.name : "Desklasso user",
      code: typeof row.data.code === "string" ? row.data.code : "",
      avatar: safeAvatarUrl(row.data.avatar),
      badge: badgeMap.get(row.id) ?? null,
      role: roles.get(row.id) ?? null,
      blocked: blocked.get(row.id) ?? null,
    }))
    .sort((a, b) => Number(!!b.badge?.vip) - Number(!!a.badge?.vip) || a.name.localeCompare(b.name));
}

export async function adminSetUserBadge(
  uid: string,
  badge: { vip: boolean; label?: string | null; tier?: string | null },
): Promise<UserBadge | null> {
  if (!uid.trim()) throw new FriendsError("Missing user ID.", 400);
  if (!badge.vip) {
    await deleteDoc(`badges/${uid}`);
    return null;
  }
  const label = (badge.label ?? "").trim().slice(0, 24) || "VIP";
  const tier = (badge.tier ?? "vip").trim().slice(0, 24) || "vip";
  await setDoc(`badges/${uid}`, { vip: true, label, tier, updated: now() });
  return { vip: true, label, tier };
}

async function countDocs(collection: string): Promise<number> {
  const reply = ok(await call({
    method: "COUNT",
    body: { structuredAggregationQuery: {
      structuredQuery: { from: [{ collectionId: collection }] },
      aggregations: [{ alias: "total", count: {} }],
    } },
  }), `Couldn't count ${collection}`);
  const rows = reply.body as { result?: { aggregateFields?: Record<string, unknown> } }[];
  return Number(fromValue(rows?.[0]?.result?.aggregateFields?.total) ?? 0);
}

export async function adminStats(): Promise<AdminStats> {
  const [accounts, vips, blocked, admins] = await Promise.all(["profiles", "badges", "blocked", "admins"].map(countDocs));
  return { accounts, vips, blocked, admins };
}

export async function adminRenameUser(uid: string, name: string): Promise<string> {
  const clean = cleanName(name);
  if (!clean) throw new FriendsError("Enter a name.", 400);
  await setDoc(`profiles/${uid}`, { name: clean, updated: now() }, { exists: true });
  return clean;
}

/** `reason` null unblocks. `by` is the signed-in admin. */
export async function adminSetBlocked(uid: string, reason: string | null, by: string): Promise<string | null> {
  if (reason === null) {
    await deleteDoc(`blocked/${uid}`);
    return null;
  }
  const text = reason.trim().slice(0, 140);
  await setDoc(`blocked/${uid}`, { reason: text, by, updated: now() });
  return text;
}

/** Owner only; the Firestore rules refuse anyone else. */
export async function adminSetAdmin(uid: string, admin: boolean): Promise<AdminRole | null> {
  if (!admin) {
    await deleteDoc(`admins/${uid}`);
    return null;
  }
  await setDoc(`admins/${uid}`, { role: "admin", added: now() }, { exists: false });
  return "admin";
}

export async function adminClearUserAvatar(uid: string): Promise<void> {
  if (!uid.trim()) throw new FriendsError("Missing user ID.", 400);
  await setDoc(`profiles/${uid}`, { avatar: "", updated: now() }, { mask: ["avatar", "updated"] });
}

export async function adminSetAnnouncement(
  next: { title: string; body: string; kind: "info" | "warn" } | null,
): Promise<GlobalAnnouncement | null> {
  if (!next) {
    await deleteDoc("announcements/global");
    return null;
  }
  const title = next.title.trim().slice(0, 80);
  const body = next.body.trim().slice(0, 280);
  if (!title && !body) throw new FriendsError("Enter a title or message for the announcement.", 400);
  const kind = next.kind === "warn" ? "warn" : "info";
  const updated = now();
  await setDoc("announcements/global", { title, body, kind, updated });
  return { title, body, kind, updated };
}
