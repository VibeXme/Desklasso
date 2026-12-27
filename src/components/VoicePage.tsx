import { useEffect, useState, type MouseEvent } from "react";
import { AudioLines, ChevronDown, Copy, Hash, LayoutGrid, Maximize, Mic, PhoneCall, ScanLine, Volume2 } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import type { Friend, Profile } from "../lib/friends";
import { readInvite, webInvite } from "../lib/inviteLink";
import { MAX_ROOM, isRoomLink, roomName, sameRoom, type RoomPerson } from "../lib/voiceRoom";
import { useSaved } from "../lib/saved";
import type { Social } from "../lib/useSocial";
import type { StreamTools } from "../lib/useStreamTools";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { ChatView } from "./ChatView";
import { SoundDevices } from "./SoundDevices";
import { Check } from "./TalkKey";
import { UserAvatar } from "./UserAvatar";
import { VoiceDetails, VoiceSettings, type VoiceStats } from "./VoiceParts";
import { CallTime, VoiceDock, VoiceStage } from "./VoiceStage";

const PHONE = /Android/i.test(navigator.userAgent);

interface VoicePageProps {
  voice: VoiceRoom;
  stats: VoiceStats | null;
  /** The text chat of the voice chat. */
  chat: Social;
  tab: "stage" | "chat";
  onTab: (tab: "stage" | "chat") => void;
  onPerson: (event: MouseEvent<HTMLElement>, person: RoomPerson | null) => void;
  tools: StreamTools;
  profile: Profile | null;
  friends: Friend[];
  /** The name others see when nobody is signed in. */
  guestName: string;
  onGuestName: (name: string) => void;
  /** Friends see this voice chat and can join it. */
  open: boolean;
  onOpen: (open: boolean) => void;
  /** Null where this device can't share its screen. */
  sharing: { on: boolean; busy: boolean; start: () => void; stop: () => void } | null;
  /** No other stream is running here. */
  canWatch: boolean;
  onScan: () => void;
  onCall: (friend: Friend) => Promise<void>;
  /** A call rings right now. */
  calling: boolean;
}

export function VoicePage({ voice, stats, chat, tab, onTab, onPerson, tools, profile, friends, guestName, onGuestName, open, onOpen, sharing, canWatch, onScan, onCall, calling }: VoicePageProps) {
  const { room, busy } = voice;
  const [link, setLink] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [called, setCalled] = useState<string | null>(null);
  useEffect(() => { setNote(null); }, [room === null]);
  const [settings, setSettings] = useState(false);
  const [spotlight, setSpotlight] = useSaved("vmax.spotlight", false);
  const settingsPanel = (
    <div className="vmax-glass-card vmax-voice-panel">
      {!PHONE && <section><h3>Devices</h3><SoundDevices /></section>}
      <VoiceSettings voice={voice} tools={tools} live={!!room} />
    </div>
  );
  const accepted = friends.filter((friend) => friend.status === "accepted");
  // One's own voice chat is not news.
  const talking = accepted.filter((friend) => friend.voice && !sameRoom(friend.voice, room?.link));
  const reachable = accepted.filter((friend) => friend.online && friend.canVoice);

  function joinLink() {
    const target = readInvite(link);
    if (!isRoomLink(target)) {
      setNote("This is not a voice chat link. Stream invites go on the Connect page.");
      return;
    }
    setNote(null);
    void voice.join(target).then((joined) => { if (joined) setLink(""); });
  }

  const address = room ? webInvite(room.link) : "";
  const copy = () => void navigator.clipboard.writeText(address)
    .then(() => setNote("Link copied. Anyone who has it can join while someone is here."), () => setNote("Select the link and copy it manually."));

  return (
    <>
      <header className="vmax-home vmax-call-head">
        <div><p className="vmax-kicker">{room ? <><span className="vmax-live-dot" data-live="true" aria-hidden="true" /> Connected</> : "Voice"}</p>
          <h1>Voice chat</h1>
          {room ? <p>{room.people.length + 1} of {MAX_ROOM} people · <CallTime since={voice.since} /></p>
            : <p>Talk any time, with or without a stream. Up to {MAX_ROOM} people, connected directly to each other.</p>}</div>
        {room && <div className="vmax-chip-row">
          {tab === "stage" && room.people.some((person) => person.streaming) && (
            <button type="button" className="vmax-icon-button" aria-pressed={spotlight} aria-label="Make the shared screen big" title={spotlight ? "Same size for everyone" : "Make the shared screen big"} onClick={() => setSpotlight(!spotlight)}>{spotlight ? <LayoutGrid size={16} /> : <Maximize size={16} />}</button>
          )}
          <div className="vmax-switch vmax-switch-small" role="group" aria-label="What to show">
            <button type="button" aria-pressed={tab === "stage"} onClick={() => onTab("stage")}><Volume2 size={15} /> Stage</button>
            <button type="button" aria-pressed={tab === "chat"} onClick={() => onTab("chat")}><Hash size={15} /> Chat{chat.unread > 0 && ` (${chat.unread})`}</button>
          </div>
        </div>}
      </header>
      {voice.error && <p className="vmax-error" role="alert">{voice.error}</p>}
      {note && <p className="vmax-status" role="status">{note}</p>}

      {room && tab === "chat" ? <section className="vmax-social vmax-room-chat" aria-label="Chat"><ChatView social={chat} /></section> : room ? <>
        <VoiceStage voice={voice} stats={stats} sharing={!!sharing?.on} canWatch={canWatch} spotlight={spotlight} onPerson={onPerson} onInvite={copy} />
        <VoiceDock voice={voice} sharing={sharing} settings={settings} onSettings={() => setSettings(!settings)} />
        {settings && settingsPanel}
        <section className="vmax-glass-card vmax-invite" aria-label="Invite to the voice chat">
          <div className="vmax-qr"><QRCodeSVG value={address} size={104} level="L" /></div>
          <div className="vmax-form">
            <p className="vmax-section-label">Invite</p>
            <div className="vmax-field-row"><input aria-label="Voice chat link" readOnly value={address} onFocus={(event) => event.currentTarget.select()} />
              <button type="button" className="vmax-primary" onClick={copy}><Copy size={16} /> Copy</button></div>
            {voice.mine && profile && <Check label="My friends can see and join this" checked={open} onChange={onOpen} />}
          </div>
        </section>
      </> : (
        <section className="vmax-lounge" aria-label="Start or join">
          <div className="vmax-glass-card vmax-lounge-start">
            <span className="vmax-lounge-mark" aria-hidden="true"><AudioLines size={30} /></span>
            <h2>Start a voice chat</h2>
            <p>Send the link to whoever should come. {sharing ? "You can share your screen at any time." : "You can watch when someone shares a screen."}</p>
            {!profile && <input aria-label="Your name" value={guestName} maxLength={32} placeholder="Your name" onChange={(event) => onGuestName(event.target.value)} />}
            <button type="button" className="vmax-primary" disabled={busy} onClick={() => void voice.join()}><Mic size={16} /> {busy ? "Connecting…" : "Start talking"}</button>
          </div>
          <form className="vmax-glass-card vmax-form" aria-label="Join a voice chat" onSubmit={(event) => { event.preventDefault(); joinLink(); }}>
            <h2>Join with a link</h2>
            <p className="vmax-status">Paste what a friend sent you, or scan their code.</p>
            <input aria-label="Voice chat link" value={link} onChange={(event) => setLink(event.target.value)} placeholder="Voice chat link" inputMode="url" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy} />
            <div className="vmax-chip-row">
              <button type="submit" className="vmax-secondary" disabled={busy || !link.trim()}>Join</button>
              <button type="button" className="vmax-secondary" disabled={busy} onClick={onScan}><ScanLine size={16} /> Scan QR</button>
            </div>
          </form>
        </section>
      )}

      {tab === "stage" && talking.length > 0 && (
        <section className="vmax-glass-card" aria-label="Friends in voice">
          <h2 className="vmax-section-label">Friends in voice</h2>
          <div className="vmax-list">{talking.map((friend) => (
            <div className="vmax-computer" key={friend.uid}>
              <UserAvatar name={friend.name} avatar={friend.avatar} />
              <div><strong translate="no">{friend.name}</strong><small>In voice</small></div>
              <button type="button" className="vmax-primary" disabled={busy} onClick={() => void voice.join(friend.voice!)}>Join</button>
            </div>
          ))}</div>
        </section>
      )}
      {tab === "stage" && room && profile && reachable.length > 0 && (
        <section className="vmax-glass-card" aria-label="Call a friend">
          <h2 className="vmax-section-label">Call a friend</h2>
          <div className="vmax-list">{reachable.map((friend) => (
            <div className="vmax-computer" key={friend.uid}>
              <UserAvatar name={friend.name} avatar={friend.avatar} />
              <div><strong translate="no">{friend.name}</strong><small>Online</small></div>
              <button type="button" className="vmax-secondary" disabled={calling} onClick={() => { setCalled(friend.uid); void onCall(friend); }}>
                <PhoneCall size={15} /> {calling && called === friend.uid ? "Calling…" : "Call"}</button>
            </div>
          ))}</div>
        </section>
      )}

      {!room && (
        <details className="vmax-disclosure">
          <summary>Voice settings<ChevronDown size={15} /></summary>
          {settingsPanel}
        </details>
      )}
      {tab === "stage" && room && room.people.length > 0 && (
        <details className="vmax-disclosure vmax-narrow-only">
          <summary>Connection<ChevronDown size={15} /></summary>
          <VoiceDetails stats={stats} nameOf={(id) => { const person = room.people.find((person) => person.id === id); return person ? roomName(person) : `Guest ${id + 1}`; }} />
        </details>
      )}
    </>
  );
}
