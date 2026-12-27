import type { CSSProperties, MouseEvent, ReactNode } from "react";
import { Hash, HeadphoneOff, Headphones, Mic, MicOff, MonitorUp, Phone, PhoneOff, Radio, ScreenShareOff, Settings, Volume2, WifiOff } from "lucide-react";
import type { Friend } from "../lib/friends";
import { personHue, roomName, sameRoom, type RoomPerson } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { peekProps } from "./StreamCard";
import { UserAvatar } from "./UserAvatar";

export interface Sharing { on: boolean; busy: boolean; start: () => void; stop: () => void }

function State({ person }: { person: Pick<RoomPerson, "connected" | "muted" | "deafened"> }) {
  if (!person.connected) return <WifiOff size={14} role="img" aria-label="Reconnecting…" />;
  if (person.deafened) return <HeadphoneOff size={14} role="img" aria-label="Deafened" />;
  return person.muted ? <MicOff size={14} role="img" aria-label="Muted" /> : null;
}

/** One line in the sidebar for someone in the voice chat. */
export function PersonLine({ voice, person, onMenu, children }: { voice: VoiceRoom; person: RoomPerson | null; onMenu: (event: MouseEvent<HTMLElement>) => void; children?: ReactNode }) {
  const name = person ? roomName(person) : voice.name ?? "You";
  return (
    <li style={{ "--hue": personHue(name) } as CSSProperties} data-speaking={voice.speaking.has(person?.id ?? null) && !(person ?? voice.me).muted} data-away={person?.connected === false}>
      <button type="button" className="vmax-side-line" onClick={onMenu} onContextMenu={onMenu} aria-haspopup="menu" {...person?.streaming ? peekProps(person.id) : {}}>
        <UserAvatar name={name} avatar={person ? person.avatar : voice.avatar} size="sm" />
        <span translate="no">{name}</span>
        {person?.streaming && <span className="vmax-live-tag">Live</span>}
        <State person={person ?? { connected: true, ...voice.me }} />
      </button>
      {children}
    </li>
  );
}

interface SideBarProps {
  voice: VoiceRoom;
  friends: Friend[];
  /** What the main area shows of the voice chat; null on another page. */
  tab: "stage" | "chat" | null;
  onTab: (tab: "stage" | "chat") => void;
  unread: number;
  mentioned: number;
  onPerson: (event: MouseEvent<HTMLElement>, person: RoomPerson | null) => void;
  onFriend: (event: MouseEvent<HTMLElement>, friend: Friend) => void;
  /** People who watch this device, or null while it does not host. */
  watchers: number | null;
  onHosting: () => void;
  sharing: Sharing | null;
  /** How the connection is right now. */
  status: { text: string; good: boolean };
  onSettings: () => void;
}

/** The voice chat, who is around, and one's own buttons at the bottom. */
export function SideBar({ voice, friends, tab, onTab, unread, mentioned, onPerson, onFriend, watchers, onHosting, sharing, status, onSettings }: SideBarProps) {
  const { room, me } = voice;
  const accepted = friends.filter((friend) => friend.status === "accepted");
  const elsewhere = accepted.filter((friend) => friend.voice && !sameRoom(friend.voice, room?.link));
  const around = accepted.filter((friend) => friend.online && !friend.voice);
  const name = voice.name ?? "You";
  return (
    <aside className="vmax-side" aria-label="Voice chat and friends">
      <div className="vmax-side-scroll">
        <h2>Voice chat</h2>
        {room ? <>
          <button type="button" className="vmax-side-line" aria-current={tab === "stage" ? "page" : undefined} onClick={() => onTab("stage")}><Volume2 size={16} /><span>Stage</span></button>
          <ul>
            <PersonLine voice={voice} person={null} onMenu={(event) => onPerson(event, null)} />
            {room.people.map((person) => <PersonLine key={person.id} voice={voice} person={person} onMenu={(event) => onPerson(event, person)} />)}
          </ul>
          <button type="button" className="vmax-side-line" aria-current={tab === "chat" ? "page" : undefined} data-unread={unread > 0} onClick={() => onTab("chat")}><Hash size={16} /><span>Chat</span>
            {unread > 0 && <span className="vmax-nav-badge" data-quiet={mentioned === 0} aria-label={mentioned > 0 ? `${mentioned} messages name you` : `${unread} new`}>{mentioned || unread}</span>}</button>
        </> : <button type="button" className="vmax-secondary" disabled={voice.busy} onClick={() => { onTab("stage"); void voice.join(); }}><Mic size={15} /> {voice.busy ? "Connecting…" : "Start talking"}</button>}
        {watchers !== null && <>
          <h2>Your stream</h2>
          <button type="button" className="vmax-side-line" onClick={onHosting}><Radio size={16} /><span>{watchers === 0 ? "Nobody watches yet" : `${watchers} watching`}</span><span className="vmax-live-tag">Live</span></button>
        </>}
        {elsewhere.length > 0 && <>
          <h2>Friends in voice</h2>
          <ul>{elsewhere.map((friend) => (
            <li key={friend.uid}><button type="button" className="vmax-side-line" disabled={voice.busy} title={`Join ${friend.name}`} onContextMenu={(event) => onFriend(event, friend)} onClick={() => { onTab("stage"); void voice.join(friend.voice!); }}>
              <UserAvatar name={friend.name} avatar={friend.avatar} size="sm" /><span translate="no">{friend.name}</span><Phone size={14} aria-label="Join" /></button></li>
          ))}</ul>
        </>}
        {around.length > 0 && <>
          <h2>Online</h2>
          <ul>{around.map((friend) => (
            <li key={friend.uid}><button type="button" className="vmax-side-line" aria-haspopup="menu" onClick={(event) => onFriend(event, friend)} onContextMenu={(event) => onFriend(event, friend)}>
              <UserAvatar name={friend.name} avatar={friend.avatar} size="sm" /><span translate="no">{friend.name}</span>{friend.hosting && <small>Hosting</small>}</button></li>
          ))}</ul>
        </>}
      </div>
      <div className="vmax-user-dock" role="toolbar" aria-label="You" style={{ "--hue": personHue(name) } as CSSProperties}>
        <button type="button" className="vmax-side-line" aria-haspopup="menu" onClick={(event) => onPerson(event, null)} onContextMenu={(event) => onPerson(event, null)}>
          <UserAvatar name={name} avatar={voice.avatar} size="sm" />
          <span><b translate="no">{name}</b><small data-good={status.good}>{status.text}</small></span></button>
        <div>
          <button type="button" className="vmax-icon-button" aria-pressed={me.muted} aria-label={me.muted ? "Unmute" : "Mute"} title={`${me.muted ? "Unmute" : "Mute"} (Ctrl+Shift+F9)`} data-off={me.muted || me.deafened} onClick={() => voice.setMe({ ...me, muted: !me.muted })}>{me.muted || me.deafened ? <MicOff size={17} /> : <Mic size={17} />}</button>
          <button type="button" className="vmax-icon-button" aria-pressed={me.deafened} aria-label={me.deafened ? "Hear others" : "Deafen"} title={me.deafened ? "Hear others" : "Deafen"} data-off={me.deafened} onClick={() => voice.setMe({ ...me, deafened: !me.deafened })}>{me.deafened ? <HeadphoneOff size={17} /> : <Headphones size={17} />}</button>
          {sharing && room && <button type="button" className="vmax-icon-button" aria-pressed={sharing.on} aria-label={sharing.on ? "Stop sharing" : "Share screen"} title={sharing.on ? "Stop sharing" : "Share screen"} disabled={sharing.busy} onClick={sharing.on ? sharing.stop : sharing.start}>{sharing.on ? <ScreenShareOff size={17} /> : <MonitorUp size={17} />}</button>}
          <button type="button" className="vmax-icon-button" aria-label="Settings" title="Settings" onClick={onSettings}><Settings size={17} /></button>
          {room && <button type="button" className="vmax-icon-button vmax-danger-button" aria-label="Leave voice" title="Leave voice" disabled={voice.busy} onClick={() => void voice.leave()}><PhoneOff size={17} /></button>}
        </div>
      </div>
    </aside>
  );
}
