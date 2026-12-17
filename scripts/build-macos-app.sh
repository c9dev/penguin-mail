#!/bin/sh
# Builds the SwiftUI Penguin Mail for macOS 26 and later into
# target/macos-app/Penguin Mail.app: the Rust core as a static library, the
# Swift package's PenguinMailApp, and the bundle around them. Nothing from
# Homebrew goes in. It signs ad hoc; scripts/sign-macos.sh does the release
# signing.
#
#   scripts/build-macos-app.sh [--release] [--demo-check]
#
# --demo-check starts the finished app on the demo's sample accounts and
# waits for its first line of log, so a bundle that cannot start fails here.
set -eu

cd "$(dirname "$0")/.."
repo=$(pwd)
config=debug
demo_check=
for arg in "$@"; do
    case $arg in
        --release) config=release ;;
        --demo-check) demo_check=1 ;;
        *)
            echo "usage: scripts/build-macos-app.sh [--release] [--demo-check]" >&2
            exit 2
            ;;
    esac
done

if [ "$config" = release ]; then
    scripts/build-native-mac.sh --rust-only --release
else
    scripts/build-native-mac.sh --rust-only
fi
xcrun swift build --package-path macos --configuration "$config" --product PenguinMailApp
binary=$(xcrun swift build --package-path macos --configuration "$config" --show-bin-path)/PenguinMailApp

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
bundle=$repo/target/macos-app/Penguin\ Mail.app
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp "$binary" "$bundle/Contents/MacOS/PenguinMailApp"
sed "s/@VERSION@/$version/g" macos/App/Info.plist.in > "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist" >/dev/null

# The icon, from the same drawings as scripts/install-macos.sh: the 16 px
# copy drawn on whole pixels for the smallest size, the scalable one for
# the rest.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
icons=app/data/icons
set_dir=$work/PenguinMail.iconset
mkdir -p "$set_dir"
for size in 16 32 64 128 256 512 1024; do
    source=$icons/scalable/apps/io.github.c9dev.PenguinMail.svg
    [ "$size" = 16 ] && source=$icons/16x16/apps/io.github.c9dev.PenguinMail.svg
    rsvg-convert -w "$size" -h "$size" "$source" -o "$set_dir/$size.png"
done
cp "$set_dir/16.png" "$set_dir/icon_16x16.png"
cp "$set_dir/32.png" "$set_dir/icon_16x16@2x.png"
cp "$set_dir/32.png" "$set_dir/icon_32x32.png"
cp "$set_dir/64.png" "$set_dir/icon_32x32@2x.png"
cp "$set_dir/128.png" "$set_dir/icon_128x128.png"
cp "$set_dir/256.png" "$set_dir/icon_128x128@2x.png"
cp "$set_dir/256.png" "$set_dir/icon_256x256.png"
cp "$set_dir/512.png" "$set_dir/icon_256x256@2x.png"
cp "$set_dir/512.png" "$set_dir/icon_512x512.png"
cp "$set_dir/1024.png" "$set_dir/icon_512x512@2x.png"
rm "$set_dir"/[0-9]*.png
iconutil -c icns "$set_dir" -o "$bundle/Contents/Resources/PenguinMail.icns"

# An ad hoc signature gives the app one identity for the Keychain and for
# notification permission, rather than none.
codesign --force --sign - "$bundle"
echo "Built $bundle"

if [ -n "$demo_check" ]; then
    log=$work/demo.log
    "$bundle/Contents/MacOS/PenguinMailApp" --demo >"$log" 2>&1 &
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
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    if [ -z "$started" ]; then
        echo "The demo did not start:" >&2
        cat "$log" >&2
        exit 1
    fi
    echo "The demo started."
fi
