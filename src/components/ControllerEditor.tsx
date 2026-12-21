import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { Check, ChevronLeft, Eye, EyeOff, Redo2, RotateCcw, SlidersHorizontal, Undo2 } from "lucide-react";
import {
  BUTTONS, CONTROLS, commitLayout, controlName, defaultLayout, isStick, redoLayout, undoLayout,
  type Button, type Control, type ControllerLayout, type LayoutHistory, type Placement,
} from "../config/touchController";
import type { GyroMode } from "../config/gyro";
import { TouchGamepad } from "./TouchGamepad";

type Gesture = {
  pointer: number; id: Control; before: ControllerLayout;
  x: number; y: number; width: number; height: number;
  radiusX: number; radiusY: number; startX: number; startY: number;
};

const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

export function ControllerEditor({ initial, opacity, size, onSave, onClose }: {
  initial: ControllerLayout; opacity: number; size: number;
  onSave: (layout: ControllerLayout) => boolean; onClose: () => void;
}) {
  const [original] = useState(initial);
  const [history, setHistory] = useState<LayoutHistory>({ past: [], current: original, future: [] });
  const [preview, setPreview] = useState<ControllerLayout | null>(null);
  const [selected, setSelected] = useState<Control>("leftStick");
  const [tools, setTools] = useState(true);
  const [leaving, setLeaving] = useState(false);
  const [error, setError] = useState("");
  const gesture = useRef<Gesture | null>(null);
  const root = useRef<HTMLElement>(null);
  const layout = preview ?? history.current;
  const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

  // Escape and the arrow keys need focus in here.
  useEffect(() => root.current?.focus(), []);

  function commit(current: ControllerLayout, key?: string) {
    setLeaving(false);
    setHistory((old) => commitLayout(old, current, key));
  }

  function close() {
    if (history.current === original || leaving) onClose();
    else { setTools(true); setLeaving(true); }
  }

  function save() {
    if (!onSave(history.current)) { setTools(true); setError("Could not save this layout on this device."); }
  }

  function down(event: PointerEvent<HTMLElement>, id: Control) {
    if (gesture.current || event.button !== 0) return;
    const target = event.currentTarget;
    const bounds = target.getBoundingClientRect();
    const area = target.parentElement?.getBoundingClientRect();
    if (!area?.width || !area.height) return;
    setSelected(id);
    target.setPointerCapture(event.pointerId);
    gesture.current = {
      pointer: event.pointerId, id, before: history.current,
      x: (bounds.left + bounds.width / 2 - area.left) / area.width * 100,
      y: (bounds.top + bounds.height / 2 - area.top) / area.height * 100,
      radiusX: bounds.width / area.width * 50, radiusY: bounds.height / area.height * 50,
      width: area.width, height: area.height,
      startX: event.clientX, startY: event.clientY,
    };
  }

  function dragged(event: PointerEvent<HTMLElement>) {
    const active = gesture.current;
    if (!active || event.pointerId !== active.pointer) return null;
    const dx = event.clientX - active.startX;
    const dy = event.clientY - active.startY;
    if (Math.hypot(dx, dy) < 3) return null;
    const { id, before } = active;
    const change = {
      x: clamp(active.x + dx / active.width * 100, active.radiusX, 100 - active.radiusX),
      y: clamp(active.y + dy / active.height * 100, active.radiusY, 100 - active.radiusY),
    };
    return { ...before, placements: { ...before.placements, [id]: { ...before.placements[id], ...change } } };
  }

  function end(event: PointerEvent<HTMLElement>, cancel = false) {
    if (gesture.current?.pointer !== event.pointerId) return;
    const next = cancel ? null : dragged(event);
    gesture.current = null;
    setPreview(null);
    if (next) commit(next);
  }

  const placement = layout.placements[selected];
  function place(change: Placement, key?: string) {
    commit({ ...layout, placements: { ...layout.placements, [selected]: { ...placement, ...change } } }, key && `${key}:${selected}`);
  }

  function keyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key === "Escape") {
      event.stopPropagation();
      close();
      return;
    }
    if (event.target instanceof HTMLSelectElement || event.target instanceof HTMLInputElement) return;
    const arrow = ARROWS[event.key];
    const control = root.current?.querySelector<HTMLElement>(`[data-control="${selected}"]`);
    const area = control?.parentElement?.getBoundingClientRect();
    if (arrow && control && area?.width && area.height) {
      event.preventDefault();
      const bounds = control.getBoundingClientRect();
      const pixels = event.shiftKey ? 10 : 2;
      const radiusX = bounds.width / area.width * 50;
      const radiusY = bounds.height / area.height * 50;
      place({
        x: clamp((bounds.left + bounds.width / 2 - area.left + arrow[0] * pixels) / area.width * 100, radiusX, 100 - radiusX),
        y: clamp((bounds.top + bounds.height / 2 - area.top + arrow[1] * pixels) / area.height * 100, radiusY, 100 - radiusY),
      }, "nudge");
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "z") {
      event.preventDefault();
      setHistory(event.shiftKey ? redoLayout : undoLayout);
    }
  }

  return (
    <section ref={root} tabIndex={-1} className="controller-editor" data-stream-controls data-dragging={preview !== null}
      aria-label="Controller studio" onKeyDown={keyDown}>
      <TouchGamepad layout={layout} size={size} opacity={opacity} editor={{
        selected, down, move: (event) => {
          if (gesture.current?.pointer === event.pointerId) setPreview(dragged(event));
        }, end, select: setSelected,
      }} />
      <header className="controller-editor-header">
        <button type="button" aria-label="Close controller studio" onClick={close}><ChevronLeft size={18} /></button>
        <h2>Controller studio</h2>
        <button type="button" aria-label="Undo" title="Undo" disabled={!history.past.length} onClick={() => setHistory(undoLayout)}><Undo2 size={17} /></button>
        <button type="button" aria-label="Redo" title="Redo" disabled={!history.future.length} onClick={() => setHistory(redoLayout)}><Redo2 size={17} /></button>
        <button type="button" aria-label="Tools" title="Show or hide the tools" aria-expanded={tools} onClick={() => setTools(!tools)}><SlidersHorizontal size={17} /></button>
        <button type="button" className="controller-editor-save" onClick={save}><Check size={17} /> Save</button>
      </header>
      {tools && (leaving ? (
        <div className="controller-editor-dock" role="alertdialog" aria-label="Unsaved changes">
          <p>You changed this layout but didn’t save it.</p>
          <div className="controller-editor-row">
            <button type="button" onClick={onClose}>Discard changes</button>
            <button type="button" autoFocus onClick={() => { setLeaving(false); root.current?.focus(); }}>Keep editing</button>
          </div>
        </div>
      ) : (
        <div className="controller-editor-dock">
          {error && <p role="alert">{error}</p>}
          <div className="controller-editor-row" role="group" aria-label="Selected control">
            <label><span>Control</span>
              <select value={selected} onChange={(event) => setSelected(event.target.value as Control)}>
                {CONTROLS.map((id) => <option key={id} value={id}>{controlName(id)}{layout.placements[id]?.hidden ? " (hidden)" : ""}</option>)}
              </select>
            </label>
            {isStick(selected) ? (
              <label className="controller-editor-check"><input type="checkbox" checked={layout.swapSticks}
                onChange={(event) => commit({ ...layout, swapSticks: event.target.checked })} /> Swap sticks</label>
            ) : (
              <label><span>Acts as</span>
                <select value={layout.bindings[selected] ?? selected} onChange={(event) => commit({
                  ...layout, bindings: { ...layout.bindings, [selected]: event.target.value as Button },
                })}>
                  {BUTTONS.map((id) => <option key={id} value={id}>{controlName(id)}</option>)}
                </select>
              </label>
            )}
            <label><span>Size <b>{placement?.scale ?? 100}%</b></span>
              <input type="range" min={60} max={150} step={5} value={placement?.scale ?? 100}
                onChange={(event) => place({ scale: Number(event.target.value) }, "scale")} />
            </label>
            <div className="controller-editor-buttons">
              <button type="button" onClick={() => place({ hidden: !placement?.hidden })}>
                {placement?.hidden ? <><Eye size={16} /> Show</> : <><EyeOff size={16} /> Hide</>}
              </button>
              <button type="button" aria-label={`Reset ${controlName(selected)}`} title="Put this control back" disabled={!placement}
                onClick={() => commit({ ...layout, placements: { ...layout.placements, [selected]: undefined } })}><RotateCcw size={16} /></button>
            </div>
          </div>
          <div className="controller-editor-row" role="group" aria-label="Whole layout">
            <label><span>Opacity <b>{layout.opacity ?? opacity}%</b></span>
              <input type="range" min={20} max={100} step={5} value={layout.opacity ?? opacity}
                onChange={(event) => commit({ ...layout, opacity: Number(event.target.value) }, "opacity")} />
            </label>
            {"DeviceMotionEvent" in window && (
              <label title="Turn the phone to move the right stick"><span>Aim by turning the phone</span>
                <select value={layout.gyro ?? "off"} onChange={(event) => commit({ ...layout, gyro: event.target.value as GyroMode })}>
                  <option value="off">Off</option>
                  <option value="aim">While LT is held</option>
                  <option value="always">Always</option>
                </select>
              </label>
            )}
            {layout.gyro && layout.gyro !== "off" && (
              <label><span>Turning speed <b>{layout.gyroSensitivity ?? 100}%</b></span>
                <input type="range" min={25} max={300} step={5} value={layout.gyroSensitivity ?? 100}
                  onChange={(event) => commit({ ...layout, gyroSensitivity: Number(event.target.value) }, "gyro")} />
              </label>
            )}
            <div className="controller-editor-buttons">
              <button type="button" aria-pressed={layout.preset === "mirrored"} title="Swap the left and right sides"
                onClick={() => commit({ ...layout, preset: layout.preset === "mirrored" ? "default" : "mirrored", placements: {} })}>Mirror</button>
              <button type="button" title="Back to the standard layout" onClick={() => commit(defaultLayout())}>Reset all</button>
            </div>
          </div>
        </div>
      ))}
    </section>
  );
}
