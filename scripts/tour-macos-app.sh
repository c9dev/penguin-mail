#!/bin/sh
# Walks the built SwiftUI Penguin Mail.app through its windows and spaces on
# the demo's sample accounts and records each window: a picture the app draws
# from its own views, and a text file with the toolbar's items, which of them
# fit, and the view tree. A window that opens empty or a toolbar that does not
# fit shows here and in no unit test. The app records itself, so the script
# needs no Screen Recording or Accessibility permission, and reads nothing of
# the screen.
#
#   scripts/tour-macos-app.sh [OUT-DIR] [PATH-TO-APP]
#
# PENGUIN_TOUR_APPEARANCE=light (or dark) draws the tour in that style, as
# Settings > Appearance > Style does, without touching the system's setting.
# PENGUIN_TOUR_ROUNDS=N then switches between the three spaces N times round,
# six switches a round. PENGUIN_TOUR_FULLSCREEN=1 adds a step with the main
# window in full screen. With PENGUIN_TRACE_SWITCH=/path/to/file each switch is
# timed into that file.
#
# It needs this Mac's architecture and a window server. Files go to OUT-DIR
# (target/macos-tour by default), a PNG and a TXT per window per step.
set -eu

cd "$(dirname "$0")/.."
out=${1:-target/macos-tour}
app=${2:-target/macos-app/Penguin Mail.app}
binary=$app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
rm -rf "$out"
mkdir -p "$out"
log=$(mktemp)
trap 'rm -f "$log"' EXIT

PENGUIN_TOUR_OUT=$(cd "$out" && pwd) "$binary" --demo --demo-tour >"$log" 2>&1 &
pid=$!
finished=
# Nine steps of about three seconds, and the start.
for _ in $(seq 1 $((120 + ${PENGUIN_TOUR_ROUNDS:-0} * 12))); do
    if grep -q "penguin-mail: tour done" "$log"; then
        finished=1
        break
    fi
    kill -0 "$pid" 2>/dev/null || break
    sleep 1
done
kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
if [ -z "$finished" ]; then
    echo "The tour did not finish:" >&2
    cat "$log" >&2
    exit 1
fi
echo "Recorded in $out:"
ls "$out"
