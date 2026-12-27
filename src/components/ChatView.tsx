import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Copy, Download, FileIcon, Paperclip, Reply, Send, SmilePlus, X } from "lucide-react";
import { REACTIONS, TYPING_MS, fileSize, personName, startsTurn, transferLabel, type ChatItem } from "../lib/social";
import { blocks, highlight, mentions, type Inline } from "../lib/markdown";
import { hasNativePicker, pickFiles } from "../lib/pickFile";
import type { Social } from "../lib/useSocial";
import { openMenu } from "./ContextMenu";
import { UserAvatar } from "./UserAvatar";

function Words({ parts }: { parts: Inline[] }) {
  return parts.map((part, index) => {
    switch (part.kind) {
      case "text": return part.text;
      case "code": return <code key={index}>{part.text}</code>;
      case "mention": return <mark key={index}>{part.text}</mark>;
      case "link": return <a key={index} href={part.text} onClick={(event) => { event.preventDefault(); void openUrl(part.text).catch(() => {}); }}>{part.text}</a>;
      case "bold": return <strong key={index}><Words parts={part.parts} /></strong>;
      case "italic": return <em key={index}><Words parts={part.parts} /></em>;
      case "strike": return <s key={index}><Words parts={part.parts} /></s>;
    }
  });
}

function MessageText({ text, me }: { text: string; me: string | null }) {
  return blocks(text, me).map((block, index) => block.kind === "code" ? (
    <pre key={index} data-language={block.language || undefined}><code>{highlight(block.text, block.language).map((token, index) => token.kind === "plain" ? token.text : <span key={index} data-token={token.kind}>{token.text}</span>)}</code></pre>
  ) : block.kind === "quote" ? <blockquote key={index}><Words parts={block.parts} /></blockquote> : <p key={index}><Words parts={block.parts} /></p>);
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

const shorten = (text: string) => text.length > 80 ? `${text.slice(0, 80)}…` : text;
const summary = (item: ChatItem | undefined) => !item ? "An earlier message" : `${item.name}: ${shorten(item.kind === "text" ? item.text : item.file)}`;

/** Who writes right now. */
function Writing({ social }: { social: Social }) {
  const [now, setNow] = useState(Date.now);
  const { writing, people } = social;
  const last = Math.max(0, ...Object.values(writing));
  useEffect(() => {
    setNow(Date.now());
    if (last + TYPING_MS <= Date.now()) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    const end = window.setTimeout(() => window.clearInterval(timer), last + TYPING_MS + 1_100 - Date.now());
    return () => { window.clearInterval(timer); window.clearTimeout(end); };
  }, [last]);
  const names = Object.entries(writing).filter(([id, at]) => now - at < TYPING_MS && people.some((person) => person.id === Number(id))).map(([id]) => personName(people, Number(id)));
  return <p className="vmax-chat-writing" aria-live="polite">{names.length === 0 ? "" : names.length === 1 ? `${names[0]} is writing…` : `${names.length} people are writing…`}</p>;
}

/** The messages, and where to write one. For a stream and for a voice chat. */
export function ChatView({ social }: { social: Social }) {
  const [text, setText] = useState("");
  const [reply, setReply] = useState<ChatItem | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const { items, people, me, setVisible } = social;
  const alone = !people.some((person) => person.id !== me && person.social);
  useEffect(() => {
    setVisible(true);
    return () => setVisible(false);
  }, [setVisible]);
  useEffect(() => { list.current?.scrollTo({ top: list.current.scrollHeight }); }, [items.length]);
  useEffect(() => {
    const box = field.current;
    if (!box) return;
    box.style.height = "auto";
    box.style.height = `${Math.min(box.scrollHeight + 2, 160)}px`;
  }, [text]);

  const send = () => {
    if (!text.trim()) return;
    void social.say(text, reply?.id ?? null).then((sent) => { if (sent) { setText(""); setReply(null); } });
  };
  const answer = (item: ChatItem) => { setReply(item); field.current?.focus(); };
  const actions = (item: ChatItem) => [
    ...item.id ? [
      { label: "React", icon: <SmilePlus size={15} />, items: REACTIONS.map((emoji) => ({ label: emoji, checked: item.reactions?.[emoji]?.includes(me ?? -1) ?? false, run: () => void social.sign(item.id, emoji) })) },
      { label: "Reply", icon: <Reply size={15} />, disabled: alone, run: () => answer(item) },
    ] : [],
    { label: item.kind === "text" ? "Copy text" : "Copy file name", icon: <Copy size={15} />, run: () => void navigator.clipboard.writeText(item.kind === "text" ? item.text : item.file).catch(() => {}) },
  ];

  return <>
    <ul ref={list} className="vmax-chat" aria-label="Messages" aria-live="polite">
      {items.length === 0 && <li className="vmax-status">{alone ? "Nobody else is here yet." : "Say hi, or drop or paste a file."}</li>}
      {items.map((item, index) => (
        <li key={item.key} data-mine={item.mine} data-mentioned={!item.mine && item.kind === "text" && mentions(item.text, social.myName)} translate="no" onContextMenu={(event) => openMenu(event, actions(item))}>
          {startsTurn(items, index) && (
            <small className="vmax-chat-who"><UserAvatar name={item.name} avatar={item.avatar} size="sm" /><b>{item.name}</b> <time dateTime={new Date(item.at).toISOString()}>{new Date(item.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time></small>
          )}
          {item.kind === "text" && item.reply ? <small className="vmax-chat-reply"><Reply size={12} aria-hidden="true" /> {summary(items.find((other) => other.id === item.reply))}</small> : null}
          <div className="vmax-chat-body">{item.kind === "text" ? <MessageText text={item.text} me={social.myName} /> : <FileLine item={item} social={social} />}</div>
          {item.reactions && Object.keys(item.reactions).length > 0 && (
            <div className="vmax-chat-signs">{Object.entries(item.reactions).map(([emoji, who]) => (
              <button key={emoji} type="button" aria-pressed={who.includes(me ?? -1)} title={who.map((id) => id === me ? "You" : personName(people, id)).join(", ")} onClick={() => void social.sign(item.id, emoji)}>{emoji} {who.length}</button>
            ))}</div>
          )}
          {!!item.id && !alone && (
            <span className="vmax-chat-tools">
              <button type="button" aria-label="React" title="React" onClick={(event) => openMenu(event, REACTIONS.map((emoji) => ({ label: emoji, run: () => void social.sign(item.id, emoji) })))}><SmilePlus size={14} /></button>
              <button type="button" aria-label="Reply" title="Reply" onClick={() => answer(item)}><Reply size={14} /></button>
            </span>
          )}
        </li>
      ))}
    </ul>
    <Writing social={social} />
    {social.error && <p className="vmax-error" role="alert">{social.error}</p>}
    {reply && <p className="vmax-chat-replying"><Reply size={13} aria-hidden="true" /><span translate="no">{summary(reply)}</span><button type="button" aria-label="Do not reply to this" onClick={() => setReply(null)}><X size={13} /></button></p>}
    <form className="vmax-chat-form" onPaste={(event) => {
      // Windows blocks drops from Explorer while Desklasso runs as administrator; pasting works.
      const files = [...event.clipboardData.files];
      if (!files.length || alone) return;
      event.preventDefault();
      void social.offer(files);
    }} onSubmit={(event) => { event.preventDefault(); send(); }}>
      <input ref={picker} type="file" multiple hidden onChange={(event) => {
        const input = event.target;
        void social.offer(input.files).finally(() => { input.value = ""; });
      }} />
      <button type="button" className="vmax-icon-button" aria-label="Send a file" title="Send a file" disabled={alone} onClick={() => {
        // Read piece by piece: a shared file can be 1 GB.
        if (hasNativePicker()) void social.offer(pickFiles("any", true));
        else picker.current?.click();
      }}><Paperclip size={16} /></button>
      <textarea ref={field} rows={1} aria-label="Message" placeholder={alone ? "Nobody to write to yet" : "Message"} title="**bold**, *italic*, `code`, ```code block```. Shift+Enter for a new line." value={text} maxLength={social.room ? 1_800 : 1_000} disabled={alone}
        onChange={(event) => { setText(event.target.value); if (event.target.value.trim()) social.typing(); }}
        onKeyDown={(event) => {
          if (event.key === "Escape" && reply) { event.stopPropagation(); setReply(null); }
          if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
          event.preventDefault();
          send();
        }} />
      <button type="submit" className="vmax-icon-button" aria-label="Send" disabled={alone || !text.trim()}><Send size={16} /></button>
    </form>
  </>;
}
