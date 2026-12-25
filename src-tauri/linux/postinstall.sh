#!/bin/sh
# Apply the udev rule now instead of after the next restart. Harmless where udev is absent.
chmod 755 /usr/bin/desklasso 2>/dev/null || true
modprobe uinput 2>/dev/null || true
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --sysname-match=uinput 2>/dev/null || true
exit 0
