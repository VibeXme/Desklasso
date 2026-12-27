import { useEffect, useState, type CSSProperties, type MouseEvent } from "react";
import { HeadphoneOff, Headphones, Mic, MicOff, MonitorPlay, MonitorUp, PhoneOff, ScreenShareOff, Settings2, UserPlus, Volume1, Volume2, VolumeX, WifiOff } from "lucide-react";
import { MAX_ROOM, callTime, linkQuality, personHue, roomName, type RoomPerson } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import type { VoiceStats } from "./VoiceParts";
import { peekProps } from "./StreamCard";
import { UserAvatar } from "./UserAvatar";

const QUALITY = ["", "Weak connection", "Fair connection", "Good connection"] as const;

/** Three bars, like a phone's reception. */
function Signal({ stats }: { stats: VoiceStats["people"][number] | undefined }) {
  if (!stats) return null;
  const quality = linkQuality(stats.rtt_ms ?? 0, stats.loss_pct);
  const text = `${QUALITY[quality]}${stats.rtt_ms === null ? "" : ` · ${Math.round(stats.rtt_ms)} ms`}${stats.relayed ? " · through a relay" : ""}`;
  return <span className="vmax-signal" data-quality={quality} role="img" aria-label={text} title={text}><i /><i /><i /></span>;
}

function MicState({ person }: { person: Pick<RoomPerson, "connected" | "muted" | "deafened"> }) {
  if (!person.connected) return <WifiOff size={13} role="img" aria-label="Reconnecting…" />;
  if (person.deafened) return <HeadphoneOff size={13} role="img" aria-label="Deafened" data-off="" />;
  if (person.muted) return <MicOff size={13} role="img" aria-label="Muted" data-off="" />;
  return <Mic size={13} role="img" aria-label="In voice" />;
}

/** How long this device has been in the voice chat. */
export function CallTime({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, []);
  return <time className="vmax-call-time">{callTime(now - since)}</time>;
}

/** Everyone in the voice chat, one tile each. */
export function VoiceStage({ voice, stats, sharing, canWatch, spotlight, onPerson, onInvite }: { voice: VoiceRoom; stats: VoiceStats | null; sharing: boolean; canWatch: boolean; /** Whoever shares a screen gets the most room. */ spotlight: boolean; onPerson: (event: MouseEvent<HTMLElement>, person: RoomPerson | null) => void; onInvite: () => void }) {
  const [volumeOf, setVolumeOf] = useState<number | null>(null);
  if (!voice.room) return null;
  const { people } = voice.room;
  const hue = (name: string) => ({ "--hue": personHue(name) }) as CSSProperties;
  const myName = voice.name ?? "You";
  return (
    <ul className="vmax-stage" data-few={people.length < 2} data-spotlight={spotlight && people.some((person) => person.streaming)} aria-label="People in the voice chat">
      <li style={hue(myName)} onContextMenu={(event) => onPerson(event, null)} data-speaking={voice.speaking.has(null) && !voice.me.muted}>
        <UserAvatar name={myName} avatar={voice.avatar} />
        {sharing && <span className="vmax-stage-live">Sharing</span>}
        <span className="vmax-stage-name"><MicState person={{ connected: true, ...voice.me }} /><b>You</b></span>
      </li>
      {people.map((person) => {
        const name = roomName(person);
        const volume = voice.volumes[person.id] ?? 100;
        const open = volumeOf === person.id;
        const VolumeIcon = volume === 0 ? VolumeX : volume < 100 ? Volume1 : Volume2;
        return (
          <li key={person.id} style={hue(name)} data-speaking={voice.speaking.has(person.id)} data-away={!person.connected} data-live={person.streaming} onContextMenu={(event) => onPerson(event, person)}>
            {voice.previews[person.id]?.picture && person.streaming ? <img className="vmax-stage-preview" src={voice.previews[person.id].picture!} alt="" draggable={false} /> : <UserAvatar name={name} avatar={person.avatar} />}
            {person.streaming && <span className="vmax-stage-live">Live</span>}
            <Signal stats={person.connected ? stats?.people.find((one) => one.id === person.id) : undefined} />
            {person.streaming && !open && (
              <button type="button" className="vmax-primary vmax-stage-watch" {...peekProps(person.id)} disabled={!canWatch || !person.connected || voice.asked !== null} onClick={() => void voice.watch(person.id)}>
                <MonitorPlay size={15} /> {voice.asked === person.id ? "Asking…" : "Watch"}</button>
            )}
            {open && (
              <label className="vmax-stage-volume"><span className="sr-only">{`Volume of ${name}`}</span>
                <input type="range" min={0} max={200} step={5} value={volume} autoFocus onChange={(event) => voice.setVolume(person.id, Number(event.target.value))}
                  onKeyDown={(event) => { if (event.key === "Escape") setVolumeOf(null); }} /><b>{volume}%</b></label>
            )}
            <span className="vmax-stage-name"><MicState person={person} /><b translate="no">{name}</b>{!person.connected && <small>Reconnecting…</small>}</span>
            <button type="button" className="vmax-stage-sound" data-changed={volume !== 100} aria-expanded={open} aria-label={`Volume of ${name}`} title={`Volume ${volume}%`} onClick={() => setVolumeOf(open ? null : person.id)}><VolumeIcon size={16} /></button>
          </li>
        );
      })}
      {people.length + 1 < MAX_ROOM && (
        <li className="vmax-stage-empty"><button type="button" onClick={onInvite}><span><UserPlus size={20} /></span><b>Invite someone</b><small>Copies the link</small></button></li>
      )}
    </ul>
  );
}

interface DockProps {
  voice: VoiceRoom;
  /** Null where this device can't share its screen. */
  sharing: { on: boolean; busy: boolean; start: () => void; stop: () => void } | null;
  settings: boolean;
  onSettings: () => void;
}

/** The buttons of a call. */
export function VoiceDock({ voice, sharing, settings, onSettings }: DockProps) {
  const { muted, deafened } = voice.me;
  return (
    <div className="vmax-dock" role="toolbar" aria-label="Voice chat">
      <button type="button" aria-pressed={muted} data-off={muted || deafened} onClick={() => voice.setMe({ muted: !muted, deafened })}>
        <span>{muted || deafened ? <MicOff size={20} /> : <Mic size={20} />}</span>{muted ? "Unmute" : "Mute"}</button>
      <button type="button" aria-pressed={deafened} data-off={deafened} onClick={() => voice.setMe({ muted, deafened: !deafened })}>
        <span>{deafened ? <HeadphoneOff size={20} /> : <Headphones size={20} />}</span>{deafened ? "Hear others" : "Deafen"}</button>
      {sharing && (
        <button type="button" aria-pressed={sharing.on} data-on={sharing.on} disabled={sharing.busy} onClick={sharing.on ? sharing.stop : sharing.start}
          title={sharing.on ? "Ends the stream for everyone" : "People here can watch. They can’t control anything until you allow it."}>
          <span>{sharing.on ? <ScreenShareOff size={20} /> : <MonitorUp size={20} />}</span>{sharing.on ? "Stop sharing" : "Share screen"}</button>
      )}
      <button type="button" aria-expanded={settings} onClick={onSettings}><span><Settings2 size={20} /></span>Settings</button>
      <button type="button" className="vmax-dock-leave" disabled={voice.busy} onClick={() => void voice.leave()}><span><PhoneOff size={20} /></span>Leave</button>
    </div>
  );
}
