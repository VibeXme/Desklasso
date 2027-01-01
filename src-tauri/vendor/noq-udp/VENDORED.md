# noq-udp, vendored

This is noq-udp 1.5.0 from crates.io (MIT OR Apache-2.0), which iroh (voice chat, and a stream's sound) sends with.

It is here for one thing: marking packets for Quality of Service (`src-tauri/src/qos.rs`).
On Linux and Android the crate gives every packet its own TOS value, which replaces the one
set on the socket, so a mark has to be added in here. On Windows marks belong to a socket and a
destination, and iroh does not show its sockets, so the crate reports both.

The changes: `src/mark.rs`, its `pub mod mark` in `src/lib.rs`, and the lines that use
`crate::mark` in `src/unix.rs` and `src/windows.rs`. Tests, benches and what only they need
are left out.

To update, copy the new version and make the same changes. Desklasso does not build if they
are missing. `qos::tests` checks that marks really leave the socket.
