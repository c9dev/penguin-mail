#!/bin/sh
# Writes UniFFI's Swift bindings to mailrs-ffi into macos/Generated and
# builds the Rust static library the SwiftUI app and the Swift tests link,
# for this Mac. Run it before `swift build` or `swift test --package-path
# macos`; scripts/build-macos-app.sh runs it for the app.
#
#   scripts/build-native-mac.sh [--release] [--arch arm64|x86_64]
#
# The library lands in target/native-mac/cargo/<debug|release>, or under
# <triple>/<debug|release> for an architecture other than this Mac's, which
# macos/Generated/lib points at. The bindings come from this Mac's own build,
# since the generator reads the interface out of a library it can load.
set -eu

cd "$(dirname "$0")/.."
repo=$(pwd)
config=debug
arch=$(uname -m)
host=$arch
while [ $# -gt 0 ]; do
    case $1 in
        --release) config=release ;;
        --arch)
            [ $# -ge 2 ] || { echo "--arch needs arm64 or x86_64" >&2; exit 2; }
            arch=$2
            shift
            ;;
        *)
            echo "usage: scripts/build-native-mac.sh [--release] [--arch arm64|x86_64]" >&2
            exit 2
            ;;
    esac
    shift
done
case $arch in
    arm64) triple=aarch64-apple-darwin ;;
    x86_64) triple=x86_64-apple-darwin ;;
    *)
        echo "unknown architecture $arch: arm64 or x86_64" >&2
        exit 2
        ;;
esac

work=$repo/target/native-mac
gen=$repo/macos/Generated

# This cargo builds in a folder of its own, so the workspace's builds and
# tests are not held up by it. It drops what an outer cargo set for its
# own crates: clippy standing in for rustc, and that build's flags.
unset RUSTC_WORKSPACE_WRAPPER CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR CARGO_BUILD_TARGET
export CARGO_TARGET_DIR="$work/cargo"
# The app and the tests link this library, and Package.swift asks for macOS 26.
export MACOSX_DEPLOYMENT_TARGET=26.0
# The generator needs only the interface, and the tests only a library to
# link, so this build keeps no incremental state and no debug info. With
# them it took 13 GB.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
"${CARGO:-cargo}" build --quiet -p mailrs-uniffi-bindgen
# ffi/Cargo.toml names only `lib`, so the static library the app and the
# Swift tests link is asked for here, beside the rlib the generator reads.
# It is this Mac's architecture alone.
profile=
[ "$config" = release ] && profile=--release
rust=$CARGO_TARGET_DIR/debug
# The library the Swift side links is the one of the profile asked for.
lib=$CARGO_TARGET_DIR/$config
if [ "$arch" = "$host" ]; then
    "${CARGO:-cargo}" rustc --quiet $profile -p mailrs-ffi --lib --crate-type lib,staticlib
    interface=$lib
else
    # The generator below runs here, so it reads this Mac's own build of
    # the interface, and the static library is the other architecture's.
    "${CARGO:-cargo}" rustc --quiet $profile -p mailrs-ffi --lib --crate-type lib
    interface=$lib
    "${CARGO:-cargo}" rustc --quiet $profile --target "$triple" -p mailrs-ffi --lib --crate-type staticlib
    lib=$CARGO_TARGET_DIR/$triple/$config
fi

# The bindings read the interface out of the compiled library, so they
# match the Rust they will call.
fresh=$work/bindings
rm -rf "$fresh"
mkdir -p "$fresh"
"$rust/uniffi-bindgen-swift" --swift-sources --headers --modulemap \
    --module-name PenguinMailFFIC --modulemap-filename module.modulemap \
    --config macos/uniffi.toml "$interface/libmailrs_ffi.rlib" "$fresh"

# Unchanged files keep their dates, so Swift does not rebuild them.
place() {
    mkdir -p "$2"
    if ! cmp -s "$fresh/$1" "$2/$1"; then
        cp "$fresh/$1" "$2/$1"
    fi
}
place PenguinMailFFI.swift "$gen/PenguinMailFFI"
place PenguinMailFFIC.h "$gen/PenguinMailFFIC"
place module.modulemap "$gen/PenguinMailFFIC"
# The app and the tests link the Rust side as this Mac's static library.
ln -sfn "$lib" "$gen/lib"

