#!/usr/bin/env bash
# Runs the app in a private headless sway, for the README pictures, without
# taking the focus of the real desktop.
#
#   scripts/readme-pictures/headless.sh start TEST_OSU_FOLDER   starts sway and the app
#   scripts/readme-pictures/headless.sh click X Y               clicks at a point
#   scripts/readme-pictures/headless.sh move X Y                moves the pointer
#   scripts/readme-pictures/headless.sh drag X Y X2 Y2          drags from one point to another
#   scripts/readme-pictures/headless.sh scroll X Y STEPS        scrolls (negative goes up)
#   scripts/readme-pictures/headless.sh key KEY...              presses keys (wtype -k names)
#   scripts/readme-pictures/headless.sh ctrl KEY                presses Ctrl + a key
#   scripts/readme-pictures/headless.sh type TEXT               types text
#   scripts/readme-pictures/headless.sh shot FILE.png           takes a screenshot
#   scripts/readme-pictures/headless.sh stop                    stops everything
#
# The app's settings and data go to a scratch folder next to the test osu!
# folder, so the real ones stay as they are. Needs sway, wtype, grim, gcc and
# wayland-scanner. The pointer is a small virtual mouse (pointer/pointer.c):
# sway's own cursor commands can't click without one.

set -euo pipefail

STATE="${XDG_RUNTIME_DIR}/osu-toolbox-readme"
APP="${APP:-$(dirname "$0")/../../target/release/osu-toolbox}"
SIZE="${SIZE:-1280x800}"

load() {
    export WAYLAND_DISPLAY SWAYSOCK
    WAYLAND_DISPLAY="$(cat "$STATE/display")"
    SWAYSOCK="$(cat "$STATE/sock")"
}

POINTER_SOURCE="$(dirname "$0")/pointer"

build_pointer() {
    wayland-scanner client-header "$POINTER_SOURCE/virtual-pointer.xml" "$STATE/virtual-pointer.h"
    wayland-scanner private-code "$POINTER_SOURCE/virtual-pointer.xml" "$STATE/virtual-pointer.c"
    gcc -O2 -I"$STATE" -o "$STATE/pointer" "$POINTER_SOURCE/pointer.c" "$STATE/virtual-pointer.c" -lwayland-client
}

pointer() { echo "$*" >"$STATE/pointer.fifo"; }

case "$1" in
start)
    osu="$(realpath "$2")"
    home="$(dirname "$osu")/app-home"
    mkdir -p "$STATE" "$home/data" "$home/config"
    cat >"$STATE/config" <<EOF
output HEADLESS-1 resolution $SIZE scale 1
default_border none
seat seat0 hide_cursor 0
exec sh -c 'echo \$WAYLAND_DISPLAY > $STATE/display; echo \$SWAYSOCK > $STATE/sock'
EOF
    rm -f "$STATE/display" "$STATE/sock"
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WAYLAND_DISPLAY= \
        setsid sway -c "$STATE/config" >"$STATE/sway.log" 2>&1 &
    echo $! >"$STATE/sway.pid"
    until [ -s "$STATE/sock" ]; do sleep 0.1; done
    load
    build_pointer
    rm -f "$STATE/pointer.fifo"
    mkfifo "$STATE/pointer.fifo"
    # Held open read-write, so the pointer lives on between commands.
    setsid sh -c "exec \"$STATE/pointer\" ${SIZE/x/ } <>\"$STATE/pointer.fifo\"" &
    echo $! >"$STATE/pointer.pid"
    # A keyboard that does nothing, so the window gets the focus.
    setsid wtype -s 3600000 -k Shift_L >/dev/null 2>&1 &
    echo $! >"$STATE/keyboard.pid"
    OSU_PATH="$osu" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" \
        setsid "$APP" >"$STATE/app.log" 2>&1 &
    echo $! >"$STATE/app.pid"
    ;;
click)
    pointer move "$2" "$3"
    sleep 0.1
    pointer down
    sleep 0.05
    pointer up
    ;;
move)
    pointer move "$2" "$3"
    ;;
drag)
    pointer move "$2" "$3"
    sleep 0.1
    pointer down
    for i in 1 2 3 4 5 6 7 8 9 10; do
        pointer move $(($2 + ($4 - $2) * i / 10)) $(($3 + ($5 - $3) * i / 10))
        sleep 0.05
    done
    pointer up
    ;;
scroll)
    pointer move "$2" "$3"
    pointer scroll "$4"
    ;;
ctrl)
    load
    wtype -M ctrl -k "$2" -m ctrl
    ;;
key)
    load
    shift
    for k in "$@"; do wtype -k "$k"; done
    ;;
type)
    load
    wtype "$2"
    ;;
shot)
    load
    grim "$2"
    ;;
stop)
    for p in app keyboard pointer sway; do
        [ -f "$STATE/$p.pid" ] && kill "$(cat "$STATE/$p.pid")" 2>/dev/null || true
        rm -f "$STATE/$p.pid"
    done
    ;;
esac
