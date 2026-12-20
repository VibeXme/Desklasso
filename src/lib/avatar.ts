/*
 * Client-side profile picture helper.
 *
 * Desklasso's Tauri CSP allows `img-src 'self' data:`, so avatars are cropped/resized
 * locally into compact JPEG data URLs (<= 36 KB) and strictly validated before
 * saving to localStorage or Firestore `profiles/{uid}.avatar`.
 */

export const MAX_AVATAR_BYTES = 36_000;
const MAX_ACCEPTED_AVATAR_CHARS = 48_000;
const AVATAR_DATA_URL = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/=]+$/i;

export function safeAvatarUrl(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > MAX_ACCEPTED_AVATAR_CHARS) return null;
  return AVATAR_DATA_URL.test(trimmed) ? trimmed : null;
}

function avatarStorageKey(uid?: string | null): string {
  return uid ? `vmax.avatar.${uid}` : "vmax.avatar.local";
}

export function loadLocalAvatar(uid?: string | null): string | null {
  try {
    return safeAvatarUrl(localStorage.getItem(avatarStorageKey(uid)));
  } catch {
    return null;
  }
}

export function saveLocalAvatar(dataUrl: string | null, uid?: string | null): boolean {
  const safe = dataUrl ? safeAvatarUrl(dataUrl) : null;
  if (dataUrl && !safe) return false;
  try {
    if (safe) localStorage.setItem(avatarStorageKey(uid), safe);
    else localStorage.removeItem(avatarStorageKey(uid));
    return true;
  } catch {
    return false;
  }
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () =>
      typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("Could not read image."));
    reader.onerror = () => reject(reader.error ?? new Error("Could not read image."));
    reader.readAsDataURL(file);
  });
}

const UNREADABLE = "Desklasso can't open that picture. iPhone HEIC photos need saving as JPEG first.";

/** Straight from the file first: a big phone photo can fail as one long data URL. */
async function openPicture(file: File): Promise<ImageBitmap | HTMLImageElement> {
  try {
    return await createImageBitmap(file);
  } catch {
    try {
      const image = new Image();
      image.src = await readFileAsDataUrl(file);
      await image.decode();
      return image;
    } catch {
      throw new Error(UNREADABLE);
    }
  }
}

/** The picture as chat sends it: 64 px, within one packet (MAX_AVATAR in social.rs). */
export async function chatAvatar(avatar: string | null): Promise<string | null> {
  const safe = safeAvatarUrl(avatar);
  if (!safe) return null;
  const image = new Image();
  image.src = safe;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 64;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, 64, 64);
  ctx.drawImage(image, 0, 0, 64, 64);
  return [0.85, 0.7, 0.5, 0.3].map((quality) => canvas.toDataURL("image/jpeg", quality)).find((url) => url.length <= 6_000) ?? null;
}

/** A small picture of a picture for the chat, within one packet, or null when it is no picture. */
export async function chatPreview(file: Blob): Promise<string | null> {
  const image = await createImageBitmap(file).catch(() => null);
  if (!image) return null;
  for (const side of [160, 110, 72]) {
    const scale = Math.min(1, side / Math.max(image.width, image.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.width * scale));
    canvas.height = Math.max(1, Math.round(image.height * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    const url = [0.7, 0.45, 0.25].map((quality) => canvas.toDataURL("image/jpeg", quality)).find((url) => url.length <= 6_000);
    if (url) return url;
  }
  return null;
}

/** Center-crops and resizes an image file into a square JPEG data URL <= 36 KB. */
export async function resizeAvatarFile(file: File): Promise<string> {
  const image = await openPicture(file);
  const side = Math.min(image.width, image.height);
  if (!side) throw new Error(UNREADABLE);
  const sx = Math.max(0, Math.floor((image.width - side) / 2));
  const sy = Math.max(0, Math.floor((image.height - side) / 2));

  for (const dim of [128, 96]) {
    const canvas = document.createElement("canvas");
    canvas.width = dim;
    canvas.height = dim;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Image processing is unavailable on this device.");
    // JPEG has no transparency: without this, see-through parts turn black.
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, dim, dim);
    ctx.drawImage(image, sx, sy, side, side, 0, 0, dim, dim);
    for (const quality of [0.84, 0.72, 0.58, 0.45]) {
      const candidate = canvas.toDataURL("image/jpeg", quality);
      if (candidate.length <= MAX_AVATAR_BYTES) {
        const verified = safeAvatarUrl(candidate);
        if (verified) return verified;
      }
    }
  }
  throw new Error("That picture is still too large after compression. Choose a simpler image.");
}
