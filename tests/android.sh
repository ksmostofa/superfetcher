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
# A video page: Python and yt-dlp come by themselves, then the choices, then the film.
if [ -n "${SUPERFETCHER:-}" ]; then
  page=https://archive.org/details/SampleVideo1280x7205mb
  adb shell "am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT 'https://youtu.be/dQw4w9WgXcQ' -n dev.superfetcher/.Main"; sleep 3; adb exec-out screencap -p > screen6.png
  curl -sS -m 200 -H "Host: 127.0.0.1:$(get port)" -H "X-Token: $(get token)" "http://127.0.0.1:8124/api/look" -d "{\"url\":\"$page\"}" | cut -c1-600 | tee look.txt
  grep -q '"picks":\[{' look.txt || {
    lib=$(adb shell pm path dev.superfetcher | tr -d '\r' | sed 's/^package://;s/base.apk$//' | head -1); own=$(adb shell "find /data/data/dev.superfetcher -name yt-dlp" | tr -d '\r' | head -1); own=${own%/yt-dlp}
    adb shell "ls -la $own $own/python $own/python/lib; find $lib -name '*.so'"
    adb shell "run-as dev.superfetcher sh -c 'PYTHONHOME=$own/python LD_LIBRARY_PATH=$own/python/lib SSL_CERT_FILE=$own/python/certs.pem \$(find $lib -name \"*.so\" | head -1) --python $own/yt-dlp -v --version'" || true
    adb logcat -d | grep -i -E "python|linker|fatal|DEBUG" | tail -30; exit 1
  }
  api add "{\"items\":[{\"url\":\"$page\"}]}"
  for i in $(seq 90); do adb shell ls /sdcard/Download | grep -q "ample.*mp4" && break; sleep 1; done
  adb shell ls -la /sdcard/Download; api state | tail -c 1500; adb shell ls /sdcard/Download | grep "ample.*mp4"
  adb exec-out screencap -p > screen7.png
fi
# A picture shared from the gallery: the app asks who gets it
adb push screen1.png /sdcard/Pictures/holiday.png; adb shell content call --uri content://media --method scan_volume --arg external_primary >/dev/null; sleep 3
pic=$(adb shell content query --uri content://media/external/images/media --projection _id | tr -d '\r' | sed -n 's/.*_id=//p' | tail -1)
[ -n "$pic" ]; adb shell am start -W -a android.intent.action.SEND -t image/png --eu android.intent.extra.STREAM "content://media/external/images/media/$pic" --grant-read-uri-permission -n dev.superfetcher/.Main; sleep 4; adb exec-out screencap -p > screen5.png
# Closed and opened again: the list is still there.
adb shell am force-stop dev.superfetcher; adb shell am start -W -n dev.superfetcher/.Main; sleep 5; adb exec-out screencap -p > screen3.png
