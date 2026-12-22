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
