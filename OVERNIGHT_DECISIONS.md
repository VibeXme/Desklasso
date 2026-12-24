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
