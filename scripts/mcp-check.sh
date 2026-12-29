#!/usr/bin/env bash
# Starts the demo with the outside-tools server on, headless, and drives it
# through `penguin-mail --mcp` (scripts/mcp-check.py).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --quiet -p mailrs
settings=$(mktemp)
result=$(mktemp)
trap 'rm -f "$settings" "$result"' EXIT
cat >"$settings" <<'EOF'
mcp_server = true
[signatures]
"dana@fernwood.example" = "Penguin Office"
EOF
shot=$(mktemp -u).png
env -u DISPLAY -u WAYLAND_DISPLAY MAILRS_SETTINGS="$settings" \
    MCP_RESULT="$result" MCP_BIN="$PWD/target/debug/penguin-mail" \
    scripts/demo-shot.sh "$shot" --wait 6 --run "$PWD/scripts/mcp-check.py"
rm -f "$shot"
# The driver runs inside a session that does not pass its exit status on.
grep -qx ok "$result" || { echo "mcp-check: failed, see the output above" >&2; exit 1; }
echo "mcp-check: ok"
