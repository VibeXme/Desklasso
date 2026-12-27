import { useEffect, useLayoutEffect, useRef, useState, type FocusEvent, type PointerEvent } from "react";
import { AppWindow, Eye, MonitorPlay, MousePointerClick, ScanLine } from "lucide-react";
import { ACCESS, sizeName, type Preview } from "../lib/streamPreview";
import { roomName } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";

/* What someone shares, before anyone watches it. One card for the whole app, shown beside whatever the mouse is on. */

interface Peek { id: number; box: DOMRect }
let point: ((peek: Peek | null, wait: number) => void) | null = null;

/** Put these on anything that stands for a person who shares their screen. */
export function peekProps(id: number) {
  const show = (event: PointerEvent<HTMLElement> | FocusEvent<HTMLElement>) => point?.({ id, box: event.currentTarget.getBoundingClientRect() }, 250);
  const hide = () => point?.(null, 200);
  return {
    onPointerEnter: (event: PointerEvent<HTMLElement>) => { if (event.pointerType !== "touch") show(event); },
    onPointerLeave: hide,
    onFocus: (event: FocusEvent<HTMLElement>) => { if (event.target.matches(":focus-visible")) show(event); },
    onBlur: hide,
  };
}

export function PreviewPicture({ preview }: { preview: Preview | undefined }) {
  return preview?.picture ? <img src={preview.picture} alt="" draggable={false} />
    : <span className="vmax-no-picture"><MonitorPlay size={26} aria-hidden="true" /><small>{preview ? "No picture from their device" : "Preview on its way"}</small></span>;
}

export function StreamCard({ voice, canWatch }: { voice: VoiceRoom; canWatch: boolean }) {
  const [peek, setPeek] = useState<Peek | null>(null);
  const [place, setPlace] = useState({ left: 0, top: 0 });
  const card = useRef<HTMLDivElement>(null);
  const timer = useRef(0);
  useEffect(() => {
    point = (next, wait) => {
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setPeek(next), wait);
    };
    return () => { point = null; window.clearTimeout(timer.current); };
  }, []);
  const person = voice.room?.people.find((person) => person.id === peek?.id && person.streaming);
  useLayoutEffect(() => {
    if (!peek || !card.current) return;
    const { offsetWidth: width, offsetHeight: height } = card.current;
    const right = peek.box.right + 10;
    setPlace({
      left: right + width < window.innerWidth - 8 ? right : Math.max(8, peek.box.left - width - 10),
      top: Math.max(8, Math.min(peek.box.top, window.innerHeight - height - 8)),
    });
  }, [peek, person === undefined]);
  if (!peek || !person) return null;
  const name = roomName(person);
  const preview = voice.previews[person.id];
  return (
    <div ref={card} className="vmax-stream-card" style={place} role="group" aria-label={`${name}’s stream`} data-stream-controls data-native-video-overlay
      onPointerEnter={() => window.clearTimeout(timer.current)} onPointerLeave={() => point?.(null, 200)}
      onFocus={() => window.clearTimeout(timer.current)} onBlur={() => point?.(null, 200)} onKeyDown={(event) => { if (event.key === "Escape") setPeek(null); }}>
      <div className="vmax-stream-card-picture"><PreviewPicture preview={preview} /><span className="vmax-live-tag">Live</span></div>
      <b translate="no">{name}</b>
      {preview && <ul>
        {preview.app && <li><AppWindow size={13} aria-hidden="true" /><span translate="no">{preview.app}</span></li>}
        <li><ScanLine size={13} aria-hidden="true" />{sizeName(preview.width, preview.height)}{preview.fps > 0 && ` · ${preview.fps} FPS`}</li>
        <li><Eye size={13} aria-hidden="true" />{preview.viewers === 0 ? "Nobody watches yet" : `${preview.viewers} watching`}</li>
        {preview.access && <li><MousePointerClick size={13} aria-hidden="true" />{ACCESS[preview.access]}</li>}
      </ul>}
      <button type="button" className="vmax-primary" disabled={!canWatch || !person.connected || voice.asked !== null} title={canWatch ? undefined : "Leave the current stream first"}
        onClick={() => void voice.watch(person.id)}><MonitorPlay size={15} /> {voice.asked === person.id ? "Asking…" : "Watch stream"}</button>
    </div>
  );
}
