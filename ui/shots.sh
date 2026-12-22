#!/bin/sh
# shots.sh OUTDIR: renders the interface with sample data in a few themes.
out=$1; here=$(dirname "$0"); mkdir -p "$out"
shot() { python3 "$here/demo.py" "$out/$1.html" "$2" "$3" "$4"
  timeout 25 chromium --headless=new --disable-gpu --no-first-run --user-data-dir="$out/profile" --window-size="$5" --virtual-time-budget=1800 --screenshot="$out/$1.png" "file://$out/$1.html" >/dev/null 2>&1; }
shot list superfetcher dark "" 960,720
shot empty superfetcher dark empty 960,720
shot light catppuccin light "" 960,720
shot settings ember dark settings 960,720
shot phone everforest dark empty 430,720
