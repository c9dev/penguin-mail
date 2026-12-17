#!/bin/sh
# Checks the three rules of the hybrid between the GTK app and the
# native Mac windows:
#
#   1. Views do not know their host: PenguinMailUI imports only SwiftUI,
#      Foundation, Observation, WebKit and the ffi module, and names no
#      GTK, GLib or AppKit window, panel, alert or application.
#   2. The ffi interface is the native app's: no gtk, glib, gio, gdk or
#      libadwaita in the dependency tree of mailrs-ffi or mailrs-client.
#   3. One handover point to GTK: only app/src/native/handover.rs opens a
#      GTK window on Swift's behalf, and ffi/ names nothing of GTK's.
#
# Prints each break and exits 1 when there is one.
set -eu
cd "$(dirname "$0")/.."
broken=0

# Prints the lines of the files after the pattern that match it, and
# marks the run broken when any does. Rule 3 is about code that opens a
# window, so for it a comment that mentions GTK's side is no break.
forbid() {
    rule=$1
    pattern=$2
    shift 2
    found=$(grep -nE "$pattern" "$@" /dev/null || true)
    if [ "$rule" = 3 ]; then
        found=$(echo "$found" | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true)
    fi
    if [ -n "$found" ]; then
        echo "rule $rule broken:" >&2
        echo "$found" | sed 's/^/  /' >&2
        broken=1
    fi
}

# Rule 1. A word boundary keeps NSAppearance and the like out of NSApp.
# SendingPanel.swift is the one bridge to AppKit the views keep: the panel
# for the Undo Send offer, which both Mac apps show. The SwiftUI app relaxes
# this rule for its own bridges, and this script goes with the hybrid.
ui=$(find macos/Sources/PenguinMailUI -name '*.swift' ! -name SendingPanel.swift | sort)
if [ -n "$ui" ]; then
    # shellcheck disable=SC2086
    forbid 1 'GTK|GLib|\bNSWindow|\bNSHostingView\b|\bNSHostingController\b|\bNSApplication|\bNSApp\b|\bNSPanel\b|\bNSAlert\b|\bNSOpenPanel\b|\bNSSavePanel\b' $ui
    # Imports outside the allowed ones, @testable and `import struct` included.
    # shellcheck disable=SC2086
    imports=$(grep -nE '^[[:space:]]*(@[A-Za-z_]+[[:space:]]+)*import[[:space:]]' $ui |
        grep -vE 'import[[:space:]]+((class|struct|enum|protocol|func|var|let|typealias)[[:space:]]+)?(SwiftUI|Foundation|Observation|WebKit|PenguinMailFFI|PenguinMailModel)\b' || true)
    if [ -n "$imports" ]; then
        echo "rule 1 broken: PenguinMailUI imports what it may not:" >&2
        echo "$imports" | sed 's/^/  /' >&2
        broken=1
    fi
fi

# Rule 2. A tree cargo cannot list fails the check rather than pass it.
for crate in mailrs-ffi mailrs-client; do
    if ! tree=$(cargo tree --quiet -p "$crate" -e normal --target all --prefix none --color never); then
        echo "rule 2 unchecked: cargo tree failed for $crate" >&2
        broken=1
        continue
    fi
    gtk=$(echo "$tree" | sed "s/ (\*)//" |
        grep -E '^(gtk|gdk|glib|gio|libadwaita|adw)[0-9a-z_-]* v' | sort -u || true)
    if [ -n "$gtk" ]; then
        echo "rule 2 broken: $crate depends on" >&2
        echo "$gtk" | sed 's/^/  /' >&2
        broken=1
    fi
done

# Rule 3. In app/src/native, a GTK window opens only in handover.rs:
# the main window, Preferences or another dialog, a window action, or
# the app's own composer (NativeWindows' composer takes no Signature).
native=$(find app/src/native -name '*.rs' ! -name handover.rs | sort)
if [ -n "$native" ]; then
    # shellcheck disable=SC2086
    forbid 3 '\.show_window\(|\bMainWindow\b|show_preferences|::present(_page)?\(|\.present(_page)?\(|activate_action|"(win|app)\.[a-z-]+"|\bApp::open_composer\b|\bapp\.open_composer\(|open_composer\([^)]*Signature' $native
fi
# ffi/ serves a native host as well, so it names no GTK type, window or
# main loop at all.
# shellcheck disable=SC2046
forbid 3 '\b(gtk|gdk|glib|gio|adw)::|\bMainWindow\b|show_window|present_page|activate_action|MainContext' $(find ffi -name '*.rs' | sort)

exit $broken
