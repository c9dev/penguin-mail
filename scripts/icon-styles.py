#!/usr/bin/env python3
"""Builds the icon style folders the app ships, from npm icon packages.

    python3 -m venv ~/.cache/icon-venv && ~/.cache/icon-venv/bin/pip install shapely svgpathtools
    ~/.cache/icon-venv/bin/python scripts/icon-styles.py [--work DIR] [--report]

For each pinned package this downloads the tarball from registry.npmjs.org,
checks its integrity hash, unpacks only the SVG files and the licence into a
fresh folder under DIR (default ~/.cache/penguin-mail-icon-build, outside the
repository), and treats all of it as data: nothing from a package runs.

The app's icon names map to each style's glyphs through the ICONS table
below. Stroke-drawn glyphs become filled outlines (GTK recolours a symbolic
icon by filling its shapes, so a stroke would not follow the theme).

Only this script needs shapely and svgpathtools. The app build does not: it
reads the committed output and never runs Python.

The output is committed: app/data/icon-styles/<id>/<name>-symbolic.svg, the
list of styles in app/data/icon-styles/styles.tsv, and the file entries in
app/data/penguin-mail.gresource.xml between the icon-styles markers. The
build never fetches anything.

A style whose LICENSE file lacks the expected licence text, or that covers
under 90 % of the app's icon names, is dropped and named in the output.
"""

import argparse
import base64
import hashlib
import io
import json
import re
import shutil
import sys
import tarfile
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "app/data/icon-styles"
GRESOURCE = ROOT / "app/data/penguin-mail.gresource.xml"
MIN_COVERAGE = 0.9

# Fluent's tarball has no LICENSE file, nor does Eva's at the package root, so
# the licence comes from the upstream repository at the matching tag.
FLUENT_LICENCE = "https://raw.githubusercontent.com/microsoft/fluentui-system-icons/1.1.348/LICENSE"

MIT = "Permission is hereby granted, free of charge"
ISC = "Permission to use, copy, modify, and/or distribute"
APACHE = "Apache License"

# id, label, package, pinned version, licence name, text the LICENSE file must
# hold, kind (fill or stroke), path pattern with the glyph name as group "k".
# The first style of a package carries the package's LICENSE credit.
def S(*a, **extra):
    """One style. Extras: floor (own coverage minimum), licurl (licence from
    upstream GitHub), tarball + sha256 (not an npm package), js (icons are
    JavaScript data, read as text and never run)."""
    return dict(zip("id label pkg ver lic marker kind pat".split(), a), **extra)



STYLES = [
    S("lucide", "Lucide", "lucide-static", "1.94.0", "ISC", ISC, "stroke", r"icons/(?P<k>[^/]+)\.svg"),
    S("tabler", "Tabler", "@tabler/icons", "3.60.0", "MIT", MIT, "stroke", r"icons/outline/(?P<k>[^/]+)\.svg"),
    S("tabler-filled", "Tabler Filled", "@tabler/icons", "3.60.0", "MIT", MIT, "fill", r"icons/filled/(?P<k>[^/]+)\.svg"),
    S("phosphor", "Phosphor", "@phosphor-icons/core", "2.1.1", "MIT", MIT, "fill", r"assets/regular/(?P<k>[^/]+)\.svg"),
    S("phosphor-bold", "Phosphor Bold", "@phosphor-icons/core", "2.1.1", "MIT", MIT, "fill", r"assets/bold/(?P<k>[^/]+)-bold\.svg"),
    S("phosphor-duotone", "Phosphor Duotone", "@phosphor-icons/core", "2.1.1", "MIT", MIT, "fill", r"assets/duotone/(?P<k>[^/]+)-duotone\.svg"),
    S("phosphor-fill", "Phosphor Fill", "@phosphor-icons/core", "2.1.1", "MIT", MIT, "fill", r"assets/fill/(?P<k>[^/]+)-fill\.svg"),
    S("remix-line", "Remix Line", "remixicon", "4.9.1", "Remix Icon License v1.0", "Remix Icon License", "fill", r"icons/[^/]+/(?P<k>[^/]+)-line\.svg"),
    S("remix-fill", "Remix Fill", "remixicon", "4.9.1", "Remix Icon License v1.0", "Remix Icon License", "fill", r"icons/[^/]+/(?P<k>[^/]+)-fill\.svg"),
    S("material-rounded", "Material Symbols Rounded", "@material-symbols/svg-400", "0.51.0", "Apache-2.0", APACHE, "fill", r"rounded/(?P<k>[^/-]+(?:_[^/-]+)*)\.svg"),
    S("material-outlined", "Material Symbols Outlined", "@material-symbols/svg-400", "0.51.0", "Apache-2.0", APACHE, "fill", r"outlined/(?P<k>[^/-]+(?:_[^/-]+)*)\.svg"),
    S("material-sharp", "Material Symbols Sharp", "@material-symbols/svg-400", "0.51.0", "Apache-2.0", APACHE, "fill", r"sharp/(?P<k>[^/-]+(?:_[^/-]+)*)\.svg"),
    S("mdi", "Material Design Icons", "@mdi/svg", "7.4.47", "Apache-2.0", "Apache 2.0", "fill", r"svg/(?P<k>[^/]+)\.svg"),
    S("bootstrap", "Bootstrap Icons", "bootstrap-icons", "1.13.2", "MIT", MIT, "fill", r"icons/(?P<k>[^/]+?)(?<!-fill)\.svg"),
    S("bootstrap-fill", "Bootstrap Icons Fill", "bootstrap-icons", "1.13.2", "MIT", MIT, "fill", r"icons/(?P<k>[^/]+)-fill\.svg", floor=0.8),
    S("font-awesome", "Font Awesome", "@fortawesome/fontawesome-free", "7.3.1", "CC BY 4.0", "CC BY 4.0", "fill", r"svgs/solid/(?P<k>[^/]+)\.svg"),
    S("heroicons", "Heroicons Outline", "heroicons", "2.2.0", "MIT", MIT, "stroke", r"24/outline/(?P<k>[^/]+)\.svg"),
    S("heroicons-solid", "Heroicons Solid", "heroicons", "2.2.0", "MIT", MIT, "fill", r"24/solid/(?P<k>[^/]+)\.svg"),
    S("feather", "Feather", "feather-icons", "4.29.2", "MIT", MIT, "stroke", r"dist/icons/(?P<k>[^/]+)\.svg"),
    S("iconoir", "Iconoir", "iconoir", "7.12.2", "MIT", MIT, "stroke", r"icons/regular/(?P<k>[^/]+)\.svg"),
    S("fluent", "Fluent Regular", "@fluentui/svg-icons", "1.1.348", "MIT", MIT, "fill", r"icons/(?P<k>[a-z0-9_]+)_16_regular\.svg", licurl=FLUENT_LICENCE),
    S("fluent-filled", "Fluent Filled", "@fluentui/svg-icons", "1.1.348", "MIT", MIT, "fill", r"icons/(?P<k>[a-z0-9_]+)_16_filled\.svg", licurl=FLUENT_LICENCE),
    S("carbon", "Carbon", "@carbon/icons", "11.94.0", "Apache-2.0", APACHE, "fill", r"svg/32/(?P<k>[^/]+)\.svg"),
    S("octicons", "Octicons", "@primer/octicons", "19.44.0", "MIT", MIT, "fill", r"build/svg/(?P<k>[^/]+)-16\.svg"),
    S("ionicons", "Ionicons", "ionicons", "8.1.1", "MIT", MIT, "stroke", r"dist/svg/(?P<k>[^/]+)-outline\.svg"),
    S("eva", "Eva", "eva-icons", "1.1.3", "MIT", MIT, "fill", r"outline/svg/(?P<k>[^/]+)-outline\.svg",
      licurl="https://raw.githubusercontent.com/akveo/eva-icons/v1.1.3/LICENSE.txt"),
    # npm's akar-icons holds no SVG files; the upstream repo's tag v1.9.14
    # (the newest it has) does. GitHub builds the tarball, so its hash is pinned here.
    S("akar", "Akar", "akar-icons", "1.9.14", "MIT", MIT, "stroke", r"src/svg/(?P<k>[^/]+)\.svg",
      tarball="https://codeload.github.com/artcoholic/akar-icons/tar.gz/refs/tags/v1.9.14",
      sha256="aea1ac82267c1b9d1c83fb328c4f01747cc85c0156b70c9c2df01050f3746e2d"),
    S("hugeicons", "Hugeicons", "@hugeicons/core-free-icons", "4.5.0", "MIT", MIT, "stroke", r"dist/cjs/(?P<k>[A-Za-z0-9]+)Icon\.js", js=True),
    S("mingcute", "MingCute", "mingcute_icon", "2.9.72", "Apache-2.0", APACHE, "fill", r"svg/[^/]+/(?P<k>[^/]+)_line\.svg"),
    S("line-awesome", "Line Awesome", "line-awesome", "2.1.0", "MIT", "MIT License", "fill", r"svg/(?P<k>[^/]+?)(?:-solid)?\.svg"),
    S("boxicons", "Boxicons", "boxicons", "2.1.4", "MIT", MIT, "fill", r"svg/regular/bx-(?P<k>[^/]+)\.svg"),
    S("pixelarticons", "Pixelarticons", "pixelarticons", "2.4.2", "MIT", MIT, "fill", r"svg/(?P<k>[^/]+)\.svg"),
]


# The app's icon names (without "-symbolic") to the glyph names the sets use,
# best match first. A name that is a tuple of one concept shares its list.
def L(s):
    return s.split()

ICON_CONCEPTS = {
    "mail": L("mail envelope email envelope-simple"),
    "mail-open": L("mail-open envelope-open envelope-open-simple mail-opened email-open mailbox drafts envelope-open-text mail-check mark-email-read mail envelope"),
    "alarm": L("alarm-clock alarm alarm-check clock clock-alert time timer bell-ring clock-outline watch history"),
    "certificate": L("certificate award badge-check rosette medal verified shield-check patch-check badge ribbon trophy seal-check seal certificate-2 workspace-premium star check-circle"),
    "calendar-soon": L("calendar-clock calendar-time calendar-event calendar-check calendar-days calendar-date calendar event date-range calendar-blank calendar-alt calendar-month clock"),
    "muted": L("volume-x volume-off volume-mute volume-slash speaker-x speaker-simple-x volume-xmark volume-variant-off volume-off-variant mute speaker-off volume volume-low speaker volume-2 sound-off"),
    "audio": L("music music-2 music-note music-note-beamed musical-note musical-notes file-audio headphones audio volume speaker note headset play volume-high volume-up volume-2 audio-lines"),
    "person": L("user person user-circle person-circle account-circle avatar user-round contact user-1 account people-alt person-simple users"),
    "phone": L("phone phone-call call telephone phone-outgoing smartphone device-mobile mobile phone-fill phone-handset phone-simple phone-portrait"),
    "lock": L("lock lock-on lock-closed lock-simple padlock lock-key lock-keyhole lock-filled lock-2 lock-alt locked lock-line"),
    "unlock": L("lock-open lock-unlock lock-open-2 unlock lock-unlocked lock-simple-open lock-open-alt lock-keyhole-open lock-open-variant padlock-unlocked lock-off shield-off shield-x shield-alert alert-triangle lock-open-outline lock-alt-open lock-open-right"),
    "monitor": L("monitor desktop-device computer desktop desktop-tower laptop screen display pc device-desktop tv device-laptop monitor-outline tv-2 television device-tv display-large"),
    "loading": L("loader loader-circle loader-2 loader-quarter spinner hourglass progress-activity clock-loader-40 hourglass-split timer loading refresh time clock hourglass-empty arrow-repeat sync rotate-cw circle-notch loader-alt"),
    "info": L("info information info-circle circle-info information-circle information-variant-circle info-circle-fill information-circle-outline help-circle question"),
    "key": L("key key-round password lock-password key-alt key-skeleton key-variant vpn-key key-fill key-2 key-outline"),
    "warning": L("alert-triangle triangle-alert warning exclamation-triangle warning-triangle alert triangle-exclamation exclamation-triangle-fill warning-alt caution alert-circle warning-circle exclamation-circle error"),
    "pencil": L("pencil edit edit-2 pen pencil-simple pen-line pen-nib pencil-line edit-pencil pen-tool square-pen edit-alt write pencil-alt create draw"),
    "folder-open": L("folder-open folder-open-2 file-open open folder-open-fill folder document-open folder-opened folder-outline folder-simple"),
    "printer": L("printer print printer-fill printing printer-check printer-outline fax print-outline print-alt"),
    "save": L("save floppy floppy-disk disk device-floppy content-save save-disk diskette floppy-disk-back save-alt download file-arrow-down floppy-disc"),
    "disk": L("hard-drive harddisk drive hard-disk hdd hard-drives database server storage disc disk device-sd-card hard-drive-2 harddrive hard-drive-outline"),
    "copy": L("copy clipboard-copy files copy-simple content-copy documents file-copy duplicate copy-document clone layers files-o copy-outline clipboard"),
    "trash": L("trash delete-bin delete-bin-2 trash-2 trash-can delete bin trash-simple delete-forever trash-alt recycle-bin garbage trash-outline delete-outline trash-o"),
    "search": L("search magnifying-glass magnify find zoom search-alt search-line magnifier search-outline zoom-in search-2"),
    "undo": L("undo undo-2 arrow-u-up-left arrow-counter-clockwise arrow-uturn-left arrow-undo reply rotate-ccw corner-up-left arrow-go-back arrow-back-up return undo-variant arrow-back arrow-left-circle history"),
    "gear": L("settings gear cog setting settings-2 gear-six cogs sliders options setting-2 cog-6-tooth settings-sliders gear-fill spanner wrench tools settings-outline cog-outline"),
    "folder-search": L("folder-search folder-magnifying folder-search-2 file-search folder-open-search search folder-tree folder-heart folder-star manage-search folder folder-open folder-smart search-folder folder-find"),
    "folder": L("folder folder-closed folder-simple folder-fill directory folder-outline folder-2 folder-o"),
    "indent": L("indent indent-increase list-indent-increase text-indent arrow-bar-right format-indent-increase indent-more align-right menu text-align-right text arrow-right-to-line arrow-right-from-line chevrons-right arrow-right text-indent-left indent-decrease"),
    "align-center": L("align-center text-align-center justify-center text-center align-text-center format-align-center justify text-align list menu"),
    "align-justify": L("align-justify text-align-justified text-align-justify justify text-justified format-align-justify align-text-justify text-justify menu list align-center text-align list-ul"),
    "align-left": L("align-left text-align-left justify-left text-left format-align-left align-text-left text-align list menu-2 text menu"),
    "align-right": L("align-right text-align-right justify-right text-right format-align-right align-text-right text-align list menu text"),
    "rich-text": L("type font-size font-size-2 text text-t typography text-a-underline format-text text-aa font bold text-size a-large-small case-sensitive letter-case type-outline textformat type-bold title format-bold format-letter-case text-bolder"),
    "arrow-down": L("arrow-down arrow-down-line down arrow-down-short arrow-narrow-down move-down south arrow-small-down arrow-down-circle chevron-down caret-down arrow-bottom arrow-downward arrow-long-down arrow-down-s"),
    "arrow-right": L("arrow-right right arrow-narrow-right arrow-right-line chevron-right arrow-forward east arrow-small-right next caret-right arrow-long-right arrow-right-s"),
    "arrow-left": L("arrow-left left arrow-narrow-left chevron-left arrow-back west arrow-small-left previous caret-left arrow-long-left arrow-left-s"),
    "arrow-up": L("arrow-up up arrow-narrow-up chevron-up north arrow-small-up caret-up arrow-top arrow-upward arrow-long-up arrow-up-s"),
    "image-broken": L("image-off image-slash image-broken broken-image image-x photo-off image-not-supported picture-off image-remove image-minus image-missing image photo picture file-image landscape images gallery mountain"),
    "image": L("image photo picture images file-image gallery landscape image-fill camera mountain image-outline photograph pictures photo-fill photo-film image-2 landscape-2 camera-photo"),
    "keyboard": L("keyboard keyboard-outline keypad keyboard-fill keys kbd key type command keyboard-o keyboard-2"),
    "plus": L("plus add plus-lg plus-small add-line plus-thick plus-circle circle-plus plus-icon addition plus-square plus-2 plus-sign"),
    "grip": L("grip-vertical grip drag-handle drag-indicator dots-six-vertical grip-lines drag handle dots-vertical menu grip-horizontal drag-vertical dots-six apps-sort reorder reorder-three reorder-two grid-dots draggable three-dots navicon bars list drag-and-drop dots-nine dots-three-vertical more-vertical ellipsis-vertical"),
    "minus": L("minus remove minus-lg minus-small dash dash-lg subtract horizontal-rule minus-thick minus-circle circle-minus minus-sign minus-2 dash-circle"),
    "paperclip": L("paperclip attachment attach clip paper-clip attach-file link paperclip-horizontal file-attachment attachment-2 paperclip-outline"),
    "forward": L("forward mail-forward corner-up-right arrow-bend-up-right arrow-uturn-right share redo arrow-forward arrow-right share-2 arrow-bend-double-up-right forward-mail mail-send arrow-turn-up-right reply share-fill"),
    "junk": L("ban shield-alert spam report octagon-alert alert-octagon shield-ban flag thumbs-down mail-warning forbidden block exclamation-octagon warning-octagon prohibit dangerous mail-x mail-off shield-x x-octagon hand stop minus-circle cancel slash alert-triangle warning"),
    "not-junk": L("shield-check badge-check check-circle circle-check mail-check check thumbs-up verified mail-open-check ok shield-checkmark patch-check shield check2-circle check-circle-fill circle-check-big tick-circle task-alt checkmark-circle checkmark"),
    "compose": L("square-pen pencil-square edit pen-square compose edit-square mail-plus pencil create new-message pen edit-2 write note-edit mail-add message-plus pencil-simple-line edit-alt pen-line edit-pencil file-edit draw plus"),
    "reply-all": L("reply-all arrow-back-up-double reply arrow-uturn-left mail-reply-all corner-up-left-double arrow-bend-double-up-left arrow-left-double reply-all-fill mail-reply chevrons-left share-all arrow-turn-up-left arrow-left corner-up-left"),
    "reply": L("reply corner-up-left arrow-back-up arrow-bend-up-left arrow-uturn-left mail-reply undo arrow-left arrow-back arrow-turn-up-left undo-2 arrow-u-up-left arrow-left-circle"),
    "refresh": L("refresh-cw refresh sync arrows-clockwise arrow-repeat arrows-rotate rotate-cw arrow-path cached arrow-clockwise reload autorenew arrows-exchange sync-alt arrow-sync exchange loop repeat arrow-reload rotate-right arrow-rotate-right arrow-circle-right update rotate redo"),
    "send-receive": L("arrow-left-right arrows-left-right refresh-cw arrows-clockwise sync arrow-repeat arrows-exchange arrow-left-right-circle repeat exchange swap switch-horizontal arrows-rotate refresh arrow-path-rounded-square arrow-sync cached arrow-path rotate-cw sync-alt"),
    "send": L("send paper-plane paper-plane-tilt send-horizontal plane paper-airplane send-fill send-2 navigation telegram paper-plane-right send-plane send-outline send-alt sent arrow-right"),
    "pin": L("map-pin pin location location-pin map-marker geo-alt marker place map-pin-line pushpin pin-map locate navigation compass crosshair gps map location-dot geo"),
    "stop": L("stop square circle-stop stop-circle player-stop media-stop stop-btn cube square-fill stop-fill stop-line"),
    "offline": L("wifi-off wifi-slash cloud-off signal-slash wifi-x wifi-xmark signal-off network-slash wifi-exclamation no-signal cloud-slash plug-off globe-off unplug offline signal-zero wifi-none wifi-low airplane-mode-active wifi-high wifi"),
    "server": L("server servers database hard-drives server-2 dns storage server-line rack cloud hdd-network hdd-rack drive network data-server hard-drive server-fill dns-outline"),
    "bell-off": L("bell-off bell-slash notifications-off bell-simple-slash notification-off bell-x bell-minus bell-ring-off mute volume-off bell-zero bell-xmark notifications-paused bell-ring bell notification-slash"),
    "check": L("check tick checkmark check-lg done check-line check2 check-small checkmark-sharp check-thick accept ok check-circle circle-check checked"),
    "menu": L("menu hamburger list menu-2 bars three-bars menu-line navicon align-justify menu-alt bars-3 burger menu-hamburger dots-vertical more-vertical kebab view-headline reorder dehaze menu-fill list-line"),
    "package": L("package archive box package-2 cube parcel archive-box packages inventory gift zip file-zip briefcase container bag shipping-box box-seam boxes delivery suitcase archive-restore"),
    "chevron-down": L("chevron-down caret-down angle-down expand-more down keyboard-arrow-down arrow-down caret-down-fill chevron-down-line arrow-drop-down arrow-down-s chevron-small-down arrow-down-short angle-small-down expand-less arrow-down-circle"),
    "chevron-right": L("chevron-right caret-right angle-right chevron-forward right keyboard-arrow-right arrow-right chevron-small-right chevron-right-line arrow-right-s navigate-next angle-small-right arrow-right-short arrow-drop-right"),
    "chevron-up": L("chevron-up caret-up angle-up expand-less up keyboard-arrow-up arrow-up chevron-small-up arrow-up-s arrow-up-short angle-small-up navigate-up arrow-drop-up"),
    "archive": L("archive archive-box box-archive package archive-fill inbox-archive archive-arrow-down archive-restore inbox folder-archive file-box zip box drawers filing-cabinet cabinet archive-add archive-2 archive-line"),
    "cake": L("cake cake-slice birthday-cake cake-candles gift party-popper cupcake cake-variant party cake-outline confetti cookie sparkles star heart present balloon balloons gift-top gift-closed"),
    "calendar": L("calendar calendar-days calendar-blank calendar-event event calendar-alt calendar-date calendar-month calendar-week date today calendar-outline calendar-2 calendar-line calendar-fill day calendar-today schedule appointment calendar-range calendar-view-month table"),
    "cloud": L("cloud cloud-fill cloudy cloud-outline weather-cloudy cloud-line cloud-simple cloud-sun cloud-drizzle cloud-lightning partly-cloudy weather cloud-circle cloud-data cloud-queue cloud-large"),
    "check-circle": L("check-circle circle-check check-circle-2 circle-check-big check-circle-fill tick-circle task-alt check-badge check2-circle checkmark-circle check-circle-outline circle-checkmark badge-check check check-line circle-check-filled verified"),
    "filter": L("filter funnel funnel-simple filter-alt filter-2 filter-list filter-variant filter-outline filter-funnel adjustments sliders funnel-x filters sliders-horizontal settings-sliders list-filter filter-line filter-fill filter-circle filter-3"),
    "flag": L("flag flag-fill flag-triangle-right flag-banner bookmark flag-filled flag-2 flag-line flag-checkered flag-alt flag-variant banner pennant"),
    "focus": L("focus target crosshair focus-2 aim scan bullseye crosshairs focus-centered center-focus-strong scope circle-dot radar bulb circle eye locate target-arrow filter-center-focus viewfinder cursor maximize"),
    "font": L("type font-size font-size-2 font text a-large-small typography text-aa text-t letter-case case-sensitive textformat text-size format-size title text-a-underline typeface font-case font-size format-font type-outline alphabet letters bold a aa case-upper"),
    "globe": L("globe world earth globe-2 language public globe-simple globe-hemisphere-west earth-america planet web internet www world-www globe-americas network globe-alt globe-europe-africa earth-americas globe-line globe-fill browser earth-line earth-fill"),
    "highlighter": L("highlighter marker pen-tool brush pencil paint-brush edit pen highlight mark format-color-fill border-color draw paintbrush pen-line ink-pen pen-nib paint pencil-line brush-2 magic-wand wand sparkles palette edit-pencil pen-fancy marker-pen"),
    "inbox": L("inbox inbox-fill inbox-full mail-inbox tray tray-arrow-down inbox-arrow-down archive mailbox download inbox-line drawer tray-full email-inbox arrow-down-to-line"),
    "link": L("link link-2 link-simple link-horizontal chain hyperlink link-variant link-line paperclip unlink external-link chain-link anchor attachment link-alt links hyperlinks insert-link share globe"),
    "mask": L("venetian-mask drama mask theater eye-off mask-happy face-mask masks-theater theater-masks user-secret mask-sad ghost incognito user-x hide visibility-off eye-slash eye-closed hat-glasses glasses sunglasses spy secret eye-invisible comedy user-round-x person-mask anonymous domino-mask shield-user vpn-lock privacy-tip"),
    "move-down": L("arrow-down-to-line arrow-down arrow-down-circle move-down arrow-down-to-dot chevron-down download arrow-bar-down arrow-down-short arrow-narrow-down caret-down arrow-down-line south arrow-down-from-line"),
    "move-up": L("arrow-up-to-line arrow-up move-up arrow-bar-up upload chevron-up arrow-up-short arrow-narrow-up caret-up arrow-up-line north"),
    "outbox": L("outbox send upload arrow-up-from-line tray-arrow-up inbox-out mail-forward mailbox paper-plane drawer-up send-and-archive unarchive arrow-up-tray inbox-arrow-up arrow-up-from-bracket outbound folder-upload cloud-upload share-box export arrow-bar-up cloud-arrow-up send-horizontal"),
    "outgoing": L("arrow-up-right arrow-up-right-square corner-up-right arrow-top-right call-made north-east external-link send arrow-right-up arrow-up-right-from-square arrow-narrow-up-right arrow-forward phone-outgoing arrow-up-right-circle trending-up share arrow-right outbound mail-forward arrow-top-right-on-square outgoing-call arrow-bend-up-right arrow-up-right-line"),
    "people": L("users users-round people group people-fill user-group users-three user-friends users-group group-line team community contacts two-people person-multiple supervised-user-circle people-outline account-multiple users-2 user-multiple accounts friends people-group person-people"),
    "plane": L("plane airplane airplane-tilt flight plane-takeoff paper-plane airplane-takeoff aeroplane send flight-takeoff jet air-plane plane-departure airplane-fill airplane-in-flight plane-up airport"),
    "shield-alert": L("shield-alert shield-exclamation shield-warning shield-x shield-off shield-ban gpp-maybe shield-question shield-slash shield-cross shield-half shield-xmark shield-bad shield-exclamation-fill shield-minus shield-x-mark gpp-bad shield-exclamation-mark shield shield-error security-alert badge-alert shield-lock"),
    "shield-half": L("shield-half shield-halved shield-half-full shield-check shield-ellipsis shield-question shield shield-checkmark shield-lock shield-tick shield-user shield-minus security shield-moon shield-outline shield-cross privacy-tip gpp-good shield-line shield-alt shield-star shield-keyhole shield-plus"),
    "shield": L("shield shield-check shield-checkmark shield-line shield-fill shield-outline security shield-keyhole shield-star shield-alt verified-user shield-tick shield-lock shield-user gpp-good shield-halved shield-half shield-plus vpn-lock security-shield shield-simple"),
    "sort": L("arrow-up-down arrows-down-up sort arrow-down-up arrows-up-down arrow-down-wide-narrow sort-ascending arrows-vertical swap-vertical sort-alt arrow-up-arrow-down sort-asc sort-desc arrows-sort switch-vertical arrow-sort sort-descending list-filter arrows-v unfold-more arrow-up-down-line chevrons-up-down caret-up-down list order filter"),
    "sparkle": L("sparkles sparkle stars magic auto-awesome wand-sparkles sparkling star-four magic-wand stars-fill sparkles-fill star-shooting asterisk shine lightning bolt zap wand wand-magic-sparkles sparkler star glitter magic-stick star-4 rating stars-line auto-fix-high"),
    "tag": L("tag tags label tag-fill tag-line price-tag price-tag-3 bookmark sell label-outline tag-outline tag-simple pricetag price-tags pricetags local-offer label-important hashtag hash tag-multiple bookmarks"),
    "text-size": L("a-large-small text-size text-aa type format-size text-height formatting font-size text-a-underline letter-case case-sensitive text title typography text-resize text-t aa format-font-size font text-scale fonts text-increase text-decrease format-letter-case resize type-bold text-fields size zoom-in maximize"),
    "translate": L("languages language globe translate globe-2 earth world translation globe-simple speech message-circle flag public web locale chat type"),
    "bell": L("bell notification notifications bell-simple bell-fill bell-line bell-ring alarm notifications-none notification-line bell-outline bell-alt bell-notification bells bell-dot notify alert ring bell-badge"),
    "stop-circle": L("octagon-x x-octagon stop-circle circle-x x-circle octagon ban circle-stop x octagon-xmark stop cancel x-circle-fill circle-xmark close-circle cross-circle stop-fill dismiss-circle octagon-alert hand forbidden block times-circle close prohibit stop-sign square-x xmark-circle"),
    "sidebar": L("panel-left sidebar panel-left-open sidebar-simple layout-sidebar side-bar view-sidebar layout-sidebar-left panel sidebar-left view-quilt dock-left layout-left table-columns columns columns-2 layout align-left menu split layout-panel-left sidebar-open side-navigation side-by-side list window app-window app browsers browser"),
    "star": L("star star-fill star-line star-filled favorite star-outline stars star-full rating heart star-rate star-solid starred bookmark grade"),
    "document": L("file-text file text-file document-text file-lines document article file-alt description file-earmark-text file-line file-simple-text note page sticky-note text-document file-text-line file-pdf paper doc file-blank documents file-document text txt clipboard file-earmark"),
    "video": L("video film movie clapperboard video-camera camera-video film-strip play-circle videocam file-video film-reel video-line play movie-camera clapboard youtube tv monitor-play screen-play media"),
    "list-bullet": L("list list-bullet list-ul list-unordered format-list-bulleted list-bullets list-dots list-checks list-check bulleted-list menu bullet-list list-circle-bullet ul list-line lists list-simple list-tree text-list"),
    "list-ordered": L("list-ordered list-ol format-list-numbered list-numbers list-numbered numbered-list list-number ol ordered-list list-1 list-start list-tree list-checks list-numeric sort-numeric text-list-numbered numbers number-list list-view list-ul"),
    "more": L("more-horizontal ellipsis dots-three dots-horizontal more three-dots ellipsis-horizontal dots more-horiz menu-dots dots-three-outline kebab dots-horizontal-triple ellipsis-h more-line more-1 more-2 options other more-fill more-vertical dots-vertical dots-three-vertical ellipsis-vertical"),
    "paged": L("layout-grid grid grid-2x2 squares-four view-module layout grid-view apps layout-dashboard layout-template layout-list columns table gallery dashboard menu-grid th-large grid-alt layout-panel-top panels-top-left cards book-open book columns-2 carousel-horizontal gallery-horizontal slides tiles widgets view-column view-carousel files stack layers copy page pages file file-text"),
    "restore": L("minimize-2 minimize shrink collapse arrows-minimize arrows-in copy fullscreen-exit window-restore restore square-stack layers browsers filter-none fullscreen window squares stack copy-simple files clone picture-in-picture picture-in-picture-2 app-window arrow-collapse arrows-pointing-in arrows-in-simple fullscreen-off unfold-less exit-full-screen contract"),
    "close": L("x close cross xmark times x-lg x-small close-line x-mark cross-2 dismiss multiply clear remove x-thin cancel x-circle times-thick"),
    "window-new": L("app-window window plus-square square-plus browser browsers window-plus external-link open-in-new new-window layout panel-top maximize plus add appwindow copy-plus browser-plus tab-plus tab-new window-new file-plus square-arrow-out-up-right arrow-up-right-square arrow-square-out external open-external launch exit expand"),
    "drawing": L("pen-tool pencil-ruler palette shapes brush paint-brush pen vector-pen drafting-compass ruler draw pen-nib paintbrush vector edit pencil image shape drawing bezier-curve compass square-pen triangle layout figma pen-fancy vector-square vector-triangle palette-line crop"),
    "presentation": L("presentation projector chart-bar file-presentation presentation-chart-bar slides monitor-play file-powerpoint presentation-screen easel slideshow bar-chart bar-chart-2 chart chart-line chart-pie chart-column bar-chart-line graph screen tv pie-chart file-chart stats analytics chart-histogram signal line-chart chart-simple chart-area graph-bar trending-up"),
    "spreadsheet": L("table sheet file-spreadsheet table-2 spreadsheet grid file-excel table-cells table-properties border-all grid-3x3 calculator table-view table-chart th list view-column columns layout-grid rows file-csv layout-list layout layout-columns rows-3 excel"),
    "external": L("external-link arrow-up-right-from-square arrow-up-right open-in-new external arrow-square-out square-arrow-out-up-right link-external box-arrow-up-right launch arrow-top-right-on-square up-right-from-square share exit arrow-up-right-square link out"),
}

# Each app icon name (without "-symbolic") and the concept that draws it.
ICONS = {
    "alarm": "alarm",
    "application-certificate": "certificate",
    "appointment-soon": "calendar-soon",
    "audio-volume-muted": "muted",
    "audio-x-generic": "audio",
    "avatar-default": "person",
    "call-start": "phone",
    "changes-prevent": "lock",
    "channel-insecure": "unlock",
    "channel-secure": "lock",
    "computer": "monitor",
    "content-loading": "loading",
    "dialog-information": "info",
    "dialog-password": "key",
    "dialog-warning": "warning",
    "document-edit": "pencil",
    "document-open": "folder-open",
    "document-print": "printer",
    "document-save": "save",
    "drive-harddisk": "disk",
    "edit-copy": "copy",
    "edit-delete": "trash",
    "edit-find": "search",
    "edit-undo": "undo",
    "emblem-system": "gear",
    "folder-saved-search": "folder-search",
    "folder": "folder",
    "format-indent-more": "indent",
    "format-justify-center": "align-center",
    "format-justify-fill": "align-justify",
    "format-justify-left": "align-left",
    "format-justify-right": "align-right",
    "format-text-rich": "rich-text",
    "go-down": "arrow-down",
    "go-next": "arrow-right",
    "go-previous": "arrow-left",
    "go-up": "arrow-up",
    "image-missing": "image-broken",
    "image-x-generic": "image",
    "inode-directory": "folder",
    "input-keyboard": "keyboard",
    "list-add": "plus",
    "list-drag-handle": "grip",
    "list-remove": "minus",
    "mail-attachment": "paperclip",
    "mail-forward": "forward",
    "mail-mark-junk": "junk",
    "mail-mark-notjunk": "not-junk",
    "mail-message-new": "compose",
    "mail-read": "mail-open",
    "mail-reply-all": "reply-all",
    "mail-reply-sender": "reply",
    "mail-send-receive": "send-receive",
    "mail-send": "send",
    "mail-unread": "mail",
    "mark-location": "pin",
    "media-playback-stop": "stop",
    "network-offline": "offline",
    "network-server": "server",
    "network-wireless-offline": "offline",
    "notifications-disabled": "bell-off",
    "object-select": "check",
    "open-menu": "menu",
    "package-x-generic": "package",
    "pan-down": "chevron-down",
    "pan-end": "chevron-right",
    "penguin-mail-archive": "archive",
    "penguin-mail-cake": "cake",
    "penguin-mail-calendar": "calendar",
    "penguin-mail-chevron-down": "chevron-down",
    "penguin-mail-chevron-right": "chevron-right",
    "penguin-mail-chevron-up": "chevron-up",
    "penguin-mail-cloud": "cloud",
    "penguin-mail-ct-mail": "mail",
    "penguin-mail-ct-ok": "check-circle",
    "penguin-mail-ct-person": "person",
    "penguin-mail-filter": "filter",
    "penguin-mail-flag-outline": "flag",
    "penguin-mail-flag": "flag",
    "penguin-mail-focus": "focus",
    "penguin-mail-font": "font",
    "penguin-mail-globe": "globe",
    "penguin-mail-highlighter": "highlighter",
    "penguin-mail-inbox": "inbox",
    "penguin-mail-link": "link",
    "penguin-mail-lock": "lock",
    "penguin-mail-mark": "mail",
    "penguin-mail-mask": "mask",
    "penguin-mail-move-down": "move-down",
    "penguin-mail-move-up": "move-up",
    "penguin-mail-outbox": "outbox",
    "penguin-mail-outgoing": "outgoing",
    "penguin-mail-people": "people",
    "penguin-mail-plane": "plane",
    "penguin-mail-shield-alert": "shield-alert",
    "penguin-mail-shield-half": "shield-half",
    "penguin-mail-shield": "shield",
    "penguin-mail-sort": "sort",
    "penguin-mail-sparkle": "sparkle",
    "penguin-mail-tag": "tag",
    "penguin-mail-text-size": "text-size",
    "preferences-desktop-display": "monitor",
    "preferences-desktop-locale": "translate",
    "preferences-system-notifications": "bell",
    "preferences-system": "gear",
    "process-stop": "stop-circle",
    "sidebar-show": "sidebar",
    "starred": "star",
    "system-search": "search",
    "system-users": "people",
    "text-x-generic": "document",
    "user-trash": "trash",
    "video-x-generic": "video",
    "view-list-bullet": "list-bullet",
    "view-list-ordered": "list-ordered",
    "view-more": "more",
    "view-paged": "paged",
    "view-refresh": "refresh",
    "view-restore": "restore",
    "window-close": "close",
    "window-new": "window-new",
    "x-office-calendar": "calendar",
    "x-office-document": "document",
    "x-office-drawing": "drawing",
    "x-office-presentation": "presentation",
    "x-office-spreadsheet": "spreadsheet",
    "adw-external-link": "external",
}
assert len(ICONS) == 127, len(ICONS)
for _name, _concept in ICONS.items():
    assert _concept in ICON_CONCEPTS, (_name, _concept)


OWNERS = {
    "@material-symbols/svg-400": "Material Symbols by Google",
    "@mdi/svg": "Material Design Icons by Pictogrammers",
    "@carbon/icons": "Carbon icons by IBM",
    "mingcute_icon": "MingCute icons by MingCute Design",
}


def key_of(raw):
    """A glyph file's stem as the tables spell it: lower case with dashes."""
    return re.sub(r"-+", "-", raw.lower().replace("_", "-"))


# --- download -------------------------------------------------------------


def fetch(st, wanted, folder):
    """Unpacks the files `wanted` matches, and any LICENSE, under folder/package."""
    pkg = st["pkg"]
    if "tarball" in st:
        with urllib.request.urlopen(st["tarball"], timeout=300) as r:
            data = r.read()
        if hashlib.sha256(data).hexdigest() != st["sha256"]:
            raise SystemExit(f"{pkg}: tarball hash does not match the pinned one")
    else:
        meta_url = f"https://registry.npmjs.org/{pkg.replace('/', '%2F')}/{st['ver']}"
        with urllib.request.urlopen(meta_url, timeout=60) as r:
            dist = json.load(r)["dist"]
        with urllib.request.urlopen(dist["tarball"], timeout=300) as r:
            data = r.read()
        algo, _, want = dist["integrity"].partition("-")
        got = base64.b64encode(hashlib.new(algo, data).digest()).decode()
        if got != want:
            raise SystemExit(f"{pkg}: integrity hash does not match")
    folder.mkdir(parents=True)
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for m in tar:
            rel = m.name.split("/", 1)[-1]
            if not m.isfile() or m.size > 2_000_000:
                continue
            if wanted(rel) or re.fullmatch(r"(?i)licen[cs]e(\.\w+)?", rel):
                m.name = "package/" + rel
                tar.extract(m, folder, filter="data")


def licence_file(pkgdir):
    return next((f for f in pkgdir.iterdir() if re.fullmatch(r"(?i)licen[cs]e(\.\w+)?", f.name)), None)


def js_svg(text):
    """An SVG from a Hugeicons data file. The file is read as text with
    regular expressions: nothing in it runs."""
    parts = []
    for tag, attrs in re.findall(r'\[\s*"(\w+)"\s*,\s*\{(.*?)\}\s*\]', text, re.S):
        if tag not in ("path", "circle", "rect", "line", "polyline", "polygon", "ellipse"):
            raise Unsupported(tag)
        out = []
        for k, v in re.findall(r'(\w+)\s*:\s*"([^"]*)"', attrs):
            if k != "key":
                out.append(f'{re.sub("([A-Z])", lambda m: "-" + m.group(1).lower(), k)}="{v}"')
        parts.append(f"<{tag} " + " ".join(out) + "/>")
    if not parts:
        raise Unsupported("no shapes")
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">' + "".join(parts) + "</svg>").encode()


# --- conversion -----------------------------------------------------------

SKIP_TAGS = {"title", "desc", "metadata"}
BAD_TAGS = {"defs", "mask", "clipPath", "use", "linearGradient", "radialGradient", "image", "text", "filter"}


class Unsupported(Exception):
    pass


def parse_style(el, inherited):
    st = dict(inherited)
    for k in ("fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin",
              "fill-rule", "opacity", "fill-opacity", "stroke-opacity", "transform", "stroke-miterlimit"):
        if k in el.attrib:
            st[k] = el.attrib[k]
    for part in el.attrib.get("style", "").split(";"):
        if ":" in part:
            k, v = part.split(":", 1)
            st[k.strip()] = v.strip()
    return st


def num(s, default=0.0):
    if s is None:
        return default
    m = re.match(r"\s*(-?[\d.]+(?:e-?\d+)?)", s)
    return float(m.group(1)) if m else default


def points(s):
    v = [float(x) for x in re.findall(r"-?\d*\.?\d+(?:e-?\d+)?", s)]
    return list(zip(v[0::2], v[1::2]))


def pts_path(pts, close):
    d = "M" + " L".join(f"{x:g} {y:g}" for x, y in pts)
    return d + ("Z" if close else "")


def shape_path(tag, a):
    """The element as a path string, or None for a path element itself."""
    if tag == "path":
        return a.get("d", "")
    if tag == "line":
        return pts_path([(num(a.get("x1")), num(a.get("y1"))), (num(a.get("x2")), num(a.get("y2")))], False)
    if tag in ("polyline", "polygon"):
        return pts_path(points(a.get("points", "")), tag == "polygon")
    if tag == "rect":
        x, y, w, h = (num(a.get(k)) for k in ("x", "y", "width", "height"))
        rx = num(a.get("rx"), num(a.get("ry")))
        ry = num(a.get("ry"), rx)
        rx, ry = min(rx, w / 2), min(ry, h / 2)
        if rx <= 0:
            return f"M{x:g} {y:g}H{x + w:g}V{y + h:g}H{x:g}Z"
        return (f"M{x + rx:g} {y:g}H{x + w - rx:g}A{rx:g} {ry:g} 0 0 1 {x + w:g} {y + ry:g}V{y + h - ry:g}"
                f"A{rx:g} {ry:g} 0 0 1 {x + w - rx:g} {y + h:g}H{x + rx:g}A{rx:g} {ry:g} 0 0 1 {x:g} {y + h - ry:g}"
                f"V{y + ry:g}A{rx:g} {ry:g} 0 0 1 {x + rx:g} {y:g}Z")
    if tag in ("circle", "ellipse"):
        cx, cy = num(a.get("cx")), num(a.get("cy"))
        rx = num(a.get("r")) if tag == "circle" else num(a.get("rx"))
        ry = rx if tag == "circle" else num(a.get("ry"))
        return (f"M{cx - rx:g} {cy:g}A{rx:g} {ry:g} 0 1 0 {cx + rx:g} {cy:g}A{rx:g} {ry:g} 0 1 0 {cx - rx:g} {cy:g}Z")
    raise Unsupported(tag)


def sample(d):
    """Polylines (list of points, closed flag) from a path string."""
    from svgpathtools import Line, parse_path

    out = []
    for sub in parse_path(d).continuous_subpaths():
        pts = []
        for seg in sub:
            n = 1 if isinstance(seg, Line) else 12
            for i in range(n):
                p = seg.point(i / n)
                pts.append((p.real, p.imag))
        end = sub[-1].end
        pts.append((end.real, end.imag))
        closed = abs(sub[0].start - sub[-1].end) < 1e-6
        out.append((pts, closed))
    return out


def stroke_geometry(d, width, cap, join):
    from shapely.geometry import LineString

    caps = {"round": "round", "butt": "flat", "square": "square"}
    joins = {"round": "round", "miter": "mitre", "bevel": "bevel"}
    parts = []
    for pts, closed in sample(d):
        if len(pts) < 2:
            continue
        line = LineString(pts)
        parts.append(line.buffer(width / 2, quad_segs=6, cap_style=caps.get(cap, "flat"),
                                 join_style=joins.get(join, "mitre")))
    return parts


def ring_path(ring, prec):
    pts = list(ring.coords)[:-1]
    return "M" + "L".join(f"{round(x, prec):g} {round(y, prec):g}" for x, y in pts) + "Z"


def convert(svg_bytes, kind):
    """Returns the new SVG text, with only filled path, rect and circle shapes."""
    from shapely.ops import unary_union

    root = ET.fromstring(svg_bytes)
    vb = root.attrib.get("viewBox")
    if not vb:
        vb = f"0 0 {num(root.attrib.get('width'), 24):g} {num(root.attrib.get('height'), 24):g}"
    size = float(vb.replace(",", " ").split()[2])
    prec = 1 if size > 100 else 2
    base = {"fill": "black", "stroke": "none"}
    if kind == "stroke":
        base = {"fill": "none", "stroke": "none"}
    filled, strokes = [], []

    def walk(el, inherited, transform):
        tag = el.tag.split("}")[-1]
        if tag in SKIP_TAGS:
            return
        if tag in BAD_TAGS:
            raise Unsupported(tag)
        st = parse_style(el, inherited)
        tr = (transform + " " + el.attrib.get("transform", "")).strip() if tag != "svg" else transform
        if tag in ("svg", "g"):
            for child in el:
                walk(child, st, tr)
            return
        fill = st.get("fill", "black")
        stroke = st.get("stroke", "none")
        if st.get("display") == "none" or st.get("visibility") == "hidden":
            return
        d = shape_path(tag, el.attrib)
        opacity = num(st.get("opacity"), 1.0) * num(st.get("fill-opacity"), 1.0)
        if fill != "none":
            attrs = []
            if st.get("fill-rule") == "evenodd":
                attrs.append('fill-rule="evenodd"')
            if opacity < 1:
                attrs.append(f'opacity="{opacity:g}"')
            if tr:
                attrs.append(f'transform="{tr}"')
            if tag == "circle":
                a = el.attrib
                shape = f'<circle cx="{num(a.get("cx")):g}" cy="{num(a.get("cy")):g}" r="{num(a.get("r")):g}"'
            else:
                shape = f'<path d="{d}"'
            filled.append(shape + "".join(" " + x for x in attrs) + "/>")
        if stroke != "none" and num(st.get("stroke-width"), 1.0) > 0:
            w = num(st.get("stroke-width"), 1.0)
            for g in stroke_geometry(d, w, st.get("stroke-linecap", "butt"), st.get("stroke-linejoin", "miter")):
                strokes.append((g, tr))

    walk(root, base, "")
    out = []
    # Strokes under one transform merge into a single outline path.
    for tr in dict.fromkeys(t for _, t in strokes):
        geom = unary_union([g for g, t in strokes if t == tr]).simplify(size * 0.0006)
        polys = [geom] if geom.geom_type == "Polygon" else list(geom.geoms)
        d = "".join(ring_path(p.exterior, prec) + "".join(ring_path(i, prec) for i in p.interiors)
                    for p in polys if not p.is_empty)
        if d:
            out.append(f'<path fill-rule="evenodd" d="{d}"' + (f' transform="{tr}"' if tr else "") + "/>")
    out = filled + out
    if not out:
        raise Unsupported("empty")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="{vb}">'
            + "".join(out) + "</svg>\n")


# --- main -------------------------------------------------------------------


def credit_of(style, text):
    if style["lic"] == "CC BY 4.0":
        return (f"Font Awesome Free {style['ver']} by @fontawesome, https://fontawesome.com. "
                "Icons are licensed CC BY 4.0, https://creativecommons.org/licenses/by/4.0/")
    for line in text.splitlines():
        if re.match(r"(?i)copyright\s*(\(c\)|©)", line.strip()):
            return re.sub(r"\s+", " ", line.strip())
    # The Apache text names no owner, so the table says who made the icons.
    return OWNERS[style["pkg"]]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", default=str(Path.home() / ".cache/penguin-mail-icon-build"))
    ap.add_argument("--reuse", action="store_true", help="keep folders from an earlier run")
    ap.add_argument("--report", action="store_true", help="print missing names, write nothing")
    args = ap.parse_args()
    work = Path(args.work)
    work.mkdir(parents=True, exist_ok=True)

    fetched = {}
    rows, kept = [], []
    for st in STYLES:
        pk = st["pkg"]
        if pk not in fetched:
            folder = work / re.sub(r"\W", "_", pk)
            if folder.exists() and not args.reuse:
                shutil.rmtree(folder)
            pats = [re.compile(s["pat"]) for s in STYLES if s["pkg"] == pk]
            print("using", pk, st["ver"], file=sys.stderr)
            if not folder.exists():
                fetch(st, lambda rel, pats=pats: any(p.fullmatch(rel) for p in pats), folder)
            if st.get("licurl") and licence_file(folder / "package") is None:
                with urllib.request.urlopen(st["licurl"], timeout=60) as r:
                    (folder / "package/LICENSE").write_bytes(r.read())
            fetched[pk] = folder / "package"
        pkgdir = fetched[pk]
        lic = licence_file(pkgdir)
        if lic is None or st["marker"] not in lic.read_text(errors="replace"):
            print(f"DROP {st['id']}: {pk} LICENSE file {'missing' if lic is None else 'is not ' + st['lic']}")
            continue
        lic_text = lic.read_text(errors="replace")
        pat = re.compile(st["pat"])
        index = {}
        js = st.get("js")
        for f in sorted(pkgdir.rglob("*.js" if js else "*.svg"), key=lambda f: (len(f.name), f.name)):
            m = pat.fullmatch(f.relative_to(pkgdir).as_posix())
            if m:
                k = m.group("k")
                if js:  # Mail01 -> mail-01, also found as mail
                    k = re.sub(r"(?<=[a-z])(?=[A-Z0-9])|(?<=[0-9])(?=[A-Z])", "-", k)
                    index.setdefault(re.sub(r"-\d+$", "", key_of(k)), f)
                index.setdefault(key_of(k), f)
        glyphs, missing = {}, []
        for name, concept in ICONS.items():
            for cand in ICON_CONCEPTS[concept]:
                f = index.get(cand)
                if f is None:
                    continue
                try:
                    glyphs[name] = convert(js_svg(f.read_text()) if js else f.read_bytes(), st["kind"])
                    break
                except Exception as e:  # unusable glyph: try the next candidate
                    print(f"  {st['id']}: {f.name} skipped ({e})", file=sys.stderr)
            else:
                missing.append(name)
        cover = len(glyphs) / len(ICONS)
        print(f"{st['id']}: {len(glyphs)}/{len(ICONS)} ({cover:.0%}), {len(index)} glyphs" + (f", missing {' '.join(missing)}" if missing and args.report else ""))
        floor = st.get("floor", MIN_COVERAGE)
        if cover < floor:
            print(f"DROP {st['id']}: under {floor:.0%} coverage")
            continue
        kept.append((st, glyphs, credit_of(st, lic_text), lic_text))
    if args.report:
        return

    if OUT.exists():
        shutil.rmtree(OUT)
    tsv = []
    files = []
    licences = {}
    for st, glyphs, credit, lic_text in kept:
        folder = OUT / st["id"]
        folder.mkdir(parents=True)
        for name, text in glyphs.items():
            (folder / f"{name}-symbolic.svg").write_text(text)
            files.append(f"icon-styles/{st['id']}/{name}-symbolic.svg")
        slug = re.sub(r"\W+", "_", st["pkg"]).strip("_")
        licences[slug] = lic_text
        tsv.append("\t".join([st["id"], st["label"], st["lic"], f"{st['pkg']} {st['ver']}", credit, slug]))
    (OUT / "licenses").mkdir()
    for slug, text in licences.items():
        (OUT / "licenses" / f"{slug}.txt").write_text(text)
        files.append(f"icon-styles/licenses/{slug}.txt")
    (OUT / "styles.tsv").write_text("\n".join(tsv) + "\n")
    block = "".join(f'    <file compressed="true">{f}</file>\n' for f in files)
    xml = GRESOURCE.read_text()
    begin, end = "    <!-- icon-styles:begin (scripts/icon-styles.py writes this block) -->\n", "    <!-- icon-styles:end -->\n"
    if begin in xml:
        xml = xml[: xml.index(begin)] + xml[xml.index(end) + len(end):]
    xml = xml.replace("  </gresource>", begin + block + end + "  </gresource>", 1)
    GRESOURCE.write_text(xml)
    print(f"wrote {len(kept)} styles, {len(files)} icons")


if __name__ == "__main__":
    main()
