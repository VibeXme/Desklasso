#!/bin/sh
# Apply the udev rule now instead of after the next restart. Harmless where udev is absent.
modprobe uinput 2>/dev/null || true
udevadm control --reload-rules 2>/dev/null || true
udevadm trigger --sysname-match=uinput 2>/dev/null || true
exit 0
