#!/bin/sh
# Two computers on one network, both virtual: finds, sends, loses the line, goes on.
#   unshare -Urnm sh -c 'mount -t tmpfs none /run && sh tests/nearby.sh target/quick/superfetcher'
set -eu
me=$(realpath "$1"); d=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null || :; wait; rm -rf "$d"' EXIT; trap 'exit 1' INT TERM
ip link set lo up
for n in a b; do
  ip netns add $n; mkdir -p "$d/$n/home" "$d/$n/in"; ip -n $n link set lo up
done
ip link add v0 netns a type veth peer name v0 netns b
ip -n a addr add 192.168.77.1/24 dev v0; ip -n b addr add 192.168.77.2/24 dev v0
ip -n a link set v0 up; ip -n b link set v0 up
on() { n=$1; shift; ip netns exec "$n" env HOME="$d/$n/home" XDG_DATA_HOME="$d/$n/home" SUPERFETCHER_NAME="Device $n" "$@"; }
ok() { echo "ok    $1"; }
same() { cmp "$1" "$2" || { echo "FAIL  $3"; cat "$d"/b/log; exit 1; }; ok "$3"; }

head -c 300000000 /dev/urandom > "$d/a/Big film.mp4"
mkdir -p "$d/a/Photos/summer"; for i in $(seq 60); do head -c 40000 /dev/urandom > "$d/a/Photos/summer/$i é.jpg"; done; : > "$d/a/Photos/empty.txt"
on b "$me" receive --yes --json -d "$d/b/in" > "$d/b/log" 2>&1 & sleep 1

on a "$me" nearby | grep -q "Device b" && ok "found by name"
on a "$me" send "$d/a/Big film.mp4" --to "device B"; same "$d/a/Big film.mp4" "$d/b/in/Big film.mp4" "one file"
on a "$me" send -q "$d/a/Photos" --to b; diff -r "$d/a/Photos" "$d/b/in/Photos" && ok "a folder of 61, one of them empty"

[ -z "$(on a "$me" send -q --text "$(printf 'one\ntwo ✓')" --to b 2>&1)" ] && sleep .3 && grep -q "two ✓" "$d/b/log" && ok "a message"

# The rest at 200 Mbit/s, so there is time to break things
tc -n a qdisc add dev v0 root netem rate 200mbit delay 2ms limit 1000
on a "$me" send -q "$d/a/Big film.mp4" --to b & s=$!
sleep 5; ip -n a link set v0 down; sleep 4; ip -n a link set v0 up; wait $s
same "$d/a/Big film.mp4" "$d/b/in/Big film-1.mp4" "the network was gone for 4 seconds"
(on a "$me" send -q "$d/a/Big film.mp4" --to b & echo $! > "$d/pid"; wait) & sleep 6; pkill -9 -f "[s]end -q $d/a/Big film.mp4"; sleep 4
t=$(date +%s%N); on a "$me" send -q "$d/a/Big film.mp4" --to b; t=$((($(date +%s%N) - t) / 1000000))
same "$d/a/Big film.mp4" "$d/b/in/Big film-2.mp4" "sent again after a crash"
[ $t -lt 11000 ] && ok "and it went on where it stopped: $t ms instead of 12600" || { echo "FAIL  it began again: $t ms"; exit 1; }
[ "$(find "$d/b/in" -name '*.part' | wc -l)" = 0 ] && ok "nothing left lying around"

# The same through the app: the page hands over the file, the other side is asked first
kill %1; tc -n a qdisc del dev v0 root; rm -rf "$d"/b/in/*
for n in a b; do on $n env SUPERFETCHER_DOWNLOADS="$d/$n/in" SUPERFETCHER_SILENT=1 "$me" app --no-open > "$d/$n/url" 2>"$d/$n/err" & done; sleep 1
api() {  # device, path, data
  n=$1; p=$2; shift 2; u=$(sed 's/#.*//' "$d/$n/url"); ip netns exec "$n" curl -sS --max-time 20 -H "X-Token: $(sed 's/.*#//' "$d/$n/url")" "$@" "${u}api/$p"
}
get() { python3 -c "import json,sys; s=json.load(sys.stdin); print($1)"; }
api a nearby -d '{"on":true}' >/dev/null; api b nearby -d '{"on":true}' >/dev/null; sleep 2
to=$(api a state | get 's["nearby"]["peers"][0]["id"]'); k=0123456789abcdef0123456789abcdef
ask() { api a send -d "{\"to\":\"$to\",\"key\":\"$1\",\"files\":[{\"name\":\"Trip/Big film.mp4\",\"size\":300000000,\"modified\":0}]}" >/dev/null; api a "stage?key=$1&n=0" --data-binary "@$d/a/Big film.mp4" -H 'Expect:' >/dev/null & sleep 1.5; }
ask $k
[ "$(api b state | get 's["nearby"]["ask"]["what"]')" = "Big film.mp4" ] && ok "the other side is asked"
[ -z "$(ls "$d/b/in")" ] && ok "nothing arrives before the yes"
api b answer -d "{\"id\":$(api b state | get 's["nearby"]["ask"]["id"]'),\"yes\":true,\"always\":true}" >/dev/null; sleep 3
same "$d/a/Big film.mp4" "$d/b/in/Trip/Big film.mp4" "sent from the page"
[ "$(api a state | get 's["items"][0]["state"]+s["items"][0]["to"]')" = "doneDevice b" ] && ok "both lists say so"
ask 1123456789abcdef0123456789abcdef; sleep 2
same "$d/a/Big film.mp4" "$d/b/in/Trip/Big film-1.mp4" "a known device is not asked about again"
[ -z "$(find "$d/a/home" -path '*outbox*' -type f)" ] && ok "the outbox is empty again"

# A phone with only a browser, both ways
api b phone -d '{"on":true}' >/dev/null; door=$(api b state | get 's["door"]'); at=${door%%#*}; key=${door##*#}
head -c 5000000 /dev/urandom > "$d/a/IMG 1.heic"
ip netns exec a curl -sS -H "X-Token: $key" --data-binary "@$d/a/IMG 1.heic" "${at}api/put?name=IMG%201.heic" >/dev/null
same "$d/a/IMG 1.heic" "$d/b/in/IMG 1.heic" "a photo from a phone's browser"
api b "stage?key=$k&n=0" --data-binary "@$d/a/IMG 1.heic" >/dev/null; api b send -d "{\"to\":\"web\",\"key\":\"$k\",\"files\":[{\"name\":\"For you.heic\"}]}" >/dev/null
id=$(api b state | get '[i["id"] for i in s["items"] if i["name"]=="For you.heic"][0]')
f=$(ip netns exec a curl -sS -H "X-Token: $key" -d "{\"id\":$id}" "${at}api/save" | get 's["at"]'); ip netns exec a curl -sS "${at%/}$f" -o "$d/a/got"
same "$d/a/IMG 1.heic" "$d/a/got" "and a file to it"
[ "$(ip netns exec a curl -sS -o /dev/null -w '%{http_code}' -H "X-Token: $key" -d '{"on":false}' "${at}api/nearby")" = 403 ] && ok "a phone cannot change settings"
ip netns exec a curl -sS -H "X-Token: $key" -d '{"text":"hello from the phone"}' "${at}api/text" >/dev/null
[ "$(api b state | get 's["items"][-1]["text"]')" = "hello from the phone" ] && ok "text from a phone"
api a send -d "{\"to\":\"$to\",\"text\":\"https://example.com/x\"}" >/dev/null; sleep 1
[ "$(api b state | get 's["items"][-1]["text"]+s["items"][-1]["from"]')" = "https://example.com/xDevice a" ] && ok "text from the page"
[ -z "$(find "$d" -name 'message-*')" ] && ok "and no copy of it stays behind"
