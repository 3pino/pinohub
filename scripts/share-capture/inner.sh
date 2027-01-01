#!/bin/sh
# Runs inside run.sh's sandbox.
state="$1"
test="$2"
ulimit -c 0

"$state/kwin_wayland" --virtual --width 1920 --height 1080 --socket wl-pinohub-share \
  --no-lockscreen --no-global-shortcuts >"$state/kwin.log" 2>&1 &
tries=0
while [ ! -S "$state/run/wl-pinohub-share" ] && [ $tries -lt 100 ]; do
  sleep 0.1
  tries=$((tries + 1))
done
sleep 1
export WAYLAND_DISPLAY=wl-pinohub-share
timeout 120 "$test" --ignored --nocapture --test-threads=1
# The sandbox ends with this shell, and everything in it
