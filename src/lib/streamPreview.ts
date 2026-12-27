import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";

/* What a voice chat sees of a shared screen before anyone watches it; see src-tauri/src/stream_preview.rs. */

export type Access = "viewer" | "gamepad" | "controller";

export interface Preview {
  /** A JPEG. Missing where the sharing device can't take one. */
  picture: string | null;
  app: string | null;
  /** 0 when the preview was taken back. */
  width: number;
  height: number;
  fps: number;
  viewers: number;
  access: Access | null;
}

export const ACCESS: Record<Access, string> = { viewer: "Watch only", gamepad: "Controller allowed", controller: "Control allowed" };

/** MAX_PICTURE in stream_preview.rs. */
const MAX_PICTURE = 28_000;
const EVERY_MS = 12_000;

/** "1080p" the way people say it, or the plain size for anything odd. */
export function sizeName(width: number, height: number): string {
  const usual = [720, 1080, 1440, 2160].includes(height) && width > height;
  return usual ? (height === 2160 ? "4K" : `${height}p`) : `${width} × ${height}`;
}

export interface Look { app: string | null; width: number; height: number; picture_width: number; picture_height: number }

/** Takes apart what `look_at_stream` packed. */
export function unpackLook(bytes: ArrayBuffer): { look: Look; pixels: Uint8ClampedArray<ArrayBuffer> } {
  const length = new DataView(bytes).getUint32(0, true);
  const look = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 4, length))) as Look;
  return { look, pixels: new Uint8ClampedArray(bytes, 4 + length) };
}

function toJpeg(look: Look, pixels: Uint8ClampedArray<ArrayBuffer>): string | null {
  if (!look.picture_width) return null;
  const canvas = document.createElement("canvas");
  canvas.width = look.picture_width;
  canvas.height = look.picture_height;
  canvas.getContext("2d")?.putImageData(new ImageData(pixels, look.picture_width, look.picture_height), 0, 0);
  for (const quality of [0.6, 0.45, 0.3, 0.15]) {
    const url = canvas.toDataURL("image/jpeg", quality);
    if (url.length <= MAX_PICTURE) return url;
  }
  return null;
}

/** While `on`, the voice chat gets a fresh preview of this device's stream every 12 seconds. */
export function useSharePreview(on: boolean, facts: Pick<Preview, "fps" | "viewers" | "access">) {
  const now = useRef(facts);
  now.current = facts;
  useEffect(() => {
    if (!on || !("__TAURI_INTERNALS__" in window)) return;
    let ended = false;
    const show = async () => {
      const { look, pixels } = unpackLook(await invoke<ArrayBuffer>("look_at_stream"));
      if (ended) return;
      await invoke("voice_room_preview", { preview: { ...now.current, app: look.app, width: look.width, height: look.height, picture: toJpeg(look, pixels) } });
    };
    // Between two streams or two voice chats there is nothing to show.
    const attempt = () => void show().catch(() => {});
    const first = window.setTimeout(attempt, 1_000);
    const timer = window.setInterval(attempt, EVERY_MS);
    return () => {
      ended = true;
      window.clearTimeout(first);
      window.clearInterval(timer);
      void invoke("voice_room_preview", { preview: null }).catch(() => {});
    };
  }, [on]);
}
