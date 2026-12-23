#!/bin/sh
# Mister Download Manager's own command line. After a crash it continues only when
# asked to, with "resume" and the state file it left, so that is what we do.
if [ -e "$2/$3.mdm.json" ]; then exec "$1" resume -c 16 "$2/$3.mdm.json"; fi
exec "$1" get -c 16 -o "$2/$3" "$4"
