// What a browser guest sends, in the same bytes as the app (see protocol.rs). No page code here,
// so tests/browserWire.test.ts can load it.

/** KeyboardEvent.code to AT scancode, the table of src/config/scancodes.ts. */
export const SCANCODES = {
  Escape: 0x01, Digit1: 0x02, Digit2: 0x03, Digit3: 0x04, Digit4: 0x05, Digit5: 0x06, Digit6: 0x07,
  Digit7: 0x08, Digit8: 0x09, Digit9: 0x0a, Digit0: 0x0b, Minus: 0x0c, Equal: 0x0d, Backspace: 0x0e,
  Tab: 0x0f, KeyQ: 0x10, KeyW: 0x11, KeyE: 0x12, KeyR: 0x13, KeyT: 0x14, KeyY: 0x15, KeyU: 0x16, KeyI: 0x17,
  KeyO: 0x18, KeyP: 0x19, BracketLeft: 0x1a, BracketRight: 0x1b, Enter: 0x1c, ControlLeft: 0x1d, KeyA: 0x1e,
  KeyS: 0x1f, KeyD: 0x20, KeyF: 0x21, KeyG: 0x22, KeyH: 0x23, KeyJ: 0x24, KeyK: 0x25, KeyL: 0x26,
  Semicolon: 0x27, Quote: 0x28, Backquote: 0x29, ShiftLeft: 0x2a, Backslash: 0x2b, KeyZ: 0x2c, KeyX: 0x2d,
  KeyC: 0x2e, KeyV: 0x2f, KeyB: 0x30, KeyN: 0x31, KeyM: 0x32, Comma: 0x33, Period: 0x34, Slash: 0x35,
  ShiftRight: 0x36, NumpadMultiply: 0x37, AltLeft: 0x38, Space: 0x39, CapsLock: 0x3a, F1: 0x3b, F2: 0x3c,
  F3: 0x3d, F4: 0x3e, F5: 0x3f, F6: 0x40, F7: 0x41, F8: 0x42, F9: 0x43, F10: 0x44, Pause: 0x45,
  ScrollLock: 0x46, Numpad7: 0x47, Numpad8: 0x48, Numpad9: 0x49, NumpadSubtract: 0x4a, Numpad4: 0x4b,
  Numpad5: 0x4c, Numpad6: 0x4d, NumpadAdd: 0x4e, Numpad1: 0x4f, Numpad2: 0x50, Numpad3: 0x51, Numpad0: 0x52,
  NumpadDecimal: 0x53, IntlBackslash: 0x56, F11: 0x57, F12: 0x58, IntlRo: 0x73, IntlYen: 0x7d,
  NumpadComma: 0x7e, NumpadEnter: 0xe01c, ControlRight: 0xe01d, NumpadDivide: 0xe035, PrintScreen: 0xe037,
  AltRight: 0xe038, NumLock: 0xe045, Home: 0xe047, ArrowUp: 0xe048, PageUp: 0xe049, ArrowLeft: 0xe04b,
  ArrowRight: 0xe04d, End: 0xe04f, ArrowDown: 0xe050, PageDown: 0xe051, Insert: 0xe052, Delete: 0xe053,
  MetaLeft: 0xe05b, MetaRight: 0xe05c, OSLeft: 0xe05b, OSRight: 0xe05c, ContextMenu: 0xe05d,
};

const INPUT = 3;
const CONTROL = 4;
const SOCIAL = 8;
const HEAD = 18;

let seq = 0;

function packet(tag, size, fill) {
  const view = new DataView(new ArrayBuffer(HEAD + size));
  view.setUint8(0, INPUT);
  view.setBigUint64(1, BigInt(++seq));
  view.setBigUint64(9, BigInt(Date.now()) * 1000n);
  view.setUint8(17, tag);
  fill?.(view);
  return view.buffer;
}

const i16 = (value) => Math.max(-32768, Math.min(32767, Math.round(value)));
const unit = (value) => Math.max(0, Math.min(1, value));

/** Everything moved so far. Each packet carries it, so the next one to arrive makes up for lost ones. */
const total = { x: 0, y: 0 };
const rest = { x: 0, y: 0 };

/** Whole counts to send for a move; fractions wait for the next one. */
export function moveBy(dx, dy) {
  const x = Math.trunc(rest.x += dx), y = Math.trunc(rest.y += dy);
  rest.x -= x;
  rest.y -= y;
  total.x = (total.x + x) | 0;
  total.y = (total.y + y) | 0;
  return packet(1, 16, (view) => {
    view.setInt32(HEAD, x);
    view.setInt32(HEAD + 4, y);
    view.setInt32(HEAD + 8, total.x);
    view.setInt32(HEAD + 12, total.y);
  });
}

export const moveTo = (x, y) => packet(2, 8, (view) => {
  view.setFloat32(HEAD, unit(x));
  view.setFloat32(HEAD + 4, unit(y));
});

export const mouseButton = (button, pressed) => packet(3, 2, (view) => {
  view.setUint8(HEAD, button);
  view.setUint8(HEAD + 1, pressed ? 1 : 0);
});

/** 120 is one notch; positive scrolls down and to the right. */
export const wheel = (dx, dy) => packet(4, 4, (view) => {
  view.setInt16(HEAD, i16(dx));
  view.setInt16(HEAD + 2, i16(dy));
});

export const key = (scancode, pressed, modifiers = 0) => packet(5, 6, (view) => {
  view.setUint32(HEAD, scancode);
  view.setUint8(HEAD + 4, pressed ? 1 : 0);
  view.setUint8(HEAD + 5, modifiers);
});

export const character = (codepoint) => packet(8, 4, (view) => view.setUint32(HEAD, codepoint));

/** Standard-mapping button number to its XInput bit. 6 and 7 are the triggers. */
export const PAD_BITS = { 0: 0x1000, 1: 0x2000, 2: 0x4000, 3: 0x8000, 4: 0x100, 5: 0x200, 8: 0x20, 9: 0x10, 10: 0x40, 11: 0x80, 12: 1, 13: 2, 14: 4, 15: 8, 16: 0x400 };

export const NEUTRAL = { buttons: 0, triggers: [0, 0], axes: [0, 0, 0, 0] };

/** A browser gamepad as the host's virtual Xbox controller takes it. */
export function readPad(pad) {
  let buttons = 0;
  for (const [index, bit] of Object.entries(PAD_BITS)) if (pad.buttons[index]?.pressed) buttons |= bit;
  const stick = (index) => i16((pad.axes[index] ?? 0) * 32767);
  return {
    buttons,
    triggers: [6, 7].map((index) => Math.round(unit(pad.buttons[index]?.value ?? 0) * 255)),
    // Browsers count down as positive, XInput up.
    axes: [stick(0), i16(-stick(1)), stick(2), i16(-stick(3))],
  };
}

export const gamepad = ({ buttons, triggers, axes }) => packet(6, 13, (view) => {
  view.setUint8(HEAD, 0);
  view.setUint16(HEAD + 1, buttons);
  view.setUint8(HEAD + 3, triggers[0]);
  view.setUint8(HEAD + 4, triggers[1]);
  axes.forEach((value, index) => view.setInt16(HEAD + 5 + index * 2, value));
});

export function control(message) {
  const json = new TextEncoder().encode(JSON.stringify(message));
  const bytes = new Uint8Array(1 + json.length);
  bytes[0] = CONTROL;
  bytes.set(json, 1);
  return bytes;
}

export const HOST = 0xfe;
export const EVERYONE = 0xff;

/** A message of the room (see social.rs): chat, who is here, asking for control. The host fills in who sent it. */
export function social(to, message) {
  const json = new TextEncoder().encode(JSON.stringify(message));
  const bytes = new Uint8Array(4 + json.length);
  bytes.set([SOCIAL, 0, to, 0]);
  bytes.set(json, 4);
  return bytes;
}

/** What the host sent: a control message, a rumble, a message of the room, or null for things a browser has no use for. */
export function read(buffer) {
  const bytes = new Uint8Array(buffer);
  if (bytes[0] === CONTROL) return JSON.parse(new TextDecoder().decode(bytes.subarray(1)));
  if (bytes[0] === 6 && bytes.length === 4) return { type: "rumble", large: bytes[1] / 255, small: bytes[2] / 255 };
  // Kept in its own field, so another guest's message can never pass for one of the host's.
  if (bytes[0] === SOCIAL && bytes[3] === 0 && bytes.length > 4) {
    return { type: "social", from: bytes[1], message: JSON.parse(new TextDecoder().decode(bytes.subarray(4))) };
  }
  return null;
}

/** Where a point of the page is on the picture, from 0 to 1, inside black bars as well. */
export function onPicture(box, picture, x, y) {
  const scale = Math.min(box.width / picture.width, box.height / picture.height);
  const width = picture.width * scale, height = picture.height * scale;
  return [unit((x - box.left - (box.width - width) / 2) / width), unit((y - box.top - (box.height - height) / 2) / height)];
}
