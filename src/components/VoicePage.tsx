import { useEffect, useState, type ReactNode } from "react";
import { ChevronDown, Copy, Mic, MonitorUp, PhoneCall, ScanLine, Square } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { inviteToVoice, type Friend, type Profile } from "../lib/friends";
import { readInvite, webInvite } from "../lib/inviteLink";
import { MAX_ROOM, isRoomLink, roomName, sameRoom } from "../lib/voiceRoom";
import type { StreamTools } from "../lib/useStreamTools";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { SoundDevices } from "./SoundDevices";
import { Check } from "./TalkKey";
import { UserAvatar } from "./UserAvatar";
import { RoomPeople, VoiceButtons, VoiceNumbers, VoiceSettings } from "./VoiceParts";

const PHONE = /Android/i.test(navigator.userAgent);

interface VoicePageProps {
  voice: VoiceRoom;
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
}

export function VoicePage({ voice, tools, profile, friends, guestName, onGuestName, open, onOpen, sharing, canWatch, onScan }: VoicePageProps) {
  const { room, busy } = voice;
  const [link, setLink] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [called, setCalled] = useState<Record<string, true>>({});
  useEffect(() => { setNote(null); setCalled({}); }, [room === null]);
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

  let invite: ReactNode = null;
  if (room) {
    const address = webInvite(room.link);
    invite = (
      <section className="vmax-glass-card vmax-invite" aria-label="Invite to the voice chat">
        <div className="vmax-qr"><QRCodeSVG value={address} size={112} level="L" /></div>
        <div className="vmax-form">
          <p className="vmax-section-label">Invite</p>
          <input aria-label="Voice chat link" readOnly value={address} onFocus={(event) => event.currentTarget.select()} />
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => void navigator.clipboard.writeText(address)
              .then(() => setNote("Copied. Anyone with this link can join while someone is here."), () => setNote("Select the link and copy it manually."))}><Copy size={16} /> Copy link</button>
          </div>
          {voice.mine && profile && <Check label="My friends can see and join this" checked={open} onChange={onOpen} />}
        </div>
      </section>
    );
  }

  return (
    <>
      <header className="vmax-home">
        <div><p className="vmax-kicker">Voice</p><h1>Voice chat</h1><p>Talk any time, with or without a stream. Up to {MAX_ROOM} people, connected directly to each other.</p></div>
      </header>
      {voice.error && <p className="vmax-error" role="alert">{voice.error}</p>}
      {note && <p className="vmax-status" role="status">{note}</p>}

      {room ? <>
        <section className="vmax-glass-card vmax-form" aria-label="Voice chat">
          <div className="vmax-row-tight">
            <h2 className="vmax-section-label">In voice <span className="vmax-muted-count">{room.people.length + 1}/{MAX_ROOM}</span></h2>
            <div className="vmax-chip-row">
              {sharing && (sharing.on
                ? <button type="button" className="vmax-secondary vmax-danger-button" disabled={sharing.busy} title="Ends the stream for everyone" onClick={sharing.stop}><Square size={15} /> Stop sharing</button>
                : <button type="button" className="vmax-secondary" disabled={sharing.busy} title="People here can watch. They can’t control anything until you allow it." onClick={sharing.start}><MonitorUp size={15} /> Share my screen</button>)}
              <VoiceButtons voice={voice} />
            </div>
          </div>
          <RoomPeople voice={voice} canWatch={canWatch} />
          {room.people.length === 0 && <p className="vmax-status">Nobody else is here yet. Send them the link.</p>}
        </section>
        {invite}
      </> : (
        <section className="vmax-glass-card vmax-form" aria-label="Start or join">
          {!profile && (
            <label className="stream-setting"><span>Your name</span>
              <input value={guestName} maxLength={32} placeholder="Guest" onChange={(event) => onGuestName(event.target.value)} /></label>
          )}
          <button type="button" className="vmax-primary" disabled={busy} onClick={() => void voice.join()}><Mic size={16} /> {busy ? "Connecting…" : "Start a voice chat"}</button>
          <form className="vmax-field-row vmax-friend-invite-row" aria-label="Join a voice chat" onSubmit={(event) => { event.preventDefault(); joinLink(); }}>
            <input aria-label="Voice chat link" value={link} onChange={(event) => setLink(event.target.value)} placeholder="Voice chat link" inputMode="url" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy} />
            <button type="button" className="vmax-secondary" aria-label="Scan QR" title="Scan QR" disabled={busy} onClick={onScan}><ScanLine size={17} /></button>
            <button type="submit" className="vmax-secondary" disabled={busy || !link.trim()}>Join</button>
          </form>
        </section>
      )}

      {talking.length > 0 && (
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
      {room && profile && reachable.length > 0 && (
        <section className="vmax-glass-card" aria-label="Call a friend">
          <h2 className="vmax-section-label">Call a friend</h2>
          <div className="vmax-list">{reachable.map((friend) => (
            <div className="vmax-computer" key={friend.uid}>
              <UserAvatar name={friend.name} avatar={friend.avatar} />
              <div><strong translate="no">{friend.name}</strong><small>Online</small></div>
              <button type="button" className="vmax-secondary" disabled={called[friend.uid]} onClick={() => {
                setCalled((all) => ({ ...all, [friend.uid]: true }));
                void inviteToVoice(profile, friend.uid, room.link).catch((reason) => {
                  setNote(`Could not call ${friend.name}: ${reason instanceof Error ? reason.message : String(reason)}`);
                  setCalled(({ [friend.uid]: _, ...rest }) => rest);
                });
              }}><PhoneCall size={15} /> {called[friend.uid] ? "Called" : "Call"}</button>
            </div>
          ))}</div>
        </section>
      )}

      <details className="vmax-disclosure">
        <summary>Voice settings<ChevronDown size={15} /></summary>
        <div className="vmax-form">
          {!PHONE && <SoundDevices />}
          <VoiceSettings voice={voice} tools={tools} live={!!room} />
        </div>
      </details>
      {room && (
        <details className="vmax-disclosure">
          <summary>Connection<ChevronDown size={15} /></summary>
          <VoiceNumbers nameOf={(id) => { const person = room.people.find((person) => person.id === id); return person ? roomName(person) : `Guest ${id + 1}`; }} />
        </details>
      )}
    </>
  );
}
