import { useEffect, useState, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { HeadphoneOff, Headphones, Mic, MicOff, PhoneOff, Volume2, WifiOff } from "lucide-react";
import { VOICE_KBPS, VOICE_QUALITY, personHue, roomName, type RoomPerson } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import type { StreamTools } from "../lib/useStreamTools";
import { UserAvatar } from "./UserAvatar";
import { playSound } from "../lib/callSounds";
import { Check, TalkKey } from "./TalkKey";
import { CallTime } from "./VoiceStage";

const PHONE = /Android/i.test(navigator.userAgent);

/** Mute, deafen and leave. */
export function VoiceButtons({ voice }: { voice: VoiceRoom }) {
  const { muted, deafened } = voice.me;
  return <>
    <button type="button" className="vmax-icon-button" aria-pressed={muted} aria-label={muted ? "Unmute" : "Mute"} title={muted ? "Unmute" : "Mute"}
      onClick={() => voice.setMe({ muted: !muted, deafened })}>{muted || deafened ? <MicOff size={16} /> : <Mic size={16} />}</button>
    <button type="button" className="vmax-icon-button" aria-pressed={deafened} aria-label={deafened ? "Hear others" : "Deafen"} title={deafened ? "Hear others" : "Deafen"}
      onClick={() => voice.setMe({ muted, deafened: !deafened })}>{deafened ? <HeadphoneOff size={16} /> : <Headphones size={16} />}</button>
    <button type="button" className="vmax-icon-button vmax-danger-button" aria-label="Leave voice" title="Leave voice" disabled={voice.busy}
      onClick={() => void voice.leave()}><PhoneOff size={16} /></button>
  </>;
}

/** The voice chat in the menu, on every page. */
export function VoiceBar({ voice, onOpen }: { voice: VoiceRoom; onOpen: () => void }) {
  if (!voice.room) return null;
  const others = voice.room.people;
  return (
    <div className="vmax-voice-bar" role="group" aria-label="Voice chat">
      <button type="button" className="vmax-voice-bar-open" onClick={onOpen}>
        <span className="vmax-voice-bar-text"><b>Voice connected</b><small>{others.length === 0 ? "Just you" : `${others.length + 1} in voice`} · <CallTime since={voice.since} /></small></span>
        <span className="vmax-voice-faces" aria-hidden="true">{others.slice(0, 3).map((person) => (
          <span key={person.id} style={{ "--hue": personHue(roomName(person)) } as CSSProperties} data-speaking={voice.speaking.has(person.id)}><UserAvatar name={roomName(person)} avatar={person.avatar} size="sm" /></span>
        ))}</span>
      </button>
      <VoiceButtons voice={voice} />
    </div>
  );
}

function PersonState({ person }: { person: Pick<RoomPerson, "connected" | "muted" | "deafened"> }) {
  if (!person.connected) return <small><WifiOff size={12} aria-hidden="true" /> Reconnecting…</small>;
  if (person.deafened) return <small><HeadphoneOff size={12} aria-hidden="true" /> Deafened</small>;
  if (person.muted) return <small><MicOff size={12} aria-hidden="true" /> Muted</small>;
  return <small><Mic size={12} aria-hidden="true" /> In voice</small>;
}

/** Everyone in the voice chat, one line each, with their loudness here behind a button. */
export function RoomPeople({ voice }: { voice: VoiceRoom }) {
  const [tuning, setTuning] = useState<number | null>(null);
  if (!voice.room) return null;
  return (
    <ul className="vmax-room" aria-label="People in the voice chat">
      <li style={{ "--hue": personHue(voice.name ?? "You") } as CSSProperties} data-speaking={voice.speaking.has(null)}>
        <UserAvatar name={voice.name ?? "You"} avatar={voice.avatar} size="sm" />
        <span className="vmax-guest-text"><b>You</b><PersonState person={{ connected: true, ...voice.me }} /></span>
      </li>
      {voice.room.people.map((person) => {
        const volume = voice.volumes[person.id] ?? 100;
        return (
          <li key={person.id} style={{ "--hue": personHue(roomName(person)) } as CSSProperties} data-speaking={voice.speaking.has(person.id)} data-away={!person.connected}>
            <UserAvatar name={roomName(person)} avatar={person.avatar} size="sm" />
            <span className="vmax-guest-text"><b translate="no">{roomName(person)}</b><PersonState person={person} /></span>
            {person.streaming && <span className="vmax-live-tag">Live</span>}
            <button type="button" className="vmax-icon-button" aria-label={`Volume of ${roomName(person)}`} title={`Volume: ${volume}%`} aria-expanded={tuning === person.id} aria-pressed={volume !== 100}
              onClick={() => setTuning(tuning === person.id ? null : person.id)}><Volume2 size={15} /></button>
            {tuning === person.id && <label className="vmax-slider"><span>Volume<b>{volume}%</b></span>
              <input type="range" min={0} max={200} step={5} value={volume} aria-label={`Volume of ${roomName(person)}`} onChange={(event) => voice.setVolume(person.id, Number(event.target.value))} /></label>}
          </li>
        );
      })}
    </ul>
  );
}

const QUIETEST = -60;

/** How loud the microphone is right now, beside the level that counts as talking. */
function Level({ threshold }: { /** Null while Desklasso decides by itself. */ threshold: number | null }) {
  const [level, setLevel] = useState(QUIETEST);
  useEffect(() => {
    const timer = window.setInterval(() => void invoke<number>("voice_level").then(setLevel).catch(() => {}), 100);
    return () => window.clearInterval(timer);
  }, []);
  const place = (db: number) => `${Math.max(0, Math.min(100, (1 - db / QUIETEST) * 100))}%`;
  return (
    <div className="vmax-level" role="meter" aria-label="Your microphone" aria-valuemin={QUIETEST} aria-valuemax={0} aria-valuenow={Math.round(Math.max(QUIETEST, level))} data-open={level >= (threshold ?? -50)}>
      <span style={{ width: place(level) }} />{threshold !== null && <i style={{ left: place(threshold) }} />}
    </div>
  );
}

/** How the microphone is cleaned up and when it is heard, and how far a stream steps back for voices. */
export function VoiceSettings({ voice, tools, live }: { voice: VoiceRoom; tools: StreamTools; /** The microphone is on. */ live: boolean }) {
  const { options, change } = voice;
  return (
    <div className="vmax-voice-settings">
      <section>
        <h3>Voice quality</h3>
        <div className="vmax-switch" role="group" aria-label="Voice quality">{VOICE_KBPS.map((kbps) => (
          <button key={kbps} type="button" aria-pressed={options.kbps === kbps} title={`${kbps} kbps to each person while you talk`} onClick={() => change({ kbps })}>{VOICE_QUALITY[kbps]}</button>
        ))}</div>
      </section>
      <section>
        <h3>When others hear you</h3>
        {!PHONE && <>
          <Check label="Push to talk" hint="Others only hear you while you hold the key." checked={tools.pushToTalk} onChange={tools.setPushToTalk} />
          {tools.pushToTalk && <TalkKey tools={tools} />}
        </>}
        <Check label="Find my voice automatically" hint="Off: you choose how loud counts as talking." checked={options.threshold === null} onChange={(on) => change({ threshold: on ? null : -45 })} />
        {options.threshold !== null && (
          <label className="vmax-slider"><span>Heard from<b>{options.threshold} dB</b></span>
            <input type="range" min={QUIETEST} max={-10} step={1} value={options.threshold} onChange={(event) => change({ threshold: Number(event.target.value) })} /></label>
        )}
        {live ? <Level threshold={options.threshold} /> : <p className="vmax-status">Join a voice chat to see how loud you are.</p>}
      </section>
      <section>
        <h3>Clean up my microphone</h3>
        <Check label="Remove background noise" hint="Fans, keys and traffic." checked={options.noise} onChange={(noise) => change({ noise })} />
        <Check label="Remove echo" hint={PHONE ? "Your phone also does this by itself." : "Keeps your speakers out of your microphone."} checked={options.echo} onChange={(echo) => change({ echo })} />
        <Check label="Even out my volume" hint="Quiet gets louder, loud never distorts." checked={options.gain} onChange={(gain) => change({ gain })} />
      </section>
      <section>
        <h3>What you hear</h3>
        <Check label="Lower the stream while someone talks" checked={options.duckOn} onChange={(duckOn) => change({ duckOn })} />
        {options.duckOn && (
          <label className="vmax-slider"><span>Lower it by<b>{options.duck}%</b></span>
            <input type="range" min={50} max={85} step={5} value={options.duck} onChange={(event) => change({ duck: Number(event.target.value) })} /></label>
        )}
        <Check label="Call sounds" hint="Joining, leaving, muting, sharing and calls." checked={options.tones} onChange={(tones) => { change({ tones }); if (tones) playSound("join"); }} />
      </section>
      {!PHONE && <section>
        <h3>What others see</h3>
        <Check label="Disable stream previews" hint="People in the voice chat then see no picture of your screen until they watch it." checked={!options.previews} onChange={(off) => change({ previews: !off })} />
      </section>}
    </div>
  );
}

export interface VoiceStats {
  kbps: number;
  ducking: boolean;
  people: { id: number; rtt_ms: number | null; relayed: boolean; jitter_ms: number; loss_pct: number }[];
}

/** How everyone's voice arrives. Each look starts the count again, so a page asks only once. */
export function useVoiceStats(on: boolean): VoiceStats | null {
  const [stats, setStats] = useState<VoiceStats | null>(null);
  useEffect(() => {
    setStats(null);
    if (!on) return;
    const look = () => void invoke<VoiceStats>("voice_stats").then(setStats).catch(() => {});
    look();
    const timer = window.setInterval(look, 2_000);
    return () => window.clearInterval(timer);
  }, [on]);
  return stats;
}

/** Voice numbers, for the stream's measurements. */
export function VoiceNumbers({ nameOf }: { nameOf: (id: number) => string }) {
  return <VoiceDetails stats={useVoiceStats(true)} nameOf={nameOf} />;
}

export function VoiceDetails({ stats, nameOf }: { stats: VoiceStats | null; nameOf: (id: number) => string }) {
  if (!stats) return null;
  return (
    <dl className="stream-details">
      <div title="What your voice takes to each person. Almost nothing while you are quiet."><dt>Your voice</dt><dd>{stats.kbps.toFixed(0)} kbps</dd></div>
      <div><dt>Stream sound</dt><dd>{stats.ducking ? "Lowered for a voice" : "Normal"}</dd></div>
      {stats.people.map((person) => (
        <div key={person.id} title="Time there and back, how uneven the voice arrives, and how much of it goes missing"><dt translate="no">{nameOf(person.id)}</dt>
          <dd>{[person.rtt_ms === null ? null : `${Math.round(person.rtt_ms)} ms${person.relayed ? " (relay)" : ""}`, `± ${person.jitter_ms.toFixed(0)} ms`, `${person.loss_pct.toFixed(1)}% lost`].filter(Boolean).join(" · ")}</dd></div>
      ))}
    </dl>
  );
}
