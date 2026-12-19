import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, FileIcon, Headphones, HeadphoneOff, Mic, MicOff, MonitorUp, Paperclip, PhoneOff, Send, SlidersHorizontal, X } from "lucide-react";
import { HOST_ID, fileSize, messageParts, personName, startsTurn, transferLabel, type ChatItem } from "../lib/social";
import type { Social } from "../lib/useSocial";
import { hasNativePicker, pickFiles } from "../lib/pickFile";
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
      <FileIcon size={18} aria-hidden="true" />
      <span className="min-w-0 flex-1">
        <b>{item.file}</b>
        <small>{fileSize(item.size)}{!item.mine && item.got !== null && ` · ${item.got === "done" ? "Saved in Downloads › VmaX" : transferLabel(item.got, item.size)}`}</small>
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

/** Voice, chat and files for everyone in the stream. */
export function SocialPanel({ social, overlay, onClose }: { social: Social; overlay: { on: boolean; toggle: () => void }; onClose?: () => void }) {
  const [text, setText] = useState("");
  const [options, setOptions] = useState(false);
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
            <button type="button" className="vmax-icon-button" aria-label="Voice settings" title="Voice settings" aria-expanded={options} aria-pressed={options}
              onClick={() => setOptions(!options)}><SlidersHorizontal size={16} /></button>
          )}
          {!PHONE && (
            <button type="button" className="vmax-icon-button" aria-label="Game overlay" title="Game overlay: voices, messages and ping over your game" aria-pressed={overlay.on}
              onClick={overlay.toggle}><MonitorUp size={16} /></button>
          )}
        </div>
        {onClose && <button type="button" className="vmax-icon-button" aria-label="Close chat" onClick={onClose}><X size={16} /></button>}
      </header>
      {options && (
        <div className="vmax-voice-options" role="group" aria-label="Voice settings">
          {!PHONE && <SoundDevices />}
          {voice.joined && others.map((person) => (
            <label key={person.id} className="vmax-slider">
              <span>{personName(people, person.id)}<b>{social.volumes[person.id] ?? 100}%</b></span>
              <input type="range" min={0} max={200} step={5} value={social.volumes[person.id] ?? 100}
                onChange={(event) => social.setVolume(person.id, Number(event.target.value))} />
            </label>
          ))}
        </div>
      )}
      <ul className="vmax-people" aria-label="People">
        {people.map((person) => (
          <li key={person.id} data-voice={person.voice} data-speaking={social.speaking.has(person.id)}
            title={person.social ? undefined : "Needs a newer VmaX to chat"}>
            <UserAvatar name={personName(people, person.id)} avatar={person.id === me ? social.myAvatar : person.profile?.avatar} size="sm" />
            {person.voice && (person.muted ? <MicOff size={12} aria-label="muted" /> : <Mic size={12} aria-label="in voice" />)}
            {person.id === me ? "You" : personName(people, person.id)}{person.id === HOST_ID && person.id !== me && " (host)"}
          </li>
        ))}
      </ul>
      <ul ref={list} className="vmax-chat" aria-label="Messages" aria-live="polite">
        {items.length === 0 && <li className="vmax-status">{alone ? "Nobody else is here yet." : "Say hi or send a file."}</li>}
        {items.map((item, index) => (
          <li key={item.key} data-mine={item.mine}>
            {startsTurn(items, index) && (
              <small className="vmax-chat-who"><UserAvatar name={item.name} avatar={item.avatar} size="sm" /><b>{item.name}</b> <time dateTime={new Date(item.at).toISOString()}>{new Date(item.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time></small>
            )}
            {item.kind === "text" ? <MessageText text={item.text} /> : <FileLine item={item} social={social} />}
          </li>
        ))}
      </ul>
      {social.error && <p className="vmax-error" role="alert">{social.error}</p>}
      <form onSubmit={(event) => {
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
