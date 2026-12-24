import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { keyboardCodeToAtScancode } from "../config/scancodes";
import { OVERLAY_KEYS, type OverlayKey } from "./overlayKeys";

const PHONE = /Android/i.test(navigator.userAgent);

function useSaved<T>(key: string, first: T) {
  const [value, setValue] = useState<T>(() => {
    try { return JSON.parse(localStorage.getItem(key) ?? "null") ?? first; } catch { return first; }
  });
  return [value, (next: T) => {
    setValue(next);
    try { localStorage.setItem(key, JSON.stringify(next)); } catch { /* It still works until Desklasso closes. */ }
  }] as const;
}

/** "Right Ctrl" for "ControlRight", "T" for "KeyT". */
export function keyName(code: string): string {
  return code.replace(/^(Key|Digit)/, "").replace(/^(.+)(Left|Right)$/, "$2 $1").replace("Control", "Ctrl")
    .replace("Meta", "Win").replace(/([a-z])([A-Z0-9])/g, "$1 $2");
}

/** The shared clipboard, push-to-talk and shared games: what is on, while a stream runs. */
export function useStreamTools(active: boolean, inVoice: boolean, pressOverlay: (key: OverlayKey) => void) {
  const overlay = useRef(pressOverlay);
  overlay.current = pressOverlay;
  const [clipboard, setClipboard] = useSaved("vmax.shareClipboard", false);
  const [shareGames, setShareGames] = useSaved("vmax.shareGames", false);
  const [pushToTalk, setPushToTalk] = useSaved("vmax.pushToTalk", false);
  const [talkKey, setTalkKey] = useSaved("vmax.talkKey", "ControlRight");
  const here = "__TAURI_INTERNALS__" in window;

  useEffect(() => {
    if (here) void invoke("set_clipboard_sharing", { on: clipboard && active }).catch(() => {});
  }, [clipboard, active, here]);
  useEffect(() => {
    if (here) void invoke("share_games", { on: shareGames }).catch(() => {});
  }, [shareGames, here]);
  useEffect(() => {
    if (here) void invoke("set_push_to_talk", { on: pushToTalk && !PHONE }).catch(() => {});
  }, [pushToTalk, here]);

  const talking = pushToTalk && inVoice && !PHONE;
  useEffect(() => {
    if (!here || PHONE || !active) return;
    const hotkey = listen<OverlayKey>("vmax://overlay-key", ({ payload }) => overlay.current(payload));
    // Where keys are heard everywhere the page must not count them a second time.
    let everywhere = false;
    void invoke<boolean>("set_app_keys", { talk: talking ? keyboardCodeToAtScancode(talkKey) : null, overlay: true })
      .then((heard) => { everywhere = heard; }).catch(() => {});
    // On Wayland the desktop may hear three of them too. It keeps those keys, so none counts twice.
    const talk = (down: boolean) => void invoke("push_to_talk_down", { down }).catch(() => {});
    const key = (event: KeyboardEvent) => {
      const plain = !event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey;
      const asks = plain ? OVERLAY_KEYS[event.code] : undefined;
      // F7 is caret browsing in WebView2. The stream still gets the key.
      if (asks) event.preventDefault();
      if (everywhere) return;
      const down = event.type === "keydown";
      if (asks && down && !event.repeat && !(talking && event.code === talkKey)) overlay.current(asks);
      if (talking && event.code === talkKey && !event.repeat) talk(down);
      if (down && event.ctrlKey && event.shiftKey && !event.altKey && event.code === "KeyO") {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat) overlay.current("open");
      }
      if (down && event.ctrlKey && event.shiftKey && !event.altKey && event.code === "Backspace" && !event.repeat) void invoke("take_input_back").catch(() => {});
    };
    const away = () => { if (!everywhere) talk(false); };
    window.addEventListener("keydown", key, true);
    window.addEventListener("keyup", key, true);
    window.addEventListener("blur", away);
    return () => {
      away();
      void hotkey.then((stop) => stop());
      void invoke("set_app_keys", { talk: null, overlay: false }).catch(() => {});
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("keyup", key, true);
      window.removeEventListener("blur", away);
    };
  }, [here, active, talking, talkKey]);

  return { clipboard, setClipboard, shareGames, setShareGames, pushToTalk, setPushToTalk, talkKey, setTalkKey };
}

export type StreamTools = ReturnType<typeof useStreamTools>;
