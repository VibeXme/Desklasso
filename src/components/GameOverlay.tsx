import { useEffect, useState } from "react";
import { MicOff } from "lucide-react";
import { MESSAGE_MS, listenAsOverlay, type OverlayData } from "../lib/gameOverlay";
import { applyAppearance, loadAppearance } from "../lib/appearance";
import { UserAvatar } from "./UserAvatar";
import "../App.css";

/** The whole content of the see-through window over a game. */
export function GameOverlay() {
  const [data, setData] = useState<OverlayData | null>(null);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    applyAppearance(loadAppearance(), null);
    document.documentElement.classList.add("vmax-game-overlay");
    return listenAsOverlay((next) => { setData(next); setNow(Date.now()); });
  }, []);
  const lines = (data?.lines ?? []).filter((line) => now - line.at < MESSAGE_MS);
  const waiting = lines.length > 0;
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [waiting]);
  if (!data) return null;
  return (
    <main className="game-overlay" data-corner={data.corner} style={{ zoom: data.size / 100 }}>
      {data.showStats && <p className="game-overlay-stats">{data.fps} FPS · {data.ping} ms</p>}
      {data.voices.map((person) => (
        <p key={person.id} data-speaking={person.speaking}>
          <UserAvatar name={person.name} avatar={person.avatar} size="sm" />{person.name}{person.muted && <MicOff size={12} />}
        </p>
      ))}
      {lines.map((line) => (
        <p key={line.key} className="game-overlay-line">
          <UserAvatar name={line.name} avatar={line.avatar} size="sm" /><span><b>{line.name}</b> {line.text}</span>
        </p>
      ))}
    </main>
  );
}
