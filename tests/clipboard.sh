#!/bin/sh
# Copying a link on a real Wayland desktop without a screen. Needs sway, wl-clipboard and python3.
set -e
me=$(realpath "$1"); d=$(mktemp -d); mkdir -m 700 "$d/run" "$d/web" "$d/home"
export XDG_RUNTIME_DIR="$d/run" HOME="$d/home" XDG_DATA_HOME="$d/data" SUPERFETCHER_DOWNLOADS="$d/out" SUPERFETCHER_SILENT=1
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
unset DISPLAY WAYLAND_DISPLAY
echo > "$d/config"; sway -c "$d/config" 2>"$d/sway.log" & sway=$!
trap 'kill $app $web $sway 2>/dev/null || true' EXIT
for i in $(seq 50); do s=$(ls "$d/run" | grep -E '^wayland-[0-9]+$' | head -1) && [ -n "$s" ] && break; sleep .2; done
[ -n "$s" ] || { cat "$d/sway.log"; exit 1; }
export WAYLAND_DISPLAY=$s
head -c 3000000 /dev/urandom > "$d/web/a.zip"; cp "$d/web/a.zip" "$d/web/old.zip"
python3 -m http.server 8126 --bind 127.0.0.1 -d "$d/web" >/dev/null 2>&1 & web=$!
printf 'http://127.0.0.1:8126/old.zip' | wl-copy
"$me" app --no-open >/dev/null & app=$!
sleep 1; "$me" set clipboard on
sleep 1; printf 'just words' | wl-copy; sleep 1
[ "$("$me" list)" = 'Nothing in the list' ] || { "$me" list; echo 'took something it should not'; exit 1; }
printf 'http://127.0.0.1:8126/a.zip' | wl-copy
for i in $(seq 40); do [ -f "$d/out/a.zip" ] && break; sleep .5; done
cmp "$d/out/a.zip" "$d/web/a.zip"
# Even when the app is killed outright, nothing goes on listening.
kill -9 $app; sleep 1; printf 'more' | wl-copy; sleep 2
if pgrep -f 'wl-paste.*--watch' >/dev/null; then echo 'the helper stayed behind'; exit 1; fi
echo passed
