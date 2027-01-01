#!/bin/sh
# Tries the capture prototype in a KWin without a screen: nothing of the running desktop is used (no /run/user, no
# system bus, no network, no /dev/uinput, and a D-Bus that can start nothing).
#
#   prototypes/mouse-share/kwin/run.sh <path of mouse-share-proto> <directory for the logs>
#   SCENARIOS=lock.sh ... tries the screen lock instead
set -e
[ $# -eq 2 ] || {
  echo "usage: $0 <path of mouse-share-proto> <log directory>" >&2
  exit 2
}
base="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$base/../../.." && pwd)"
bin="$(readlink -f "$1")"
mkdir -p "$2"
state="$(cd "$2" && pwd)"
rm -rf "$state/run" "$state/config" "$state/data" "$state/cache" "$state/home"
umask 077
mkdir -p "$state/run" "$state/config" "$state/data/applications" "$state/cache" "$state/home" "$state/xdg/menus"
# Without a menu file KDE does not index the .desktop files
cp "$repo/scripts/kde-display/applications.menu" "$state/xdg/menus/"
chmod 700 "$state/run"
rm -f "$state"/*.log "$state"/*.out "$state"/*.in
: >"$state/blocked"
# A copy has none of the capabilities of the installed one, which the sandbox could not give it
cp "$(command -v kwin_wayland)" "$state/kwin_wayland"
# The test drives the compositor with fake input, which KWin gives to programs that ask for it here
printf '[Desktop Entry]\nType=Application\nName=probe\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
  "$bin" >"$state/data/applications/mouse-share-proto.desktop"
# Two layouts, to see that the one in use is told
printf '[Layout]\nUse=true\nLayoutList=jp,us\nModel=jp106\n' >"$state/config/kxkbrc"
set --
[ ! -e /dev/uinput ] || set -- --ro-bind "$state/blocked" /dev/uinput
bwrap --dev-bind / / --unshare-pid --proc /proc --unshare-net --die-with-parent \
  --tmpfs /run/user --tmpfs /run/dbus "$@" \
  env -i PATH=/usr/bin:/bin HOME="$state/home" LANG=C.UTF-8 \
  XDG_RUNTIME_DIR="$state/run" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
  XDG_CACHE_HOME="$state/cache" XDG_CONFIG_DIRS="$state/xdg" XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 XDG_SESSION_TYPE=wayland NO_AT_BRIDGE=1 \
  dbus-run-session --config-file="$repo/scripts/kde-display/dbus.conf" -- sh "$base/${SCENARIOS:-inner.sh}" "$state" "$bin"
