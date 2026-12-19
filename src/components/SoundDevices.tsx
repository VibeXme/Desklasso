import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { loadSoundChoice, saveSoundChoice, type SoundChoice, type SoundDevice } from "../lib/soundDevices";

/** The microphone and speaker pickers, in voice and in Settings. A change is heard at once. */
export function SoundDevices() {
  const [devices, setDevices] = useState<{ inputs: SoundDevice[]; outputs: SoundDevice[] } | null>(null);
  const [choice, setChoice] = useState(loadSoundChoice);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<{ inputs: SoundDevice[]; outputs: SoundDevice[] }>("sound_devices").then(setDevices, (reason) => setError(String(reason)));
  }, []);

  function pick(patch: Partial<SoundChoice>) {
    const next = { ...choice, ...patch };
    setChoice(next);
    setError(null);
    saveSoundChoice(next).catch((reason) => setError(String(reason)));
  }

  const picker = (label: string, value: string, list: SoundDevice[] | undefined, change: (id: string) => void) => (
    <label className="stream-setting">
      {label}
      <select value={value} disabled={!list} onChange={(event) => change(event.target.value)}>
        <option value="">System default</option>
        {list && value && !list.some((device) => device.id === value) && <option value={value}>Saved device (unplugged)</option>}
        {list?.map((device) => <option key={device.id} value={device.id}>{device.name}</option>)}
      </select>
    </label>
  );

  return (
    <div className="vmax-sound-devices">
      {picker("Microphone", choice.input, devices?.inputs, (input) => pick({ input }))}
      {picker("Speaker", choice.output, devices?.outputs, (output) => pick({ output }))}
      {error && <p className="vmax-error" role="alert">{error}</p>}
    </div>
  );
}
