#!/bin/sh
# Inside run.sh's sandbox: the session (PipeWire, KWin without a screen), Pinohub, a window of another program, and
# the fake device that checks.
base="$1"
state="$2"
app="$3"
ulimit -c 0

await() { # $1: a test, tried for 10 s
  tries=0
  while ! eval "$1" && [ $tries -lt 100 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
}

pipewire >"$state/pipewire.log" 2>&1 &
await '[ -S "$state/run/pipewire-0" ]'
wireplumber -p policy >"$state/wireplumber.log" 2>&1 &
await 'pw-cli ls Client 2>/dev/null | grep -q WirePlumber'
sleep 2
QT_LOGGING_RULES="kwin_screencast.debug=true" \
  "$state/kwin_wayland" --virtual --width 1920 --height 1080 --socket wl-pinohub-test \
  --no-lockscreen --no-global-shortcuts >"$state/kwin.log" 2>&1 &
await '[ -S "$state/run/wl-pinohub-test" ]'
sleep 0.5
export WAYLAND_DISPLAY=wl-pinohub-test GDK_BACKEND=wayland
"$app" >"$state/app.log" 2>&1 &
PINOHUB_APP_PID=$!
export PINOHUB_APP_PID
/usr/bin/python3 "$base/window.py" >"$state/window.log" 2>&1 &
timeout 200 /usr/bin/python3 "$base/device.py"
# The sandbox ends with this shell, and everything in it
