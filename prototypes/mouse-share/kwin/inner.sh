#!/bin/sh
# Runs inside run.sh's sandbox: the scenarios, each followed by what the capture logged.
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

"$state/kwin_wayland" --virtual --width 1920 --height 1080 --socket wl-probe --no-lockscreen \
  --no-global-shortcuts >"$state/kwin.log" 2>&1 &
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

start() { # $1: name, then the arguments of the capture; it becomes the current one
  cur="$1"
  shift
  mkfifo "$state/$cur.in"
  "$bin" "$@" --log "$state/$cur.log" <"$state/$cur.in" >"$state/$cur.out" 2>&1 &
  pid=$!
  exec 4>"$state/$cur.in"
  await 'grep -q ready "$state/$cur.log" 2>/dev/null'
  seen=0
  sleep 0.5
}

show() { # what the current capture logged since the last time, without the times; motions are counted
  total=$(wc -l <"$state/$cur.log")
  tail -n +$((seen + 1)) "$state/$cur.log" | cut -d' ' -f2- | sed 's/^motion .*/motion/' | uniq -c |
    sed "s/^ *1 \(.*\)/   [$cur] \1/;s/^ *\([0-9][0-9]*\) \(.*\)/   [$cur] \2 (x\1)/"
  seen=$total
}

alive() {
  if kill -0 "$pid" 2>/dev/null; then echo "   [$cur] process alive"; else
    wait "$pid"
    echo "   [$cur] process gone (status $?)"
  fi
}

inside='a 960 540'
right='m 2000 0'
left='m -5000 0'

echo "== 1. cross the right edge"
start c1 right
d "$inside"
d "$right"
show

echo "== 2. input while captured"
d 'm -50 20' 'b 272 1' 'b 272 0' 'k 30 1' 'k 30 0' 'm -400 0'
show

echo "== 3. Meta+Shift+Esc"
d 'k 125 1' 'k 42 1' 'k 1 1' 'k 1 0' 'k 42 0' 'k 125 0'
show

echo "== 4. the pointer is free afterwards: inside, and out again"
d "$inside"
d "$right"
show

echo "== 5. release from outside (the other device says the pointer came back)"
echo release >&4
sleep 0.5
show
d "$inside" 'm 20 0'
show
d "$right"
show
echo release >&4
sleep 0.5

echo "== 6. kill -9 while captured"
d "$inside"
d "$right"
show
kill -9 "$pid"
sleep 1
alive
start c2 left
d "$left"
show
echo release >&4
sleep 0.5

echo "== 7. the main loop hangs, watchdog on"
d "$inside"
start c3 right
d "$right"
echo hang >&4
sleep 6
show
alive
start c4 left
d "$left"
show
echo release >&4
sleep 0.5
kill "$pid"

echo "== 8. the main loop hangs, no watchdog"
d "$inside"
start c5 right --no-watchdog
hung=$pid
d "$right"
echo hang >&4
sleep 6
show
alive
start c6 left
d "$left"
echo "   moved left while the other one hangs:"
show
kill -9 "$hung"
sleep 1
d "$left"
echo "   after killing it:"
show
echo release >&4
sleep 0.5
kill "$pid"

echo "== 9. a button is held when the pointer reaches the edge"
d "$inside"
start c7 right
d 'b 272 1'
d "$right"
echo "   held:"
show
d 'b 272 0'
echo "   released at the edge:"
show
d 'm 10 0'
show
echo release >&4
sleep 0.5

echo "== 10. the other layout"
dbus-send --session --print-reply=literal --dest=org.kde.keyboard /Layouts org.kde.KeyboardLayouts.setLayout uint32:1
dbus-send --session --print-reply=literal --dest=org.kde.keyboard /Layouts org.kde.KeyboardLayouts.getLayout
dbus-send --session --print-reply=literal --dest=org.kde.keyboard /Layouts org.kde.KeyboardLayouts.getLayoutsList
sleep 1
d "$inside"
d "$right"
sleep 1
echo "   crossed:"
show
d 'k 30 1' 'k 30 0'
echo "   after a key:"
show
echo release >&4
sleep 0.5
kill "$pid"

echo "== 11. over a fullscreen window"
GDK_BACKEND=wayland /usr/bin/python3 "$(dirname "$0")/window.py" >"$state/window.log" 2>&1 &
await 'grep -q ready "$state/window.log"'
sleep 2
d "$inside" 'b 272 1' 'b 272 0' 'k 30 1' 'k 30 0'
echo "   the window got before crossing: $(grep -v ready "$state/window.log" | tr '\n' ' ')"
start c8 right
d "$right"
show
before=$(wc -l <"$state/window.log")
d 'k 31 1' 'k 31 0' 'b 272 1' 'b 272 0'
show
echo "   the window got while captured: $(tail -n +$((before + 1)) "$state/window.log" | tr '\n' ' ')"
echo release >&4
sleep 0.5
before=$(wc -l <"$state/window.log")
d "$inside" 'b 272 1' 'b 272 0' 'k 32 1' 'k 32 0'
echo "   the window got after release: $(tail -n +$((before + 1)) "$state/window.log" | tr '\n' ' ')"
kill "$pid"

echo q >&3
sleep 0.5
echo "== done"
