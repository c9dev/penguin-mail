#!/bin/sh
# Runs the Snap's direct-notification test against a stand-in service on a
# private session bus, so nothing reaches the desktop. Needs python3-gi.
set -eu
here=$(dirname "$0")
exec env -u DISPLAY -u WAYLAND_DISPLAY GDK_BACKEND=x11 xvfb-run -a dbus-run-session -- sh -c '
    python3 -I "$1/fake-notification-server.py" & server=$!
    trap "kill $server" EXIT
    sleep 1
    cargo test -j 4 -p mailrs --bin penguin-mail --features packaging-snap \
        -- --ignored the_stand_in_service
' sh "$here"
