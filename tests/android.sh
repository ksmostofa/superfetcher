#!/bin/sh
# On an emulator: share a link from "another app" and find the right file in Downloads.
set -eux
d=$(mktemp -d); head -c 30000000 /dev/urandom > "$d/shared.bin"; head -c 5000000 /dev/urandom > "$d/linked.bin"
python3 -m http.server 8123 -d "$d" >/dev/null 2>&1 & trap "kill $!" EXIT
adb install -r superfetcher-android.apk
adb shell pm grant dev.superfetcher android.permission.POST_NOTIFICATIONS
adb shell am start -W -n dev.superfetcher/.Main
sleep 6; adb exec-out screencap -p > screen1.png
adb shell "am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT 'Look at this: http://10.0.2.2:8123/shared.bin' -n dev.superfetcher/.Main"
adb shell "am start -W -a android.intent.action.VIEW -d 'superfetcher:http://10.0.2.2:8123/linked.bin'"
for i in $(seq 40); do adb shell ls /sdcard/Download | tr -d '\r' | sort | tr '\n' ' ' | grep -q "linked.bin shared.bin" && break; sleep 1; done
adb exec-out screencap -p > screen2.png
adb shell ls -la /sdcard/Download
adb shell run-as dev.superfetcher cat cache/log || true
adb logcat -d | grep -i -E "superfetcher|AndroidRuntime" | tail -40 || true
for f in shared linked; do
  test "$(adb shell sha256sum /sdcard/Download/$f.bin | cut -c1-64)" = "$(sha256sum "$d/$f.bin" | cut -c1-64)"
done
# Closed and opened again: the list is still there.
adb shell am force-stop dev.superfetcher; adb shell am start -W -n dev.superfetcher/.Main; sleep 5; adb exec-out screencap -p > screen3.png
