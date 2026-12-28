#!/bin/sh
# The extra screen on KDE, checked by what is in the video (development/display.md, "試験"): runs the given
# pinohub-app in a KWin without a screen, with a fake adb and a fake Android device, puts windows on the virtual
# monitor and looks at the frames the device gets.
#
#   scripts/kde-display/run.sh <path of pinohub-app> [directory for the logs and the frames]
#
# Needs kwin_wayland (Plasma 6), pipewire, wireplumber, GStreamer with pipewiresrc and an H.264 encoder, bwrap, ffmpeg
# and Python with gi (GTK 3), numpy and Pillow. Nothing of the running desktop is used: the sandbox has no /run/user,
# no system bus and no network, /dev/uinput cannot be written, and /sys/bus/usb/devices is a fake.
set -e
[ $# -ge 1 ] || {
  echo "usage: $0 <path of pinohub-app> [log directory]" >&2
  exit 2
}
base="$(cd "$(dirname "$0")" && pwd)"
app="$(readlink -f "$1")"
if [ -n "$2" ]; then
  mkdir -p "$2"
  state="$(cd "$2" && pwd)"
else
  state="$(mktemp -d /tmp/pinohub-kde-display.XXXXXX)"
fi
umask 077
mkdir -p "$state/run" "$state/config" "$state/data/applications" "$state/cache" "$state/home" "$state/usb"
mkdir -p "$state/xdg/menus"
chmod 700 "$state/run"
cp "$base/applications.menu" "$state/xdg/menus/"
tools="$state/home/.3pino-works/pinohub/app/tools/display/adb"
mkdir -p "$tools"
cp "$base/fake-adb" "$tools/adb"
chmod 755 "$tools/adb"
: >"$state/blocked"
printf '#!/bin/sh\nexit 126\n' >"$state/pkexec"
chmod 755 "$state/pkexec"
# A copy has none of the capabilities of the installed one, which the sandbox could not give it
cp "$(command -v kwin_wayland)" "$state/kwin_wayland"
# What the package's pinohub-app.desktop asks of KWin, for this binary
printf '[Desktop Entry]\nType=Application\nName=pinohub\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1,org_kde_kwin_fake_input\n' \
  "$app" >"$state/data/applications/pinohub-app.desktop"
# No pen tablet and no password dialog from here: what would make them is covered, where it is there
set --
[ ! -e /dev/uinput ] || set -- "$@" --ro-bind "$state/blocked" /dev/uinput
[ ! -e /usr/bin/pkexec ] || set -- "$@" --ro-bind "$state/pkexec" /usr/bin/pkexec
status=0
bwrap --dev-bind / / --unshare-pid --proc /proc --unshare-net --die-with-parent \
  --tmpfs /run/user --tmpfs /run/dbus "$@" \
  --bind "$state/usb" /sys/bus/usb/devices \
  env -i PATH=/usr/bin:/bin HOME="$state/home" LANG=C.UTF-8 ${CI:+CI="$CI"} \
  XDG_RUNTIME_DIR="$state/run" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
  XDG_CACHE_HOME="$state/cache" XDG_CONFIG_DIRS="$state/xdg" XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 \
  XDG_SESSION_TYPE=wayland NO_AT_BRIDGE=1 GTK_USE_PORTAL=0 PINOHUB_FAKE="$state" PINOHUB_USB="$state/usb" \
  dbus-run-session --config-file="$base/dbus.conf" -- sh "$base/inner.sh" "$base" "$state" "$app" || status=$?
echo "logs: $state"
exit $status
