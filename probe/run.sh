#!/bin/sh
set -eu
adb shell getprop ro.build.version.release
adb shell settings put secure immersive_mode_confirmations confirmed
adb logcat -c
status=0
gradle -p probe :app:connectedDebugAndroidTest \
    -Pandroid.testInstrumentationRunnerArguments.expect="$EXPECT" --no-daemon --console=plain || status=$?
echo '--- CopyReader and the probe'
adb logcat -d -s CopyProbe:* || true
echo '--- input focus of the probe (system events)'
adb logcat -b events -d -s input_focus | grep -i 'probe' | tail -n 40 || true
exit $status
