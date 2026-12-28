#!/bin/sh
# The extra screen's input on an Android 16 emulator made for it (test.py, development/display.md, "試験"): installs
# the given APK there and runs the checks. For CI: needs KVM and the Android SDK at $ANDROID_HOME.
#
#   scripts/android-screen/run.sh <debug APK> [directory for the emulator's log]
set -e
[ $# -ge 1 ] || {
  echo "usage: $0 <apk> [log directory]" >&2
  exit 2
}
base="$(cd "$(dirname "$0")" && pwd)"
apk="$(readlink -f "$1")"
logs="${2:-$(mktemp -d /tmp/pinohub-android-screen.XXXXXX)}"
mkdir -p "$logs"
image="system-images;android-36;google_apis;x86_64"
tools="$ANDROID_HOME/cmdline-tools/latest/bin"
adb="$ANDROID_HOME/platform-tools/adb"
yes | "$tools/sdkmanager" --install "$image" emulator platform-tools >/dev/null
# A place of its own for the emulator: where avdmanager and the emulator look on their own differs
ANDROID_AVD_HOME="$(mktemp -d /tmp/pinohub-avd.XXXXXX)"
export ANDROID_AVD_HOME
# A tablet's screen: the extra screen's device
echo no | "$tools/avdmanager" create avd --force -n pinohub-screen -k "$image" -d pixel_tablet
"$ANDROID_HOME/emulator/emulator" -avd pinohub-screen -port 5580 -no-window -no-audio -no-snapshot -no-boot-anim \
  -gpu swiftshader_indirect >"$logs/emulator.log" 2>&1 &
device=emulator-5580
trap '"$adb" -s $device emu kill >/dev/null 2>&1 || true' EXIT
timeout 300 "$adb" -s $device wait-for-device
timeout 300 sh -c "until [ \"\$('$adb' -s $device shell getprop sys.boot_completed 2>/dev/null)\" = 1 ]; do sleep 2; done"
# The APK has the libraries of a real device (arm64), which this image translates
"$adb" -s $device install -g "$apk"
status=0
ADB="$adb" "$base/test.py" $device || status=$?
"$adb" -s $device logcat -d >"$logs/logcat.txt" 2>&1 || true
exit $status
