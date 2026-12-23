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
# From a computer to the phone, through a door in the emulator's wall
if [ -n "${SUPERFETCHER:-}" ]; then
  adb root; sleep 3; adb wait-for-device # the test machine is ours, so we may look inside
  at=$(adb shell "find /data/data/dev.superfetcher -name app.json -exec cat {} +"); get() { echo "$at" | python3 -c "import json,sys; print(json.load(sys.stdin)['$1'])"; }
  adb forward tcp:8124 "tcp:$(get port)"; adb forward tcp:53317 tcp:53317
  api() { curl -sS -H "Host: 127.0.0.1:$(get port)" -H "X-Token: $(get token)" "http://127.0.0.1:8124/api/$1" ${2:+-d "$2"}; }
  api nearby '{"on":true}'; sleep 2
  "$SUPERFETCHER" send --to 127.0.0.1 "$d/linked.bin" --name Laptop & s=$!; sleep 4; adb exec-out screencap -p > screen4.png
  id=$(api state | python3 -c "import json,sys; print(json.load(sys.stdin)['nearby']['ask']['id'])"); api answer "{\"id\":$id,\"yes\":true}"; wait $s
  test "$(adb shell sha256sum '/sdcard/Download/linked-1.bin' | cut -c1-64)" = "$(sha256sum "$d/linked.bin" | cut -c1-64)"
  api state | python3 -c "import json,sys; print('the phone calls itself', json.load(sys.stdin)['nearby']['name'])"
fi
# A picture shared from the gallery: the app asks who gets it
adb push screen1.png /sdcard/Pictures/holiday.png; adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Pictures/holiday.png >/dev/null; sleep 3
pic=$(adb shell content query --uri content://media/external/images/media --projection _id | tr -d '\r' | sed -n 's/.*_id=//p' | tail -1)
[ -z "$pic" ] || { adb shell am start -W -a android.intent.action.SEND -t image/png --eu android.intent.extra.STREAM "content://media/external/images/media/$pic" --grant-read-uri-permission -n dev.superfetcher/.Main; sleep 4; adb exec-out screencap -p > screen5.png; }
# Closed and opened again: the list is still there.
adb shell am force-stop dev.superfetcher; adb shell am start -W -n dev.superfetcher/.Main; sleep 5; adb exec-out screencap -p > screen3.png
