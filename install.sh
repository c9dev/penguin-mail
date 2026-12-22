#!/bin/sh
# One-line installer for people who download Penguin Mail. It picks the apt or
# dnf repository, the Flatpak or the AppImage for this system. scripts/install.sh
# differs: it builds Penguin Mail from source for developers and installs the
# result under ~/.local. Usage and options: run this file with --help.
set -eu

# The body sits in one function so a piped sh reads the whole file before it
# runs anything: a download cut off halfway does nothing.
_penguin_mail_main() {

SITE=https://c9dev.github.io/penguin-mail
RELEASES=https://github.com/c9dev/penguin-mail/releases
FLATPAK_ID=io.github.c9dev.penguin-mail
APPIMAGE_ID=io.github.c9dev.PenguinMail

_esc=$(printf '\033')
C_DIM='' C_OK='' C_RST=''
if [ -z "${NO_COLOR:-}" ] && [ -t 1 ]; then
    C_DIM="${_esc}[38;5;245m" C_OK="${_esc}[38;5;108m" C_RST="${_esc}[0m"
fi
E_ON='' E_OFF=''
if [ -z "${NO_COLOR:-}" ] && [ -t 2 ]; then E_ON="${_esc}[91m" E_OFF="${_esc}[0m"; fi

step() { printf '  %s%-14s%s%s%s%s\n' "$C_DIM" "$1" "$C_RST" "$C_OK" "$2" "$C_RST"; }
die() {
    printf '  %s%-14s%s%s\n' "$E_ON" Error "$E_OFF" "$*" >&2
    exit 1
}

usage() {
    cat <<EOF
Installs Penguin Mail on Linux. Without an option it picks the best method
for this system.

From the web, set the method after the pipe:
  curl -fsSL https://raw.githubusercontent.com/c9dev/penguin-mail/main/install.sh | PENGUIN_MAIL_METHOD=flatpak sh

From a downloaded copy, use a flag:
  sh install.sh --flatpak

Methods (PENGUIN_MAIL_METHOD value, or flag):
  package    --package    the apt or dnf package, where this system's GTK and
                          libadwaita are new enough
  flatpak    --flatpak    the Flatpak from Penguin Mail's repository
  appimage   --appimage   the AppImage, in ~/.local/bin
  --help                  show this text
EOF
}

# True when version $1 is at least version $2 (dotted numbers).
version_ge() {
    awk -v a="$1" -v b="$2" 'BEGIN {
        n = split(a, x, "."); m = split(b, y, ".")
        for (i = 1; i <= (n > m ? n : m); i++) {
            if (x[i] + 0 > y[i] + 0) exit 0
            if (x[i] + 0 < y[i] + 0) exit 1
        }
        exit 0 }'
}

as_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    elif command -v sudo >/dev/null 2>&1; then
        sudo "$@"
    else
        die "This step needs root and sudo is not installed. Run as root or install sudo."
    fi
}

# Sets os, cpu, deb_arch, version_id and pretty.
detect() {
    os=$(uname -s)
    case "$(uname -m)" in
    x86_64 | amd64) cpu=x86_64 deb_arch=amd64 ;;
    aarch64 | arm64) cpu=aarch64 deb_arch=arm64 ;;
    *) die "Unsupported CPU $(uname -m). Downloads: $RELEASES/latest" ;;
    esac
    version_id='' pretty=Linux
    # shellcheck disable=SC1091
    if [ -r /etc/os-release ]; then
        version_id=$(. /etc/os-release && printf '%s' "${VERSION_ID:-}")
        pretty=$(. /etc/os-release && printf '%s' "${NAME:-Linux}")
    fi
}

apt_candidate() { apt-cache policy "$1" 2>/dev/null | sed -n 's/^ *Candidate: //p'; }

# True when every apt package named in the arguments has a candidate version
# at least as new as the floor after it: apt_fits <package> <floor>...
apt_fits() {
    while [ $# -gt 0 ]; do
        _cand=$(apt_candidate "$1")
        case "$_cand" in '' | '(none)') return 1 ;; esac
        dpkg --compare-versions "$_cand" ge "$2" || return 1
        shift 2
    done
}

# The same for dnf, with the newest version the repositories hold. A floor of
# 0 only asks that the package exists.
dnf_fits() {
    while [ $# -gt 0 ]; do
        _cand=$(dnf -q repoquery --latest-limit=1 --queryformat '%{version}\n' "$1" 2>/dev/null | head -n 1)
        [ -n "$_cand" ] && version_ge "$_cand" "$2" || return 1
        shift 2
    done
}

# Sets kind to apt, deb13 or dnf when this system's own packages meet the
# library floors of a Penguin Mail package, else to nothing. It asks the
# package manager, not the distribution's name, so Mint, Pop!_OS and Rocky
# get what their base release gets. The floors are the Depends and Requires
# that scripts/package.sh, package-debian.sh and package-rpm.sh write; the
# weekly install-script workflow fails if they drift from a real release.
package_kind() {
    kind=''
    if command -v apt-get >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then
        # A fresh system has no package lists. Refresh them when root is
        # within reach; otherwise leave the choice to the Flatpak or AppImage.
        case $(apt_candidate libgtk-4-1) in
        '' | '(none)')
            if [ "$(id -u)" -eq 0 ] || command -v sudo >/dev/null 2>&1; then
                as_root apt-get -qq update >/dev/null 2>&1 || true
            elif [ "$method" = package ]; then
                as_root true # stops with the message that root is needed
            fi ;;
        esac
        if apt_fits libgtk-4-1 4.19.3 libadwaita-1-0 '1.8~alpha' libwebkitgtk-6.0-4 2.39.90 libc6 2.39; then
            kind=apt
        elif apt_fits libgtk-4-1 4.13.8 libadwaita-1-0 '1.7~alpha' libwebkitgtk-6.0-4 2.39.90 libc6 2.39; then
            kind=deb13
        fi
    elif command -v dnf >/dev/null 2>&1; then
        if dnf_fits gtk4 4.20 libadwaita 1.8 webkitgtk6.0 0; then kind=dnf; fi
    fi
    return 0
}

# Stops with the one message for a release that has no build for this CPU.
no_build() { die "The latest release has no file for this system ($cpu) yet. See $RELEASES/latest"; }

fetch_sums() {
    curl -fsSL --retry 3 -o "$1/SHA256SUMS" "$RELEASES/latest/download/SHA256SUMS" ||
        die "Could not download SHA256SUMS from $RELEASES/latest"
}

# Downloads the release file whose name matches the awk regex $1 into the
# directory $2, checks it against the release's SHA256SUMS, and prints its name.
fetch_release_file() {
    [ -s "$2/SHA256SUMS" ] || fetch_sums "$2"
    _name=$(awk -v p="$1" '$2 ~ p { print $2 }' "$2/SHA256SUMS")
    [ -n "$_name" ] || no_build
    [ "$(printf '%s\n' "$_name" | wc -l)" -eq 1 ] ||
        die "The latest release has more than one file for $cpu. See $RELEASES/latest"
    curl -fsSL --retry 3 -o "$2/$_name" "$RELEASES/latest/download/$_name" ||
        die "Could not download $_name"
    # The signature check needs gpgv, which not every system has. With gpgv
    # present, a missing signature or key stops the install.
    if command -v gpgv >/dev/null 2>&1; then
        curl -fsSL --retry 3 -o "$2/SHA256SUMS.asc" "$RELEASES/latest/download/SHA256SUMS.asc" ||
            die "Could not download the signature SHA256SUMS.asc"
        curl -fsSL --retry 3 -o "$2/keyring.gpg" "$SITE/penguin-mail-archive-keyring.gpg" ||
            die "Could not download the signing key from $SITE"
        gpgv --keyring "$2/keyring.gpg" "$2/SHA256SUMS.asc" "$2/SHA256SUMS" 2>/dev/null ||
            die "The signature on SHA256SUMS is not valid"
    else
        # stderr: callers capture this function's stdout as the file name.
        step Warning "gpgv is not installed, so the signature was not checked" >&2
    fi
    (cd "$2" && grep -F -- " $_name" SHA256SUMS | sha256sum -c - >/dev/null) ||
        die "$_name does not match its checksum in SHA256SUMS"
    printf '%s\n' "$_name"
}

install_apt() {
    # Check what apt will read before changing anything: the repository must
    # list this CPU.
    _release=$(curl -fsSL --retry 3 "$SITE/dists/stable/Release") ||
        die "Could not read the repository from $SITE"
    printf '%s\n' "$_release" | grep -Eq "^Architectures:.*[[:space:]]$deb_arch([[:space:]]|\$)" || no_build
    curl -fsSL --retry 3 -o "$1/key.gpg" "$SITE/penguin-mail-archive-keyring.gpg" ||
        die "Could not download the repository key from $SITE"
    curl -fsSL --retry 3 -o "$1/penguin-mail.sources" "$SITE/penguin-mail.sources" ||
        die "Could not download the repository file from $SITE"
    as_root install -Dm644 "$1/key.gpg" /usr/share/keyrings/penguin-mail-archive-keyring.gpg
    as_root install -Dm644 "$1/penguin-mail.sources" /etc/apt/sources.list.d/penguin-mail.sources
    step Repository "added"
    as_root apt-get -qq update >/dev/null
    as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq penguin-mail >/dev/null
    step Package "penguin-mail installed"
}

# Debian 13 has GTK and libadwaita older than the apt repository's package
# needs, so the release carries a separate .deb for it.
install_deb13() {
    _file=$(fetch_release_file "^penguin-mail_.*\\.deb13_${deb_arch}\\.deb\$" "$1")
    step Download "$_file, checksum verified"
    as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$1/$_file" >/dev/null
    step Package "penguin-mail installed (update by running this again)"
}

install_dnf() {
    fetch_sums "$1"
    grep -Eq "\\.$cpu\\.rpm\$" "$1/SHA256SUMS" || no_build
    curl -fsSL --retry 3 -o "$1/penguin-mail.repo" "$SITE/rpm/penguin-mail.repo" ||
        die "Could not download the repository file from $SITE"
    as_root install -Dm644 "$1/penguin-mail.repo" /etc/yum.repos.d/penguin-mail.repo
    step Repository "added"
    as_root dnf install -y -q penguin-mail >/dev/null
    step Package "penguin-mail installed"
}

install_flatpak() {
    [ "$cpu" = x86_64 ] || die "The Flatpak is built for x86_64 only. Use the appimage method."
    command -v flatpak >/dev/null 2>&1 || die "flatpak is not installed. Install it, or use the appimage method."
    step Flatpak "installing (the first install downloads the GNOME runtime)"
    flatpak install --user -y --or-update "$SITE/flatpak/penguin-mail.flatpakref" >/dev/null
    step Package "$FLATPAK_ID installed"
}

install_appimage() {
    _file=$(fetch_release_file "^penguin-mail-.*-${cpu}\\.AppImage\$" "$1")
    step Download "$_file, checksum verified"
    _bin=${HOME:?HOME is not set}/.local/bin
    _apps=$HOME/.local/share/applications
    _icons=$HOME/.local/share/icons/hicolor/scalable/apps
    mkdir -p "$_bin" "$_apps" "$_icons"
    chmod 755 "$1/$_file"
    # Same folder, then rename: a running copy keeps working during an update.
    cp "$1/$_file" "$_bin/.penguin-mail.new"
    mv -f "$_bin/.penguin-mail.new" "$_bin/penguin-mail"
    step Location "$_bin/penguin-mail"
    # Without FUSE the AppImage unpacks itself on every start.
    _extra=''
    if [ ! -e /dev/fuse ]; then
        _extra=' --appimage-extract-and-run'
        step Note "No FUSE here: each start unpacks about 1 GB into the temporary folder"
    fi
    (cd "$1" && "$_bin/penguin-mail" --appimage-extract "$APPIMAGE_ID.desktop" >/dev/null &&
        "$_bin/penguin-mail" --appimage-extract "$APPIMAGE_ID.svg" >/dev/null) ||
        die "Could not read the launcher out of the AppImage"
    sed "s|^Exec=penguin-mail|Exec=\"$_bin/penguin-mail\"$_extra|" \
        "$1/squashfs-root/$APPIMAGE_ID.desktop" >"$_apps/$APPIMAGE_ID.desktop"
    cp "$1/squashfs-root/$APPIMAGE_ID.svg" "$_icons/$APPIMAGE_ID.svg"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$_apps" 2>/dev/null || true
    fi
    step Launcher "added to the app menu"
    start_cmd="$_bin/penguin-mail$_extra"
    case ":$PATH:" in *":$_bin:"*) start_cmd="penguin-mail$_extra" ;; esac
}

method=${PENGUIN_MAIL_METHOD:-}
for arg in "$@"; do
    case "$arg" in
    --package) method=package ;;
    --flatpak) method=flatpak ;;
    --appimage) method=appimage ;;
    --help) usage; return 0 ;;
    *) usage >&2; die "Unknown option: $arg" ;;
    esac
done
case "$method" in
'' | package | flatpak | appimage) ;;
*) die "PENGUIN_MAIL_METHOD must be package, flatpak or appimage, not $method" ;;
esac

detect
case "$os" in
Linux) ;;
Darwin)
    step System "macOS"
    step Download "$RELEASES/latest"
    step Next "Get the macos-arm64 zip, unzip it and move Penguin Mail.app to Applications. It needs an Apple silicon Mac."
    return 0 ;;
*) die "$os is not supported. Downloads: $RELEASES/latest" ;;
esac
command -v curl >/dev/null 2>&1 || die "curl is not installed. Install it and run this again."

kind=''
if [ -z "$method" ] || [ "$method" = package ]; then package_kind; fi
if [ -z "$method" ]; then
    if [ -n "$kind" ]; then method=package
    elif [ "$cpu" = x86_64 ] && command -v flatpak >/dev/null 2>&1; then method=flatpak
    else method=appimage; fi
fi
if [ "$method" = package ] && [ -z "$kind" ]; then
    die "No Penguin Mail package fits $pretty $version_id: its GTK or libadwaita is too old, or it has no apt or dnf. Use the flatpak or appimage method."
fi
step System "$pretty $version_id, $cpu"
step Method "$method"

start_cmd=penguin-mail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
case "$method" in
package) "install_$kind" "$tmp" ;;
flatpak) install_flatpak; start_cmd="flatpak run $FLATPAK_ID" ;;
appimage) install_appimage "$tmp" ;;
esac
step Done "Start Penguin Mail from your app menu, or run: $start_cmd"

}

_penguin_mail_main "$@"
