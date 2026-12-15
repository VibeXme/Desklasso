#!/bin/sh
# Puts Cloudflare's own Linux helper where internet.rs embeds it, and checks it against a pinned SHA-256.
# The build fails without it, like the Windows one (see src-tauri/resources/README.md).
set -eu
version=2026.10.7
sha256=1f99fb518b83dec2ba8d870a7cc991d82a77e6196295a3d2754ba17ab9f91872
target="$(dirname "$0")/../resources/cloudflared-linux-amd64"
if [ -f "$target" ] && echo "$sha256  $target" | sha256sum -c --status; then
  exit 0
fi
curl -fsSL --retry 3 -o "$target.part" \
  "https://github.com/cloudflare/cloudflared/releases/download/$version/cloudflared-linux-amd64"
if ! echo "$sha256  $target.part" | sha256sum -c --status; then
  rm -f "$target.part"
  echo "cloudflared-linux-amd64 checksum mismatch" >&2
  exit 1
fi
mv "$target.part" "$target"
