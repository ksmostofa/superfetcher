#!/bin/sh
# The fast loop: only our program, all lines at the same time, on this computer.
#   bench/quick.sh [rounds] [tool]       under a minute for 3 rounds
# Each line has its own sandbox, so they do not disturb each other. For the
# record, use bench/controlled.py, which races everyone one after the other.
n=${1:-3}; tool=${2:-superfetcher}; dir=$(mktemp -d)
for line in ${LINES_:-steady lossy server every phone dsl satellite little}; do
  unshare -Urnm sh -c "mount -t tmpfs none /run && TMPDIR=/run exec python3 -u bench/controlled.py --rounds $n --tool $tool --line $line --out $dir/$line.json" > "$dir/$line" 2>&1 &
done
wait
for line in ${LINES_:-steady lossy server every phone dsl satellite little}; do grep -E 'median|exit|rror' "$dir/$line" | sed -E "s/^ +/$line /; s/median +//; s/ +cpu.*mem +([0-9.]+) MB/ /" | awk '{printf "%-8s", $1; $1=""; print}'; done
rm -rf "$dir"
