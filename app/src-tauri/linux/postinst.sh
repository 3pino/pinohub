#!/bin/sh
# The general CLI and proxy core are unprivileged. Only local administrators can execute the copy that makes a TUN.
set -e
core=/usr/lib/pinohub/pinohub-core
if [ -f "$core" ] && command -v setcap >/dev/null 2>&1; then
  # Set access before adding the capability. If sudo is not a group here, leave the normal proxy available.
  if ! chown root:sudo "$core" || ! chmod 0750 "$core" || ! setcap cap_net_admin+ep "$core"; then
    echo "pinohub: could not prepare $core (the tun device will not be available)" >&2
  fi
fi
# What the extra screen runs as the administrator (dev.pinohub.app.policy)
chmod 0755 /usr/lib/pinohub/permit-pen /usr/lib/pinohub/install-display 2>/dev/null || true
# A device that is plugged in already gets the permission of 70-pinohub-android.rules at once
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload 2>/dev/null || true
  udevadm trigger --action=change --subsystem-match=usb 2>/dev/null || true
fi
exit 0
