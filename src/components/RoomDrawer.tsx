import type { MouseEvent } from "react";
import type { GuestTelemetry } from "../types";
import type { RoomPerson } from "../lib/voiceRoom";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { PersonLine } from "./SideBar";
import type { VoiceStats } from "./VoiceParts";

/** What one guest may do on this PC. */
export type GuestRole = "voice_only" | "viewer" | "controller";
const ROLES: [GuestRole, string, string][] = [
  ["voice_only", "Voice only", "Ends the stream for them"],
  ["viewer", "Viewer", "They watch and can’t control anything"],
  ["controller", "Controller", "They can use what you allow guests on this PC"],
];

interface RoomDrawerProps {
  voice: VoiceRoom;
  stats: VoiceStats | null;
  onPerson: (event: MouseEvent<HTMLElement>, person: RoomPerson | null) => void;
  /** Whoever watches this device, with what the host allows each. */
  guests: (GuestTelemetry & { role: GuestRole })[];
  onRole: (slot: number, role: GuestRole) => void;
  /** Numbers of the stream that runs here, if one does. */
  stream: [string, string][];
}

/** Everyone in detail, on the right. */
export function RoomDrawer({ voice, stats, onPerson, guests, onRole, stream }: RoomDrawerProps) {
  const people = voice.room?.people ?? [];
  return (
    <aside className="vmax-drawer" aria-label="People and connection">
      {voice.room && <section>
        <h2>{`In voice — ${people.length + 1}`}</h2>
        <ul>
          <PersonLine voice={voice} person={null} onMenu={(event) => onPerson(event, null)} />
          {people.map((person) => {
            const link = stats?.people.find((one) => one.id === person.id);
            const volume = voice.volumes[person.id] ?? 100;
            return (
              <PersonLine key={person.id} voice={voice} person={person} onMenu={(event) => onPerson(event, person)}>
                <label className="vmax-drawer-volume"><input type="range" min={0} max={200} step={5} value={volume} aria-label={`Volume of ${person.name ?? "this person"}`} onChange={(event) => voice.setVolume(person.id, Number(event.target.value))} /><b>{volume}%</b></label>
                {link && person.connected && <small>{[link.rtt_ms === null ? null : `${Math.round(link.rtt_ms)} ms`, `${link.loss_pct.toFixed(1)}% lost`, link.relayed ? "Relay" : "Direct"].filter(Boolean).join(" · ")}</small>}
              </PersonLine>
            );
          })}
        </ul>
      </section>}
      {guests.length > 0 && <section>
        <h2>{`Watching you — ${guests.length}`}</h2>
        <ul>{guests.map((guest) => {
          const name = guest.name ?? `Player ${guest.slot + 1}`;
          return (
            <li key={guest.slot}><b translate="no">{name}</b>
              <div className="vmax-switch vmax-switch-small" role="group" aria-label={`What ${name} may do`}>{ROLES.map(([role, label, hint]) => (
                <button key={role} type="button" title={hint} aria-pressed={guest.role === role} onClick={() => { if (guest.role !== role) onRole(guest.slot, role); }}>{label}</button>
              ))}</div></li>
          );
        })}</ul>
      </section>}
      {stream.length > 0 && <section>
        <h2>Stream</h2>
        <dl>{stream.map(([what, value]) => <div key={what}><dt>{what}</dt><dd>{value}</dd></div>)}</dl>
      </section>}
    </aside>
  );
}
