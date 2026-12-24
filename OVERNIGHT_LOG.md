# Overnight log

## Baseline (7.17.0)
- `cargo test --lib`: 484 passed, 4 failed, 21 ignored while the PC was busy. All four passed when run alone; they measure timing.
- `cargo clippy`: more than 100 findings, nearly all `unwrap` in tests.
- `tsc`, page tests, page build and the Linux and Android type checks: clean.

## Phase 1: diagnostics
- `report.rs` tests: 4 of 4. Page diagnostics tests: 3 of 3. `tsc` clean. Linux type check clean.
- `vmax.exe --self-test` run on Windows 11: names both graphics cards, NVENC and AMF encoders, exit 0.
- **Needs Linux:** `--self-test` and "Copy diagnostics" on a real Wayland and X11 desktop.

## Phase 2: browser viewer
- Rust: 2 tests with a stand-in browser (page, foreign website refused, one-time link, limits, key press, H.264 picture, removal, approval number). 1 opt-in test through a real Cloudflare address: page and handshake work, address closes when hosting ends.
- Page: 6 tests of the packet format against the app's own key table.
- Tried in a real Chromium on this PC: 1920x1080, H.264, RTT 2 to 4 ms, buffer 7 to 31 ms, decode 1 to 8 ms. Mouse, keys, wheel, on-screen controller, leaving and joining again work.
- Full suite: 489 passed, 5 failed while another program used the CPU. The five measure timing; alone they passed 3 times out of 3.
- **Needs other hardware:** Safari on iPhone and iPad, Firefox, a real controller in the browser, a guest on another network.

## Phase 3: Linux Wayland
- Windows: 14 input tests pass, including the new key. Linux: code and tests type-check from Windows; the repair-command test was copied out and passes.
- **Needs a Linux PC:** the shortcut question on GNOME, KDE and Hyprland; `--self-test` on Wayland; typing é, ñ, ü through `wtype` on Sway or Hyprland. The Linux CI job runs the rest.

## Phase 4: connections and relay
- App: 78 tests for addresses, port mapping and links pass, including a stand-in NAT-PMP router. Relay: 42 pass, including forwarding both ways on this PC, the speed limit, the limit on guesses and the open mode.
- The relay's Docker build was broken before v8 (a source file was missing from it). The exact file list it copies now builds here; Docker itself is not on this PC.
- **Needs other hardware:** a router with NAT-PMP, two PCs in one Tailscale, ZeroTier or WireGuard network, the systemd unit, `docker build`.

## Phase 5: codecs, sound, statistics, benchmark
- 33 tests for codecs, sound and the benchmark pass. Linux and Android type checks exit 0. Page: 84 tests pass, `tsc` clean. The stats line and the self-test button were looked at in a browser.
- Benchmark on this PC (RTX 3050, H.265, 1080p60, debug build, nearly still screen): 0 of 600 frames dropped. Total p50 11.8, p95 14.1, p99 18.6 ms, of which encoding is 10.7 ms.
- **Needs other hardware:** AV1 streaming (RTX 40, RX 7000 or Intel Arc as host; this PC cannot encode AV1), the voice-chat separation on a Linux host with PipeWire, `--benchmark` on Linux.

## Phase 6: packages, signing, security document
- `tests/packaging.test.ts`: 2 of 2. `winget validate` on the generated files: succeeded. The workflow and the Flatpak file parse as YAML, the metainfo as XML.
- The packaging and checksum step was run twice on this PC with stand-in files: same bytes both times, `sha256sum -c` passes.
- **Needs other hardware or accounts:** `flatpak-builder` (Linux), `makepkg` (Arch), a real `winget install --manifest` after the release exists, Azure signing with a paid account, one full run of the release workflow.
