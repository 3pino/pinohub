#!/usr/bin/env bash
# Linux CI: the real core with the tun config (core/desktop-sample-tun.json), without and with CAP_NET_ADMIN.
# Without it the core ends with the words Pinohub reads as "no administrator rights" (tunnel/mod.rs
# `unavailable_note`); with it, set as the .deb's postinst does, the device and the tailnet's route are there.
# Needs sudo and a core in app/src-tauri/binaries/ (scripts/fetch-core.sh --desktop).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
core="$root/app/src-tauri/binaries/pinohub-core-x86_64-unknown-linux-gnu"
config="$root/core/desktop-sample-tun.json"
# The sample's log and state are there
dir=/tmp/pinohub-sample
mkdir -p "$dir"
cp "$core" "$dir/plain"
cp "$core" "$dir/capable"
chmod 0755 "$dir/plain" "$dir/capable"

if timeout 30 "$dir/plain" run -c "$config" -D "$dir" >"$dir/plain.out" 2>&1; then
  echo "the core ran without the capability" >&2
  exit 1
fi
if ! cat "$dir/plain.out" "$dir/core.log" | grep -iE 'not permitted|permission denied'; then
  echo "unexpected failure without the capability:" >&2
  cat "$dir/plain.out" "$dir/core.log" >&2
  exit 1
fi

sudo setcap cap_net_admin+ep "$dir/capable"
"$dir/capable" run -c "$config" -D "$dir" >"$dir/capable.out" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
for _ in $(seq 30); do
  if ip route get 100.100.100.100 2>/dev/null | grep -q 'dev pinohub'; then
    echo "the tailnet's route goes to the tun device"
    exit 0
  fi
  kill -0 "$pid" 2>/dev/null || break
  sleep 1
done
echo "no route through the tun device:" >&2
cat "$dir/capable.out" "$dir/core.log" >&2
exit 1
