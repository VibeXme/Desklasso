#!/bin/sh
# Gathers what the AppImage carries besides Tauri's own bundle, on the Ubuntu 22.04 builder after
# installing the GStreamer packages named in the release workflow. Writes into OUTPUT_FOLDER:
#   plugins/           the GStreamer plugins, for GSTREAMER_PLUGINS_DIR
#   tauri.conf.json    extra config for `tauri build --config`
# Build with LINUXDEPLOY_EXCLUDED_LIBRARIES='libva.so*;libva-*.so*;libpipewire-0.3.so*'.
set -eu
out=${1:?usage: appimage-prepare.sh OUTPUT_FOLDER}
lib=/usr/lib/x86_64-linux-gnu
mkdir -p "$out/plugins"
# Only these, not every installed plugin: each one pulls its libraries into the AppImage.
# Core and conversions; computer sound and playback; screen capture and drawing; encoders,
# decoders and parsers (VA-API, NVIDIA, then software).
for plugin in coreelements coretracers app playback typefindfunctions videoconvert videoscale videorate \
  videofilter rawparse audioconvert audioresample audiomixer volume interleave \
  autodetect pulseaudio alsa audioparsers opus isomp4 matroska \
  ximagesrc pipewire opengl gtk \
  vaapi va nvcodec x264 openh264 libav videoparsersbad codecalpha debugutilsbad; do
  cp "$lib/gstreamer-1.0/libgst$plugin.so" "$out/plugins/"
done
# libva must match the system's graphics drivers, so the system's copy is used. These only load
# where the system has none, because software decoding (libav) needs libva too.
files=""
for name in libva.so.2 libva-drm.so.2 libva-x11.so.2 libva-wayland.so.2; do
  files="$files${files:+,}\"/usr/lib/vmax-fallback/$name\": \"$lib/$name\""
done
printf '{"bundle": {"linux": {"appimage": {"files": {%s}}}}}\n' "$files" > "$out/tauri.conf.json"
