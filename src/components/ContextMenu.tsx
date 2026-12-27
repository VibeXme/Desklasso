import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Check, ChevronLeft, ChevronRight } from "lucide-react";

/* The right-click menu. There is one for the whole app; `openMenu` shows it from anywhere. */

export interface MenuItem {
  label: string;
  icon?: ReactNode;
  /** The shortcut that does the same, only shown here. */
  keys?: string;
  checked?: boolean;
  danger?: boolean;
  disabled?: boolean;
  run?: () => void;
  /** More items on a page of their own. */
  items?: MenuEntry[];
  /** A loudness, in percent, instead of something to click. */
  slider?: { value: number; max: number; change: (value: number) => void };
}
/** "line" separates groups. */
export type MenuEntry = MenuItem | "line";

interface Open { x: number; y: number; items: MenuEntry[]; title?: string }
let show: ((menu: Open | null) => void) | null = null;

/** True where the text's own menu (copy, paste, spelling) is the better one. */
function wantsTextMenu(target: EventTarget | null): boolean {
  return target instanceof Element && !!target.closest("input:not([type='checkbox'], [type='range'], [type='radio']), textarea, [contenteditable]")
    || !!window.getSelection()?.toString();
}

/** Opens the menu at the pointer, or below the button that was pressed with the keyboard. */
export function openMenu(event: { clientX: number; clientY: number; currentTarget: EventTarget | null; target: EventTarget | null; preventDefault: () => void; stopPropagation: () => void }, items: MenuEntry[], title?: string) {
  if (wantsTextMenu(event.target)) return;
  event.preventDefault();
  event.stopPropagation();
  const box = event.clientX || event.clientY || !(event.currentTarget instanceof Element) ? null : event.currentTarget.getBoundingClientRect();
  show?.({ x: box ? box.left : event.clientX, y: box ? box.bottom : event.clientY, items, title });
}

function Slider({ item }: { item: MenuItem & Required<Pick<MenuItem, "slider">> }) {
  const [value, setValue] = useState(item.slider.value);
  return (
    <label className="vmax-menu-slider">{item.icon}<span>{item.label}</span><b>{value}%</b>
      <input type="range" min={0} max={item.slider.max} step={5} value={value} onChange={(event) => { setValue(Number(event.target.value)); item.slider.change(Number(event.target.value)); }} /></label>
  );
}

/** Mounted once. `onOpen` hears when a menu opens and closes. */
export function ContextMenu({ onOpen }: { onOpen?: (open: boolean) => void }) {
  const [menu, setMenu] = useState<Open | null>(null);
  /** The pages that were opened, the last one in front. */
  const [path, setPath] = useState<MenuItem[]>([]);
  const box = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState({ left: 0, top: 0 });
  const before = useRef<Element | null>(null);
  const told = useRef(onOpen);
  told.current = onOpen;
  useEffect(() => {
    show = (next) => { before.current = document.activeElement; setPath([]); setMenu(next); };
    return () => { show = null; };
  }, []);
  const close = () => {
    setMenu(null);
    if (before.current instanceof HTMLElement) before.current.focus({ preventScroll: true });
  };
  const open = menu !== null;
  useEffect(() => {
    if (!open) return;
    told.current?.(true);
    const away = (event: Event) => { if (!(event.target instanceof Node && box.current?.contains(event.target))) setMenu(null); };
    const gone = () => setMenu(null);
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("wheel", away, true);
    window.addEventListener("resize", gone);
    window.addEventListener("blur", gone);
    return () => {
      told.current?.(false);
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("wheel", away, true);
      window.removeEventListener("resize", gone);
      window.removeEventListener("blur", gone);
    };
  }, [open]);
  useLayoutEffect(() => {
    if (!menu || !box.current) return;
    const { offsetWidth: width, offsetHeight: height } = box.current;
    setPlace({ left: Math.max(8, Math.min(menu.x, window.innerWidth - width - 8)), top: Math.max(8, Math.min(menu.y, window.innerHeight - height - 8)) });
    box.current.querySelector<HTMLElement>("button:not(:disabled)")?.focus({ preventScroll: true });
  }, [menu, path]);
  if (!menu) return null;

  const page = path[path.length - 1];
  const move = (event: KeyboardEvent) => {
    const key = event.key;
    if (key === "Escape" || key === "Tab") { event.preventDefault(); event.stopPropagation(); close(); return; }
    if (key === "ArrowLeft" && page && !(event.target instanceof HTMLInputElement)) { setPath(path.slice(0, -1)); return; }
    if (key === "ArrowRight" && event.target instanceof HTMLElement && event.target.dataset.more) { event.target.click(); return; }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(key) || !box.current) return;
    event.preventDefault();
    const all = [...box.current.querySelectorAll<HTMLElement>("button:not(:disabled), input")];
    const at = all.indexOf(document.activeElement as HTMLElement);
    all[key === "Home" ? 0 : key === "End" ? all.length - 1 : (at + (key === "ArrowDown" ? 1 : -1) + all.length) % all.length]?.focus();
  };
  const items = page?.items ?? menu.items;
  return (
    <div ref={box} role="menu" aria-label={page?.label ?? menu.title ?? "Menu"} className="vmax-menu" style={place} data-stream-controls data-native-video-overlay
      onKeyDown={move} onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); }}>
      {page ? <button type="button" className="vmax-menu-back" onClick={() => setPath(path.slice(0, -1))}><ChevronLeft size={16} />{page.label}</button>
        : menu.title && <p className="vmax-menu-title" translate="no">{menu.title}</p>}
      {items.map((item, index) => item === "line" ? <hr key={index} />
        : item.slider ? <Slider key={item.label} item={{ ...item, slider: item.slider }} /> : (
          <button key={item.label} type="button" role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"} aria-checked={item.checked} aria-haspopup={item.items ? "menu" : undefined}
            data-more={item.items ? "yes" : undefined} data-danger={item.danger} disabled={item.disabled}
            onPointerEnter={(event) => event.currentTarget.focus({ preventScroll: true })}
            onClick={() => { if (item.items) setPath([...path, item]); else { close(); item.run?.(); } }}>
            <span className="vmax-menu-icon">{item.icon}</span><span>{item.label}</span>
            {item.keys && <kbd>{item.keys}</kbd>}{item.checked && <Check size={15} />}{item.items && <ChevronRight size={15} />}
          </button>
        ))}
    </div>
  );
}
