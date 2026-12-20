#!/usr/bin/env bash
# Builds Penguin Mail for Fedora and packs it into an rpm that installs
# under /usr. Run it on the oldest Fedora the rpm should install on: rpm
# reads the libraries the binaries link against and requires each one, so
# they must be Fedora's own.
#
#   scripts/package-rpm.sh <version> <out>
#
# The rpm comes out unsigned. Signing is a step of its own that runs no
# build, so no build script or proc macro ever shares a process
# environment with the signing key; see the rpm job in release.yml.
#
# The build turns on the packaging-rpm feature, so the app leaves updates
# to dnf instead of offering to install a .deb. Besides the staged tree,
# the rpm carries the repository's public key and a .repo file, so a
# person who installs it once gets later versions from `dnf upgrade`, as
# the .deb does with apt.
set -euo pipefail
# Packages must not inherit a group-writable umask from whoever builds them.
umask 022

cd "$(dirname "$0")/.."
version=${1:?usage: scripts/package-rpm.sh <version> <out>}
out=${2:?usage: scripts/package-rpm.sh <version> <out>}
mkdir -p "$out"
out=$(realpath "$out")
here=$(pwd)
# x86_64 or aarch64, as rpm names the architecture.
arch=$(uname -m)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo build --release --locked -p mailrs -p mailrs-cli --features mailrs/packaging-rpm
tree="$work/tree"
scripts/stage.sh "$tree"

mkdir -p "$work/SPECS" "$work/RPMS" "$work/BUILD"
cat > "$work/SPECS/penguin-mail.spec" <<SPEC
# The binaries arrive built, so there is nothing to compile and no
# debug information to split out.
%global debug_package %{nil}
%global _build_id_links none

Name:           penguin-mail
Version:        $version
Release:        1
Summary:        Mail and calendar for Linux
License:        GPL-3.0-or-later
URL:            https://github.com/c9dev/penguin-mail
ExclusiveArch:  $arch

Requires:       gtk4 >= 4.20
Requires:       libadwaita >= 1.8
Requires:       webkitgtk6.0
Requires:       gnupg2
Requires:       gnome-online-accounts
Requires:       gnome-online-accounts-gtk
Recommends:     gnupg2-smime
Recommends:     bubblewrap
Recommends:     (gnome-shell-extension-appindicator if gnome-shell)

%description
Reads, sorts and sends mail for several Gmail accounts, keeps them in
sync from the system tray, and signs and encrypts with OpenPGP or S/MIME.

%install
mkdir -p %{buildroot}/usr
cp -r $tree/. %{buildroot}/usr/
install -Dm644 $here/packaging/apt/penguin-mail-archive-keyring.asc \\
    %{buildroot}/etc/pki/rpm-gpg/RPM-GPG-KEY-penguin-mail
install -Dm644 $here/packaging/rpm/penguin-mail.repo \\
    %{buildroot}/etc/yum.repos.d/penguin-mail.repo
install -Dm644 $here/LICENSE %{buildroot}/usr/share/licenses/penguin-mail/LICENSE

%files
%license /usr/share/licenses/penguin-mail/LICENSE
/usr/bin/penguin-mail
/usr/bin/penguin-mail-cli
/usr/share/applications/io.github.c9dev.PenguinMail.desktop
/usr/share/metainfo/io.github.c9dev.PenguinMail.metainfo.xml
/usr/share/icons/hicolor/scalable/apps/io.github.c9dev.PenguinMail.svg
/usr/share/icons/hicolor/symbolic/apps/io.github.c9dev.PenguinMail-symbolic.svg
/usr/share/icons/hicolor/symbolic/apps/io.github.c9dev.PenguinMail-unread-symbolic.svg
/usr/share/icons/hicolor/scalable/apps/io.github.c9dev.PenguinMail-unread.svg
/usr/share/icons/hicolor/16x16/apps/io.github.c9dev.PenguinMail.png
/usr/share/locale/*/LC_MESSAGES/penguin-mail.mo
/etc/pki/rpm-gpg/RPM-GPG-KEY-penguin-mail
# dnf keeps a .repo file the person edited or removed, as dpkg keeps a
# conffile.
%config(noreplace) /etc/yum.repos.d/penguin-mail.repo
SPEC

rpmbuild --quiet -bb \
    --define "_topdir $work" \
    --define "_rpmdir $work/RPMS" \
    "$work/SPECS/penguin-mail.spec"
rpm="penguin-mail-$version-1.$arch.rpm"
mv "$work/RPMS/$arch/$rpm" "$out/$rpm"

echo "Packed $out/$rpm"
