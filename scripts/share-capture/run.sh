#!/bin/sh
# The mouse and keyboard's capture on KDE (app/src-tauri/tests/share_capture.rs) in a KWin without a screen. Nothing
# of the running desktop is used: the sandbox has no /run/user, no system bus and no network, and /dev/uinput cannot
# be written.
#
#   scripts/share-capture/run.sh <test binary of share_capture> [directory for the logs]
#
# The test binary: `cargo test --test share_capture --no-run` in app/src-tauri. Needs kwin_wayland (Plasma 6), bwrap
# and dbus.
set -e
[ $# -ge 1 ] || {
  echo "usage: $0 <test binary> [log directory]" >&2
  exit 2
}
base="$(cd "$(dirname "$0")" && pwd)"
test="$(readlink -f "$1")"
if [ -n "$2" ]; then
  mkdir -p "$2"
  state="$(cd "$2" && pwd)"
else
  state="$(mktemp -d /tmp/pinohub-share-capture.XXXXXX)"
fi
umask 077
mkdir -p "$state/run" "$state/config" "$state/data" "$state/cache" "$state/home"
chmod 700 "$state/run"
: >"$state/blocked"
# A copy has none of the capabilities of the installed one, which the sandbox could not give it
cp "$(command -v kwin_wayland)" "$state/kwin_wayland"
# Two layouts, to see that the one in use is told
printf '[Layout]\nUse=true\nLayoutList=jp,us\nModel=jp106\n' >"$state/config/kxkbrc"
set --
[ ! -e /dev/uinput ] || set -- --ro-bind "$state/blocked" /dev/uinput
status=0
# KWin gives fake input to the test: the checks are off in this compositor only
bwrap --dev-bind / / --unshare-pid --proc /proc --unshare-net --die-with-parent \
  --tmpfs /run/user --tmpfs /run/dbus "$@" \
  env -i PATH=/usr/bin:/bin HOME="$state/home" LANG=C.UTF-8 KWIN_WAYLAND_NO_PERMISSION_CHECKS=1 \
  XDG_RUNTIME_DIR="$state/run" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
  XDG_CACHE_HOME="$state/cache" XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 XDG_SESSION_TYPE=wayland NO_AT_BRIDGE=1 \
  dbus-run-session --config-file="$base/../kde-display/dbus.conf" -- sh "$base/inner.sh" "$state" "$test" || status=$?
[ "$status" -eq 0 ] || tail -n 30 "$state/kwin.log"
echo "logs: $state"
exit $status
