#!/bin/sh
# On a Mac: setup makes an app, and a `superfetcher:` link reaches it, as from Safari.
set -eux
d=$(mktemp -d); mkdir "$d/web"; head -c 3000000 /dev/urandom > "$d/web/linked.bin"
(cd "$d/web" && python3 -m http.server 8124 --bind 127.0.0.1 >/dev/null 2>&1 &)
export SUPERFETCHER_SILENT=1
target/quick/superfetcher setup
plutil -p ~/Applications/Superfetcher.app/Contents/Info.plist | grep -A8 -i url
codesign -v ~/Applications/Superfetcher.app
sleep 2; open "superfetcher:http://127.0.0.1:8124/linked.bin"
for i in $(seq 40); do [ -f ~/Downloads/linked.bin ] && break; sleep 1; done
cmp ~/Downloads/linked.bin "$d/web/linked.bin"

# The icon in the menu bar, clicked by the Mac's own means where the Mac allows that.
pkill superfetcher || true; sleep 2; unset SUPERFETCHER_SILENT
target/quick/superfetcher app --no-open > "$d/url" & p=$!; sleep 4
target/quick/superfetcher set tray on; sleep 3
screencapture -x screen-mac.png || true
bar='tell application "System Events" to tell (first process whose unix id is '$p')'
if osascript -e "$bar to click menu bar item 1 of menu bar 1"; then
  sleep 1; screencapture -x screen-mac-menu.png || true
  osascript -e "$bar to get name of menu items of menu 1 of menu bar item 1 of menu bar 1" | tee "$d/menu"; grep -q 'Pause all' "$d/menu"
  osascript -e "$bar to click menu item \"Quit\" of menu 1 of menu bar item 1 of menu bar 1"; sleep 3; ! kill -0 $p
else
  echo 'The Mac does not let this script click'; target/quick/superfetcher set tray off; target/quick/superfetcher list; kill -INT $p; wait $p
fi
