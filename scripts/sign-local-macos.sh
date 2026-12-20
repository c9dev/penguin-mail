#!/bin/sh
# Signs an app bundle built on this Mac with an identity that stays the same
# from one build to the next.
#
#   scripts/sign-local-macos.sh "path/to/Penguin Mail.app"
#
# Keychain remembers "Always Allow" against an app's designated requirement.
# An ad hoc signature's requirement is the hash of the code, so every build
# looks like a new app and asks for the keychain password again for every
# stored password and token. A certificate gives every build the requirement
# `identifier ... and certificate leaf = ...`, which a rebuild does not change.
#
# The identity is, in order: the one PENGUIN_MAIL_SIGN_IDENTITY names (a hash
# or a name `security find-identity -v -p codesigning` lists), else the first
# "Apple Development" identity in the keychains, which Xcode makes for anyone
# with an Apple account. With neither, or when signing with it fails, the
# bundle is signed ad hoc as before, and the script says so. The identity and
# its name stay on this Mac: nothing here writes them down, and the
# signature is for builds that stay on this Mac. scripts/sign-macos.sh signs
# a release. PENGUIN_MAIL_LOCAL_SIGNING=0 signs ad hoc without a word, as CI
# and tests do.
#
# The first signing with a key in the login keychain may ask once whether
# codesign may use it: choose Always Allow. The first start of an app signed
# with a new identity asks once more per stored item, because those items still
# name the old ad hoc signature; Always Allow there too, and rebuilds stop
# asking.
set -eu

bundle=${1:?usage: sign-local-macos.sh app-bundle}
adhoc() {
    exec codesign --force --sign - "$bundle"
}
[ "${PENGUIN_MAIL_LOCAL_SIGNING:-1}" != 0 ] || adhoc

identity=${PENGUIN_MAIL_SIGN_IDENTITY:-}
if [ -z "$identity" ]; then
    identity=$(security find-identity -v -p codesigning 2>/dev/null |
        awk '/"Apple Development:/ { print $2; exit }')
fi
if [ -z "$identity" ]; then
    echo "No signing identity found, so the app is signed ad hoc and Keychain will ask again after each build." >&2
    echo "Xcode > Settings > Accounts makes an Apple Development identity, or set PENGUIN_MAIL_SIGN_IDENTITY." >&2
    adhoc
fi
# No secure timestamp: it needs the network, and a local build has no use for it.
if ! codesign --force --timestamp=none --sign "$identity" "$bundle"; then
    echo "Signing with the identity failed, so the app is signed ad hoc." >&2
    adhoc
fi
echo "Signed $bundle with a stable identity."
