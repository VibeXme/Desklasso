import { useEffect, useRef, useState } from "react";
import { Download, FileIcon, Headphones, HeadphoneOff, Mic, MicOff, Paperclip, PhoneOff, Send, X } from "lucide-react";
import { HOST_ID, fileSize, personName, transferLabel, type ChatItem } from "../lib/social";
import type { Social } from "../lib/useSocial";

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
export function SocialPanel({ social, onClose }: { social: Social; onClose?: () => void }) {
  const [text, setText] = useState("");
  const list = useRef<HTMLUListElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const { voice, setVoice, setVisible, items, people, me } = social;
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
        </div>
        {onClose && <button type="button" className="vmax-icon-button" aria-label="Close chat" onClick={onClose}><X size={16} /></button>}
      </header>
      <ul className="vmax-people" aria-label="People">
        {people.map((person) => (
          <li key={person.id} data-voice={person.voice} data-speaking={social.speaking.has(person.id)}
            title={person.social ? undefined : "Needs a newer VmaX to chat"}>
            {person.voice && (person.muted ? <MicOff size={12} aria-label="muted" /> : <Mic size={12} aria-label="in voice" />)}
            {person.id === me ? "You" : personName(people, person.id)}{person.id === HOST_ID && person.id !== me && " (host)"}
          </li>
        ))}
      </ul>
      <ul ref={list} className="vmax-chat" aria-label="Messages" aria-live="polite">
        {items.length === 0 && <li className="vmax-status">{alone ? "Nobody else is here yet." : "Say hi or send a file."}</li>}
        {items.map((item) => (
          <li key={item.key} data-mine={item.mine}>
            {!item.mine && <small>{item.name}</small>}
            {item.kind === "text" ? <p>{item.text}</p> : <FileLine item={item} social={social} />}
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
        <button type="button" className="vmax-icon-button" aria-label="Send a file" title="Send a file" disabled={alone} onClick={() => picker.current?.click()}><Paperclip size={16} /></button>
        <input aria-label="Message" placeholder="Message" value={text} maxLength={1000} disabled={alone} onChange={(event) => setText(event.target.value)} />
        <button type="submit" className="vmax-icon-button" aria-label="Send" disabled={alone || !text.trim()}><Send size={16} /></button>
      </form>
    </section>
  );
}
