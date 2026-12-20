# Bundled internet helper

`cloudflared.exe` is the unmodified Cloudflare Windows amd64 2026.10.7
binary. Its Windows Authenticode signature was verified as valid, issued to
Cloudflare, Inc. The Apache 2.0 license is in `cloudflared-LICENSE`.
Source and releases: https://github.com/cloudflare/cloudflared

`cloudflared-linux-amd64` is the unmodified Cloudflare Linux amd64 2026.10.7
binary (SHA-256 `1f99fb518b83dec2ba8d870a7cc991d82a77e6196295a3d2754ba17ab9f91872`).
It is not kept in git: `src-tauri/linux/fetch-cloudflared.sh` downloads it from
Cloudflare's GitHub release and refuses any other bytes. CI runs it before building.

The Windows and x86-64 Linux programs embed the helper and extracts it to app-local data
on demand, verifying its bytes against the embedded copy before launch (on Linux it is
made readable and runnable only by the signed-in user).
Android does not embed or launch it. Desklasso owns the helper's process and binds
its signaling server only to a random loopback port. Closing Desklasso stops it.

This is a third-party reachability service, not a proprietary NAT bypass.
Quick Tunnel URLs change after restart, have no uptime guarantee, and are
intended for testing. Production needs a provisioned public Desklasso relay or
named tunnel. Do not hardcode a temporary URL as a shipping default.

`ViGEmBus.exe` is the official 1.22.0 installer from
https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0 . Its Authenticode
signature was verified as valid, signed by Nefarius Software Solutions e.U.
SHA-256: `89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A`.
It is embedded only for Windows and launched only when the user selects driver
installation; Windows controls elevation and the installer UI. ViGEmBus has
reached end of life. Its upstream license is in `ViGEmBus-LICENSE`.
