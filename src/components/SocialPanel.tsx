import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, FileIcon, Gamepad2, Headphones, HeadphoneOff, Mic, MicOff, MonitorUp, Paperclip, PhoneOff, Send, SlidersHorizontal, X } from "lucide-react";
import { HOST_ID, fileSize, messageParts, personName, startsTurn, transferLabel, type ChatItem } from "../lib/social";
import type { Social } from "../lib/useSocial";
import { hasNativePicker, pickFiles } from "../lib/pickFile";
import { CORNERS, type GameOverlayControl } from "../lib/gameOverlay";
import { keyName, type StreamTools } from "../lib/useStreamTools";
import { keyboardCodeToAtScancode } from "../config/scancodes";
import { SoundDevices } from "./SoundDevices";
import { UserAvatar } from "./UserAvatar";

const PHONE = /Android/i.test(navigator.userAgent);

function MessageText({ text }: { text: string }) {
  return <p>{messageParts(text).map((part, index) => part.link
    ? <a key={index} href={part.text} onClick={(event) => { event.preventDefault(); void openUrl(part.text).catch(() => {}); }}>{part.text}</a>
    : part.text)}</p>;
}

function FileLine({ item, social }: { item: Extract<ChatItem, { kind: "file" }>; social: Social }) {
  const peers = Object.entries(item.sent);
  return (
    <div className="vmax-chat-file">
      {item.preview ? <img src={item.preview} alt="" /> : <FileIcon size={18} aria-hidden="true" />}
      <span className="min-w-0 flex-1">
        <b>{item.file}</b>
        <small>{fileSize(item.size)}{!item.mine && item.got !== null && ` · ${item.got === "done" ? "Saved in Downloads › Desklasso" : transferLabel(item.got, item.size)}`}</small>
        {peers.map(([peer, sent]) => (
          <small key={peer} className="flex items-center gap-1.5">{personName(social.people, Number(peer))} · {transferLabel(sent, item.size)}
            {typeof sent === "number" && <button type="button" aria-label="Stop sending" onClick={() => void social.cancel(Number(peer), item.id)}><X size={13} /></button>}
          </small>
        ))}
      </span>
      {!item.mine && item.got === null && <>
        <button type="button" className="vmax-icon-button" aria-label={`Save ${item.file}`} title="Save" onClick={() => void social.answer(item.from, item.id, true)}><Download size={15} /></button>
        <button type="button" className="vmax-icon-button" aria-label={`Decline ${item.file}`} title="Decline" onClick={() => void social.answer(item.from, item.id, false)}><X size={15} /></button>
      </>}
      {!item.mine && typeof item.got === "number" && (
        <button type="button" className="vmax-icon-button" aria-label="Stop" title="Stop" onClick={() => void social.cancel(item.from, item.id)}><X size={15} /></button>
      )}
    </div>
  );
}

function Check({ label, hint, checked, onChange }: { label: string; hint?: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return <label className="vmax-check"><input type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} /><span>{label}{hint && <small>{hint}</small>}</span></label>;
}

/** Shows the talk key; after a click the next key pressed becomes it. */
function TalkKey({ tools }: { tools: StreamTools }) {
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!asking) return;
    const choose = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopImmediatePropagation();
      setAsking(false);
      if (event.code !== "Escape" && keyboardCodeToAtScancode(event.code) !== null) tools.setTalkKey(event.code);
    };
    window.addEventListener("keydown", choose, true);
    return () => window.removeEventListener("keydown", choose, true);
  }, [asking, tools]);
  return <button type="button" className="vmax-secondary" aria-pressed={asking} onClick={() => setAsking(!asking)}>{asking ? "Press a key" : keyName(tools.talkKey)}</button>;
}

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
export function SocialPanel({ social, overlay, tools, onClose }: { social: Social; overlay: GameOverlayControl; tools: StreamTools; onClose?: () => void }) {
  const [text, setText] = useState("");
  const [open, setOpen] = useState<"options" | "games" | null>(null);
  const options = open === "options";
  const list = useRef<HTMLUListElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const { voice, setVoice, setVisible, items, people, me } = social;
  const others = people.filter((person) => person.voice && person.id !== me);
  const alone = !people.some((person) => person.id !== me && person.social);

  useEffect(() => {
    setVisible(true);
    return () => setVisible(false);
  }, [setVisible]);
  useEffect(() => { list.current?.scrollTo({ top: list.current.scrollHeight }); }, [items.length]);

  return (
    <section className="vmax-social" aria-label="Chat and voice">
      <header>
        <div className="vmax-chip-row">
          {voice.joined ? <>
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
          {/* A phone picks its own microphone and speaker, so there it only has volumes. */}
          {(!PHONE || (voice.joined && others.length > 0)) && (
            <button type="button" className="vmax-icon-button" aria-label="Voice and sharing options" title="Voice and sharing options" aria-expanded={options} aria-pressed={options}
              onClick={() => setOpen(options ? null : "options")}><SlidersHorizontal size={16} /></button>
          )}
          <button type="button" className="vmax-icon-button" aria-label="Games" title="Games on the host" aria-expanded={open === "games"} aria-pressed={open === "games"}
            onClick={() => setOpen(open === "games" ? null : "games")}><Gamepad2 size={16} /></button>
          {!PHONE && (
            <button type="button" className="vmax-icon-button" aria-label="Game overlay" title="Game overlay: voices, messages and ping over your game (Ctrl+Shift+O, or F8 to hide everything)" aria-pressed={overlay.on}
              onClick={overlay.toggle}><MonitorUp size={16} /></button>
          )}
        </div>
        {onClose && <button type="button" className="vmax-icon-button" aria-label="Close chat" onClick={onClose}><X size={16} /></button>}
      </header>
      {open === "games" && <Games social={social} tools={tools} />}
      {options && (
        <div className="vmax-voice-options" role="group" aria-label="Voice and sharing options">
          {!PHONE && <>
            <Check label="Shared clipboard" hint="Text and pictures you copy go to the others in the stream." checked={tools.clipboard} onChange={tools.setClipboard} />
            <SoundDevices />
            <div className="vmax-row-tight">
              <Check label="Push to talk" checked={tools.pushToTalk} onChange={tools.setPushToTalk} />
              {tools.pushToTalk && <TalkKey tools={tools} />}
            </div>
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
          {voice.joined && others.map((person) => (
            <label key={person.id} className="vmax-slider">
              <span>{personName(people, person.id)}<b>{social.volumes[person.id] ?? 100}%</b></span>
              <input type="range" min={0} max={200} step={5} value={social.volumes[person.id] ?? 100}
                onChange={(event) => social.setVolume(person.id, Number(event.target.value))} />
            </label>
          ))}
        </div>
      )}
      <ul className="vmax-people" aria-label="People" translate="no">
        {people.map((person) => (
          <li key={person.id} data-voice={person.voice} data-speaking={social.speaking.has(person.id)}
            title={person.social ? undefined : "Needs a newer Desklasso to chat"}>
            <UserAvatar name={personName(people, person.id)} avatar={person.id === me ? social.myAvatar : person.profile?.avatar} size="sm" />
            {person.voice && (person.muted ? <MicOff size={12} aria-label="muted" /> : <Mic size={12} aria-label="in voice" />)}
            {person.id === me ? "You" : personName(people, person.id)}{person.id === HOST_ID && person.id !== me && " (host)"}
          </li>
        ))}
      </ul>
      <ul ref={list} className="vmax-chat" aria-label="Messages" aria-live="polite">
        {items.length === 0 && <li className="vmax-status">{alone ? "Nobody else is here yet." : "Say hi, or drop or paste a file."}</li>}
        {items.map((item, index) => (
          <li key={item.key} data-mine={item.mine} translate="no">
            {startsTurn(items, index) && (
              <small className="vmax-chat-who"><UserAvatar name={item.name} avatar={item.avatar} size="sm" /><b>{item.name}</b> <time dateTime={new Date(item.at).toISOString()}>{new Date(item.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time></small>
            )}
            {item.kind === "text" ? <MessageText text={item.text} /> : <FileLine item={item} social={social} />}
          </li>
        ))}
      </ul>
      {social.error && <p className="vmax-error" role="alert">{social.error}</p>}
      <form onPaste={(event) => {
        // Windows blocks drops from Explorer while Desklasso runs as administrator; pasting works.
        const files = [...event.clipboardData.files];
        if (!files.length || alone) return;
        event.preventDefault();
        void social.offer(files);
      }} onSubmit={(event) => {
        event.preventDefault();
        if (text.trim()) void social.say(text).then((sent) => { if (sent) setText(""); });
      }}>
        <input ref={picker} type="file" multiple hidden onChange={(event) => {
          const input = event.target;
          void social.offer(input.files).finally(() => { input.value = ""; });
        }} />
        <button type="button" className="vmax-icon-button" aria-label="Send a file" title="Send a file" disabled={alone} onClick={() => {
          // Read piece by piece: a shared file can be 1 GB.
          if (hasNativePicker()) void social.offer(pickFiles("any", true));
          else picker.current?.click();
        }}><Paperclip size={16} /></button>
        <input aria-label="Message" placeholder="Message" value={text} maxLength={1000} disabled={alone} onChange={(event) => setText(event.target.value)} />
        <button type="submit" className="vmax-icon-button" aria-label="Send" disabled={alone || !text.trim()}><Send size={16} /></button>
      </form>
    </section>
  );
}
