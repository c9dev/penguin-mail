#!/bin/sh
# Walks the built SwiftUI Penguin Mail through its windows and spaces on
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
# timed into that file, and so is each open of a conversation that
# PENGUIN_TOUR_OPENS=N makes: N times between the longest conversation in the
# list and the next. MAILRS_DEMO_BULK=N gives the demo N more threads and a
# conversation of forty messages to time them on. With PENGUIN_TOUR_BUDGET_MS
# set as well, the tour fails when the median open kept the main thread busy
# for longer than that:
#
#   MAILRS_DEMO_BULK=2000 PENGUIN_TOUR_OPENS=6 PENGUIN_TOUR_BUDGET_MS=80 \
#       PENGUIN_TRACE_SWITCH=/tmp/opens.log scripts/tour-macos-app.sh
#
# It needs this Mac's architecture and a window server. Files go to OUT-DIR
# (target/macos-tour by default), a PNG and a TXT per window per step.
set -eu

cd "$(dirname "$0")/.."
out=${1:-target/macos-tour}
app=${2:-target/macos-app/$(scripts/mac-edition.sh app-name).app}
binary=$app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
rm -rf "$out"
mkdir -p "$out"
log=$(mktemp)
trap 'rm -f "$log"' EXIT

PENGUIN_TOUR_OUT=$(cd "$out" && pwd) "$binary" --demo --demo-tour >"$log" 2>&1 &
pid=$!
finished=
# Ten steps of about three seconds, three rounds of the sidebar button, the
# windows each step records, and the start.
for _ in $(seq 1 $((240 + ${PENGUIN_TOUR_ROUNDS:-0} * 12 + ${PENGUIN_TOUR_OPENS:-0} * 7 + ${MAILRS_DEMO_BULK:-0} / 20))); do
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
# The tour clicks the title bar as a person would and says what went wrong.
grep "penguin-mail: tour note" "$log" || true
if grep "penguin-mail: tour problem" "$log" >&2; then
    exit 1
fi
# How long each open of a conversation kept the main thread busy, from the
# trace: its lines name the list, which a switch between spaces does not.
trace=${PENGUIN_TRACE_SWITCH:-}
if [ -n "${PENGUIN_TOUR_OPENS:-}" ] && [ -f "$trace" ]; then
    median=$(grep ', list of ' "$trace" | sed -n 's/.*main thread busy \([0-9]*\) ms.*/\1/p' |
        sort -n | awk '{ v[NR] = $1 } END { if (NR) print v[int((NR + 1) / 2)] }')
    echo "Opening a conversation kept the main thread busy for ${median:-?} ms (median)"
    budget=${PENGUIN_TOUR_BUDGET_MS:-}
    if [ -n "$budget" ] && [ -n "$median" ] && [ "$median" -gt "$budget" ]; then
        echo "That is over the budget of $budget ms" >&2
        exit 1
    fi
fi
