#!/bin/sh
# Two computers on one network, both virtual: finds, sends, loses the line, goes on.
#   unshare -Urnm sh -c 'mount -t tmpfs none /run && sh tests/nearby.sh target/quick/superfetcher'
set -eu
me=$(realpath "$1"); d=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$d"' EXIT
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
ip netns exec a sh -c "ip route" >/dev/null
