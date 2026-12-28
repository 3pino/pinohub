#!/bin/sh
# Pinohub Clip's watch of the clipboard on display servers of its own, without a screen (development/push.md):
# X11 (Xvfb) and Wayland (KWin). Nothing of a running desktop is used.
#
#   scripts/test-clipboard.sh
#
# Needs kwin_wayland (Plasma 6), wl-clipboard, Xvfb with xvfb-run, xclip and dbus-run-session.
set -e
base="$(cd "$(dirname "$0")" && pwd)"
cd "$base/../app/src-tauri"
run="$(mktemp -d /tmp/pinohub-clipboard.XXXXXX)"
set -- cargo test --locked copies_on_a_display_server -- --ignored --nocapture

echo "== X11"
env -u WAYLAND_DISPLAY xvfb-run -a "$@"

echo "== Wayland"
status=0
env -u DISPLAY XDG_RUNTIME_DIR="$run" dbus-run-session --config-file="$base/kde-display/dbus.conf" -- sh -c '
  log="$1"
  shift
  kwin_wayland --virtual --socket wl-clipboard-test --no-lockscreen --no-global-shortcuts >"$log" 2>&1 &
  kwin=$!
  tries=0
  while [ ! -S "$XDG_RUNTIME_DIR/wl-clipboard-test" ] && [ $tries -lt 100 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
  status=0
  WAYLAND_DISPLAY=wl-clipboard-test "$@" || status=$?
  kill $kwin
  exit $status
' sh "$run/kwin.log" "$@" || status=$?
[ "$status" = 0 ] || cat "$run/kwin.log"
exit "$status"
