import { useEffect, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { GripVertical, Maximize2, MoveDiagonal2, PhoneOff, Volume2, VolumeX } from "lucide-react";
import { useSaved } from "../lib/saved";
import { BAR, keepInside, type MiniBox } from "../lib/miniBox";

const window_ = () => ({ width: window.innerWidth, height: window.innerHeight });

/** Where the small player is, and how it is moved. */
export function useMiniPlayer() {
  const [saved, setSaved] = useSaved<MiniBox>("vmax.miniPlayer", { right: 16, bottom: 16, width: 360 });
  const [, setSize] = useState(0);
  useEffect(() => {
    const again = () => setSize((count) => count + 1);
    window.addEventListener("resize", again);
    return () => window.removeEventListener("resize", again);
  }, []);
  const box = keepInside(saved, window_());
  /** Follows the pointer from the button that was pressed until it is let go. */
  const follow = (change: (x: number, y: number) => MiniBox) => (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    const handle = event.currentTarget;
    const from = { x: event.clientX, y: event.clientY };
    handle.setPointerCapture(event.pointerId);
    const move = (event: globalThis.PointerEvent) => setSaved(keepInside(change(event.clientX - from.x, event.clientY - from.y), window_()));
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("lostpointercapture", end);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("lostpointercapture", end);
  };
  const keys = (change: (x: number, y: number) => MiniBox) => (event: KeyboardEvent) => {
    const step = ({ ArrowLeft: [-24, 0], ArrowRight: [24, 0], ArrowUp: [0, -24], ArrowDown: [0, 24] } as Record<string, [number, number]>)[event.key];
    if (!step) return;
    event.preventDefault();
    setSaved(keepInside(change(...step), window_()));
  };
  const move = (x: number, y: number) => ({ ...box, right: box.right - x, bottom: box.bottom - y });
  // The other corner stays where it is.
  const resize = (x: number, y: number) => {
    const width = keepInside({ ...box, width: box.width + (Math.abs(x) > Math.abs(y) ? x : y * 16 / 9) }, window_()).width;
    return { width, right: box.right - (width - box.width), bottom: box.bottom - (width - box.width) * 9 / 16 };
  };
  const style: CSSProperties = { right: box.right, bottom: box.bottom, width: box.width, height: box.width * 9 / 16 + BAR };
  return { style, drag: { onPointerDown: follow(move), onKeyDown: keys(move) }, size: { onPointerDown: follow(resize), onKeyDown: keys(resize) } };
}

/** The buttons under the small picture. */
export function MiniBar({ player, name, silent, onSilent, onOpen, onLeave }: {
  player: ReturnType<typeof useMiniPlayer>; name: string; silent: boolean; onSilent: () => void; onOpen: () => void; onLeave: () => void;
}) {
  return (
    <div className="vmax-mini-bar" role="toolbar" aria-label="Small player">
      <button type="button" className="vmax-mini-grip" aria-label="Move the small player" title="Drag, or use the arrow keys" {...player.drag}><GripVertical size={15} /><span translate="no">{name}</span></button>
      <button type="button" aria-pressed={silent} aria-label={silent ? "Turn the stream’s sound on" : "Turn the stream’s sound off"} title={silent ? "Sound on" : "Sound off"} onClick={onSilent}>{silent ? <VolumeX size={16} /> : <Volume2 size={16} />}</button>
      <button type="button" aria-label="Back to the big picture" title="Big picture" onClick={onOpen}><Maximize2 size={15} /></button>
      <button type="button" data-danger aria-label="Leave the stream" title="Leave the stream" onClick={onLeave}><PhoneOff size={15} /></button>
      <button type="button" className="vmax-mini-size" aria-label="Resize the small player" title="Drag, or use the arrow keys" {...player.size}><MoveDiagonal2 size={14} /></button>
    </div>
  );
}
