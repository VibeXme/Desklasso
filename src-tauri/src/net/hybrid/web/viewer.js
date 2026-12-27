// The guest's side of a browser link: joins the host over WebRTC and sends input as the app does.
import * as wire from "./wire.js";

const $ = (id) => document.getElementById(id);
const video = $("video"), audio = $("audio"), stage = $("stage"), hud = $("hud");
const touchFirst = matchMedia("(pointer: coarse)").matches;
const secret = location.hash.slice(1);
/** Private windows and strict settings can refuse storage. The page works without it. */
const memory = {
  get(name) { try { return localStorage.getItem(name); } catch { return null; } },
  set(name, value) { try { localStorage.setItem(name, value); } catch { /* Asked again next time. */ } },
};
// The link works for one person. This is how the host knows the same one comes back, also when
// they closed the tab and opened the link again.
const viewer = memory.get("viewer") ?? crypto.randomUUID();
memory.set("viewer", viewer);
const HIDE_AFTER = 3000;
const TRIES = 5;
// The host sends something five times a second.
const SILENT = 5000;

let peer = null, ordered = null, motion = null;
let tries = 0, statsTimer = 0, previous = null, heard = 0;

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const open = (channel) => channel?.readyState === "open";

/** Clicks and keys must arrive, in order. */
function press(bytes) {
  if (open(ordered)) ordered.send(bytes);
}

/** A late move is worthless, so moves are never sent again. */
function move(bytes) {
  // On a link that is stuck, old moves would only pile up behind each other.
  if (open(motion) && motion.bufferedAmount < 16384) motion.send(bytes);
}

function say(text, pin = "") {
  $("note").textContent = text;
  $("pin").textContent = pin;
  $("pin").hidden = !pin;
}

function showStart(text) {
  stage.hidden = true;
  $("start").hidden = false;
  $("go").disabled = !secret;
  $("go").textContent = text ? "Join again" : "Join";
  say(text);
}

// ---------- Connecting ----------

function gathered(pc) {
  const done = new Promise((resolve) => {
    if (pc.iceGatheringState === "complete") resolve();
    pc.addEventListener("icegatheringstatechange", () => pc.iceGatheringState === "complete" && resolve());
  });
  return Promise.race([done, wait(2000)]);
}

/** Gives the host this browser's offer and waits for its answer, however long the owner takes to say yes. */
function askHost(sdp) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(`wss://${location.host}/join`.replace("wss:", location.protocol === "https:" ? "wss:" : "ws:"));
    socket.onopen = () => { say("Reached the host. Joining…"); socket.send(JSON.stringify({ key: secret, viewer, sdp })); };
    socket.onmessage = ({ data }) => {
      const reply = JSON.parse(data);
      if (reply.wait) say("Waiting for the host to let you in. They see this number:", reply.wait);
      if (reply.no) reject(Object.assign(new Error(reply.no), { final: true }));
      if (reply.answer) resolve(reply.answer);
    };
    socket.onclose = () => reject(new Error("The host can't be reached. The link stops working when they stop hosting, so ask them for a new one."));
  });
}

async function connect() {
  const pc = new RTCPeerConnection({ iceServers: [{ urls: ["stun:stun.cloudflare.com:3478", "stun:stun.l.google.com:19302"] }] });
  peer?.close();
  peer = pc;
  previous = null;
  const picture = pc.addTransceiver("video", { direction: "recvonly" });
  const sound = pc.addTransceiver("audio", { direction: "recvonly" });
  // Shown at once instead of smoothed over, and each on its own so sound never holds the picture back.
  for (const { receiver } of [picture, sound]) {
    if ("jitterBufferTarget" in receiver) receiver.jitterBufferTarget = 0;
    if ("playoutDelayHint" in receiver) receiver.playoutDelayHint = 0;
  }
  video.srcObject = new MediaStream([picture.receiver.track]);
  audio.srcObject = new MediaStream([sound.receiver.track]);
  ordered = pc.createDataChannel("vmax-control");
  motion = pc.createDataChannel("vmax-motion", { ordered: false, maxRetransmits: 0 });
  ordered.binaryType = motion.binaryType = "arraybuffer";
  ordered.onmessage = motion.onmessage = ({ data }) => receive(wire.read(data));

  const offer = await pc.createOffer();
  // Browsers play Opus in mono unless the offer says otherwise.
  await pc.setLocalDescription({ type: "offer", sdp: offer.sdp.replace(/useinbandfec=1/g, "useinbandfec=1;stereo=1") });
  await gathered(pc);
  const sdp = await askHost(pc.localDescription.sdp);
  say("Connecting…");
  await pc.setRemoteDescription({ type: "answer", sdp });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("This network blocks the direct connection. Try another one, such as mobile data instead of Wi-Fi, or use the Desklasso app, which has more ways to connect.")), 15000);
    ordered.onopen = () => { clearTimeout(timer); resolve(); };
  });
  press(wire.control({ type: "client_capabilities", preferred_codecs: ["h264"], sound: 1, name: `${$("name").value.trim() || "Guest"} (browser)` }));
  press(wire.social(wire.HOST, { type: "hello" }));
  heard = performance.now();
  ordered.onclose = () => { if (peer === pc) void lost(); };
}

function receive(message) {
  heard = performance.now();
  if (!message) return;
  if (message.type === "ping") press(wire.control({ type: "pong", client_ts_us: message.client_ts_us, peer_ts_us: 0 }));
  else if (message.type === "rumble") rumble(message);
  else if (message.type === "social") room(message.from, message.message);
  else if (message.type === "disconnect") leave(message.reason || "The host ended the session.");
  // The game hid the pointer, so it wants movement, not a position. A click then locks the mouse.
  else if (message.type === "cursor_position") hostHidesPointer = !message.visible;
}

async function join() {
  $("go").disabled = true;
  say("Connecting…");
  try {
    if (!window.RTCPeerConnection) throw Object.assign(new Error("This browser can't show streams. Open the link in Chrome, Edge, Firefox or Safari."), { final: true });
    const plays = window.RTCRtpReceiver?.getCapabilities?.("video")?.codecs;
    if (plays && !plays.some((codec) => codec.mimeType.toLowerCase() === "video/h264")) {
      throw Object.assign(new Error("This browser can't play H.264 video. Open the link in Chrome, Edge or Safari."), { final: true });
    }
    await connect();
  } catch (error) {
    leave(error.message);
    throw error;
  }
  tries = 0;
  $("start").hidden = true;
  stage.hidden = false;
  showHud();
  void stayAwake();
  if (!hinted) {
    hinted = true;
    hint(touchFirst ? "One finger moves the mouse and a tap clicks. Two fingers scroll, a two-finger tap right-clicks. More is under ⋯ at the top."
      : "Click the picture to use the mouse and keyboard. Controllers work once you press a button. More is under ⋯ at the top.", 9000);
  }
  void video.play().catch(() => {});
  void audio.play().catch(() => {});
  clearInterval(statsTimer);
  statsTimer = setInterval(showStats, 1000);
}

async function lost() {
  releaseAll();
  clearInterval(statsTimer);
  peer?.close();
  peer = null;
  while (tries < TRIES) {
    // A phone that was locked goes on when its owner is back, instead of using up its tries.
    while (document.hidden) await new Promise((done) => document.addEventListener("visibilitychange", done, { once: true }));
    tries += 1;
    $("start").hidden = false;
    stage.hidden = true;
    try {
      await join();
      return;
    } catch (error) {
      if (error.final) return;
      if (tries === TRIES) break;
      $("go").disabled = true;
      say(`Connection lost. Trying again (${tries}/${TRIES})…`);
      await wait(1500 * tries);
    }
  }
  tries = 0;
}

/** Phones dim and lock while nobody touches them, even with a stream on. */
let awake = null;
async function stayAwake() {
  if (stage.hidden || document.hidden || (awake && !awake.released)) return;
  awake = await navigator.wakeLock?.request("screen").catch(() => null) ?? null;
}
document.addEventListener("visibilitychange", () => void stayAwake());

function leave(text) {
  releaseAll();
  void awake?.release();
  awake = null;
  showChat(false);
  control = null;
  clearInterval(statsTimer);
  const pc = peer;
  peer = null;
  if (open(ordered)) press(wire.control({ type: "disconnect", reason: "left" }));
  // Closing at once would drop the goodbye.
  setTimeout(() => pc?.close(), 200);
  if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
  showStart(text);
}

// ---------- Numbers ----------

async function showStats() {
  const pc = peer;
  if (!pc) return;
  if (performance.now() - heard > SILENT) return lost();
  const report = [...(await pc.getStats()).values()];
  const now = report.find((entry) => entry.type === "inbound-rtp" && entry.kind === "video");
  const route = report.find((entry) => entry.type === "transport")?.selectedCandidatePairId;
  const pair = report.find((entry) => entry.id === route) ?? report.find((entry) => entry.type === "candidate-pair" && entry.nominated && entry.state === "succeeded");
  if (!now) return;
  const ends = [pair?.localCandidateId, pair?.remoteCandidateId].map((id) => report.find((entry) => entry.id === id)?.candidateType);
  const path = ends.includes("relay") ? "RELAY" : ends[1] === "host" ? "DIRECT LAN" : "DIRECT P2P";
  const since = (name) => (now[name] ?? 0) - (previous?.[name] ?? 0);
  const per = (sum, count) => since(count) > 0 ? (1000 * since(sum)) / since(count) : null;
  const ms = (value) => value === null || value === undefined ? "-" : `${value.toFixed(0)} ms`;
  const packets = since("packetsReceived"), lost = Math.max(0, since("packetsLost"));
  const rtt = pair?.currentRoundTripTime === undefined ? null : pair.currentRoundTripTime * 1000;
  const loss = packets + lost ? (100 * lost) / (packets + lost) : 0;
  if (!pressed("stats")) {
    const quality = loss > 3 || rtt > 120 ? "Weak connection" : loss > 0.5 || rtt > 60 ? "Fair connection" : "Good connection";
    $("stats").textContent = rtt === null ? quality : `${quality}, ${ms(rtt)}`;
  } else $("stats").textContent = [
    "H.264", path, `${now.framesPerSecond ?? 0} FPS`,
    `RTT ${ms(rtt)}`,
    `buffer ${ms(per("jitterBufferDelay", "jitterBufferEmittedCount"))}`,
    `decode ${ms(per("totalDecodeTime", "framesDecoded"))}`,
    `loss ${loss.toFixed(1)}%`,
    `${((since("bytesReceived") * 8) / 1e6).toFixed(1)} Mbps`,
  ].join(" | ");
  previous = now;
}

// ---------- The room: what this guest may use, and chat ----------

const DEVICES = ["controller", "mouse", "keyboard"];
/** What the host lets this guest use. Null until it says so, and for hosts that never do. */
let control = null;
let people = [], hinted = false, hintTimer = 0;

function hint(text, forMs = 5000) {
  $("hint").textContent = text;
  $("hint").hidden = false;
  clearTimeout(hintTimer);
  hintTimer = setTimeout(() => { $("hint").hidden = true; }, forMs);
}

function room(from, message) {
  if (message.type === "roster") {
    people = message.people;
    $("talk").hidden = false;
  } else if (message.type === "chat") addLine(from === wire.HOST ? "Host" : people.find((person) => person.id === from)?.name || "Guest", message.text);
  else if (message.type === "control" && from === wire.HOST) mayUse(message);
  // Said at once, so the sender does not wait for a page that can't take files.
  else if (message.type === "file_offer") press(wire.social(from, { type: "file_cancel", id: message.id }));
}

function mayUse(next) {
  const before = control;
  control = next;
  const allowed = DEVICES.filter((device) => control[device]);
  const text = allowed.length ? `You can use: ${allowed.join(", ")}` : "You can only watch";
  $("rights").textContent = text;
  $("rights").hidden = false;
  if (before && DEVICES.some((device) => before[device] !== control[device])) hint(text);
  else if ($("ask").disabled && !allowed.length) hint("The host didn't give you control");
  else if (!before && allowed.length < DEVICES.length) hint(`${text}.${allowed.length ? "" : " Press Ask for control at the top if you want to play."}`, 9000);
  $("ask").disabled = false;
  $("ask").textContent = "Ask for control";
  showButtons();
  // Someone on a phone who may only use a controller needs one to touch.
  if (touchFirst && control.controller && !control.mouse && !before?.controller && !realPad()) showPad(true);
  if (!control.controller) showPad(false);
}

function showButtons() {
  const may = (device) => control?.[device] !== false;
  $("lock").hidden = touchFirst || !may("mouse");
  $("touch").hidden = !touchFirst || !may("mouse");
  $("keys").hidden = !touchFirst || !may("keyboard");
  $("gamepad").hidden = !may("controller");
  $("ask").hidden = DEVICES.some(may);
}

$("ask").onclick = () => {
  press(wire.social(wire.HOST, { type: "ask_control" }));
  $("ask").disabled = true;
  $("ask").textContent = "Asked the host…";
  // The host may not see it, so asking again has to be possible.
  setTimeout(() => { $("ask").disabled = false; $("ask").textContent = "Ask for control"; }, 30000);
};

function addLine(name, text) {
  const line = document.createElement("p"), who = document.createElement("b"), lines = $("lines");
  who.textContent = `${name}: `;
  line.append(who, text);
  lines.append(line);
  while (lines.childElementCount > 200) lines.firstChild.remove();
  lines.scrollTop = lines.scrollHeight;
  if ($("chat").hidden) {
    $("talk").textContent = "Chat (new)";
    hint(`${name}: ${text}`, 7000);
  }
}

function showChat(show) {
  $("chat").hidden = !show;
  setPressed("talk", show);
  if (show) { releaseAll(); $("talk").textContent = "Chat"; $("line").focus(); }
}
$("talk").onclick = () => showChat($("chat").hidden);
$("chat").addEventListener("keydown", (event) => { if (event.key === "Escape") { showChat(false); video.focus(); } });
$("say").onsubmit = (event) => {
  event.preventDefault();
  const text = $("line").value.trim();
  if (!text || !open(ordered)) return;
  press(wire.social(wire.EVERYONE, { type: "chat", text }));
  addLine("You", text);
  $("line").value = "";
};

// ---------- Controls on top ----------

let hideTimer = 0;
function showHud(show = true) {
  hud.hidden = !show;
  $("handle").setAttribute("aria-expanded", String(show));
  clearTimeout(hideTimer);
  if (show) hideTimer = setTimeout(() => hud.contains(document.activeElement) || hud.matches(":hover") ? showHud() : showHud(false), HIDE_AFTER);
}
$("handle").onclick = () => showHud(hud.hidden);
const pressed = (id) => $(id).getAttribute("aria-pressed") === "true";
const setPressed = (id, on) => $(id).setAttribute("aria-pressed", String(on));

$("leave").onclick = () => leave("You left.");
$("mute").onclick = () => { audio.muted = !audio.muted; setPressed("mute", audio.muted); };
$("full").hidden = !document.documentElement.requestFullscreen;
$("full").onclick = async () => {
  if (document.fullscreenElement) return document.exitFullscreen();
  await document.documentElement.requestFullscreen({ navigationUI: "hide" });
  // Chrome then hands over Escape, Alt+Tab and the Windows key too.
  await navigator.keyboard?.lock?.().catch(() => {});
  video.focus();
};
$("stats").onclick = () => { setPressed("stats", !pressed("stats")); void showStats(); };
showButtons();
$("touch").onclick = () => setPressed("touch", !pressed("touch"));
function showPad(show) {
  if (show === pressed("gamepad")) return;
  setPressed("gamepad", show);
  $("pad").hidden = !show;
  touchPad = show ? structuredClone(wire.NEUTRAL) : null;
}
$("gamepad").onclick = () => showPad(!pressed("gamepad"));
$("keys").onclick = () => $("typing").focus();

// ---------- Keyboard ----------

const heldKeys = new Set(), heldButtons = new Set();

function releaseAll() {
  for (const code of heldKeys) press(wire.key(code, false));
  for (const button of heldButtons) press(wire.mouseButton(button, false));
  heldKeys.clear();
  heldButtons.clear();
}

const modifiers = (event) => (event.shiftKey ? 1 : 0) | (event.ctrlKey ? 2 : 0) | (event.altKey ? 4 : 0) | (event.metaKey ? 8 : 0);

function onKey(event) {
  if (stage.hidden || hud.contains(event.target) || $("chat").contains(event.target) || event.target === $("handle") || event.target === $("typing")) return;
  const code = wire.SCANCODES[event.code];
  if (code === undefined) return;
  event.preventDefault();
  const down = event.type === "keydown";
  if (!down && !heldKeys.has(code)) return;
  if (down) heldKeys.add(code); else heldKeys.delete(code);
  press(wire.key(code, down, modifiers(event)));
  // A Mac never tells that a key was let go while Command was down.
  if (!down && event.key === "Meta") releaseAll();
}
addEventListener("keydown", onKey);
addEventListener("keyup", onKey);
addEventListener("blur", releaseAll);
document.addEventListener("visibilitychange", () => document.hidden && releaseAll());
addEventListener("pagehide", () => { releaseAll(); if (open(ordered)) press(wire.control({ type: "disconnect", reason: "left" })); });

// A phone keyboard gives text, not keys.
$("typing").addEventListener("beforeinput", (event) => {
  event.preventDefault();
  const tap = (name) => { press(wire.key(wire.SCANCODES[name], true)); press(wire.key(wire.SCANCODES[name], false)); };
  if (event.inputType === "deleteContentBackward") tap("Backspace");
  else if (event.inputType === "insertLineBreak") tap("Enter");
  else for (const letter of event.data ?? "") letter === "\n" ? tap("Enter") : press(wire.character(letter.codePointAt(0)));
});

// ---------- Mouse ----------

let hostHidesPointer = false;
const locked = () => document.pointerLockElement === video;

function position(event) {
  if (!video.videoWidth) return null;
  return wire.onPicture(video.getBoundingClientRect(), { width: video.videoWidth, height: video.videoHeight }, event.clientX, event.clientY);
}

async function lock() {
  try {
    // Without the system's own pointer acceleration, as games expect.
    await video.requestPointerLock({ unadjustedMovement: true });
  } catch {
    await video.requestPointerLock();
  }
}
$("lock").onclick = () => locked() ? document.exitPointerLock() : void lock().catch(() => {});
document.addEventListener("pointerlockchange", () => { setPressed("lock", locked()); releaseAll(); });

video.addEventListener("pointermove", (event) => {
  if (event.pointerType === "touch") return;
  if (locked()) {
    move(wire.moveBy(event.movementX, event.movementY));
    return;
  }
  const at = position(event);
  if (at) move(wire.moveTo(...at));
});

function onButton(event, down) {
  if (event.pointerType === "touch") return;
  event.preventDefault();
  if (down === heldButtons.has(event.button)) return;
  // The click lands where the pointer is now, even if the last move got lost.
  if (locked()) press(wire.moveBy(0, 0));
  else {
    const at = position(event);
    if (at) press(wire.moveTo(...at));
  }
  if (down) heldButtons.add(event.button); else heldButtons.delete(event.button);
  press(wire.mouseButton(event.button, down));
}
video.addEventListener("mousedown", (event) => {
  video.focus({ preventScroll: true });
  if (hostHidesPointer && !locked() && !touchFirst) void lock().catch(() => {});
  onButton(event, true);
});
addEventListener("mouseup", (event) => heldButtons.has(event.button) && onButton(event, false));
stage.addEventListener("contextmenu", (event) => event.preventDefault());
video.addEventListener("wheel", (event) => {
  event.preventDefault();
  const scale = event.deltaMode === 1 ? 40 : event.deltaMode === 2 ? 800 : 1.2;
  press(wire.wheel(event.wheelDeltaX ? -event.wheelDeltaX : event.deltaX * scale, event.wheelDeltaY ? -event.wheelDeltaY : event.deltaY * scale));
}, { passive: false });

// ---------- Touch as a trackpad ----------
// One finger moves, a tap clicks, two fingers scroll, a two-finger tap right-clicks, and a tap
// followed by a drag holds the button down.

const fingers = new Map();
let gesture = null, lastTap = 0;
const TAP_MS = 250, TAP_PX = 10, SPEED = 1.6;

function click(button) {
  press(wire.moveBy(0, 0));
  press(wire.mouseButton(button, true));
  press(wire.mouseButton(button, false));
}

function onTouch(event) {
  if (event.pointerType !== "touch" || !pressed("touch")) return;
  event.preventDefault();
  const { pointerId, clientX: x, clientY: y } = event;
  if (event.type === "pointerdown") {
    fingers.set(pointerId, { x, y });
    video.setPointerCapture(pointerId);
    if (fingers.size === 1) {
      gesture = { at: performance.now(), far: 0, most: 1, drag: performance.now() - lastTap < TAP_MS };
      if (gesture.drag) { heldButtons.add(0); press(wire.mouseButton(0, true)); }
    } else if (gesture) gesture.most = Math.max(gesture.most, fingers.size);
    return;
  }
  const finger = fingers.get(pointerId);
  if (!finger || !gesture) return;
  if (event.type === "pointermove") {
    const dx = x - finger.x, dy = y - finger.y;
    finger.x = x;
    finger.y = y;
    gesture.far += Math.hypot(dx, dy);
    if (gesture.most === 1) move(wire.moveBy(dx * SPEED, dy * SPEED));
    // Each of the two fingers reports the same movement.
    else if (gesture.far > TAP_PX) press(wire.wheel(-dx * 2, -dy * 2));
    return;
  }
  fingers.delete(pointerId);
  if (fingers.size) return;
  const tap = event.type === "pointerup" && gesture.far < TAP_PX && performance.now() - gesture.at < TAP_MS;
  if (gesture.drag) { heldButtons.delete(0); press(wire.mouseButton(0, false)); }
  else if (tap) { click(gesture.most > 1 ? 2 : 0); if (gesture.most === 1) lastTap = performance.now(); }
  gesture = null;
}
for (const type of ["pointerdown", "pointermove", "pointerup", "pointercancel"]) video.addEventListener(type, onTouch);

// ---------- Controllers ----------

let touchPad = null, lastPad = "", lastPadAt = 0;

function realPad() {
  return (navigator.getGamepads?.() ?? []).find((pad) => pad?.connected && pad.mapping === "standard") ?? null;
}

setInterval(() => {
  if (stage.hidden || !document.hasFocus()) return;
  const real = realPad();
  const state = real ? wire.readPad(real) : touchPad;
  // The host keeps a controller only for guests that have one.
  if (!state && !lastPad) return;
  const next = JSON.stringify(state ?? wire.NEUTRAL), now = performance.now();
  // Repeated, since one that got lost would leave a button stuck.
  if (next === lastPad && now - lastPadAt < 100) return;
  move(wire.gamepad(state ?? wire.NEUTRAL));
  lastPad = state ? next : "";
  lastPadAt = now;
}, 8);

function rumble({ large, small }) {
  const motor = realPad()?.vibrationActuator;
  if (!motor) return;
  if (!large && !small) void motor.reset?.();
  else void motor.playEffect?.("dual-rumble", { duration: 2000, strongMagnitude: large, weakMagnitude: small }).catch(() => {});
}

/** The controller drawn on the screen. */
function buildPad() {
  const place = (element, styles) => $("pad").append(Object.assign(element, { style: styles }));
  const hold = (element, change) => {
    const set = (on) => (event) => {
      event.preventDefault();
      event.stopPropagation();
      if (on) element.setPointerCapture(event.pointerId);
      element.classList.toggle("on", on);
      if (touchPad) change(on);
    };
    element.onpointerdown = set(true);
    element.onpointerup = element.onpointercancel = set(false);
  };
  const button = (label, name, styles, change, wide) => {
    const element = document.createElement("button");
    element.textContent = label;
    element.setAttribute("aria-label", name);
    element.tabIndex = -1;
    if (wide) element.className = "wide";
    hold(element, change);
    place(element, styles);
  };
  const bit = (index) => (on) => { touchPad.buttons = on ? touchPad.buttons | wire.PAD_BITS[index] : touchPad.buttons & ~wire.PAD_BITS[index]; };
  const trigger = (index) => (on) => { touchPad.triggers[index] = on ? 255 : 0; };
  const right = (x, y) => `right:${x}px;bottom:${y}px`, left = (x, y) => `left:${x}px;bottom:${y}px`;
  button("A", "A", right(74, 150), bit(0));
  button("B", "B", right(20, 204), bit(1));
  button("X", "X", right(128, 204), bit(2));
  button("Y", "Y", right(74, 258), bit(3));
  button("▲", "Up", left(74, 258), bit(12));
  button("▼", "Down", left(74, 150), bit(13));
  button("◀", "Left", left(20, 204), bit(14));
  button("▶", "Right", left(128, 204), bit(15));
  button("LT", "Left trigger", left(20, 362), trigger(0), true);
  button("LB", "Left shoulder", left(20, 318), bit(4), true);
  button("RT", "Right trigger", right(20, 362), trigger(1), true);
  button("RB", "Right shoulder", right(20, 318), bit(5), true);
  button("Back", "Back", "left:calc(50% - 72px);bottom:var(--middle)", bit(8), true);
  button("Start", "Start", "left:calc(50% + 8px);bottom:var(--middle)", bit(9), true);
  const stick = (first, styles) => {
    const element = document.createElement("div"), knob = document.createElement("i");
    element.className = "stick";
    element.append(knob);
    const set = (event) => {
      event.preventDefault();
      const box = element.getBoundingClientRect(), reach = box.width / 2;
      let x = 0, y = 0;
      if (event.type === "pointerdown") element.setPointerCapture(event.pointerId);
      if (event.type !== "pointerup" && event.type !== "pointercancel") {
        if (!element.hasPointerCapture(event.pointerId)) return;
        x = (event.clientX - box.left - reach) / (reach * 0.7);
        y = (event.clientY - box.top - reach) / (reach * 0.7);
        const length = Math.max(1, Math.hypot(x, y));
        x /= length;
        y /= length;
      }
      knob.style.translate = `${x * reach * 0.6}px ${y * reach * 0.6}px`;
      if (touchPad) {
        touchPad.axes[first] = Math.round(x * 32767);
        touchPad.axes[first + 1] = Math.round(-y * 32767);
      }
    };
    element.onpointerdown = element.onpointermove = element.onpointerup = element.onpointercancel = set;
    place(element, styles);
  };
  stick(0, left(20, 12));
  stick(2, right(20, 12));
}
buildPad();

// ---------- Start ----------

$("name").value = memory.get("name") ?? "";
// The sound may have to wait for a tap, for example after the page came back by itself.
addEventListener("pointerdown", () => { if (peer && audio.paused) void audio.play().catch(() => {}); });
if (!secret) {
  $("go").disabled = true;
  say("Part of the link is missing. Ask for it again and open the whole link.");
} else if (/FBAN|FBAV|Instagram|; wv\)/.test(navigator.userAgent)) {
  say("You opened this inside another app. If anything doesn't work, open the link in Chrome or Safari instead, before you join.");
}
$("join").onsubmit = (event) => {
  event.preventDefault();
  memory.set("name", $("name").value.trim());
  tries = 0;
  // Started by a tap, so the browser lets the sound play.
  void audio.play().catch(() => {});
  void join().catch(() => {});
};
