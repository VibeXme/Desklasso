import { useEffect, useState } from "react";

const FINE_POINTER = "(any-pointer: fine)";

/**
 * True on phones and tablets, which get the touch toolbar, on-screen keyboard and
 * shortcut keys. A PC or laptop with a touch screen still has a mouse or touchpad
 * and a keyboard, so it keeps the desktop controls and real keys like Alt+Tab.
 * Updates when a Windows tablet's keyboard cover is attached or removed.
 */
export function useTouchFirst(): boolean {
  const touch = navigator.maxTouchPoints > 0;
  // A phone's stylus also counts as a fine pointer, so mobile stays touch-first.
  const mobile = /Android|iPhone|iPad/i.test(navigator.userAgent);
  const [fine, setFine] = useState(() => typeof matchMedia === "function" && matchMedia(FINE_POINTER).matches);
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const media = matchMedia(FINE_POINTER);
    const update = () => setFine(media.matches);
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  return touch && (mobile || !fine);
}
