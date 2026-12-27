#!/bin/sh
# The permission of the pen (「許可」, src/display/linux/tablet.rs) goes with the app; an update keeps it.
set -e
if [ "$1" = remove ] || [ "$1" = purge ]; then
  rm -f /etc/udev/rules.d/70-pinohub-uinput.rules /etc/modules-load.d/pinohub-uinput.conf
  udevadm control --reload 2>/dev/null || true
  udevadm trigger --action=change --sysname-match=uinput 2>/dev/null || true
fi
exit 0
