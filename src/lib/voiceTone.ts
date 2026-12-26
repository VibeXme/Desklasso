let sound: AudioContext | null = null;

/** Two soft notes: up when someone comes, down when someone leaves. */
export function playTone(up: boolean) {
  try {
    sound ??= new AudioContext();
    void sound.resume();
    const start = sound.currentTime + 0.02;
    (up ? [523, 784] : [659, 440]).forEach((pitch, index) => {
      const at = start + index * 0.09;
      const note = new OscillatorNode(sound!, { frequency: pitch });
      const loudness = new GainNode(sound!, { gain: 0 });
      loudness.gain.setValueAtTime(0, at);
      loudness.gain.linearRampToValueAtTime(0.06, at + 0.015);
      loudness.gain.exponentialRampToValueAtTime(0.0001, at + 0.22);
      note.connect(loudness).connect(sound!.destination);
      note.start(at);
      note.stop(at + 0.24);
    });
  } catch {
    // No sound output: the message on screen says the same.
  }
}
