import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import "../App.css";

const SHOW_MS = 4_000;
const FADE_MS = 1_000;
/** One guest can not fill the memory with a line that never ends. */
const MAX_LINE = 4_000;
const MAX_LINES = 200;
/** By player slot. */
const COLORS = ["#ff4d6d", "#3ddc84", "#4ba6ff", "#ffc53d"];

type Line = { from: number; points: [number, number][]; at: number };

/** The whole content of the see-through window over the host's shared screen: guests' strokes. */
export function Drawing() {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    document.documentElement.classList.add("vmax-game-overlay");
    const lines = new Map<string, Line>();
    let frame = 0;
    const paint = () => {
      const target = canvas.current;
      const context = target?.getContext("2d");
      if (!target || !context) return;
      const scale = window.devicePixelRatio || 1;
      const [width, height] = [Math.round(window.innerWidth * scale), Math.round(window.innerHeight * scale)];
      if (target.width !== width || target.height !== height) Object.assign(target, { width, height });
      context.clearRect(0, 0, width, height);
      context.lineCap = context.lineJoin = "round";
      const now = performance.now();
      const thick = Math.max(3, height / 240);
      for (const [key, line] of lines) {
        const left = SHOW_MS + FADE_MS - (now - line.at);
        if (left <= 0) {
          lines.delete(key);
          continue;
        }
        context.globalAlpha = Math.min(1, left / FADE_MS);
        const places = line.points.map(([x, y]) => [(x / 65535) * width, (y / 65535) * height]);
        // A dark edge, so it shows on any background.
        for (const [color, size] of [["rgb(0 0 0 / .55)", thick * 1.8], [COLORS[line.from % COLORS.length], thick]] as const) {
          context.strokeStyle = color;
          context.lineWidth = size;
          context.beginPath();
          // A tap points at something: a ring around it.
          if (places.length === 1) context.arc(places[0][0], places[0][1], thick * 5, 0, Math.PI * 2);
          places.forEach(([x, y], index) => index ? context.lineTo(x, y) : places.length > 1 && context.moveTo(x, y));
          context.stroke();
        }
      }
      frame = lines.size ? requestAnimationFrame(paint) : 0;
    };
    const heard = listen<{ from: number; line: number; points: [number, number][] }>("vmax://drawing", ({ payload: { from, line, points } }) => {
      if (!points.length) return;
      const key = `${from}:${line}`;
      const known = lines.get(key) ?? { from, points: [], at: 0 };
      if (known.points.length < MAX_LINE) known.points.push(...points);
      known.at = performance.now();
      lines.set(key, known);
      if (lines.size > MAX_LINES) lines.delete(lines.keys().next().value ?? "");
      frame ||= requestAnimationFrame(paint);
    });
    return () => {
      cancelAnimationFrame(frame);
      void heard.then((stop) => stop());
    };
  }, []);
  return <canvas ref={canvas} className="fixed inset-0 h-full w-full" aria-hidden="true" />;
}
