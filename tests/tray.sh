#!/bin/sh
# The icon near the clock on Linux, asked over D-Bus the way a desktop does it: tray.sh PROGRAM. Needs dbus and gdbus.
set -eu
[ -n "${INSIDE:-}" ] || { me=$(realpath "$1"); INSIDE=1 exec dbus-run-session -- sh "$0" "$me"; }
me=$1; d=$(mktemp -d); trap 'kill $p $w 2>/dev/null || true; rm -rf "$d"' EXIT
unset SUPERFETCHER_SILENT; export HOME="$d" XDG_DATA_HOME="$d/data" SUPERFETCHER_DOWNLOADS="$d/out"; mkdir -p "$d/web"
w=; "$me" app --no-open > "$d/url" & p=$!; sleep 2
ask() { at=$1; what=$2; shift 2; gdbus call --session --dest "org.kde.StatusNotifierItem-$p-1" --object-path "$at" --method "$what" "$@"; }
menu() { ask /Menu com.canonical.dbusmenu.GetLayout -- 0 -1 '[]'; }
click() { ask /Menu com.canonical.dbusmenu.Event "$1" clicked "<0>" 0 >/dev/null; sleep 1.5; }
has() { case "$1" in *"$2"*) ;; *) echo "No '$2' in: $1"; exit 1;; esac; }

has "$(ask /StatusNotifierItem org.freedesktop.DBus.Properties.GetAll org.kde.StatusNotifierItem)" "'Menu': <objectpath '/Menu'>"
has "$(ask /StatusNotifierItem org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierItem IconPixmap | cut -c1-40)" '64, 64'
gdbus introspect --session --dest "org.kde.StatusNotifierItem-$p-1" --object-path /Menu | grep -q GetLayout
has "$(menu)" "'Pause all'>, 'enabled': <false>"
# An address that takes the call and never answers keeps a download going.
python3 -c "import socket,time; s=socket.create_server(('127.0.0.1',8126)); k=[]
while 1: k.append(s.accept())" & w=$!
sleep 1; "$me" add http://127.0.0.1:8126/slow.bin >/dev/null; sleep 2
has "$(menu)" "'1 downloading'"; has "$(menu)" "'Pause all'>, 'enabled': <true>"
click 2; has "$("$me" list)" aused; has "$(menu)" "'Resume all'>, 'enabled': <true>"
for i in 1 2 3 4 5 6 7 8 9 10; do click 3; case "$(menu)" in *downloading*) break;; esac; done; echo "resumed after $i"; has "$(menu)" "'1 downloading'"
ask /Menu com.canonical.dbusmenu.EventGroup '[(2, "clicked", <"">, uint32 0)]' >/dev/null; sleep 1.5; has "$("$me" list)" aused
# This bus has no bar to put it in, and it says so.
"$me" set tray off >/dev/null; ! ask /Menu com.canonical.dbusmenu.AboutToShow 0 2>/dev/null
! "$me" set tray on 2> "$d/said"; has "$(cat "$d/said")" 'no place'
click 5; ! kill -0 $p 2>/dev/null
echo passed
