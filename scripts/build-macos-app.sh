#!/bin/sh
# Builds the SwiftUI Penguin Mail for macOS 26 and later into
# target/macos-app: the Rust core as a static library, the Swift package's
# PenguinMailApp, and the bundle around them. Nothing from Homebrew goes in.
# The bundle is Penguin Mail Preview.app or Penguin Mail.app, as
# macos/App/edition says (scripts/mac-edition.sh). It signs with the identity scripts/sign-local-macos.sh
# finds, or ad hoc; scripts/sign-macos.sh does the release signing.
#
#   scripts/build-macos-app.sh [--release] [--arch arm64|x86_64] [--demo-check]
#
# --arch builds for the other architecture than this Mac's, as the Intel app
# is built on an Apple silicon runner. --demo-check starts the finished app
# on the demo's sample accounts and waits for its first line of log, so a
# bundle that cannot start fails here. It needs this Mac's architecture.
set -eu

cd "$(dirname "$0")/.."
repo=$(pwd)
config=debug
arch=$(uname -m)
demo_check=
while [ $# -gt 0 ]; do
    case $1 in
        --release) config=release ;;
        --demo-check) demo_check=1 ;;
        --arch)
            [ $# -ge 2 ] || { echo "--arch needs arm64 or x86_64" >&2; exit 2; }
            arch=$2
            shift
            ;;
        *)
            echo "usage: scripts/build-macos-app.sh [--release] [--arch arm64|x86_64] [--demo-check]" >&2
            exit 2
            ;;
    esac
    shift
done
if [ -n "$demo_check" ] && [ "$arch" != "$(uname -m)" ]; then
    echo "--demo-check starts the app, so it needs this Mac's architecture, $(uname -m)" >&2
    exit 2
fi

if [ "$config" = release ]; then
    scripts/build-native-mac.sh --release --arch "$arch"
else
    scripts/build-native-mac.sh --arch "$arch"
fi
xcrun swift build --package-path macos --configuration "$config" --arch "$arch" --product PenguinMailApp
binary=$(xcrun swift build --package-path macos --configuration "$config" --arch "$arch" --show-bin-path)/PenguinMailApp

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=$(scripts/mac-edition.sh app-name)
identifier=$(scripts/mac-edition.sh app-id)
bundle=$repo/target/macos-app/$name.app
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp "$binary" "$bundle/Contents/MacOS/PenguinMailApp"
sed "s/@VERSION@/$version/g; s/@NAME@/$name/g; s/@IDENTIFIER@/$identifier/g" macos/App/Info.plist.in > "$bundle/Contents/Info.plist"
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

# The menu bar icon: the one-color drawings, which the menu bar colors.
symbolic=$icons/scalable/apps/io.github.c9dev.PenguinMail
cp "$symbolic-symbolic.svg" "$bundle/Contents/Resources/MenuBar.svg"
cp "$symbolic-unread-symbolic.svg" "$bundle/Contents/Resources/MenuBarUnread.svg"

# The providers' marks on Add Account's tiles, as pictures the app can
# load: the drawings as they are, the SVGs rendered with rsvg-convert, since
# ImageMagick mangles gradients.
mkdir -p "$bundle/Contents/Resources/logos"
for logo in app/data/logos/*; do
    name=$(basename "$logo")
    case $name in
        *.svg) rsvg-convert -w 128 -h 128 "$logo" -o "$bundle/Contents/Resources/logos/${name%.svg}.png" ;;
        *.png) cp "$logo" "$bundle/Contents/Resources/logos/$name" ;;
    esac
done

# The translations, compiled where the app looks for them: beside the binary
# in Contents/share/locale. Without them every person gets English.
command -v msgfmt >/dev/null || { echo "msgfmt is missing: brew install gettext" >&2; exit 1; }
for po in po/*.po; do
    lang=$(basename "$po" .po)
    mkdir -p "$bundle/Contents/share/locale/$lang/LC_MESSAGES"
    msgfmt "$po" -o "$bundle/Contents/share/locale/$lang/LC_MESSAGES/penguin-mail.mo"
done

# A signing identity that stays the same gives the app one identity for the
# Keychain and for notification permission, so a rebuild does not ask for the
# keychain password again. Without one the signature is ad hoc, which is the
# hash of this build and asks again.
scripts/sign-local-macos.sh "$bundle"
echo "Built $bundle"

if [ -n "$demo_check" ]; then
    scripts/check-macos-app.sh --start "$bundle"
fi
