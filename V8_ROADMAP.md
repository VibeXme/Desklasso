# Desklasso v8 roadmap

Branch `feat/v8-overnight`, cut from 7.17.0 (4ba1b35). Each phase ends in one compiling commit.

| Phase | Already there in 7.17.0 | Added in v8 |
|---|---|---|
| 1 Diagnostics | Stream and host text reports, Linux `--self-test` | System, GPU, encoders, capture method, last 20 problems, one scrubber, Markdown block, copy button on errors and in Settings, Windows `--self-test` |
| 2 Browser viewer | str0m link, H.264 and Opus, one-time keys, guest slots, Cloudflare tunnel | A page the host serves, browser link in the invite panel, mouse/keys/touch/controller over data channels |
| 3 Linux Wayland | Portal screen sharing and input, keysym typing, X11 app keys | GlobalShortcuts portal, deeper `--self-test` with fix commands |
| 4 Network | UPnP, NAT detection, relay with UDP mode | Mesh and LAN first, NAT-PMP, path badge, relay limits, loopback test, systemd unit |
| 5 Media | Codec tiers, HDR to SDR, process loopback | Stats strip, `--benchmark`, check of codec order and voice exclusion |
| 6 Packaging | PKGBUILD, SignPath, signing script | Flatpak, winget, `.SRCINFO`, `SHA256SUMS.txt`, Azure signing hook, `SECURITY_AND_PROTOCOL.md` |

## Rules for every phase

- The app's existing permission checks stay the only way in. New ways to connect call them, never copy them.
- No new heavy dependency. What is already in the tree is used first.
- Code for another system is behind `cfg` and type-checked from here; what needs that system is listed in `OVERNIGHT_LOG.md`.
- `cargo test`, the page tests, `tsc`, and the Linux check run before each commit. `cargo clippy` may not get worse than its baseline.
