#!/bin/sh
# Sending a file to the next room: Superfetcher against LocalSend's own command line, and with it.
#   unshare -Urnm sh -c 'mount -t tmpfs none /run && sh bench/nearby.sh SUPERFETCHER LOCALSEND-CLI'
set -u
me=$(realpath "$1"); ls=$(realpath "$2"); d=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null || :; wait; rm -rf "$d"' EXIT; trap 'exit 1' INT TERM
for n in a b; do ip netns add $n; mkdir -p "$d/$n/home" "$d/$n/in"; ip -n $n link set lo up; done
ip link add v0 netns a type veth peer name v0 netns b
ip -n a addr add 192.168.77.1/24 dev v0; ip -n b addr add 192.168.77.2/24 dev v0
ip -n a link set v0 up; ip -n b link set v0 up
on() { n=$1; shift; ip netns exec "$n" env HOME="$d/$n/home" XDG_DATA_HOME="$d/$n/home" XDG_CONFIG_HOME="$d/$n/home" SUPERFETCHER_NAME="dev-$n" LOCALSEND_ALIAS="dev-$n" TERM=xterm "$@"; }
export LC_ALL=C
listen() {  # who
  if [ "$1" = ours ]; then on b "$me" receive --yes --json -d "$d/b/in" > "$d/b/log" 2>&1 &
  else (while :; do sleep .02; echo y; done) | on b script -qfec "$ls --destination $d/b/in" /dev/null > "$d/b/log" 2>&1 & fi
  sleep 1.5
}
send() { w=$1; shift; if [ "$w" = ours ]; then on a "$me" send -q --to 192.168.77.2 "$@"; else on a "$ls" send --to 192.168.77.2 "$@" < /dev/null; fi > "$d/a/log" 2>&1; }
trial() {  # what it is, file or folder
  for pair in "ours ours" "theirs theirs" "ours theirs" "theirs ours"; do
    set -- "$1" "$2" $pair; listen "$4"
    t=$(date +%s%N); timeout 120 ip netns list >/dev/null; send "$3" "$2"; c=$?; t=$((($(date +%s%N) - t) / 1000000))
    sleep .3; r=WRONG  # LocalSend drops folders, so only what is in the files counts
    sums() { find "$1" -type f ! -name '.*' -exec sha256sum {} + | cut -c1-64 | sort; }
    [ "$(sums "$2")" = "$(sums "$d/b/in")" ] && r=right
    printf '%-24s %-6s -> %-6s %7s ms  %s\n' "$1" "$3" "$4" $t "$r (exit $c)"
    [ $r = WRONG ] && { tail -n 3 "$d/a/log"; ls -A "$d/b/in" | head -3; }
    pkill -f "[r]eceive --yes --json -d $d"; pkill -f "[l]ocalsend-cli --destination $d"; kill $(jobs -p) 2>/dev/null; wait 2>/dev/null; rm -rf "$d/b/in"; mkdir "$d/b/in"
  done
}
head -c 1000000000 /dev/urandom > "$d/a/film.mp4"; head -c 60000000 /dev/urandom > "$d/a/clip.mp4"
mkdir "$d/a/photos"; for i in $(seq 1000); do head -c 30000 /dev/urandom > "$d/a/photos/$i.jpg"; done
trial "1 GB, no limit" "$d/a/film.mp4"
trial "1000 small files" "$d/a/photos"
tc -n a qdisc replace dev v0 root netem rate 300mbit delay 3ms 1ms loss 0.2% limit 2000; tc -n b qdisc replace dev v0 root netem delay 3ms 1ms
trial "60 MB, home Wi-Fi" "$d/a/clip.mp4"
trial "1000 small, home Wi-Fi" "$d/a/photos"
tc -n a qdisc replace dev v0 root netem rate 60mbit delay 10ms 8ms loss 2% limit 2000
trial "60 MB, bad Wi-Fi" "$d/a/clip.mp4"
