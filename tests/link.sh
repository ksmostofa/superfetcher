#!/bin/bash
# Links through a relay on this computer. Needs workerd, which comes with wrangler.
#   bash tests/link.sh target/quick/superfetcher PATH/TO/workerd
# With "live" instead of a path: over the internet, through the real one.
set -eu
me=$(realpath "$1"); d=$(mktemp -d); export HOME=$d XDG_DATA_HOME=$d SUPERFETCHER_RELAY=http://127.0.0.1:8797
[ "$2" = live ] && SUPERFETCHER_RELAY=https://fetchlink.pages.dev
trap 'kill $(jobs -p) 2>/dev/null || :; rm -rf "$d"' EXIT
ok() { echo "ok    $1"; }; bad() { echo "FAIL  $1"; cat "$d"/log* 2>/dev/null | tail -5; exit 1; }
relay() { [ "$2" = live ] && return; "$2" serve "$(dirname "$0")/../link/test.capnp" & relay=$!; for i in $(seq 50); do curl -s -o /dev/null $SUPERFETCHER_RELAY/x && return; sleep .1; done; }
share() { : > "$d/log"; "$me" send --link --json "$@" > "$d/log" 2>&1 & s=$!; for i in $(seq 200); do url=$(sed -n 's/.*"url":"\([^"]*\)".*/\1/p' "$d/log" | head -1); [ -n "$url" ] && return; sleep .1; done; bad "no link"; }
relay "$@"
mkdir -p "$d/Trip/day 1" "$d/in"; head -c 200000000 /dev/urandom > "$d/Big é.mp4"; for i in 1 2 3; do head -c 3000000 /dev/urandom > "$d/Trip/day 1/$i.jpg"; done; : > "$d/Trip/empty"; echo hi > "$d/Trip/hi.txt"

share "$d/Big é.mp4"
t=$(date +%s%N); "$me" -q -d "$d/in" "$url"; t=$((($(date +%s%N) - t) / 1000000))
cmp "$d/Big é.mp4" "$d/in/Big é.mp4" && ok "one file, 200 MB in $t ms"
sleep .3; grep -q '"taken"' "$d/log" && ok "the sender knows"
key=${url#*#}; c=A; [ "${key%"${key#?}"}" = A ] && c=B # not the last letter: most of that one is padding
"$me" -q -d "$d/in" "${url%#*}#$c${key#?}" 2>/dev/null && bad "a wrong key" || ok "a wrong key gets nothing"
curl -s "$SUPERFETCHER_RELAY/get/$(basename "${url%#*}")/0.0" | head -c 5000000 > "$d/seen"; ! cmp -s -n 100000 "$d/seen" "$d/Big é.mp4" && ok "the relay sees only noise"

rm "$d/in/"*; "$me" -q --limit 60M -d "$d/in" "$url" & g=$!; sleep 2.5; kill -9 $g; wait $g 2>/dev/null || :
"$me" --json -d "$d/in" "$url" > "$d/got"; cmp "$d/Big é.mp4" "$d/in/Big é.mp4"
n=$(sed -n 's/.*"done".*"network_bytes":\([0-9]*\).*/\1/p' "$d/got" | tail -1); [ "$n" -lt 199000000 ] && ok "after a crash it goes on: $((n / 1000000)) of 200 MB" || bad "began again: $n"

[ "$2" = live ] || { rm "$d/in/"*; "$me" -q --limit 60M -d "$d/in" "$url" & g=$!; sleep 1; kill -STOP $s; kill -9 $relay; wait $relay 2>/dev/null || :; sleep 1; relay "$@"; kill -CONT $s; wait $g; cmp "$d/Big é.mp4" "$d/in/Big é.mp4" && ok "the relay was gone for a while"; }
kill $s; share "$d/Trip"; "$me" -q -d "$d/in" "$url"; diff -r "$d/Trip" "$d/in/Trip" && ok "a folder"
kill $s; sleep .3; "$me" -q -d "$d/in" "$url" 2> "$d/said" && bad "nobody shares this" || grep -q "stopped sharing" "$d/said" && ok "a link that ended says so"
share --text "https://example.com/é"; [ "$("$me" "$url")" = "https://example.com/é" ] && ok "a message"
kill $s; share --once "$d/Trip/hi.txt"; "$me" -q -d "$d/in" "$url"; wait $s && ok "stops after the first one if asked"
echo changed > "$d/f"; share "$d/f"; sleep 1.1; echo changes > "$d/f"; "$me" -q -d "$d/in" "$url" 2>/dev/null && bad "another file" || ok "a file that changed is not sent"
kill $s; export SUPERFETCHER_DOWNLOADS=$d/in SUPERFETCHER_SILENT=1
"$me" app --no-open > "$d/app" 2>&1 & sleep 1; url=$("$me" link "$d/Trip"); rm -rf "$d/in/"*
"$me" -q -d "$d/in" "$url"; diff -r "$d/Trip" "$d/in/Trip" && "$me" list | grep -q "downloaded 1 times" && ok "a link kept by the app"
id=$("$me" --json list 2>/dev/null | head -c 0; "$me" list --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["items"][0]["id"])')
"$me" remove "$id"; sleep .5; "$me" -q -d "$d/in" "$url" 2>/dev/null && bad "it still works" || ok "taken off the list, it is gone"
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}' "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"link\",\"arguments\":{\"paths\":[\"$d/f\"]}}}" | timeout 10 "$me" mcp | grep -q "$SUPERFETCHER_RELAY/" && ok "an agent makes one"
