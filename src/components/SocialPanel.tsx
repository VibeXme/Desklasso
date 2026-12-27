import { useEffect, useState } from "react";
import { Gamepad2, Headphones, HeadphoneOff, Mic, MicOff, MonitorUp, PhoneOff, SlidersHorizontal, X } from "lucide-react";
import { HOST_ID, personName } from "../lib/social";
import type { Social } from "../lib/useSocial";
import { Check } from "./TalkKey";
import { RoomPeople, VoiceButtons, VoiceSettings } from "./VoiceParts";
import { CORNERS, type GameOverlayControl } from "../lib/gameOverlay";
import type { StreamTools } from "../lib/useStreamTools";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { roomName } from "../lib/voiceRoom";
import { SoundDevices } from "./SoundDevices";
import { ChatView } from "./ChatView";
import { UserAvatar } from "./UserAvatar";

const PHONE = /Android/i.test(navigator.userAgent);

function Games({ social, tools }: { social: Social; tools: StreamTools }) {
  const [started, setStarted] = useState<number | null>(null);
  const host = social.me === HOST_ID;
  const { games, askGames } = social;
  useEffect(() => { void askGames(); }, [askGames]);
  return (
    <div className="vmax-voice-options" role="group" aria-label="Games">
      {host && <Check label="Guests can start these games" checked={tools.shareGames} onChange={tools.setShareGames} />}
      {!games ? <p className="vmax-status">Looking for games…</p>
        : !games.on ? <p className="vmax-status">The host does not share games.</p>
        : games.list.length === 0 ? <p className="vmax-status">No Steam or Epic games found.</p> : (
          <ul className="vmax-games" translate="no">
            {games.list.map((game) => (
              <li key={game.id}><button type="button" className="vmax-secondary" disabled={started === game.id} onClick={() => {
                // One press is one game; a launcher takes seconds to show anything.
                setStarted(game.id);
                window.setTimeout(() => setStarted(null), 5000);
                void social.startGame(game);
              }}><Gamepad2 size={15} />{game.name}</button></li>
            ))}
          </ul>
        )}
    </div>
  );
}

/** Voice, chat and files for everyone in the stream. */
export function SocialPanel({ social, overlay, tools, room, onClose }: { social: Social; overlay: GameOverlayControl; tools: StreamTools; /** Takes the place of the stream's own voice while it is on. */ room: VoiceRoom; onClose?: () => void }) {
  const [open, setOpen] = useState<"options" | "games" | null>(null);
  const options = open === "options";
  const { voice, setVoice, people, me } = social;
  const others = people.filter((person) => person.voice && person.id !== me);
  // Whoever is in the voice chat already has a line there. The two lists only share names.
  const talking = new Set(room.room?.people.map(roomName));
  const listed = room.room ? people.filter((person) => person.id !== me && !talking.has(personName(people, person.id))) : people;

  return (
    <section className="vmax-social" aria-label="Chat and voice">
      <header>
        <h2>{room.room || voice.joined ? "Voice and chat" : "Chat"}</h2>
        <div className="vmax-social-tools">
          <button type="button" className="vmax-icon-button" aria-label="Voice and sharing options" title="Voice and sharing options" aria-expanded={options} aria-pressed={options}
            onClick={() => setOpen(options ? null : "options")}><SlidersHorizontal size={16} /></button>
          <button type="button" className="vmax-icon-button" aria-label="Games" title="Games on the host" aria-expanded={open === "games"} aria-pressed={open === "games"}
            onClick={() => setOpen(open === "games" ? null : "games")}><Gamepad2 size={16} /></button>
          {!PHONE && (
            <button type="button" className="vmax-icon-button" aria-label="Game overlay" title="Game overlay: voices, messages and ping over your game (Ctrl+Shift+O, or F8 to hide everything)" aria-pressed={overlay.on}
              onClick={overlay.toggle}><MonitorUp size={16} /></button>
          )}
          {onClose && <button type="button" className="vmax-icon-button" aria-label="Close chat" title="Close" onClick={onClose}><X size={16} /></button>}
        </div>
      </header>
      {open === "games" && <Games social={social} tools={tools} />}
      {options && (
        <div className="vmax-voice-options" role="group" aria-label="Voice and sharing options">
          <Check label="Shared clipboard" hint={PHONE ? "Text you copy goes to the others in the stream." : "Text and pictures you copy go to the others in the stream."} checked={tools.clipboard} onChange={tools.setClipboard} />
          {/* A phone picks its own microphone and speaker. */}
          {!PHONE && <>
            <SoundDevices />
            {overlay.on && <>
              <label className="stream-setting"><span>Overlay</span>
                <select value={overlay.options.corner} onChange={(event) => overlay.change({ corner: event.target.value as typeof overlay.options.corner })}>
                  {CORNERS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
                </select></label>
              <label className="vmax-slider"><span>Overlay size<b>{overlay.options.size}%</b></span>
                <input type="range" min={70} max={160} step={10} value={overlay.options.size} onChange={(event) => overlay.change({ size: Number(event.target.value) })} /></label>
              <div className="vmax-chip-row">
                <Check label="FPS and ping" hint="F6" checked={overlay.options.stats} onChange={(stats) => overlay.change({ stats })} />
                <Check label="Voices" hint="F7" checked={overlay.options.voices} onChange={(voices) => overlay.change({ voices })} />
                <Check label="Messages" checked={overlay.options.messages} onChange={(messages) => overlay.change({ messages })} />
              </div>
            </>}
          </>}
          <VoiceSettings voice={room} tools={tools} live={voice.joined || !!room.room} />
          {voice.joined && others.map((person) => (
            <label key={person.id} className="vmax-slider">
              <span>{personName(people, person.id)}<b>{social.volumes[person.id] ?? 100}%</b></span>
              <input type="range" min={0} max={200} step={5} value={social.volumes[person.id] ?? 100}
                onChange={(event) => social.setVolume(person.id, Number(event.target.value))} />
            </label>
          ))}
        </div>
      )}
      <RoomPeople voice={room} />
      <div className="vmax-voice-controls" role="group" aria-label="Voice">
        {room.room ? <VoiceButtons voice={room} /> : voice.joined ? <>
          <button type="button" className="vmax-icon-button" aria-pressed={voice.muted} aria-label={voice.muted ? "Unmute" : "Mute"} title={voice.muted ? "Unmute" : "Mute"}
            onClick={() => void setVoice({ ...voice, muted: !voice.muted })}>{voice.muted || voice.deafened ? <MicOff size={16} /> : <Mic size={16} />}</button>
          <button type="button" className="vmax-icon-button" aria-pressed={voice.deafened} aria-label={voice.deafened ? "Hear others" : "Deafen"} title={voice.deafened ? "Hear others" : "Deafen"}
            onClick={() => void setVoice({ ...voice, deafened: !voice.deafened })}>{voice.deafened ? <HeadphoneOff size={16} /> : <Headphones size={16} />}</button>
          <button type="button" className="vmax-icon-button vmax-danger-button" aria-label="Leave voice" title="Leave voice" disabled={social.voiceBusy}
            onClick={() => void setVoice({ joined: false, muted: false, deafened: false })}><PhoneOff size={16} /></button>
        </> : (
          <button type="button" className="vmax-secondary" disabled={social.voiceBusy} title="Headphones stop echo"
            onClick={() => void setVoice({ joined: true, muted: false, deafened: false })}><Mic size={15} /> Join voice</button>
        )}
      </div>
      {listed.length > 0 && <ul className="vmax-people" aria-label="People" translate="no">
        {listed.map((person) => (
          <li key={person.id} data-voice={person.voice} data-speaking={social.speaking.has(person.id)}
            title={person.social ? undefined : "Needs a newer Desklasso to chat"}>
            <UserAvatar name={personName(people, person.id)} avatar={person.id === me ? social.myAvatar : person.profile?.avatar} size="sm" />
            {person.voice && (person.muted ? <MicOff size={12} aria-label="muted" /> : <Mic size={12} aria-label="in voice" />)}
            {person.id === me ? "You" : personName(people, person.id)}{person.id === HOST_ID && person.id !== me && " (host)"}
          </li>
        ))}
      </ul>}
      {room.error && <p className="vmax-error" role="alert">{room.error}</p>}
      <ChatView social={social} />
    </section>
  );
}
