<p align="center">
  <a href="https://vibexme.github.io/Desklasso/"><img src="docs/screenshots/banner.png" alt="Desklasso: play your PC from your phone. Click to open the website and try the demo." width="100%"></a>
</p>

<p align="center">
  <a href="https://github.com/VibeXme/Desklasso/releases/latest"><img src="https://img.shields.io/github/v/release/VibeXme/Desklasso?style=for-the-badge&label=version&color=ff7a00&labelColor=0b1720" alt="Latest version"></a>
  <a href="https://github.com/VibeXme/Desklasso/releases"><img src="https://img.shields.io/github/downloads/VibeXme/Desklasso/total?style=for-the-badge&color=19dceb&labelColor=0b1720" alt="Total downloads"></a>
</p>

<h1 align="center">Desklasso: play your PC from your phone</h1>

<p align="center"><b>Free remote desktop and PC game streaming for Windows, Linux and Android.</b><br>Desklasso streams your Windows or Linux PC to an Android phone or another PC. Share a link, and whoever opens it sees your screen and can use your mouse, keyboard and controller. Free, no ads, no account needed.</p>


<p align="center">
  <a href="https://vibexme.github.io/Desklasso/"><b>Website and demo</b></a> ·
  <a href="https://vibexme.github.io/Desklasso/start.html">Your first stream</a> ·
  <a href="https://vibexme.github.io/Desklasso/linux.html">Desklasso on Linux</a> ·
  <a href="https://vibexme.github.io/Desklasso/away.html">Play away from home</a> ·
  <a href="release-notes.md">What's new</a>
</p>

<p align="center">The website has a demo you can play in your browser: aim from your phone, set the ping yourself, and feel what 40 ms is like.</p>

## What people use it for

- **Play PC games on a phone or Chromebook.** The game runs on your PC, the phone shows it and sends your controls. [How](https://vibexme.github.io/Desklasso/play-pc-games-on-phone.html)
- **Play local co-op games online.** Up to 4 friends join your PC with a link, each with their own controller. Only you need the game. [How](https://vibexme.github.io/Desklasso/play-local-co-op-online.html)
- **Talk and share your screen.** Voice chat for up to 8 people, with or without a game running, with text chat, files and a preview of each shared screen. [How](https://vibexme.github.io/Desklasso/voice-chat.html)
- **Host from Linux.** Works on X11 and Wayland, with packages for Arch, Ubuntu, Debian and Fedora. [How](https://vibexme.github.io/Desklasso/linux.html)

<img src="docs/screenshots/voice.webp" alt="A Desklasso voice chat with four people, one of them sharing their screen" width="100%">

## Download

Install Desklasso on both devices: the PC you share, and the phone or computer you watch on. Both should run the same version.

| Your device | File | What it does |
| --- | --- | --- |
| **Windows 10 or 11** | [Desklasso.exe](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso.exe) or [Desklasso-Setup.exe](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Setup.exe) | Host or view. Portable `Desklasso.exe` or installer with Start Menu shortcuts and optional UAC service |
| **Android 8 or later** | [Desklasso-Android-arm64.apk](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Android-arm64.apk) | View and control, with a touch mouse, on-screen controller and PC key bar |
| **Chromebook** | [Desklasso-Chromebook.apk](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Chromebook.apk) | View and control a PC, or show the Chromebook's screen. [How to install it](#chromebook) |
| **Linux, any recent 64-bit distro** | [AppImage](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Linux-x86_64.AppImage) | Host or view. One file, nothing to install, updates itself |
| **Ubuntu or Debian** | [.deb](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Linux-amd64.deb) | Host or view. Also sets up the virtual keyboard, mouse and controller |
| **Fedora** | [.rpm](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Linux-x86_64.rpm) | Host or view. Also sets up the virtual keyboard, mouse and controller |
| **Arch Linux** | [PKGBUILD](https://github.com/VibeXme/Desklasso/releases/latest/download/PKGBUILD) and [desklasso.install](https://github.com/VibeXme/Desklasso/releases/latest/download/desklasso.install) | Host or view. Put both in one folder and run `makepkg -si` |

Older versions are on the [releases page](https://github.com/VibeXme/Desklasso/releases).

> [!NOTE]
> Desklasso isn't code-signed, so Windows shows "Unknown publisher". Download it only from the [website](https://vibexme.github.io/Desklasso/#download) or the GitHub releases page. On Windows, Desklasso asks to run as administrator, so people you let in can use apps like Task Manager. You can turn that off in Settings.

**Updates:** Desklasso looks for new versions by itself. Windows and the AppImage download the update and use it the next time you open Desklasso. Android, .deb and .rpm show **Update now** and ask you to confirm. If Android refuses an update, uninstall Desklasso and install the new version. You can turn this off in Settings.

### Chromebook

Chromebooks install apps from outside the Play Store through their Linux terminal. This needs a Chromebook that runs Android apps, and one managed by a school or workplace usually blocks it.

1. In ChromeOS **Settings**, search for **Linux** and turn on the Linux development environment.
2. On the same Linux page, open **Develop Android apps** and turn on **ADB debugging**. The Chromebook restarts.
3. Download [Desklasso-Chromebook.apk](https://github.com/VibeXme/Desklasso/releases/latest/download/Desklasso-Chromebook.apk) and move it to **Linux files** in the Files app.
4. Open **Terminal**, choose **penguin**, and run these one at a time. Allow the connection when ChromeOS asks, then run the last one again if it failed.

```
sudo apt install -y adb
adb connect arc
adb install -r Desklasso-Chromebook.apk
```

If it says there is more than one device, run `adb devices` and use one of the names it lists: `adb -s emulator-5554 install -r Desklasso-Chromebook.apk`.

To show the Chromebook's screen, open **Host**, press **Start hosting** and allow the whole screen. Guests can only watch: ChromeOS doesn't let apps pass on a guest's mouse, keyboard or controller, or the Chromebook's sound. Some Chromebooks may send a black picture.

## Your first stream

1. **On the PC you want to share,** open **Host** and press **Start hosting**. On Linux with Wayland, your desktop asks which screen to share.
2. **Send the invite.** Copy the invite link and send it in any chat, show the QR code, or read out the short code.
3. **On the other device,** tap the link and press **Open Desklasso**. Or open **Connect**, paste the link or code (or tap **Scan QR**) and press **Join**.

Someone who types only the short code waits until you allow them in, and both screens show the same number so you know it's them. The [first stream guide](https://vibexme.github.io/Desklasso/start.html) walks through it with pictures.

> [!WARNING]
> Treat the invite link like a password. Whoever has the full link joins right away, without asking, and can control your PC while you're hosting. For one guest, a **One-time link** on the Host page is safer.

<details>
<summary><b>Join your own devices without a link</b></summary>

1. Sign in to the same Desklasso account on both devices.
2. On your PC, open **Host** and turn on **Always available**.
3. On the other device, open **Connect** and pick your PC.

There's no code and no approval, so use a strong password for your account.

</details>

## Screenshots

| Host your PC | Send one link | Watch it live |
| --- | --- | --- |
| ![The Host page: pick a screen and press Start hosting](docs/screenshots/host.webp) | ![The invite: a link, a QR code and a short code](docs/screenshots/invite.webp) | ![Hosting: who joined, what they control, and how the link is doing](docs/screenshots/live.webp) |

<details>
<summary><b>On a phone, and the host settings</b></summary>

<p>
  <img src="docs/screenshots/phone-connect.webp" alt="The Connect page on an Android phone, with a box for an invite link or code" width="260">
  <img src="docs/screenshots/settings.webp" alt="Host settings for resolution, frame rate and bitrate" width="520">
</p>

</details>

## What you get

**Picture and sound**
- **1080p at 60 FPS by default**, encoded and decoded on your graphics hardware. Presets go up to 1440p at 120 FPS on a home network.
- **Hardware encoding on NVIDIA, AMD and Intel graphics**, built-in graphics included. If no graphics card can encode, Desklasso uses the processor. Pick one in **Encode with** in host settings.
- **HDR and 10-bit Windows desktops look right.** The host converts them to normal colour before encoding.
- **The PC's sound comes with the picture.** Leave chosen apps out of it if you like.
- **A phone, tablet or laptop as an extra display.** On Windows, a viewer's device can become one more screen in its own size while it watches, over USB, a LAN cable or Wi-Fi. It needs the free [Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/latest) and Desklasso running as administrator. On Android, turn on USB tethering to use the cable.
- **Watch any of the host's screens.** Switch while you stream with Ctrl+Shift+M, or Ctrl+Shift+D for the next one.

**Control**
- **Your phone is the mouse.** Swipe to look around in games, and hold Left or Right to drag or aim.
- **Trackpad gestures.** Pinch to zoom, and tap with three fingers for right-click.
- **PC keys on a phone.** A key bar adds Ctrl, Alt, Esc and the F keys, plus Alt+Tab and Task Manager in one tap.
- **Bring your controller.** Xbox and PlayStation controllers work, phone controllers and rumble work on Android, and you get on-screen controls without one.
- **A raw game mouse.** Mouse moves go out 1:1, with no Windows pointer acceleration. OTG and Bluetooth mice work on Android.
- **Aim by turning the phone.** Turn it on in the on-screen controller's editor.
- **Pens keep their pressure.** Draw on a tablet, and the drawing app on the host gets pressure, tilt and the eraser.
- **Settings per game.** Each game can have its own bitrate, frame rate and on-screen controller.
- **Touchscreen PCs and tablets work too.** On a touchscreen PC a tap lands where your finger is, and the picture can match a tablet's screen shape.

**Sharing**
- **Guests without the app.** Make a browser link, and a friend joins from Chrome, Edge, Firefox or Safari without installing anything.
- **Four players, one PC.** Everyone gets a controller slot. The first to join also gets the keyboard and mouse.
- **One-time links.** Make a link for one person that expires, and choose if they get the controller, keyboard or mouse.
- **Chat, voice and files.** Talk with push-to-talk or an open microphone, and drop files on the stream to send them.
- **Point and draw.** Draw on the shared screen without taking control. Lines fade after a few seconds.
- **Screenshots and recordings.** Save the stream you are watching, with sound, on your own device.
- **Shared clipboard.** Copy text or a picture on one computer and paste it on the other. Phones share text. It's off until you turn it on.
- **Your game list.** Show the others in the stream which games you have.
- **You decide what guests touch.** Keyboard, mouse and controller each have a switch, and one button takes all control back.
- **Friends.** Share this computer with a friend, join theirs from the Friends page, and see who is watching and their ping.
- **Your own devices, no codes.** Sign in if you like, and your PC shows up on your phone, ready to connect.
- **Wake a sleeping PC.** Press **Wake up** next to it. The PC's network card must allow it, and from outside your home another of your devices has to be on there with Desklasso open.
- **Privacy at the desk.** A Windows host can turn its own screen black while someone is connected, and lock when they leave. The Start menu and notifications can still show.

**Everyday use**
- **Host from Windows or Linux**, and watch from Windows, Linux, Android or a Chromebook. A Chromebook can also show its screen.
- **A small overlay for your games.** See who is talking, new messages, FPS and ping over the game. Press Ctrl+Shift+O to turn it on or off. F6 hides FPS and ping, F7 hides the voices, and F8 hides everything.
- **In your language.** English, Spanish, Portuguese, French, German and Hindi.
- **Plain answers when it lags.** Desklasso names the cause of a stutter while you stream, and suggests a fix.
- **A small window on Android.** Keep watching while you use another app.
- **No account needed.** Sign in only if you want your devices and settings to follow you.
- **Stays up to date** by itself.

By default, Windows' own Yes/No administrator prompts (UAC) and the lock screen are protected from ordinary apps. You can opt in to installing the `DesklassoService` background service during `Desklasso-Setup.exe` or in **Settings → General** (note: anyone you allow to control your PC — including friends with Skip approval — can answer administrator prompts while it is enabled).

## How it connects

Desklasso is built for Wi-Fi that isn't perfect, and for playing over the internet, not only at home.

- **Direct first.** Your devices connect straight to each other when they can, over IPv6 or IPv4, with UPnP and port prediction for strict routers. A relay takes over only when the direct path fails or turns bad.
- **Direct only, if you want it.** Turn on **Direct only, never relay** in **Host options** on the Host page. If no direct path opens, the stream stops and says why instead of using the relay.
- **Lost packets come back.** On a nearby connection Desklasso asks for the missing pieces again, so a dropped packet doesn't freeze the picture.
- **Bitrate that backs off.** When the link fills up, Desklasso lowers the bitrate to keep your ping down, down to 1 Mbps on a very slow link, then climbs back.
- **Steadier far away with a free relay.** Guests never set anything up. On the host, a free relay account takes about three minutes. The [away from home guide](https://vibexme.github.io/Desklasso/away.html) shows how, and the [setup guide](SETUP.md) covers every optional step, including a self-hosted relay.

The overlay shows how the two devices found each other: **Direct LAN**, **Direct P2P** (over the internet) or **Direct Mesh** (Tailscale, ZeroTier or WireGuard) is the best case, and **Relay** means the backup is carrying the stream.

## Security and privacy

Letting someone control your computer takes trust. Here is what Desklasso does, and what stays up to you.

**What Desklasso does**
- **Encrypts the session.** The default connection is QUIC over UDP with TLS. Direct links use ChaCha20-Poly1305. The optional Legacy Raw UDP mode isn't encrypted.
- **Checks who it talks to.** The invite link carries the host's public key, and a device with another key can't answer in its place.
- **Asks you about codes.** Someone who types only the short code waits until you allow them.
- **Keeps your screen private.** No ads, no analytics, and we don't record or store your screen. See the [Privacy Policy](PRIVACY.md).

**What stays up to you**
- **Guard the invite link.** Whoever has the full link joins right away while you're hosting.
- **Use a strong account password.** With **Always available** on, your account opens your PC without a code.
- **Get Desklasso from here or the website**, since it isn't code-signed. Each release from version 8 lists its checksums in `SHA256SUMS.txt`.

[Security and protocol](SECURITY_AND_PROTOCOL.md) has the details, with the known limits.

## Desklasso on Linux

Every Linux download can host and view, on X11 and Wayland. The [Linux guide](https://vibexme.github.io/Desklasso/linux.html) covers installing, the self-test and fixes.

```sh
# AppImage: make it runnable, check it works, then open it
chmod +x Desklasso-Linux-x86_64.AppImage
./Desklasso-Linux-x86_64.AppImage --self-test
./Desklasso-Linux-x86_64.AppImage

# Ubuntu or Debian
sudo apt install ./Desklasso-Linux-amd64.deb

# Fedora
sudo dnf install ./Desklasso-Linux-x86_64.rpm
```

The self-test checks screen capture, video encoding and decoding on your PC. `--benchmark` streams your screen to itself for eleven seconds and prints how long each step takes. Both also work on Windows, from a terminal.

<details>
<summary><b>When can a Linux PC host?</b></summary>

| Situation | Hosting |
| --- | --- |
| X11 desktop | Yes, without a question on the screen |
| GNOME, KDE and other Wayland desktops with a screen sharing portal | Yes. The desktop asks once which screen to share |
| Hosting that starts by itself on Wayland | Yes, after you allowed the screen once by hand, where the desktop remembers it |
| No hardware encoder | Yes, on the processor, with more load and delay |
| `/dev/uinput` not allowed | Guests only watch until you press "Install controller driver" on the Host page |
| Wayland desktop without a portal or PipeWire | No. Desklasso names the packages that are missing |
| No desktop running, such as a server without a screen, or the login screen | No |
| ARM computers, such as a Raspberry Pi | No download yet |

</details>

<details>
<summary><b>Fixes for common Linux problems</b></summary>

**Viewers can watch but not control the PC.** Press **Install controller driver** on the Host page, then sign out and back in.

**The viewer is stuck on "Awaiting keyframe".** Your PC is missing the H.264 decoder:

- Arch: `sudo pacman -S gst-libav gst-plugins-good gst-plugins-bad gst-plugin-va gst-plugin-gtk` (add `intel-media-driver` for Intel graphics)
- Ubuntu or Debian: `sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad gstreamer1.0-gl gstreamer1.0-gtk3`
- Fedora: `sudo dnf install gstreamer1-plugin-openh264 gstreamer1-plugins-good-gtk gstreamer1-plugins-bad-free`

**Push-to-talk or the overlay keys do nothing in a game.** On Wayland your desktop asks once whether Desklasso may use these keys, and you can change them in its keyboard settings. F6 to F8 only work while Desklasso is in front there. On X11 they all work everywhere.

**Text typed on a phone comes out wrong.** On Wayland desktops that don't let apps type text, phone typing needs a US keyboard layout on the PC.

**The AppImage does not open at all.** Some distributions leave out FUSE. Run it with `--appimage-extract-and-run`.

</details>

## If the stream stutters

Look at the stats bar at the top of the stream. It tells you where the trouble is.

| What you see | Where the trouble is | What helps |
| --- | --- | --- |
| **Loss** stays above 2% | Weak or crowded Wi-Fi, or mobile data | Use 5 GHz Wi-Fi or a cable, or move closer to the router |
| **Ping** keeps jumping | The connection is full or unstable | Lower the bitrate, and pause downloads and uploads |
| **Encode** is above 16 ms and FPS is low | The host PC is busy | Limit the game's FPS, or lower the resolution |
| **Decode** is above 16 ms | The viewing device is too slow | Lower the resolution or frame rate |
| The connection says **Relay** | There is no direct path | [Add a free relay account](https://vibexme.github.io/Desklasso/away.html), or turn on UPnP or IPv6 on the host's router |

A relay can't fix bad Wi-Fi, so move the host to a cable or 5 GHz Wi-Fi first. Desklasso repairs lost packets and smooths out uneven ones, but it can't hide a connection that stops completely.

Still stuck? Press **Copy diagnostics** in the stream panel and [report a problem](https://github.com/VibeXme/Desklasso/issues).

## Questions

<details>
<summary><b>Is Desklasso free?</b></summary>

Yes. Desklasso is free to download and use, with no ads and no account needed. It's also open source under the [GPL-3.0](LICENSE).

</details>

<details>
<summary><b>Is it like Parsec, Moonlight or Steam Remote Play?</b></summary>

It does the same kind of job: your PC runs the game or app, and you see and control it from another device. Desklasso streams the whole desktop, so any game or app works, it hosts from Windows and Linux, and the Windows version is a single file with no installer.

</details>

<details>
<summary><b>Can I play my PC games on my Android phone?</b></summary>

Yes. Install Desklasso on the PC and on the phone, start hosting on the PC, and open the invite link on the phone. You can play with a controller, or use the phone's screen as a touch mouse and controller.

</details>

<details>
<summary><b>Does it work away from home?</b></summary>

Yes. Desklasso tries a direct connection first and falls back to a relay. For long distances you can add a free relay account, which takes about three minutes. The [away from home guide](https://vibexme.github.io/Desklasso/away.html) shows how.

</details>

<details>
<summary><b>Can I host from Linux?</b></summary>

Yes, with any of the Linux downloads, including the AppImage. Hosting on Linux is newer than on Windows, and on Wayland your desktop asks which screen to share. See [Desklasso on Linux](https://vibexme.github.io/Desklasso/linux.html).

</details>

<details>
<summary><b>Which graphics cards work for hosting?</b></summary>

NVIDIA, AMD and Intel graphics can all encode the stream, built-in graphics included. Without one that can, Desklasso encodes on the processor, which is slower.

</details>

<details>
<summary><b>Is there a Mac or iPhone version?</b></summary>

Not at the moment. Desklasso hosts on Windows and Linux, and you can watch from Windows, Android, Linux and Chromebooks.

</details>

<details>
<summary><b>Can someone join my PC without me knowing?</b></summary>

With the default settings they need one of these: your invite link or your own Desklasso account. Someone with only the short code waits until you allow them.

</details>

## For developers

[CONTRIBUTING.md](CONTRIBUTING.md) covers the checks and pull requests. Report security problems as [SECURITY.md](SECURITY.md) says, not in an issue.

### How it is built

Desklasso is a [Tauri 2](https://tauri.app) app. The interface is React and TypeScript; everything that captures, encodes, sends and injects is Rust.

- **Host:** captures the screen (Desktop Duplication on Windows, PipeWire or X11 on Linux), encodes it on the graphics card and sends it to up to four guests. It alone decides what each guest may do.
- **Viewer:** decodes with a built-in player on Windows, Linux and Android, or in a browser over WebRTC, and sends input back.
- **Connection:** an encrypted QUIC handshake (iroh), then the best direct path, or a relay if none opens.
- **Accounts (optional):** Firebase Authentication and Firestore, guarded by [firebase/firestore.rules](firebase/firestore.rules). Streams never pass through them.
- **Relay (optional):** [relay-server](relay-server), a separate program you can host.

[Security and protocol](SECURITY_AND_PROTOCOL.md) goes deeper.

### Build from source

**Both systems:** [Rust](https://rustup.rs) stable and Node.js 22.

**Windows 10 or 11** also needs the Visual Studio 2022 Build Tools with **Desktop development with C++** and a Windows SDK. NSIS is only needed for the installer.

```powershell
git clone https://github.com/VibeXme/Desklasso.git
cd Desklasso
npm ci
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1 -SkipAndroid
```

The script also downloads the tunnel helper the app needs and checks its hash. Run it once before `npm run tauri dev`.

**Linux** (these are the packages for Ubuntu 22.04 or later):

```sh
sudo apt install libunwind-dev
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf \
  libasound2-dev libudev-dev libdbus-1-dev libssl-dev libxdo-dev cmake file rpm \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav
git clone https://github.com/VibeXme/Desklasso.git
cd Desklasso
npm ci
src-tauri/linux/fetch-cloudflared.sh
npm run tauri -- build --bundles deb
```

The package lands in `src-tauri/target/release/bundle/deb/`.

**Accounts and relays:** the app streams without any of them. To turn on sign-in and friends in your build, connect [your own Firebase project](SETUP.md#accounts-on-your-own-firebase-project). [.env.example](.env.example) lists every setting.

<details>
<summary><b>Run it and test it</b></summary>

```sh
npm ci
npm run tauri dev
```

The Vite dev server listens on <http://localhost:1420>, matching `devUrl` in
`src-tauri/tauri.conf.json`.

### Tests

```powershell
cd src-tauri
cargo test --lib
```

</details>

<details>
<summary><b>Build for Windows and Android</b></summary>

### Windows

Requirements:

- Rust stable, `x86_64-pc-windows-msvc` target
- Node.js 22
- Visual Studio 2022 Build Tools with the **Desktop development with C++** workload
- Windows 10/11 SDK
- NSIS (only for the installer)

```powershell
npm install
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1
```

Outputs at the repository root:

- `Desklasso.exe` — portable executable
- `Desklasso-Setup.exe` — NSIS installer (per-user, no UAC; installs WebView2 if missing)

To remove Windows' "Unknown publisher" warning, configure a code-signing certificate as described in [SIGNING.md](SIGNING.md). Without one, both files are left unsigned with a warning.

### Android

Requirements:

- Android SDK with platform `android-37.0` and build-tools `37.0.0`
- NDK `29.0.14206865`
- JDK 21
- Rust target `aarch64-linux-android`

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\setup_android_env.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\build_vmax_release.ps1 -SkipWindows -SkipInstaller
```

Output: `Desklasso-Android-arm64.apk`

> On Windows without Developer Mode, Tauri cannot create the jniLibs symlink, so
> the build script copies the compiled `libvmax_lib.so` into the Gradle project
> before packaging.

</details>

<details>
<summary><b>Set up or host a relay</b></summary>

For a regional **Auto** endpoint with room codes and authenticated TURN over UDP and TLS, use the [regional VPS deployment guide](deploy/server/README.md).

Desklasso prefers a direct QUIC path when the peers can establish one. For internet
hosting, the host app can automatically select from configured Desklasso
WebSocket relays. It verifies bidirectional packet forwarding and ranks the
working relays by the median of three packet round trips measured from the
host. This is a host-side comparison, so it does not predict the viewer's
network path or capture-to-display latency.

### Optional TURN over UDP

With a version 5.3.4 or later viewer and signaling server, a compatible Windows
host can use an authenticated IPv4 TURN allocation. To configure automatic
credentials on a host with Cloudflare Realtime TURN support, create a TURN key
in the Cloudflare dashboard and set
`VMAX_CLOUDFLARE_TURN_KEY_ID` and `VMAX_CLOUDFLARE_TURN_API_TOKEN` in the
host application's launch environment. The host requests temporary credentials
and uses the first advertised UDP endpoint that successfully allocates a relay.
Keep the scoped API token private and configure it only on the hosting machine.

For another provider or a fallback when Cloudflare is unavailable, set:

- `VMAX_TURN_SERVER` — UDP TURN endpoint as `hostname:port`, such as
  `turn.cloudflare.com:3478`.
- `VMAX_TURN_USERNAME` and `VMAX_TURN_PASSWORD` — TURN client credentials
  issued by your provider. Use scoped, short-lived credentials when available.

The viewer does not need those credentials. Desklasso verifies the UDP route with
authenticated packets before switching traffic to it. Direct UDP takes
priority, and WebSocket forwarding remains available when UDP is blocked
or the TURN allocation is unavailable. Update self-hosted signaling servers
so they can pass TURN addresses in session setup. Endpoint availability,
bandwidth charges and latency depend on the operator and network.

### Self-host a WebSocket signaling relay

To run a relay on a machine near your players:

```sh
cargo build --manifest-path relay-server/Cargo.toml --release --locked
VMAX_RELAY_PORT=8787 ./relay-server/target/release/desklasso-relay
```

The relay listens on loopback. Put a TLS reverse proxy with WebSocket support
in front of it. For example, use this Caddy configuration with your own DNS name:

```caddyfile
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

The same program can also pass on streams when no direct path opens. It never sees inside them:

```sh
VMAX_UDP_RELAY_SECRET=$(openssl rand -hex 16) ./desklasso-relay udp --bind 0.0.0.0:3479 --max-mbps 50
```

`--help` lists the options. [deploy/server](deploy/server/README.md) has a Docker setup and [deploy/udp-relay](deploy/udp-relay/README.md) a systemd service.

Run one instance per region and add the resulting `wss://` URLs in Network
options or as a comma-separated `VMAX_PUBLIC_RELAY_URLS` value on the
host. Use a regional DNS name for each instance so both peers reach the same
relay when using an invite. The relay software has no usage fee. Infrastructure
and bandwidth depend on your hosting provider.

</details>

<details>
<summary><b>Where things are in this repo</b></summary>

| Path | Purpose |
| --- | --- |
| `src/` | React + TypeScript frontend |
| `src-tauri/` | Rust backend (Tauri v2), capture, encode, transport |
| `src-tauri/windows/` | NSIS installer script and prerequisites |
| `relay-server/` | Signaling and stream relay you can host yourself |
| `packaging/` | WinGet and Flatpak files, and the script that fills them in for a release |
| `src-tauri/shaders/` | HLSL shaders for NV12/CAS presentation |
| `docs/screenshots/` | Screenshots used in this README |
| `gh-pages` branch | Sends the old website address to the new one, and holds the Google sign-in page. The website itself is in [vibexme.github.io](https://github.com/VibeXme/vibexme.github.io) |
| `tools/` | Asset generation helpers |
| `build_vmax_release.ps1` | Windows + installer + Android build driver |
| `setup_android_env.ps1` | Android SDK/JDK/NDK environment setup |

</details>

## License

Copyright © 2026 VibeXme and contributors.

Desklasso is free software under the [GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). You may use, study, change and share it. If you share a changed version, share its source under the same licence. It comes without any warranty.

Parts made by others keep their own licences, such as `cloudflared` (Apache 2.0) and the ViGEmBus driver, whose licence texts are in [src-tauri/resources](src-tauri/resources). The licence covers the code, not the Desklasso name and logo: please give a changed version its own name.

The [Terms of Use](TERMS.md) and [Privacy Policy](PRIVACY.md) cover the official apps, website and account service.
