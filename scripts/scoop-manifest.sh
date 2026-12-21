#!/bin/sh
# Regenerates bucket/penguin-mail.json from a published release. The Windows
# installer asset name and its sha256 digest come from the GitHub release,
# so the manifest matches what the release actually ships.
#
#   scripts/scoop-manifest.sh [version]   default: the latest release
#
# Run it by hand after a release to point the manifest at the new version.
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

names = [a["name"] for a in release.get("assets", [])
         if a["name"].endswith("-setup.exe")]
if len(names) != 1:
    raise SystemExit(
        f"Release {release.get('tag_name')} has {len(names)} setup.exe assets; one is needed: {names}")
name = names[0]
found = next(a for a in release["assets"] if a["name"] == name)
digest = found.get("digest") or ""
if not digest.startswith("sha256:"):
    raise SystemExit(f"{name} has no sha256 digest")
sha = digest.removeprefix("sha256:")

manifest = {
    "version": version,
    "description": "Mail and calendar",
    "homepage": "https://penguin-mail.com",
    "license": "GPL-3.0-or-later",
    "url": f"https://github.com/c9dev/penguin-mail/releases/download/v{version}/{name}",
    "hash": sha,
    "installer": {
        "script": [
            '$setup = Get-ChildItem "$dir" -Filter "penguin-mail-*-setup.exe" | Select-Object -First 1',
            "Start-Process $setup.FullName -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-' -Wait",
        ]
    },
    "uninstaller": {
        "script": [
            r'$unins = "$env:LOCALAPPDATA\Programs\Penguin Mail\unins000.exe"',
            "if (Test-Path $unins) { Start-Process $unins -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait }",
        ]
    },
    "checkver": "github",
}

text = json.dumps(manifest, indent=4) + "\n"
path = Path("bucket/penguin-mail.json")
path.parent.mkdir(exist_ok=True)
if path.exists() and path.read_text() == text:
    print(f"bucket/penguin-mail.json already installs {version}.")
else:
    path.write_text(text)
    print(f"Wrote bucket/penguin-mail.json for {version}.")
PY
