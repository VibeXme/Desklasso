# Decisions made overnight

## General
- **Base version.** The plan names 7.13.2; the repository was already at 7.17.0. v8 builds on 7.17.0, so parts that exist are extended, not written again.
- **Nothing is published.** Pushing to `main` starts a public release. All v8 work stays on the local branch `feat/v8-overnight`.
- **Clippy.** The code had more than 100 findings before v8 (nearly all `unwrap` in tests). The bar is "no new findings", not zero.

## Phase 1: diagnostics
- **One scrubber, in Rust.** Every report goes through `report::finish_report`, also the ones the page builds. A second scrubber in the page would drift from it.
- **All addresses are removed, not only private ones.** A public address identifies a home connection in a public issue just as well.
- **Problems are scrubbed before they are stored**, so nothing private waits in memory for a copy.
- **The Markdown block is a plain `text` fence.** It keeps the columns readable and nothing in it can turn into a link or a mention on GitHub.
- **Windows `--self-test` lists, it does not encode.** Real encoding is measured by `--benchmark` (phase 5).

## Phase 2: browser viewer
- **One link type, not two.** The page speaks the app's own packets over two data channels, and the host reuses its existing WebRTC link. Every rule (one-time link, approval, seats, permissions, removal) is the same code as for app guests.
- **No re-encoding, High profile kept.** The host sends the H.264 it already makes. The plan named constrained baseline, but every current browser decodes High, and switching would cost quality for app guests in the same room.
- **The room drops to H.264 while a browser watches.** One encoder feeds everyone. The invite panel says so.
- **The page comes through the Cloudflare helper that is already in the app.** Pointer lock, controllers and the clipboard need `https`, and a home PC has no certificate. Cloudflare carries the page and the handshake, never the picture or input. Whoever controls the tunnel could change the page, so app guests stay the safer choice; `SECURITY_AND_PROTOCOL.md` says this.
- **No WebTransport fast path.** The WebRTC path measured 7 to 31 ms of buffer and 2 ms of decoding here. A second media path would double the code for little.
- **No relay for browsers unless the host has a TURN server.** App guests use a public relay the browser cannot speak to. The page says plainly when no direct way exists.

## Phase 3: Linux Wayland
- **Three global keys, not all of them:** push-to-talk (Ctrl+Alt+V to start with), overlay (Ctrl+Shift+O), take control back (Ctrl+Shift+Backspace). A key the desktop grabs is kept from every program, so grabbing F6 to F8 would break games and the stream itself. The desktop's own settings can change all three.
- **Asked once.** If someone declines the desktop's question, Desklasso does not ask again until it restarts. The keys still work with Desklasso in front.
- **A guest cannot open the host's microphone.** Wayland does not say whose key it was, so a global key within 250 ms of a guest's key press is ignored. Cost: push-to-talk can need a second press while a guest is typing.
- **Taking control back is new on Windows and X11 too**, and only ever takes: pressing it twice changes nothing.
- **Text on Sway and Hyprland uses `wtype` when it is installed.** They lack the keyboard portal. A virtual keyboard protocol of our own would need a Wayland client library for this one case.
- **The self-test prints commands, it does not run them.**

## Phase 4: connections and relay
- **The first direct answer wins, wherever it comes from.** All addresses are tried at once: home network, mesh, internet. A mesh is not forced over a public path that answered sooner, because Tailscale may itself be going through one of its relays. A home or mesh answer no longer waits a quarter second for IPv6.
- **NAT-PMP runs next to UPnP**, not after it. It costs one small packet and helps routers that have only that.
- **The badge has four words.** IPv4 or IPv6, and why a relay was needed, are in its tooltip and in the copied report.
- **The relay program is now called `desklasso-relay`.** The settings and environment names did not change, so running servers keep working after the file is replaced.
- **The relay still needs a secret unless `--open` is given.** An open one only sends to peers that wrote to it first; otherwise anyone could use it to flood a stranger.
- **Over the limit means dropped packets, not a closed stream.** Desklasso already lowers its bitrate when packets get lost.

## Phase 5: codecs, sound, statistics, benchmark
- **AV1 goes first only where the fast path can play it.** The order is AV1, H.265, H.264. A Windows viewer puts AV1 first after its built-in player really opened an AV1 decoder; otherwise it names AV1 last. Without that check, a PC missing Microsoft's AV1 decoder would fall back to the slower page player. Phones and Linux keep H.265 or H.264 first, because AV1 was never tried there.
- **The host only encodes AV1 in hardware.** No such encoder means H.265, then H.264. Browser guests and several guests at once still get what all of them can play.
- **10-bit H.265 now sits beside H.265 in the order**, not ahead of AV1.
- **HDR needed nothing new.** The host already turns an HDR screen into a normal picture and says so.
- **Voice chat stays out of the shared sound.** Windows already did this for the usual device; it now also does when that device was picked by name. Linux records each program on its own, but only during a voice chat: outside one, the plain recording misses no short sound. Limit: another output picked by hand still carries the voices if voice chat plays there.
- **One stats line for everything:** codec, path, FPS, encode, RTT, decode, loss, bitrate. A narrow screen keeps FPS, RTT and loss. "Delay" and the resolution moved into the panel under it.
- **The benchmark uses session code from end to end**, over the encrypted direct link between two local sockets. Its first second (opening the encoder and decoder) is not counted. On Wayland it films a test picture, since the desktop would ask before sharing the screen.

## Phase 6: packages, signing, security document
- **One small script fills in everything:** `packaging/generate.mjs`, no dependencies. A missing value stops the release instead of shipping a broken manifest.
- **The WinGet folder is `manifests/v/VibeXme/Desklasso/<version>/` with three files,** which is what WinGet's own repository demands. One single file is only accepted for local tests.
- **The package files travel in `Desklasso-Packages.tar.gz`,** because GitHub renames files that start with a dot (`.SRCINFO`).
- **Checksums cover every file on the release page** except the list itself, sorted by name.
- **Flatpak repackages the released .deb.** Building from source needs the network, which flatpak-builder forbids, or a list of about 900 crates to maintain.
- **Flatpak permissions stay small.** Guests' controllers, and control of an X11 desktop, need `/dev/uinput`. Flatpak only gives that together with every device, so it is one command for those who want it. The tray icon is left out: it needs five more libraries.
- **Azure signing runs only when its secret exists,** and a file that is still unsigned afterwards stops the release. The action is pinned to the exact commit of v2.0.0. SignPath and the .pfx way stay as they were.
- **Nothing is submitted.** AUR, WinGet and Flathub each need the owner's account.
- **The security document names the weak spots too:** Cloudflare can read a browser guest's handshake, the matching numbers have a known gap, Legacy Raw UDP is not encrypted, updates trust the GitHub account.
