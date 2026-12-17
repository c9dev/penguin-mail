#!/usr/bin/env bash
# Runs install.sh in a throwaway container, checks what it installed, and
# starts the installed app with scripts/smoke-start.sh. The install-script
# workflow runs it for each image; run it by hand the same way:
#
#   scripts/test-install-script.sh <image> <expect>
#
# <expect> is what the script must do on that image:
#   apt | deb13 | dnf | flatpak | appimage   install that way, then start the app
#   no-build   stop with "no file for this system" and leave nothing behind
#   error:<text>   stop with exit 1 and <text> in the error
# Settings, all optional environment variables:
#   AS_USER=sudo|nosudo   run as an ordinary user, with or without sudo
#   MINT=1                rewrite /etc/os-release as Linux Mint 22
#   ARGS="--flatpak"      options for install.sh
#   METHOD=flatpak        PENGUIN_MAIL_METHOD for install.sh
set -euo pipefail

image=${1:?usage: scripts/test-install-script.sh <image> <expect>}
expect=${2:?usage: scripts/test-install-script.sh <image> <expect>}
repo=$(cd "$(dirname "$0")/.." && pwd)

opts=()
# bubblewrap, which Flatpak runs apps in, needs more than a container allows.
[ "$expect" = flatpak ] && opts+=(--privileged)

docker run --rm "${opts[@]}" -v "$repo":/repo:ro \
    -e EXPECT="$expect" -e AS_USER="${AS_USER:-}" -e MINT="${MINT:-}" \
    -e ARGS="${ARGS:-}" -e METHOD="${METHOD:-}" \
    "$image" sh -eu -c '
fail() { echo "FAIL: $*" >&2; exit 1; }

# Only what a bare image lacks, and what the check itself needs: curl, a
# virtual display and a session bus. Package lists are emptied afterwards,
# as in a fresh install.
if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends ca-certificates curl xvfb xauth dbus-daemon dbus-bin >/dev/null
    if [ "$AS_USER" = sudo ]; then apt-get install -y -qq sudo >/dev/null; fi
    rm -rf /var/lib/apt/lists/*
elif command -v dnf >/dev/null; then
    pkgs="xorg-x11-server-Xvfb dbus-daemon"
    if [ "$AS_USER" = sudo ]; then pkgs="$pkgs sudo"; fi
    if [ "$EXPECT" = flatpak ]; then pkgs="$pkgs flatpak"; fi
    dnf install -y -q $pkgs >/dev/null
elif command -v pacman >/dev/null; then
    pkgs="curl xorg-server-xvfb dbus"
    if [ "$AS_USER" = sudo ]; then pkgs="$pkgs sudo"; fi
    pacman -Sy --noconfirm --needed $pkgs >/dev/null
fi
if [ -n "$MINT" ]; then
    printf "%s\n" "NAME=\"Linux Mint\"" "VERSION_ID=\"22\"" "ID=linuxmint" "ID_LIKE=\"ubuntu debian\"" > /etc/os-release
fi
runas=""
if [ -n "$AS_USER" ]; then
    useradd -m tester
    runas=tester
    if [ "$AS_USER" = sudo ]; then echo "tester ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/tester; fi
fi
# Runs a command line as the test user, or as root when there is none.
run() { if [ -n "$runas" ]; then su -s /bin/sh "$runas" -c "$1"; else sh -c "$1"; fi; }

# Piped into sh, as a person runs it.
status=0
run "cd /tmp && cat /repo/install.sh | PENGUIN_MAIL_METHOD=$METHOD sh -s -- $ARGS" >/tmp/out 2>&1 || status=$?
cat /tmp/out

nothing_installed() {
    [ ! -e /usr/bin/penguin-mail ] && [ ! -e /etc/apt/sources.list.d/penguin-mail.sources ] &&
        [ ! -e /etc/yum.repos.d/penguin-mail.repo ] &&
        [ -z "$(run "ls \$HOME/.local/bin 2>/dev/null")" ] || fail "something was installed"
}
case "$EXPECT" in
no-build)
    [ "$status" -eq 1 ] && grep -q "no file for this system" /tmp/out || fail "expected the no-file error, got status $status"
    nothing_installed; echo "PASS: clean no-file error"; exit 0 ;;
error:*)
    [ "$status" -eq 1 ] && grep -qF -- "${EXPECT#error:}" /tmp/out || fail "expected error \"${EXPECT#error:}\", got status $status"
    nothing_installed; echo "PASS: error as expected"; exit 0 ;;
esac
[ "$status" -eq 0 ] || fail "install.sh exited $status"

case "$EXPECT" in
apt) dpkg -s penguin-mail >/dev/null && [ -e /etc/apt/sources.list.d/penguin-mail.sources ] ;;
deb13) dpkg -s penguin-mail >/dev/null && [ ! -e /etc/apt/sources.list.d/penguin-mail.sources ] ;;
dnf) rpm -q penguin-mail >/dev/null && [ -e /etc/yum.repos.d/penguin-mail.repo ] ;;
flatpak) run "flatpak list --user --app" | grep -q io.github.c9dev.penguin-mail ;;
appimage) run "test -x \$HOME/.local/bin/penguin-mail && test -e \$HOME/.local/share/applications/io.github.c9dev.PenguinMail.desktop" ;;
esac || fail "$EXPECT is not installed"

# The command the script tells a person to run is the one to start.
start=$(sed -n "s/^.*or run: //p" /tmp/out)
[ -n "$start" ] || fail "no start command in the output"
echo "Starting: $start"
run "cd /repo && scripts/smoke-start.sh $start"
echo "PASS: $EXPECT installed and started"
'
