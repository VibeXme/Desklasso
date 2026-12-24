# Morning report: Desklasso v8

All six phases are built and committed on the local branch `feat/v8-overnight`. **Nothing is pushed or published.** The version number still says 7.17.0; it goes up when you decide to release.

## What is new

| Phase | You get |
| --- | --- |
| 1. Diagnostics | **Copy diagnostics** gives one report with addresses, names, codes and folders removed. `--self-test` now works on Windows too |
| 2. Browser guests | A friend opens a link in a browser and plays, with nothing to install. Same permissions, approval and one-time links as the app. This covers iPhone, iPad and Mac |
| 3. Linux Wayland | Push-to-talk, the overlay and "take control back" work while a game is in front. Better typing on Sway and Hyprland. The self-test prints the command that fixes each problem |
| 4. Connections | Home network, Tailscale, ZeroTier, WireGuard and internet addresses are tried at the same time. NAT-PMP routers. One badge that names the path. Your own relay is now `desklasso-relay`, with a speed limit and an open mode |
| 5. Video and sound | AV1 comes first where both sides handle it in hardware. Voice chat stays out of the shared sound. One stats line. `--benchmark` and a button for it |
| 6. Packages | WinGet, AUR and Flatpak files filled in by the release, `SHA256SUMS.txt`, optional Azure signing, `SECURITY_AND_PROTOCOL.md` |

On Windows, Linux X11 and Wayland, **Ctrl+Shift+Backspace takes control back** from every guest at once.

## Commits on `feat/v8-overnight`

| Commit | What |
| --- | --- |
| `e293ba6` | v8 phase 1: one scrubbed diagnostics report with a copy button, and --self-test on Windows |
| `d7d0ade` | v8 phase 2: guests can join from a web browser, without installing anything |
| `859615c` | v8 phase 3: global keys on Wayland, a key that takes control back, and a self-test that names the fix |
| `8b46cc3` | v8 phase 4: mesh networks, NAT-PMP, one path badge, and a relay with limits |
| `5c0a679` | v8 phase 5: AV1 first where it plays, one stats line, and a real benchmark |
| `102e21a` | v8 phase 6: WinGet, AUR and Flatpak files, checksums, Azure signing, and a security document |
| `d120c57` | v8 final checks: --benchmark no longer crashes when started from a terminal |

This report is one more commit on top.

The files are listed by `git diff --stat 4ba1b35 feat/v8-overnight`. Most of the new code is in `src-tauri/src/net/hybrid/web.rs` and `web/` (browser guests), `net/hybrid/benchmark.rs`, `report.rs`, `input/app_keys_linux.rs`, `stun.rs`, `wan_transport.rs`, `relay-server/`, `src/components/StatsStrip.tsx` and `packaging/`.

## Test results

| Check | Result |
| --- | --- |
| Rust, whole app | 497 passed, 1 failed, 24 skipped (they need a real session or hardware) |
| The one that failed, run alone | Passed 3 of 3. It measures timing and trips when the PC is busy |
| Relay | 42 passed |
| Page | 86 passed, type check clean, build done |
| Linux and Android code | Both type-check from this PC |
| `--self-test` and `--benchmark` in a terminal | Both work. The benchmark crashed on its first real start, and that is fixed |
| WinGet files | Accepted by `winget validate` |
| `cargo clippy` | Fails, as it did before v8; see "Good to know" |

## Benchmark

This PC: RTX 3050 Laptop, H.265, 1080p at 60 FPS, a build without optimisations, a nearly still screen.

```text
picture   this screen, 60 FPS asked, 60.0 shown, 0.7 Mbps
dropped   0 of 600 frames, 0 packets lost
               p50     p95     p99  ms
capture       0.09    0.14    0.20
encode        5.44    5.66    6.13
transport     0.52    0.80    4.82
decode        0.41    0.51    0.58
total         6.48    7.26   10.83
```

Both ends ran on one computer. A real session adds half the ping and the wait for each screen. Another run the same night gave a total of 11.8 ms (p50), with encoding at 10.7 ms, so compare several runs.

## How to try it

The installed app is still 7.17.0. The new build is `src-tauri\target\debug\vmax.exe`. It is a test build, and its window only opens while `npm run tauri dev` runs.

**The whole app** (close the installed Desklasso first, also in the tray)

```powershell
npm run tauri dev
```

**Browser guest:** start hosting, open **One-time link** on the Host page, choose **Browser (no install)**, press **Create link**, and open the link on a phone or another computer. It needs an internet connection, and the first one takes a few seconds.

**Benchmark** (films your screen for 11 seconds; also in Settings → General → Troubleshoot)

```powershell
.\src-tauri\target\debug\vmax.exe --benchmark | Out-Host
```

**Self-test**

```powershell
.\src-tauri\target\debug\vmax.exe --self-test | Out-Host
```

**Your own relay**, on a server with an open UDP port 3479 (`--help` shows every option)

```powershell
cargo build --release --manifest-path relay-server/Cargo.toml --locked
```

```sh
VMAX_UDP_RELAY_SECRET=<16 characters or more> ./relay-server/target/release/desklasso-relay udp --bind 0.0.0.0:3479 --max-mbps 50
```

**Package files**, from a folder with the release's `Desklasso-Setup.exe`, `Desklasso-Linux-amd64.deb`, `PKGBUILD` and `vmax.install`

```powershell
node packaging/generate.mjs <folder>
```

## Not tried yet, because this PC can't

- **Two real computers over the internet.** Every stream test ran on this PC.
- **iPhone, iPad, Safari, Firefox,** and a real controller in a browser. Chromium works.
- **Linux on a real desktop:** the shortcut question on GNOME, KDE and Hyprland, typing on Sway and Hyprland, voice kept out of the sound, `--benchmark`. The code is type-checked only.
- **AV1 streaming:** needs an RTX 40, RX 7000 or Intel Arc on the host.
- **A phone or Chromebook:** the Android code compiles, no app was built.
- **Routers with NAT-PMP, and a Tailscale, ZeroTier or WireGuard network.**
- **`flatpak-builder`, `makepkg`, `docker build`, the systemd service, Azure signing,** and one full run of the changed release workflow.

## Good to know

- **Browser guests trust Cloudflare for the page.** Picture and input go directly, but Cloudflare could read the handshake. The app has no such step. The details and other known limits are in [SECURITY_AND_PROTOCOL.md](SECURITY_AND_PROTOCOL.md).
- **`cargo clippy` fails, and did before v8.** The project forbids `unwrap` outside tests, and the code has it in 93 places, 2 of them new. Nothing in the release runs this check.
- **Waiting for your accounts:** sending the files to WinGet, AUR and Flathub, and Azure signing (a paid service, open to publishers from some countries only).
- **Windows may show a firewall question** for a test program. You can close it.
- Your own unfinished edits in `build_vmax_release.ps1` and `deploy/server/haproxy.cfg` were left alone and are not in these commits.

Why things were done this way is in [OVERNIGHT_DECISIONS.md](OVERNIGHT_DECISIONS.md), and every check is in [OVERNIGHT_LOG.md](OVERNIGHT_LOG.md).
