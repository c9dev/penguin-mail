#!/usr/bin/env bash
# Retakes the README screenshots from the demo, on a hidden display.
#
#   scripts/screenshots.sh              every shot in docs/screenshots
#   scripts/screenshots.sh dark rules   only the shots named
#   SCREENSHOTS_DARK=1 OUT=dir scripts/screenshots.sh   every shot, dark, into dir
#
# Each shot starts the demo afresh with its own settings, drives it into
# one state through the accessibility tree and the keyboard, and saves the
# window. scripts/screenshots.py holds the list of shots and what each one
# does. A full run takes about four minutes. A shot that goes wrong saves
# what was on screen as target/failed-N.png and stops the run.
#
# Nothing talks to Google: the demo runs on sample accounts in a throwaway
# store, the welcome shot runs with an empty home directory, and the
# assistant shot answers from a scripted model on 127.0.0.1.
#
# Needs Xvfb and xvfb-run, dbus-run-session, at-spi2-core, ImageMagick's
# import, and python3 with the GObject, AT-SPI and Xlib bindings:
#   Debian, Ubuntu  sudo apt install xvfb dbus-daemon at-spi2-core imagemagick \
#                       python3-gi gir1.2-atspi-2.0 python3-xlib
#   Fedora          sudo dnf install xorg-x11-server-Xvfb dbus-daemon \
#                       at-spi2-core ImageMagick python3-gobject \
#                       gobject-introspection python3-xlib
#   Arch            sudo pacman -S xorg-server-xvfb dbus at-spi2-core \
#                       imagemagick python-gobject python-xlib
#   openSUSE        sudo zypper install xorg-x11-server-Xvfb xvfb-run \
#                       dbus-1-daemon at-spi2-core ImageMagick python3-gobject \
#                       python3-python-xlib
#   NixOS           nix develop
set -euo pipefail

cd "$(dirname "$0")/.."

for tool in Xvfb xvfb-run dbus-run-session python3 import; do
    if ! command -v "$tool" >/dev/null; then
        echo "screenshots.sh needs $tool; see the comment at the top" >&2
        exit 2
    fi
done
if ! python3 -c 'import Xlib, gi' 2>/dev/null; then
    echo "screenshots.sh needs python3-xlib and python3-gi" >&2
    exit 2
fi
. scripts/at-spi.sh
find_at_spi screenshots.sh

cargo build --quiet -p mailrs

# The same sandbox a11y-names.sh uses: its own home and runtime directory,
# so the settings and keyring of the copy you use stay out of the run.
sandbox=$(mktemp -d)
take_down() {
    for proc in /proc/[0-9]*; do
        pid=${proc#/proc/}
        [ "$pid" = "$$" ] && continue
        if { tr '\0' '\n' <"$proc/environ"; } 2>/dev/null |
            grep -qxF "XDG_RUNTIME_DIR=$sandbox/run"; then
            kill "$pid" 2>/dev/null
        fi
    done
}
trap 'take_down; rm -rf "$sandbox"' EXIT
export HOME="$sandbox/home"
export XDG_RUNTIME_DIR="$sandbox/run"
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
# A GnuPG home of the run's own. With only HOME moved, gpg still takes
# $HOME/.gnupg for the default home and talks to the agent already running
# for the person's own keys, so a secret key the run imports would land in
# their keyring. A home by another name gets an agent of its own.
export GNUPGHOME="$sandbox/gnupg"
mkdir -m 700 "$GNUPGHOME"
# GSettings in a file inside the sandbox, which the desktop portal reads
# too: the accent colour and the light or dark preference it hands the app
# come from here, not from the machine the script runs on.
export GSETTINGS_BACKEND=keyfile
mkdir -p "$HOME/.config/glib-2.0/settings"
cat >"$HOME/.config/glib-2.0/settings/keyfile" <<'KEYFILE'
[org/gnome/desktop/interface]
color-scheme='default'
accent-color='purple'
KEYFILE
export PENGUIN_MAIL_LOCALE_DIR="$PWD/target/locale"
# The screenshots are in English whatever the machine speaks.
export LANG=en_US.UTF-8 LANGUAGE=en_US LC_ALL=en_US.UTF-8

# MAILRS_DEMO_NOW=HH:MM takes the shots as if it were that time today: a
# small preload (scripts/demo-clock.c) shifts the demo's wall clock, so the
# seeded mail, the Today and Yesterday labels and the Next card agree. The
# machine's own clock may be at midnight. The preload goes only to the demo.
# It defaults to 08:30, the time the README shots show.
offset=0
preload=
MAILRS_DEMO_NOW=${MAILRS_DEMO_NOW:-08:30}
if [ -n "${MAILRS_DEMO_NOW:-}" ]; then
    mkdir -p target
    cc -shared -fPIC -O2 -o target/demo-clock.so scripts/demo-clock.c -ldl
    want=$(date -d "today $MAILRS_DEMO_NOW" +%s)
    offset=$((want - $(date +%s)))
    preload=$PWD/target/demo-clock.so
fi
export DEMO_CLOCK_OFFSET=$offset DEMO_CLOCK_PRELOAD=$preload

driver=$PWD/scripts/screenshots.py
app=$PWD/target/debug/penguin-mail
out=${OUT:-$PWD/docs/screenshots}
inside="
$launcher --launch-immediately &
sleep 1
$registry &
sleep 1
python3 '$driver' '$app' '$out' '$sandbox' $*
"
xvfb-run -a --server-args="-screen 0 1600x1000x24" \
    dbus-run-session -- bash -c "$inside"
