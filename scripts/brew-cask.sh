#!/bin/sh
# Regenerates Casks/penguin-mail.rb from a published release. The arm64
# macOS asset name and its sha256 digest come from the GitHub release,
# so the cask matches what the release actually ships, including the
# -unsigned suffix while the builds are unsigned. Release 1.1.2 ships an
# arm64 app only; Intel Macs stay on 1.1.1.
#
# A release with a penguin-mail-legacy zip has the SwiftUI app under the
# plain name, which needs macOS 26. Its cask then gives macOS 14 and 15 the
# legacy app, so an upgrade there never brings one that cannot start. The
# preview's zip is in no cask.
#
#   scripts/brew-cask.sh [version]   default: the latest release
#
# Run it by hand after a release to point the cask at the new version.
set -eu

cd "$(dirname "$0")/.."

repo=${PENGUIN_MAIL_REPO:-c9dev/penguin-mail}
api=${GITHUB_API_URL:-https://api.github.com}

fetch() {
    if [ -n "${GITHUB_TOKEN:-}" ]; then
        curl -fsSL -H "Authorization: Bearer $GITHUB_TOKEN" "$api$1"
    else
        curl -fsSL "$api$1"
    fi
}

version=${1:-}
if [ -z "$version" ]; then
    version=$(fetch "/repos/$repo/releases/latest" |
        python3 -c 'import json, sys; print(json.load(sys.stdin)["tag_name"].lstrip("v"))')
fi
version=${version#v}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch "/repos/$repo/releases/tags/v$version" > "$work/release.json"

python3 - "$work/release.json" "$version" <<'PY'
import json
import sys
from pathlib import Path

release_file, version = sys.argv[1:3]
release = json.loads(Path(release_file).read_text())


def asset(name):
    prefix = f"{name}-{version}-macos-arm64"
    names = [a["name"] for a in release.get("assets", [])
             if a["name"].startswith(prefix) and a["name"].endswith(".zip")]
    if len(names) != 1:
        raise SystemExit(
            f"Release {release.get('tag_name')} has {len(names)} arm64 zips; one is needed: {names}")
    found = next(a for a in release["assets"] if a["name"] == names[0])
    digest = found.get("digest") or ""
    if not digest.startswith("sha256:"):
        raise SystemExit(f"{names[0]} has no sha256 digest")
    return names[0][len(prefix):].removesuffix(".zip"), digest.removeprefix("sha256:")


def url(name, suffix):
    return (f"https://github.com/c9dev/penguin-mail/releases/download/v{version}/"
            f"{name}-{version}-macos-#{{arch}}{suffix}.zip")


suffix, arm_sha = asset("penguin-mail")
binary = 'binary "#{appdir}/Penguin Mail.app/Contents/MacOS/penguin-mail"'
if any(a["name"].startswith(f"penguin-mail-legacy-{version}-") for a in release["assets"]):
    legacy_suffix, legacy_sha = asset("penguin-mail-legacy")
    files = f'''  on_sequoia :or_older do
    sha256 arm: "{legacy_sha}"
    url "{url("penguin-mail-legacy", legacy_suffix)}"

    {binary}
  end
  on_tahoe :or_newer do
    sha256 arm: "{arm_sha}"
    url "{url("penguin-mail", suffix)}"
  end
  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Penguin Mail.app"'''
else:
    files = f'''  sha256 arm:  "{arm_sha}"
  url "{url("penguin-mail", suffix)}"
  depends_on arch: :arm64

  app "Penguin Mail.app"
  {binary}'''

cask = f'''cask "penguin-mail" do
  name "Penguin Mail"
  desc "Mail and calendar for Linux and macOS"
  homepage "https://penguin-mail.com"

  version "{version}"
  arch arm: "arm64"
{files}

  zap trash: "~/Library/Application Support/penguin-mail"

  caveats <<~EOS
    The build is not notarized, so macOS blocks the first launch.
    Clear its quarantine attribute once and it opens normally:
      xattr -cr "#{{appdir}}/Penguin Mail.app"

    brew upgrade penguin-mail brings each new version.
  EOS

  livecheck do
    url :url
    strategy :github_latest
  end
end
'''

path = Path("Casks/penguin-mail.rb")
path.parent.mkdir(exist_ok=True)
if path.exists() and path.read_text() == cask:
    print(f"Casks/penguin-mail.rb already installs {version}.")
else:
    path.write_text(cask)
    print(f"Wrote Casks/penguin-mail.rb for {version}.")
PY