#!/bin/sh
# The .deb's postinst: gives the tailnet core (a child process of pinohub) the one capability it needs to make
# the tun device, so that no program has to run as root (docs/tunnel.md, "PC"). An AppImage cannot have this.
set -e
core=/usr/bin/pinohub-core
if [ -f "$core" ] && command -v setcap >/dev/null 2>&1; then
  setcap cap_net_admin+ep "$core" || echo "pinohub: could not give $core the capability (the tun device will not be available)" >&2
fi
exit 0
