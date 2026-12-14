import { useEffect, useRef } from "react";
import { X } from "lucide-react";

const MODIFIERS = [["ControlLeft", "Ctrl"], ["AltLeft", "Alt"], ["ShiftLeft", "Shift"], ["MetaLeft", "Win"]] as const;
const KEYS: readonly (readonly [code: string, label: string, name?: string])[] = [
  ["Escape", "Esc"], ["Tab", "Tab"], ["Enter", "Enter"], ["Backspace", "⌫", "Backspace"], ["Delete", "Del", "Delete"],
  ["ArrowLeft", "←", "Left arrow"], ["ArrowUp", "↑", "Up arrow"], ["ArrowDown", "↓", "Down arrow"], ["ArrowRight", "→", "Right arrow"],
  ["Home", "Home"], ["End", "End"], ["PageUp", "PgUp", "Page up"], ["PageDown", "PgDn", "Page down"],
  ...Array.from({ length: 12 }, (_, index) => [`F${index + 1}`, `F${index + 1}`] as const),
];
const SHORTCUTS = [
  ["Alt+Tab", ["AltLeft", "Tab"]],
  ["Alt+F4", ["AltLeft", "F4"]],
  ["Win+D", ["MetaLeft", "KeyD"]],
  ["Win+Tab", ["MetaLeft", "Tab"]],
  ["Copy", ["ControlLeft", "KeyC"]],
  ["Paste", ["ControlLeft", "KeyV"]],
  ["Undo", ["ControlLeft", "KeyZ"]],
  ["Task Manager", ["ControlLeft", "ShiftLeft", "Escape"]],
] as const;

/** Keys a phone keyboard does not have. Modifiers stay down until tapped again. */
export function ShortcutKeys({ held, onHold, onKeys, onClose }: {
  held: readonly string[];
  onHold: (code: string) => void;
  onKeys: (codes: readonly string[]) => void;
  onClose: () => void;
}) {
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // Keep focus in the text field, or every tap here closes the phone keyboard.
    const keepFocus = (event: Event) => event.preventDefault();
    const element = bar.current;
    element?.addEventListener("mousedown", keepFocus);
    return () => element?.removeEventListener("mousedown", keepFocus);
  }, []);
  return (
    <div ref={bar} data-stream-controls className="shortcut-keys" role="toolbar" aria-label="Shortcut keys">
      <button type="button" aria-label="Close shortcut keys" onClick={onClose}><X size={17} /></button>
      {MODIFIERS.map(([code, label]) => (
        <button key={code} type="button" aria-pressed={held.includes(code)} title={`Hold ${label}`} onClick={() => onHold(code)}>{label}</button>
      ))}
      {KEYS.slice(0, 2).map(([code, label]) => (
        <button key={code} type="button" onClick={() => onKeys([code])}>{label}</button>
      ))}
      {SHORTCUTS.map(([label, codes]) => (
        <button key={label} type="button" className="shortcut-combo" onClick={() => onKeys(codes)}>{label}</button>
      ))}
      {KEYS.slice(2).map(([code, label, name]) => (
        <button key={code} type="button" aria-label={name} onClick={() => onKeys([code])}>{label}</button>
      ))}
    </div>
  );
}
