#!/bin/bash
# Temporary: the hub's copy watch with a real Shizuku on an emulator, driven by adb (not for merge)
set -u
PKG=dev.pinohub.probe
SHIZUKU=moe.shizuku.privileged.api
fails=0

say() { echo; echo "== $*"; }
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; fails=$((fails + 1)); since | tail -n 25; }

logs() { adb logcat -d -v time -s 'CopyProbe:*'; }
mark() { adb shell log -t CopyProbe "MARK $*"; }
since() { logs | awk '/MARK /{buf=""; next} {buf = buf $0 "\n"} END {printf "%s", buf}'; }

expect() { # expect <seconds> <pattern> <what>
    local i=0
    while [ "$i" -lt $(($1 * 2)) ]; do
        if since | grep -qE "$2"; then pass "$3"; return; fi
        sleep 0.5
        i=$((i + 1))
    done
    fail "$3 (no '$2')"
}

status() {
    adb shell am broadcast -n $PKG/.ControlReceiver --es cmd status >/dev/null
    sleep 1
    logs | grep 'STATUS ' | tail -n 1 | sed 's/.*STATUS status //'
}

watching() { # watching yes|no <what>
    local s
    s=$(status)
    if echo "$s" | grep -q "watching: $1"; then pass "$2 [$s]"; else fail "$2 [$s]"; fi
}

readers() { # readers <count> <what>
    local n
    n=$(adb shell "pgrep -f 'logcat -v [b]rief' | wc -l" | tr -d '\r ')
    if [ "$n" = "$1" ]; then pass "$2 [$n]"; else fail "$2 [$n readers, not $1]"; fi
}

cmd() { adb shell am broadcast -n $PKG/.ControlReceiver --es cmd "$1" >/dev/null; sleep 2; }
screen_off_on() {
    adb shell input keyevent KEYCODE_SLEEP
    sleep 3
    adb shell input keyevent KEYCODE_WAKEUP
    sleep 1
    adb shell wm dismiss-keyguard
    sleep 3
}
kill_reader() { adb shell "pkill -f 'logcat -v [b]rief'"; sleep 2; }
copy() { adb shell am start -S -n dev.pinohub.other/.CopyActivity --es text "$1" >/dev/null; }
# As the shell user, as adb starts it on a real device
start_server() { adb shell su shell "$lib/lib/x86_64/libshizuku.so" | tail -n 3; sleep 5; }

adb wait-for-device
# Before the server: restarting adbd ends what it started. Root is for opening Shizuku's list of apps
adb root >/dev/null
adb wait-for-device
sleep 3
say "Android $(adb shell getprop ro.build.version.release | tr -d '\r')"
adb logcat -G 8M
adb logcat -c
adb install probe/app/build/outputs/apk/debug/app-debug.apk
adb install probe/other/build/outputs/apk/debug/other-debug.apk
adb install probe/shizuku.apk
lib=$(adb shell pm path $SHIZUKU | head -n 1 | tr -d '\r' | sed 's/^package://; s,/base.apk$,,')
api=$(adb shell getprop ro.build.version.sdk | tr -d '\r')
allow_in_config() {
    local uid
    uid=$(adb shell pm list packages -U $PKG | tr -d '\r' | sed 's/.*uid://')
    adb shell "echo '{\"version\":2,\"packages\":[{\"uid\":$uid,\"flags\":2,\"packages\":[\"$PKG\"]}]}' > /data/user_de/0/com.android.shell/shizuku.json"
    adb shell chown shell:shell /data/user_de/0/com.android.shell/shizuku.json
}
# Shizuku 13.6.0 lists no apps on Android 17: there, allow it in the server's config before the server starts
[ "$api" -ge 37 ] && allow_in_config
adb shell settings put system screen_off_timeout 1800000
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard
start_server
adb shell appops set $PKG SYSTEM_ALERT_WINDOW allow
adb shell am start-foreground-service -n $PKG/.ProbeService
sleep 3

if [ "$api" -ge 37 ]; then
    say "1. (Android 17: allowed from the start)"
    cmd on
    watching yes "on, with Shizuku's permission"
    readers 1 "one reader"
else
say "1. Shizuku's permission given later, in the Shizuku app"
cmd on
watching no "on, without Shizuku's permission"
adb shell am start -W -n $SHIZUKU/moe.shizuku.manager.management.ApplicationManagementActivity
sleep 10
adb shell uiautomator dump /sdcard/ui.xml
ui=$(adb shell cat /sdcard/ui.xml | tr '>' '\n')
bounds=$(echo "$ui" | grep -m 1 'text="clip-probe"' |
    sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p')
if [ -z "$bounds" ]; then
    echo "$ui" | grep -o 'text="[^"]\+"' | head -n 40
    fail "clip-probe is not in Shizuku's list"
else
    read -r x1 y1 x2 y2 <<<"$bounds"
    adb shell input tap $(((x1 + x2) / 2)) $(((y1 + y2) / 2))
    echo "tapped clip-probe in Shizuku's list"
fi
sleep 3
adb shell input keyevent KEYCODE_HOME
sleep 3
watching no "the grant alone does not start it (nothing reports it)"
mark screen
screen_off_on
watching yes "started at the next screen on"
readers 1 "one reader"
fi

say "2. copies in another app are sent"
for i in 1 2 3 4 5 6; do
    mark "copy$i"
    copy "copy-$i"
    expect 15 "SENT copy-$i" "copy-$i sent"
    since | grep -E 'CopyReader|CopyWatch|other app'
    if ! since | grep -q "SENT copy-$i"; then
        adb logcat -d -v time | grep -E "ClipboardService|Denying|dev.pinohub.other" | tail -n 8
    fi
    adb shell input keyevent KEYCODE_HOME
    sleep 2
done
[ "${QUICK:-}" = 1 ] && { say "failed checks: $fails"; exit "$fails"; }

say "3. the reader ends after running for over a minute"
sleep 65
mark end1
kill_reader
expect 5 'ended by itself .*a screen on after 0 s' "ended by itself, no wait"
watching no "not started again by itself"
readers 0 "no reader"
screen_off_on
watching yes "started at the next screen on"
readers 1 "one reader"

say "4. the reader keeps ending at once"
mark end2
kill_reader
expect 5 'a screen on after 60 s' "held back 60 s"
screen_off_on
watching no "screen on within the wait"
sleep 62
screen_off_on
watching yes "screen on after the wait"
readers 1 "one reader"
mark end3
kill_reader
expect 5 'a screen on after 120 s' "held back 120 s"

say "5. overlay permission taken and given in settings"
cmd off
cmd on
watching yes "turning it off and on forgets the wait"
readers 1 "one reader"
mark deny
adb shell appops set $PKG SYSTEM_ALERT_WINDOW deny
expect 5 'stopping the watch' "stopped when the permission was taken"
watching no "without the permission"
readers 0 "no reader"
screen_off_on
watching no "screen on does not start it without the permission"
mark allow
adb shell appops set $PKG SYSTEM_ALERT_WINDOW allow
expect 5 'reading logcat through Shizuku' "started when the permission was given, without a screen event"
watching yes "with the permission"
readers 1 "one reader"

say "6. turned off"
cmd off
watching no "off"
screen_off_on
watching no "screen on does not start it while off"
readers 0 "no reader"
cmd on
screen_off_on
screen_off_on
readers 1 "one reader after repeated screen ons"

say "7. Shizuku's server restarts"
adb shell "pkill -f '[s]hizuku_server'"
sleep 3
watching no "server gone"
start_server
# On Android 17 this Shizuku hands its binder only to a process that starts
if [ "$api" -ge 37 ]; then
    adb shell am force-stop $PKG
    adb shell am start-foreground-service -n $PKG/.ProbeService >/dev/null
    sleep 5
fi
watching yes "started again with the server"
processes() {
    adb shell 'ps -A -o PID,PPID,USER,ELAPSED,ARGS' | grep -E 'logcat -v brief|shizuku_server'
    for p in $(adb shell "pgrep -f 'logcat -v [b]rief'" | tr -d '\r'); do
        echo "pid $p $(adb shell "grep SigIgn /proc/$p/status" | tr -d '\r')"
    done
}
mark copy2
copy copy-two
expect 10 'SENT copy-two' "copy-two sent"
adb shell input keyevent KEYCODE_HOME
sleep 2
processes
mark copy3
copy copy-three
expect 10 'SENT copy-three' "copy-three sent"
adb shell input keyevent KEYCODE_HOME
sleep 3
processes
readers 1 "one reader after two copies"

say "log of the watch"
logs | grep -E 'CopyWatch|CopyReader|SENT|process started|other app'
say "failed checks: $fails"
exit "$fails"
