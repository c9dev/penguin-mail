#!/usr/bin/env bash
# Packs an AppImage-only build staged by stage.sh. Build mailrs with
# packaging-appimage in its own job; never reuse this tree for native packages.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
tree=$(realpath "${1:?usage: scripts/appimage.sh <tree> <version> <out>}")
version=${2:?usage: scripts/appimage.sh <tree> <version> <out>}
mkdir -p "${3:?usage: scripts/appimage.sh <tree> <version> <out>}"
out=$(realpath "$3")
# Each architecture's tools are pinned with their own sums below.
arch=$(uname -m)
case $arch in
x86_64)
    tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
aarch64)
    tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
*)
    echo 'AppImage supports x86_64 and aarch64.' >&2
    exit 1
    ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
appdir="$work/PenguinMail.AppDir"
mkdir -p "$appdir/usr"
cp -a "$tree/." "$appdir/usr/"
for file in bin/penguin-mail bin/penguin-mail-cli share/applications/io.github.c9dev.PenguinMail.desktop \
    share/icons/hicolor/scalable/apps/io.github.c9dev.PenguinMail.svg \
    share/metainfo/io.github.c9dev.PenguinMail.metainfo.xml; do
    test -s "$appdir/usr/$file" || { echo "Missing staged file: $file" >&2; exit 1; }
done
# Older tools read the store listing only under its appdata name.
ln -s io.github.c9dev.PenguinMail.metainfo.xml \
    "$appdir/usr/share/metainfo/io.github.c9dev.PenguinMail.appdata.xml"
mkdir -p "$appdir/usr/lib/penguin-mail"
cc -O2 -Wall -Wextra -Werror -shared -fPIC packaging/appimage/runtime.c \
    -o "$appdir/usr/lib/penguin-mail/appimage-runtime.so" $(pkg-config --cflags --libs gio-2.0) -ldl
cc -O2 -Wall -Wextra -Werror -static packaging/appimage/bwrap.c -o "$appdir/usr/bin/bwrap"
cc -O2 packaging/appimage/probe.c -o "$appdir/usr/lib/penguin-mail/probe" \
    $(pkg-config --cflags --libs gtk4 webkitgtk-6.0 libsoup-3.0)
python3 packaging/appimage/collect.py "$appdir"
install -m755 packaging/appimage/AppRun "$appdir/AppRun"
cp "$appdir/usr/share/applications/io.github.c9dev.PenguinMail.desktop" "$appdir/"
cp "$appdir/usr/share/icons/hicolor/scalable/apps/io.github.c9dev.PenguinMail.svg" "$appdir/"
install -Dm644 LICENSE "$appdir/usr/share/doc/penguin-mail/LICENSE"
# Tagged releases, checked against their sums before they run. The type-2
# runtime is static and supports extraction when FUSE is unavailable. Its
# "continuous" release is replaced on every upstream build, so a pin on it
# breaks; release downloads also need no API token.
curl --proto '=https' --tlsv1.2 -fL --retry 3 "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$arch.AppImage" -o "$work/appimagetool"
curl --proto '=https' --tlsv1.2 -fL --retry 3 "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch" -o "$work/runtime"
printf '%s  %s\n' \
    "$tool_sum" "$work/appimagetool" "$runtime_sum" "$work/runtime" | sha256sum -c -
chmod 755 "$work/appimagetool"
# Unpacked here rather than with --appimage-extract-and-run, whose runtime
# leaves its copy in the temporary folder.
(cd "$work" && ./appimagetool --appimage-extract >/dev/null)
# appimagetool's own check also fetches every link in the listing, and GitHub's
# runners are refused by some of those sites. Run the same check offline and
# tell appimagetool to skip its copy.
appstreamcli validate-tree --no-net "$appdir"
ARCH=$arch "$work/squashfs-root/AppRun" --no-appstream --runtime-file "$work/runtime" \
    "$appdir" "$out/penguin-mail-$version-$arch.AppImage"
