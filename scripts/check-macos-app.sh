#!/bin/sh
# Checks a built SwiftUI Penguin Mail.app against what it promises: no
# Homebrew, GTK or GLib library behind its binary, the bundle identifier
# io.github.c9dev.PenguinMail and a minimum system of 26.0.
#
#   scripts/check-macos-app.sh "target/macos-app/Penguin Mail.app"
set -eu

if [ $# -ne 1 ]; then
    echo "usage: scripts/check-macos-app.sh PATH-TO-APP" >&2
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
if [ "$identifier" != io.github.c9dev.PenguinMail ]; then
    echo "The bundle identifier is $identifier, not io.github.c9dev.PenguinMail" >&2
    bad=1
fi
minimum=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$plist")
if [ "$minimum" != 26.0 ]; then
    echo "LSMinimumSystemVersion is $minimum, not 26.0" >&2
    bad=1
fi

[ "$bad" -eq 0 ] && echo "$app is clean."
exit "$bad"
