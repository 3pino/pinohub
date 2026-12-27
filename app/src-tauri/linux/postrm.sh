#!/bin/sh
# The permission of the pen (「許可」, src/display/linux/tablet.rs) goes with the app; an update keeps it.
set -e
rule=/etc/udev/rules.d/70-pinohub-uinput.rules
if { [ "$1" = remove ] || [ "$1" = purge ]; } && [ -e "$rule" ]; then
  rm -f "$rule" /etc/modules-load.d/pinohub-uinput.conf
  udevadm control --reload 2>/dev/null || true
  # What was given stays on the device until a restart unless it is taken away. What another rule gives comes back
  # with the trigger. Without setfacl (package acl), chmod closes it
  setfacl -b /dev/uinput 2>/dev/null || chmod 0600 /dev/uinput 2>/dev/null || true
  udevadm trigger --action=change --sysname-match=uinput 2>/dev/null || true
fi
exit 0
