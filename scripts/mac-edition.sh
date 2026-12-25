#!/bin/sh
# Prints a name of one of the two Mac apps, as macos/App/edition decides it:
#
#   preview  the SwiftUI app goes out beside the GTK app, as Penguin Mail
#            Preview, and the GTK app keeps its name
#   main     the SwiftUI app is Penguin Mail, and the GTK app becomes
#            Penguin Mail (Legacy)
#
# That one word is the whole switch: the Rust side reads it too, in
# client/src/update/edition.rs.
#
#   scripts/mac-edition.sh app-name|app-id|gtk-name|gtk-id
set -eu

edition=$(cat "$(dirname "$0")/../macos/App/edition")
id=io.github.c9dev.PenguinMail
case $edition in
    preview)
        app_name="Penguin Mail Preview" app_id=$id.Preview
        gtk_name="Penguin Mail" gtk_id=$id
        ;;
    main)
        app_name="Penguin Mail" app_id=$id
        gtk_name="Penguin Mail (Legacy)" gtk_id=$id.Legacy
        ;;
    *)
        echo "macos/App/edition holds one word, preview or main, not: $edition" >&2
        exit 1
        ;;
esac
case ${1:-} in
    app-name) echo "$app_name" ;;
    app-id) echo "$app_id" ;;
    gtk-name) echo "$gtk_name" ;;
    gtk-id) echo "$gtk_id" ;;
    *)
        echo "usage: scripts/mac-edition.sh app-name|app-id|gtk-name|gtk-id" >&2
        exit 2
        ;;
esac
