#!/bin/sh
# Builds the Swift package in macos/ for the native Mac windows: it writes
# UniFFI's Swift bindings to mailrs-ffi into macos/Generated, then builds
# the PenguinMailGTKHost static library for each architecture asked for.
# app/build.rs runs it when the `native-mac` feature is on; run it by hand
# before `swift test --package-path macos`.
#
#   scripts/build-native-mac.sh [--release] [--rust-only] [arm64] [x86_64]
#
# With no architecture it builds both. The library lands in
# target/native-mac/<arch>/<debug|release>. With --rust-only it stops after
# the bindings and the Rust static library, which is all the SwiftUI app and
# the Swift tests need (scripts/build-macos-app.sh does this).
set -eu

cd "$(dirname "$0")/.."
repo=$(pwd)
config=debug
archs=
rust_only=
for arg in "$@"; do
    case $arg in
        --release) config=release ;;
        --rust-only) rust_only=1 ;;
        arm64 | x86_64) archs="$archs $arg" ;;
        *)
            echo "usage: scripts/build-native-mac.sh [--release] [--rust-only] [arm64] [x86_64]" >&2
            exit 2
            ;;
    esac
done
archs=${archs:-arm64 x86_64}

work=$repo/target/native-mac
gen=$repo/macos/Generated

# app/build.rs runs this inside a cargo that holds target/'s lock, so this
# cargo builds in a folder of its own. It drops what the outer one set for
# its own crates: clippy standing in for rustc, and that build's flags.
unset RUSTC_WORKSPACE_WRAPPER CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR CARGO_BUILD_TARGET
export CARGO_TARGET_DIR="$work/cargo"
# The Swift tests link this library, and Package.swift asks for macOS 26.
export MACOSX_DEPLOYMENT_TARGET=26.0
# The generator needs only the interface, and the tests only a library to
# link, so this build keeps no incremental state and no debug info. With
# them it took 13 GB.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
"${CARGO:-cargo}" build --quiet -p mailrs-uniffi-bindgen
# ffi/Cargo.toml names only `lib`, so the static library the Swift tests
# link is asked for here, beside the rlib the generator reads. It is this
# Mac's architecture alone: the host library built below holds no Rust,
# and the app links ffi's rlib through cargo.
if [ "$config" = release ]; then
    "${CARGO:-cargo}" rustc --quiet --release -p mailrs-ffi --lib --crate-type lib,staticlib
else
    "${CARGO:-cargo}" rustc --quiet -p mailrs-ffi --lib --crate-type lib,staticlib
fi
rust=$CARGO_TARGET_DIR/debug
# The library the Swift side links is the one of the profile asked for.
lib=$CARGO_TARGET_DIR/$config

# The bindings read the interface out of the compiled library, so they
# match the Rust they will call. They are the same on both architectures.
fresh=$work/bindings
rm -rf "$fresh"
mkdir -p "$fresh"
"$rust/uniffi-bindgen-swift" --swift-sources --headers --modulemap \
    --module-name PenguinMailFFIC --modulemap-filename module.modulemap \
    --config macos/uniffi.toml "$lib/libmailrs_ffi.rlib" "$fresh"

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
# The tests link the Rust side as this Mac's static library.
ln -sfn "$lib" "$gen/lib"

if [ -n "$rust_only" ]; then
    exit 0
fi

# Swift writes each architecture's library to the same path inside its
# scratch folder, so each gets a folder of its own, and the library is
# copied where app/build.rs looks for it.
for arch in $archs; do
    set -- --package-path macos --scratch-path "$work/swift-$arch" \
        --configuration "$config" --arch "$arch"
    xcrun swift build "$@" --product PenguinMailGTKHost
    mkdir -p "$work/$arch/$config"
    cp "$(xcrun swift build "$@" --show-bin-path)/libPenguinMailGTKHost.a" "$work/$arch/$config/"
done
