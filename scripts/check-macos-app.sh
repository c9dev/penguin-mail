#!/bin/sh
# Checks a built SwiftUI Penguin Mail against what it promises: no
# Homebrew, GTK or GLib library behind its binary, the name and bundle
# identifier of this tree's edition (scripts/mac-edition.sh), a minimum system of 26.0 and the compiled
# translations the app reads from Contents/share/locale. With --start it
# also runs the app on the demo's sample accounts and waits for its first
# line of log, so a bundle that cannot start fails here. It then opens a
# message window, a composer and a problem window and waits for each to say
# it got its content, since a window that stays empty is a bug nothing else
# here sees. Last it starts the demo as if at login, with its icon in the
# menu bar, which must open no window. That needs this Mac's architecture,
# and a window server.
#
#   scripts/check-macos-app.sh [--start] "target/macos-app/Penguin Mail Preview.app"
set -eu

start=
if [ "${1:-}" = --start ]; then
    start=1
    shift
fi
if [ $# -ne 1 ]; then
    echo "usage: scripts/check-macos-app.sh [--start] PATH-TO-APP" >&2
    exit 2
fi
app=$1
plist=$app/Contents/Info.plist
binary=$app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")
bad=0

# What `otool -L` names, and the same for every library the bundle carries.
for file in "$binary" $(find "$app/Contents" -name '*.dylib' -o -name '*.framework' 2>/dev/null); do
    [ -f "$file" ] || continue
    if otool -L "$file" | tail -n +2 | grep -E '/opt/homebrew|/usr/local|libgtk|libglib|libadwaita' >&2; then
        echo "$file links a library the app must not use" >&2
        bad=1
    fi
done

identifier=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")
wanted=$("$(dirname "$0")/mac-edition.sh" app-id)
if [ "$identifier" != "$wanted" ]; then
    echo "The bundle identifier is $identifier, not $wanted" >&2
    bad=1
fi
# The updater looks for the new app under this name.
wanted=$("$(dirname "$0")/mac-edition.sh" app-name).app
if [ "$(basename "$app")" != "$wanted" ]; then
    echo "The bundle is called $(basename "$app"), not $wanted" >&2
    bad=1
fi
minimum=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$plist")
if [ "$minimum" != 26.0 ]; then
    echo "LSMinimumSystemVersion is $minimum, not 26.0" >&2
    bad=1
fi

# The app looks for its catalogues beside the binary, in Contents/share/locale
# (client/src/language.rs). A bundle without one runs in English for everyone.
catalogue=$app/Contents/share/locale/pt_PT/LC_MESSAGES/penguin-mail.mo
if [ ! -s "$catalogue" ]; then
    echo "The bundle holds no translations: $catalogue is missing" >&2
    bad=1
fi

[ "$bad" -eq 0 ] || exit "$bad"
echo "$app is clean."

if [ -n "$start" ]; then
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    "$binary" --demo --demo-windows >"$log" 2>&1 &
    pid=$!
    started=
    for _ in $(seq 1 60); do
        if grep -q "penguin-mail: core open" "$log" 2>/dev/null; then
            started=1
            break
        fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.5
    done
    if [ -z "$started" ]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        echo "The demo did not start:" >&2
        cat "$log" >&2
        exit 1
    fi
    echo "The demo started."

    # Each window the app opens for itself must get its content. Up to 30
    # seconds for the list to load and the three windows to come up.
    missing=
    for _ in $(seq 1 60); do
        missing=
        for kind in conversation composer problem; do
            grep -q "penguin-mail: window ready $kind" "$log" 2>/dev/null || missing="$missing $kind"
        done
        [ -z "$missing" ] && break
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.5
    done
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    if [ -n "$missing" ]; then
        echo "These windows stayed empty:$missing" >&2
        cat "$log" >&2
        exit 1
    fi
    echo "The demo's windows got their content."

    # Started as if at login with the icon in the menu bar, no main window
    # opens. The app says so once the icon's menu has its counts.
    "$binary" --demo --demo-menu-bar --background >"$log" 2>&1 &
    pid=$!
    for _ in $(seq 1 80); do
        grep -q "penguin-mail: main window" "$log" 2>/dev/null && break
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.5
    done
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    if ! grep -q "penguin-mail: main window closed, menu .*unread message" "$log"; then
        echo "The copy started at login did not stay in the menu bar:" >&2
        cat "$log" >&2
        exit 1
    fi
    echo "The copy started at login stayed in the menu bar."
fi
