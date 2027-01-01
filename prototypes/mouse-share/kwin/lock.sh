#!/bin/sh
# Runs inside run.sh's sandbox (SCENARIOS=lock.sh): the screen locks while captured. What the capture still gets then
# would be the password, going to the other device. Never press Enter while locked: it would try to log in.
state="$1"
bin="$2"
ulimit -c 0

await() { # $1: a test, tried for 10 s
  tries=0
  while ! eval "$1" && [ $tries -lt 100 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
}

"$state/kwin_wayland" --virtual --width 1920 --height 1080 --socket wl-probe --no-global-shortcuts \
  >"$state/kwin.log" 2>&1 &
await '[ -S "$state/run/wl-probe" ]'
sleep 1
export WAYLAND_DISPLAY=wl-probe

mkfifo "$state/drive.in"
"$bin" drive <"$state/drive.in" >"$state/drive.log" 2>&1 &
exec 3>"$state/drive.in"
await 'grep -q ready "$state/drive.log"'

d() { # lines for the driver
  for line in "$@"; do echo "$line" >&3; done
  sleep 0.5
}

mkfifo "$state/c.in"
"$bin" right --log "$state/c.log" <"$state/c.in" >"$state/c.out" 2>&1 &
exec 4>"$state/c.in"
await 'grep -q ready "$state/c.log" 2>/dev/null'
sleep 0.5

seen=0
show() {
  total=$(wc -l <"$state/c.log")
  tail -n +$((seen + 1)) "$state/c.log" | cut -d' ' -f2- | sed 's/^motion .*/motion/' | uniq -c |
    sed "s/^ *1 \(.*\)/   \1/;s/^ *\([0-9][0-9]*\) \(.*\)/   \2 (x\1)/"
  seen=$total
}

locked() {
  echo "   screen locked: $(dbus-send --session --print-reply=literal --dest=org.freedesktop.ScreenSaver /ScreenSaver \
    org.freedesktop.ScreenSaver.GetActive 2>&1 | tr -s ' ')"
}

inside='a 960 540'
right='m 2000 0'
left='m -5000 0'

echo "== 1. captured"
d "$inside" "$right"
show
echo "== 2. the screen locks"
dbus-send --session --print-reply --dest=org.freedesktop.ScreenSaver /ScreenSaver org.freedesktop.ScreenSaver.Lock >/dev/null
sleep 5
locked
echo "   logged at the lock:"
show
echo "== 3. typing and moving while locked"
d 'k 30 1' 'k 30 0' 'm -50 20' 'b 272 1' 'b 272 0'
sleep 1
show
echo "== 4. Meta+Shift+Esc while locked"
d 'k 125 1' 'k 42 1' 'k 1 1' 'k 1 0' 'k 42 0' 'k 125 0'
sleep 1
show
echo "== 5. to the edge again while locked"
echo release >&4
sleep 0.5
d "$left" "$right"
sleep 1
d 'k 30 1' 'k 30 0'
show
locked
echo q >&3
sleep 0.5
echo "== done"
