import { useEffect, useState } from "react";
import { keyName, type StreamTools } from "../lib/useStreamTools";
import { keyboardCodeToAtScancode } from "../config/scancodes";

export function Check({ label, hint, checked, onChange }: { label: string; hint?: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return <label className="vmax-check"><input type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} /><span>{label}{hint && <small>{hint}</small>}</span></label>;
}

/** Shows the talk key; after a click the next key pressed becomes it. */
export function TalkKey({ tools }: { tools: StreamTools }) {
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!asking) return;
    const choose = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopImmediatePropagation();
      setAsking(false);
      if (event.code !== "Escape" && keyboardCodeToAtScancode(event.code) !== null) tools.setTalkKey(event.code);
    };
    window.addEventListener("keydown", choose, true);
    return () => window.removeEventListener("keydown", choose, true);
  }, [asking, tools]);
  return <button type="button" className="vmax-secondary" aria-pressed={asking} onClick={() => setAsking(!asking)}>{asking ? "Press a key" : keyName(tools.talkKey)}</button>;
}
