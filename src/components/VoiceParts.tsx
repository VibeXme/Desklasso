import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { HeadphoneOff, Headphones, Mic, MicOff, MonitorPlay, PhoneOff, WifiOff } from "lucide-react";
import { VOICE_KBPS, roomName, type RoomPerson } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import type { StreamTools } from "../lib/useStreamTools";
import { UserAvatar } from "./UserAvatar";
import { Check, TalkKey } from "./TalkKey";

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
        <span className="vmax-live-dot" data-live="true" aria-hidden="true" />
        <span className="vmax-voice-faces" aria-hidden="true">{others.slice(0, 4).map((person) => (
          <span key={person.id} data-speaking={voice.speaking.has(person.id)}><UserAvatar name={roomName(person)} avatar={person.avatar} size="sm" /></span>
        ))}</span>
        <span>{others.length === 0 ? "Just you" : `${others.length + 1} in voice`}</span>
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

/** Everyone in the voice chat, with their loudness here and their stream. */
export function RoomPeople({ voice, canWatch }: { voice: VoiceRoom; canWatch: boolean }) {
  if (!voice.room) return null;
  return (
    <ul className="vmax-room" aria-label="People in the voice chat">
      <li data-speaking={voice.speaking.has(null)}>
        <UserAvatar name={voice.name ?? "You"} avatar={voice.avatar} />
        <span className="vmax-guest-text"><b>You</b><PersonState person={{ connected: true, ...voice.me }} /></span>
      </li>
      {voice.room.people.map((person) => {
        const volume = voice.volumes[person.id] ?? 100;
        return (
          <li key={person.id} data-speaking={voice.speaking.has(person.id)} data-away={!person.connected}>
            <UserAvatar name={roomName(person)} avatar={person.avatar} />
            <span className="vmax-guest-text"><b translate="no">{roomName(person)}</b><PersonState person={person} /></span>
            {person.streaming && (
              <button type="button" className="vmax-primary" disabled={!canWatch || !person.connected || voice.asked !== null} onClick={() => void voice.watch(person.id)}>
                <MonitorPlay size={15} /> {voice.asked === person.id ? "Asking…" : "Watch"}</button>
            )}
            <label className="vmax-slider"><span>Volume<b>{volume}%</b></span>
              <input type="range" min={0} max={200} step={5} value={volume} aria-label={`Volume of ${roomName(person)}`} onChange={(event) => voice.setVolume(person.id, Number(event.target.value))} /></label>
          </li>
        );
      })}
    </ul>
  );
}

const QUIETEST = -60;

/** How loud the microphone is right now, beside the level that counts as talking. */
function Level({ threshold }: { threshold: number }) {
  const [level, setLevel] = useState(QUIETEST);
  useEffect(() => {
    const timer = window.setInterval(() => void invoke<number>("voice_level").then(setLevel).catch(() => {}), 100);
    return () => window.clearInterval(timer);
  }, []);
  const place = (db: number) => `${Math.max(0, Math.min(100, (1 - db / QUIETEST) * 100))}%`;
  return (
    <div className="vmax-level" role="meter" aria-label="Your microphone" aria-valuemin={QUIETEST} aria-valuemax={0} aria-valuenow={Math.round(Math.max(QUIETEST, level))} data-open={level >= threshold}>
      <span style={{ width: place(level) }} /><i style={{ left: place(threshold) }} />
    </div>
  );
}

/** How the microphone is cleaned up and when it is heard, and how far a stream steps back for voices. */
export function VoiceSettings({ voice, tools, live }: { voice: VoiceRoom; tools: StreamTools; /** The microphone is on. */ live: boolean }) {
  const { options, change } = voice;
  return (
    <div className="vmax-voice-settings">
      {!PHONE && (
        <div className="vmax-row-tight">
          <Check label="Push to talk" hint="Others only hear you while you hold the key." checked={tools.pushToTalk} onChange={tools.setPushToTalk} />
          {tools.pushToTalk && <TalkKey tools={tools} />}
        </div>
      )}
      <Check label="Find my voice automatically" hint="Off: you choose how loud counts as talking." checked={options.threshold === null} onChange={(on) => change({ threshold: on ? null : -45 })} />
      {options.threshold !== null && <>
        <label className="vmax-slider"><span>Heard from<b>{options.threshold} dB</b></span>
          <input type="range" min={QUIETEST} max={-10} step={1} value={options.threshold} onChange={(event) => change({ threshold: Number(event.target.value) })} /></label>
        {live ? <Level threshold={options.threshold} /> : <p className="vmax-status">Join a voice chat to see how loud you are.</p>}
      </>}
      <Check label="Remove background noise" checked={options.noise} onChange={(noise) => change({ noise })} />
      <Check label="Remove echo" hint={PHONE ? "Your phone also does this by itself." : "Keeps your speakers out of your microphone."} checked={options.echo} onChange={(echo) => change({ echo })} />
      <Check label="Even out my volume" checked={options.gain} onChange={(gain) => change({ gain })} />
      <label className="stream-setting"><span>Voice quality</span>
        <select value={options.kbps} onChange={(event) => change({ kbps: Number(event.target.value) })}>
          {VOICE_KBPS.map((kbps) => <option key={kbps} value={kbps}>{kbps} kbps</option>)}
        </select></label>
      <Check label="Lower the stream while someone talks" checked={options.duckOn} onChange={(duckOn) => change({ duckOn })} />
      {options.duckOn && (
        <label className="vmax-slider"><span>Lower it by<b>{options.duck}%</b></span>
          <input type="range" min={50} max={85} step={5} value={options.duck} onChange={(event) => change({ duck: Number(event.target.value) })} /></label>
      )}
    </div>
  );
}

interface VoiceStats {
  kbps: number;
  ducking: boolean;
  people: { id: number; rtt_ms: number | null; relayed: boolean; jitter_ms: number; loss_pct: number }[];
}

/** Voice numbers, for the stream's measurements and the Voice page. */
export function VoiceNumbers({ nameOf }: { nameOf: (id: number) => string }) {
  const [stats, setStats] = useState<VoiceStats | null>(null);
  useEffect(() => {
    const look = () => void invoke<VoiceStats>("voice_stats").then(setStats).catch(() => {});
    look();
    const timer = window.setInterval(look, 2_000);
    return () => window.clearInterval(timer);
  }, []);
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
