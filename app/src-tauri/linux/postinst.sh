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
exit 0
