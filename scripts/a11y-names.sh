#!/usr/bin/env bash
# Walks the accessible tree of a running Penguin Mail and names every
# control a screen reader would announce as nothing.
#
#   scripts/a11y-names.sh          open the demo on a hidden display
#   scripts/a11y-names.sh --here   read the copy already on your screen
#
# A button with an icon and no label is what this is looking for: GTK
# gives it no name, and a tooltip is not one. The exit status is 1 while
# anything is unnamed, so a build machine can hold the line.
#
# On the hidden display it also opens every menu it can reach, since a
# menu is in the accessible tree only while it is open, opens a
# conversation to read its message view and invitation card, opens a
# reply and a forward in the composer with their history shown, opens Add
# Account on its tiles and its Other page, opens Switch to JMAP from the
# Fastmail account's menu, and walks the calendar. Then it starts the demo
# again for the Add Account page for a calendar without mail, the Gmail
# route, app password and consent pages, and reads each. Last it goes
# through the own Google project setup with the keyboard alone, and checks
# that a failed sign-in through it leads back to the step that fixes it.
# One last start inserts a table in the composer, renames its cells from
# their headers, then opens a cell's menu with the keyboard and edits the
# grid's rows and columns through it, reading the focus and the cell
# names after each mutation.
#
# The hidden display needs Xvfb and xvfb-run, dbus-run-session,
# at-spi2-core, python3 with the GObject and AT-SPI bindings, and the XTest
# library to click and type:
#   Debian, Ubuntu  sudo apt install xvfb dbus-daemon at-spi2-core python3-gi \
#                       gir1.2-atspi-2.0 libxtst6
#   Fedora          sudo dnf install xorg-x11-server-Xvfb dbus-daemon \
#                       at-spi2-core python3-gobject gobject-introspection libXtst
#   Arch            sudo pacman -S xorg-server-xvfb dbus at-spi2-core \
#                       python-gobject libxtst
#   openSUSE        sudo zypper install xorg-x11-server-Xvfb xvfb-run \
#                       dbus-1-daemon at-spi2-core python3-gobject libXtst6
#   NixOS           nix develop
set -euo pipefail

cd "$(dirname "$0")/.."
here=${1:-}

walk=$(mktemp)
trap 'rm -f "$walk"' EXIT
cat > "$walk" <<'PYTHON'
import re
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib

# How many screens of each list to look through for rows with menus.
PAGES = 6

# How long to wait for the window to reach the bus. A cold demo store
# takes a few seconds to fill before anything is drawn.
PATIENCE = 60

# Roles a person acts on. Everything else is scenery, and a heading or a
# label says what it says through its own text.
# Both spellings of a plain button are here: AT-SPI has called it one and
# then the other, and which one arrives is the toolkit's business.
ACTS = {
    "button", "check box", "check menu item", "combo box", "entry", "link",
    "list item", "menu item", "page tab", "password text", "push button",
    "radio button", "radio menu item", "slider", "spin button", "switch",
    "table cell", "text", "toggle button",
}

found = []


def webkit_key_text(node, role, name):
    """Whether `node` is the text view WebKit keeps inside every web view.
    WebKitGTK parents a GtkTextView to the view, unseen at 0 x 0, to turn
    key bindings such as Ctrl+C and Ctrl+A into editing commands, and it
    reaches the bus as an editable, multi-line "text" with no name. Nobody
    can land on it, and hiding the widget would take copy away from the
    message view, so the walk skips it. The match is narrow: that role,
    no name, no size, no children, and a sibling holding the web page's
    "filler", which only a web view has."""
    if role != "text" or name or node.get_child_count():
        return False
    try:
        box = node.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        states = node.get_state_set()
        parent = node.get_parent()
    except Exception:
        return False
    if box.width or box.height or parent is None:
        return False
    if not (states.contains(Atspi.StateType.EDITABLE) and states.contains(Atspi.StateType.MULTI_LINE)):
        return False
    for index in range(parent.get_child_count()):
        sibling = parent.get_child_at_index(index)
        if sibling is None or sibling == node:
            continue
        for inner in range(sibling.get_child_count()):
            child = sibling.get_child_at_index(inner)
            if child is not None and child.get_role_name() == "filler":
                return True
    return False


def walk(node, path, sink=None):
    """Records every control under `node` into `sink` (`found` by
    default), and says whether a named control was found in there.

    A control that holds another named control is a wrapper rather than
    something a person acts on, and wanting a name of its own would be
    asking for the same words twice: a list view puts every row inside a
    list item of its own, and the row is what carries the name."""
    if sink is None:
        sink = found
    try:
        role = node.get_role_name()
        name = (node.get_name() or "").strip()
    except Exception:
        # A window that closed mid-walk takes its children with it.
        return False
    if webkit_key_text(node, role, name):
        return False
    here = path + ["%s %r" % (role, name) if name else role]
    wraps = False
    for index in range(node.get_child_count()):
        child = node.get_child_at_index(index)
        if child is not None and walk(child, here, sink):
            wraps = True
    if role in ACTS and (name or not wraps):
        sink.append((role, name, " > ".join(here[-4:])))
    return (role in ACTS and bool(name)) or wraps


def penguins():
    desktop = Atspi.get_desktop(0)
    apps = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
    named = [(a, a.get_name() or "") for a in apps if a is not None]
    return [a for a, name in named if name.startswith("io.github.c9dev")], [
        name for _, name in named
    ]


def controls():
    found.clear()
    for app in penguins()[0]:
        walk(app, [])
    return len(found)


# The app reaches the bus before it has drawn anything, and the mailboxes
# arrive from the store a moment after that. Wait for the count to hold
# still rather than for a guessed number of seconds.
waited, before = 0, -1
while waited < PATIENCE:
    now = controls()
    if now > 0 and now == before:
        break
    before = now
    time.sleep(2)
    waited += 2
if not found:
    print("Penguin Mail never reached the accessibility bus.", file=sys.stderr)
    print("On it after %ds: %s" % (waited, ", ".join(penguins()[1]) or "nothing"), file=sys.stderr)
    sys.exit(2)


# A menu reaches the accessible tree only while it is open, so the walk
# above never sees one. On the hidden display the script opens every
# menu it can reach: the right-click menu of each row on screen, and the
# menu behind each button that has one, with each submenu of both. It
# needs a pointer and a keyboard for the rows, and on your own screen
# those are yours, so --here leaves menus alone.
def nodes(node):
    # A composer can close while its accessibility objects are being read.
    try:
        count = node.get_child_count()
    except GLib.Error:
        return
    yield node
    for index in range(count):
        try:
            child = node.get_child_at_index(index)
        except GLib.Error:
            continue
        if child is not None:
            yield from nodes(child)


def showing_menus():
    try:
        return [n for app in penguins()[0] for n in nodes(app) if n.get_role_name() == "menu"]
    except Exception:
        return []


def wait_until(test, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return True
        time.sleep(0.1)
    return test()


class Input:
    """Pointer and keys on the hidden display, through the XTest
    extension. AT-SPI's own event synthesis reaches nothing under Xvfb."""

    def __init__(self):
        import ctypes

        try:
            self.x11 = ctypes.CDLL("libX11.so.6")
            self.xtst = ctypes.CDLL("libXtst.so.6")
        except OSError:
            print("a11y-names.sh needs libxtst6 to open menus", file=sys.stderr)
            sys.exit(2)
        self.x11.XOpenDisplay.restype = ctypes.c_void_p
        self.display = ctypes.c_void_p(self.x11.XOpenDisplay(None))

    def right_click(self, x, y):
        self.xtst.XTestFakeMotionEvent(self.display, -1, x, y, 0)
        self.x11.XFlush(self.display)
        time.sleep(0.1)
        for pressed in (1, 0):
            self.xtst.XTestFakeButtonEvent(self.display, 3, pressed, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.05)

    def click(self, x, y):
        self.xtst.XTestFakeMotionEvent(self.display, -1, x, y, 0)
        self.x11.XFlush(self.display)
        time.sleep(0.1)
        for pressed in (1, 0):
            self.xtst.XTestFakeButtonEvent(self.display, 1, pressed, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.05)

    def scroll_down(self, x, y):
        self.xtst.XTestFakeMotionEvent(self.display, -1, x, y, 0)
        for _ in range(8):
            for pressed in (1, 0):
                self.xtst.XTestFakeButtonEvent(self.display, 5, pressed, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.02)

    def resize(self, width, height):
        """Sizes every top-level window, as a window manager would; the
        hidden display has none."""
        import ctypes

        self.x11.XDefaultRootWindow.restype = ctypes.c_ulong
        root = self.x11.XDefaultRootWindow(self.display)
        root_ret, parent = ctypes.c_ulong(), ctypes.c_ulong()
        children = ctypes.POINTER(ctypes.c_ulong)()
        count = ctypes.c_uint()
        self.x11.XQueryTree(self.display, ctypes.c_ulong(root), ctypes.byref(root_ret),
                            ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
        for index in range(count.value):
            self.x11.XMoveResizeWindow(self.display, ctypes.c_ulong(children[index]), 0, 0, width, height)
        self.x11.XFlush(self.display)

    def key(self, keysym, held=()):
        """Presses `keysym` with the keys in `held` (keysyms) down."""
        codes = [self.x11.XKeysymToKeycode(self.display, k) for k in held]
        for code in codes:
            self.xtst.XTestFakeKeyEvent(self.display, code, 1, 0)
        code = self.x11.XKeysymToKeycode(self.display, keysym)
        for pressed in (1, 0):
            self.xtst.XTestFakeKeyEvent(self.display, code, pressed, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.05)
        for code in reversed(codes):
            self.xtst.XTestFakeKeyEvent(self.display, code, 0, 0)
        self.x11.XFlush(self.display)
        time.sleep(0.05)

    def top_windows(self):
        """Every top-level window in stacking order, bottom first, as
        (id, width, height, map_state)."""
        import ctypes

        # XWindowAttributes up to map_state, then room for the rest.
        class Attributes(ctypes.Structure):
            _fields_ = [("x", ctypes.c_int), ("y", ctypes.c_int), ("width", ctypes.c_int),
                        ("height", ctypes.c_int), ("border_width", ctypes.c_int),
                        ("depth", ctypes.c_int), ("visual", ctypes.c_void_p),
                        ("root", ctypes.c_ulong), ("klass", ctypes.c_int),
                        ("bit_gravity", ctypes.c_int), ("win_gravity", ctypes.c_int),
                        ("backing_store", ctypes.c_int), ("backing_planes", ctypes.c_ulong),
                        ("backing_pixel", ctypes.c_ulong), ("save_under", ctypes.c_int),
                        ("colormap", ctypes.c_ulong), ("map_installed", ctypes.c_int),
                        ("map_state", ctypes.c_int), ("pad", ctypes.c_char * 256)]

        self.x11.XDefaultRootWindow.restype = ctypes.c_ulong
        root = self.x11.XDefaultRootWindow(self.display)
        root_ret, parent = ctypes.c_ulong(), ctypes.c_ulong()
        children = ctypes.POINTER(ctypes.c_ulong)()
        count = ctypes.c_uint()
        self.x11.XQueryTree(self.display, ctypes.c_ulong(root), ctypes.byref(root_ret),
                            ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
        windows = []
        for index in range(count.value):
            attributes = Attributes()
            self.x11.XGetWindowAttributes(self.display, ctypes.c_ulong(children[index]),
                                          ctypes.byref(attributes))
            windows.append((children[index], attributes.width, attributes.height, attributes.map_state))
        return windows

    def focus_window(self, window):
        import ctypes

        self.x11.XSetInputFocus(self.display, ctypes.c_ulong(window), 2, 0)
        self.x11.XFlush(self.display)
        time.sleep(0.3)

    def focus_largest(self):
        """Gives the keyboard focus back to the largest top-level window,
        as a window manager would once a dialog in front of it closes. The
        hidden display has none, so the focus otherwise stays nowhere."""
        best, area = None, 0
        for window, width, height, map_state in self.top_windows():
            # A window that is not viewable (map_state 2) cannot take the
            # focus: X answers BadMatch, which ends the walk.
            if map_state == 2 and width * height > area:
                best, area = window, width * height
        if best is not None:
            self.focus_window(best)

    def focus_topmost(self):
        """Gives the keyboard focus to the first viewable window in
        reverse stacking order, the one drawn over every other, as a
        window manager would for a window that just opened. focus_largest
        can pick the main window instead of the composer in front of it."""
        for window, width, height, map_state in reversed(self.top_windows()):
            if map_state == 2 and width and height:
                self.focus_window(window)
                return

    def escape(self):
        code = self.x11.XKeysymToKeycode(self.display, 0xFF1B)
        for pressed in (1, 0):
            self.xtst.XTestFakeKeyEvent(self.display, code, pressed, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.05)


menus_seen = set()


def record(opener):
    """Adds the items of every menu showing to `found`, once for each
    distinct menu, and gives back the items that open a submenu.

    GTK rebuilds a menu's items when its model changes, so an item read a
    moment ago can be gone from the bus. A read that meets one starts
    again on the rebuilt menu, and nothing is recorded until a read gets
    through whole: skipping the menu could hide an item with no name."""
    for _ in range(3):
        try:
            read = read_menus()
        except Exception:
            time.sleep(0.3)
            continue
        submenus = []
        for said, opens in read:
            if said in menus_seen:
                continue
            menus_seen.add(said)
            for index, (role, name) in enumerate(said):
                found.append((role, name, "menu from %s > %s %d" % (opener, role, index + 1)))
            submenus += opens
        return submenus
    print("A menu from %s kept changing while it was read." % opener, file=sys.stderr)
    sys.exit(2)


def read_menus():
    """Every menu showing, as its items' roles and names and the names of
    the items that open a submenu."""
    read = []
    for menu in showing_menus():
        items = [n for n in nodes(menu) if n.get_role_name() in ACTS]
        said = tuple((n.get_role_name(), (n.get_name() or "").strip()) for n in items)
        opens = [
            name for n, (_, name) in zip(items, said)
            if name and n.get_state_set().contains(Atspi.StateType.HAS_POPUP)
        ]
        read.append((said, opens))
    return read


def close(keys):
    for _ in range(3):
        if wait_until(lambda: not showing_menus(), 0.5):
            return
        keys.escape()
    print("A menu would not close.", file=sys.stderr)
    sys.exit(2)


def visit(opener, open_menu, keys):
    """Opens a menu with `open_menu`, records it, then opens it again for
    each of its submenus. Gives back whether a menu opened."""
    if not (open_menu() and wait_until(showing_menus, 1.0)):
        close(keys)
        return False
    time.sleep(0.3)
    submenus = record(opener)
    close(keys)
    for title in submenus:
        if not (open_menu() and wait_until(showing_menus, 1.0)):
            break
        item = next(
            (n for m in showing_menus() for n in nodes(m) if (n.get_name() or "").strip() == title),
            None,
        )
        if item is not None and item.get_action_iface() is not None:
            item.get_action_iface().do_action(0)
            time.sleep(0.8)
            record("%s > %s" % (opener, title))
        close(keys)
    return True


def in_view(node, row):
    """Whether the whole of `row`, a box in window coordinates, lies inside
    every scrolled view that holds `node`. Only its middle is clicked, but
    the extents the accessibility bus reports sit some pixels off from where
    the row is drawn, so a row cut off at the foot of its list can have its
    middle in the list by the numbers and the click below it."""
    parent = node.get_parent()
    while parent is not None:
        if parent.get_role_name() == "scroll pane":
            box = parent.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
            if not (box.x <= row.x and row.x + row.width <= box.x + box.width
                    and box.y <= row.y and row.y + row.height <= box.y + box.height):
                return False
        parent = parent.get_parent()
    return True


def web_place(node):
    """Where the web page that holds `node` sits in the window, as the
    point its own coordinates start from, and the page's size. Gives
    (0, 0, None) for a node outside any page.

    WebKit reports the extents of what is inside a page from the page's
    own corner, and the page node itself reports (0, 0), so a click aimed
    at a list item of a message lands that far up and to the left of it,
    on the sidebar. The page's place in the window is the first ancestor
    above it that has one, past the scroll pane that holds the page, whose
    extents are the page's scroll offset."""
    parent = node.get_parent()
    while parent is not None and parent.get_role_name() != "document web":
        parent = parent.get_parent()
    if parent is None:
        return 0, 0, None
    size = parent.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    above = parent.get_parent()
    while above is not None:
        # The page's own scroll pane and filler report where the page's
        # content has scrolled to, as (0, -offset): that is no place in the
        # window, so they are passed over.
        if above.get_role_name() in ("scroll pane", "filler"):
            above = above.get_parent()
            continue
        box = above.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        if box.x or box.y:
            return box.x, box.y, size
        above = above.get_parent()
    return 0, 0, size


def rows_in_view(bounds):
    """Every row on screen, with the point at its middle."""
    for app in penguins()[0]:
        for row in nodes(app):
            try:
                if row.get_role_name() != "list item":
                    continue
                box = row.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
                name = (row.get_name() or "").strip()
                left, top, page = web_place(row)
            except Exception:
                continue
            # Window coordinates stand for screen ones here: nothing
            # manages the hidden display, so the window sits at its top
            # left corner.
            x, y = left + box.x + box.width // 2, top + box.y + box.height // 2
            if box.width <= 0 or not (0 < x < bounds.width and 0 < y < bounds.height):
                continue
            if page is not None:
                # A row of a page is in view when the page's own box, moved
                # to where the page is, holds it whole.
                if 0 <= box.x and box.x + box.width <= page.width and 0 <= box.y and box.y + box.height <= page.height:
                    yield name, x, y
                continue
            # A row scrolled out of its list still has a place. A click
            # there lands on whatever covers it, and at the foot of the
            # sidebar that opens the window menu GTK draws when no window
            # manager is running, which is GTK's and not the app's.
            if in_view(row, box):
                yield name, x, y


def open_menus():
    keys = Input()
    opened = 0
    frame = next(n for app in penguins()[0] for n in nodes(app) if n.get_role_name() == "frame")
    bounds = frame.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    # Rows go by name: two rows that read the same, such as the Inbox of
    # two accounts, offer the same menu.
    tried = set()
    for _ in range(PAGES):
        fresh = [(name, x, y) for name, x, y in rows_in_view(bounds) if name not in tried]
        if not fresh:
            break
        for name, x, y in fresh:
            tried.add(name)

            def right_click(x=x, y=y):
                keys.right_click(x, y)
                return True

            opened += visit("row %r" % name[:40], right_click, keys)
        # The rows below the fold have menus too, such as those of labels
        # and smart mailboxes.
        for app in penguins()[0]:
            for pane in nodes(app):
                if pane.get_role_name() == "scroll pane":
                    box = pane.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
                    if box.width > 0 and box.height > 0:
                        keys.scroll_down(box.x + box.width // 2, box.y + box.height // 2)
        time.sleep(0.5)
    # A right click on a thread row opened its conversation, and that
    # brought the conversation's own buttons out.
    buttons = [
        n for app in penguins()[0] for n in nodes(app)
        if n.get_role_name() == "toggle button"
        and n.get_state_set().contains(Atspi.StateType.HAS_POPUP)
        and n.get_state_set().contains(Atspi.StateType.SHOWING)
    ]
    for button in buttons:
        name = (button.get_name() or "").strip()

        def press(button=button):
            action = button.get_action_iface()
            return action is not None and action.do_action(0)

        opened += visit("button %r" % name[:40], press, keys)
    if not opened:
        print("No menu opened, so none was checked.", file=sys.stderr)
        sys.exit(2)
    print("%d menus opened" % opened)


def walk_conversation(keys):
    """Opens the design review invitation and walks the conversation pane
    once its message view has loaded, into a list of its own like the
    calendar's. The main walk runs before any conversation is open, so
    without this nothing in the message view, the invitation card among
    it, was ever read. Fails when the invitation is not on screen.

    Reports the conversation's own line and gives back how many of its
    controls came back with no name."""

    def rows():
        for app in penguins()[0]:
            for n in nodes(app):
                try:
                    if n.get_role_name() == "list item":
                        yield n, (n.get_name() or "").strip()
                except Exception:
                    continue

    def pane():
        for app in penguins()[0]:
            for n in nodes(app):
                try:
                    if n.get_role_name() == "grouping" and (n.get_name() or "").strip() == "Conversation":
                        return n
                except Exception:
                    continue
        return None

    def page_loaded():
        conversation = pane()
        return conversation is not None and any(
            n.get_role_name() == "document web" for n in nodes(conversation)
        )

    frame = next(n for app in penguins()[0] for n in nodes(app) if n.get_role_name() == "frame")
    bounds = frame.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    def clickable(row):
        box = row.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        x, y = box.x + box.width // 2, box.y + box.height // 2
        if box.width > 0 and 0 < x < bounds.width and 0 < y < bounds.height and in_view(row, box):
            return x, y
        return None

    # The list makes rows only near what it shows, and newer threads can
    # fill the screen, so a search brings the invitation up first.
    def invitation_spots():
        spots = [clickable(row) for row, name in rows() if "Offline editor design review" in name]
        return [spot for spot in spots if spot is not None]

    if not invitation_spots():
        keys.focus_largest()
        keys.key(ord("/"))
        time.sleep(0.5)
        for letter in "offline editor":
            keys.key(0x20 if letter == " " else ord(letter))
        wait_until(lambda: bool(invitation_spots()), 10.0)
    spots = invitation_spots()
    if not spots:
        print("The invitation's row is not on screen. Rows:", file=sys.stderr)
        for row, name in rows():
            box = row.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
            print("  %r at %d,%d" % (name[:50], box.x, box.y), file=sys.stderr)
        sys.exit(2)
    # A click selects the row, which opens it in the pane; Enter would
    # open it in a window of its own.
    keys.click(*spots[0])
    if not wait_until(page_loaded, 20.0):
        print("No conversation opened with its message view.", file=sys.stderr)
        sys.exit(2)
    # The page reaches the bus a moment before its own contents do.
    time.sleep(2)
    conversation_found = []
    walk(pane(), ["Conversation"], conversation_found)
    unnamed = [row for row in conversation_found if not row[1]]
    print("conversation: %d controls, %d unnamed" % (len(conversation_found), len(unnamed)))
    for role, _, path in unnamed:
        print("  %s" % path)
    return len(unnamed)


def walk_calendar(keys):
    """Switches to the Calendar space and walks each of its views, Day,
    Week, Month and the narrow List, into a list of its own, so `found`'s
    own count stays what the mail walk left it. In Week it opens the
    popover of an invitation on the range on screen, so Join and Yes,
    Maybe and No are walked; in Month it opens a crowded day's "N more"
    list. It also reads the main menu while the calendar shows, since
    Show Declined Events is there only then.

    Reports the calendar's own line and gives back how many of its
    controls came back with no name, which the exit status adds to the
    mail walk's own count."""

    def find_first(predicate):
        for app in penguins()[0]:
            for n in nodes(app):
                try:
                    role = n.get_role_name()
                    name = (n.get_name() or "").strip()
                except Exception:
                    continue
                if predicate(role, name):
                    return n
        return None

    def on_screen(node):
        try:
            return node.get_state_set().contains(Atspi.StateType.SHOWING)
        except Exception:
            return False

    def in_this_range(node):
        try:
            return node.get_state_set().contains(Atspi.StateType.VISIBLE)
        except Exception:
            return False

    def activate(node):
        # A libadwaita toggle may carry no AT-SPI action, unlike a plain
        # button; click its centre instead, the way a row's menu opens.
        try:
            action = node.get_action_iface()
        except Exception:
            action = None
        if action is not None:
            try:
                if action.do_action(0):
                    return True
            except Exception:
                pass
        try:
            box = node.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        except Exception:
            return False
        keys.click(box.x + box.width // 2, box.y + box.height // 2)
        return True

    def total_nodes():
        try:
            return sum(1 for app in penguins()[0] for _ in nodes(app))
        except Exception:
            return -1

    def settle():
        """Waits for the tree to hold still after a view changed: its
        pages fill from the store a moment after they appear."""
        before = -1
        for _ in range(20):
            time.sleep(0.5)
            now = total_nodes()
            if now == before and now > 0:
                return
            before = now

    calendar_found = []

    def walk_view(view):
        for app in penguins()[0]:
            walk(app, [view], calendar_found)

    def button_named(pattern):
        return find_first(
            lambda role, name: role in ("button", "push button") and re.search(pattern, name)
        )

    # Libadwaita's own toggles arrive as either "toggle button" or "radio
    # button", so the switch is found by its name and any acted-on role.
    # While mail shows, the name carries the invitations waiting for an
    # answer: "Calendar, 2 waiting for your answer".
    toggle = find_first(
        lambda role, name: role in ACTS and (name == "Calendar" or name.startswith("Calendar, "))
    )
    if toggle is None or not activate(toggle):
        print("No 'Calendar' toggle to switch spaces.", file=sys.stderr)
        sys.exit(2)
    # A plain gtk::Button arrives as "button" here, not "push button";
    # both spellings are in ACTS for the same reason the mail walk needs
    # them (see the comment there).
    today = None
    if wait_until(lambda: button_named(r"^Today$") is not None, 5.0):
        today = button_named(r"^Today$")
    if today is None:
        print("The calendar page never reached the accessibility bus.", file=sys.stderr)
        sys.exit(2)
    # Nothing gives the hidden display's window the keyboard until
    # something in it is clicked; Today is safe to press.
    box = today.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    keys.click(box.x + box.width // 2, box.y + box.height // 2)
    settle()

    def show_view(view):
        switch = find_first(lambda role, name: role in ACTS and name == view)
        if switch is None or not activate(switch):
            print("No %r in the view switch." % view, file=sys.stderr)
            sys.exit(2)
        settle()

    for view in ("Day", "Week", "Month"):
        show_view(view)
        walk_view(view)
        if view == "Week":
            # An invitation on the range on screen: its popover holds the
            # answer buttons. The ranges either side are hidden from the
            # bus, so the first match is one a person can see.
            def invitations():
                found = []
                for app in penguins()[0]:
                    for n in nodes(app):
                        try:
                            if n.get_role_name() in ("button", "push button") and (
                                n.get_name() or ""
                            ).strip().startswith("Quarterly review,"):
                                found.append(n)
                        except Exception:
                            continue
                return found

            def shown_invitation():
                # The carousel keeps the weeks either side, and may hold a
                # copy of this one while it recycles a page, so the first
                # match is not always the one a person sees. Prefer a block
                # showing on screen; in the evening the week opens scrolled
                # past 15:00, so take one visible in this week after that.
                found = invitations()
                for test in (on_screen, in_this_range):
                    for n in found:
                        if test(n):
                            return n
                return None

            invitation = None
            if wait_until(lambda: shown_invitation() is not None, 5.0):
                invitation = shown_invitation()
            if invitation is None:
                print("No invitation on the week on screen to open.", file=sys.stderr)
                seen = []
                for app in penguins()[0]:
                    for n in nodes(app):
                        try:
                            name = (n.get_name() or "").strip()
                            if n.get_role_name() in ("button", "push button") and ", " in name and ":" in name:
                                seen.append(name[:50])
                        except Exception:
                            continue
                print("  event blocks seen: %d, e.g. %s" % (len(seen), seen[:12]), file=sys.stderr)
                for n in invitations():
                    print(
                        "  found %r showing=%s visible=%s"
                        % ((n.get_name() or "")[:60], on_screen(n), in_this_range(n)),
                        file=sys.stderr,
                    )
                sys.exit(2)
            activate(invitation)
            if not wait_until(lambda: button_named(r"^Maybe$") is not None, 5.0):
                print("The invitation's popover showed no answers.", file=sys.stderr)
                sys.exit(2)
            time.sleep(0.2)
            walk_view("Week popover")
            keys.escape()
            settle()
        if view == "Month":
            # A week row grows to hold its events while the window has
            # room, so the window goes short enough for the busiest week
            # to fold a day into "N more".
            keys.resize(1400, 560)
            wait_until(lambda: button_named(r"^\d+ more events? on ") is not None, 5.0)
            more = button_named(r"^\d+ more events? on ")
            if more is None:
                print("No crowded day in the month to open.", file=sys.stderr)
                sys.exit(2)
            before = total_nodes()
            activate(more)
            wait_until(lambda: total_nodes() != before, 5.0)
            time.sleep(0.3)
            walk_view("Month more")
            keys.escape()
            keys.resize(1400, 900)
            settle()

    # The narrow window shows the agenda in place of Week and Month. Its
    # switch says Agenda as the wide one does, so wait for Week to go too.
    show_view("Week")
    keys.resize(600, 900)

    def narrow_switch():
        def named(label):
            return find_first(lambda role, name: role in ACTS and name == label) is not None

        return named("Agenda") and not named("Week")

    if not wait_until(narrow_switch, 5.0):
        print("A narrow window never offered the agenda.", file=sys.stderr)
        sys.exit(2)
    settle()
    walk_view("Agenda")
    keys.resize(1400, 900)
    settle()

    # The main menu, while the calendar shows, which adds Show Declined
    # Events to it. `record` files its items with the mail walk's menus.
    menu = find_first(lambda role, name: role == "toggle button" and name == "Main Menu")

    def press_menu():
        action = menu.get_action_iface() if menu is not None else None
        return action is not None and action.do_action(0)

    if menu is None or not visit("button 'Main Menu' in the calendar", press_menu, keys):
        print("The main menu would not open in the calendar.", file=sys.stderr)
        sys.exit(2)
    if not any(name == "Show Declined Events" for _, name, _ in found):
        print("The main menu in the calendar had no Show Declined Events.", file=sys.stderr)
        sys.exit(2)

    # New Event, the editor and its Custom Repeat page. The button stays
    # put across every view visited above, so this comes last rather than
    # once per view.
    new_event = button_named(r"^New Event$")
    if new_event is None or not activate(new_event):
        print("No 'New Event' button on the calendar page.", file=sys.stderr)
        sys.exit(2)
    if not wait_until(
        lambda: find_first(
            lambda role, name: role not in ("button", "push button") and name == "New Event"
        )
        is not None,
        5.0,
    ):
        print("The New Event dialog never reached the accessibility bus.", file=sys.stderr)
        sys.exit(2)
    settle()
    video = find_first(lambda role, name: role == "grouping" and name == "Video Call")
    if video is None or not any(n.get_name() == "Add Google Meet" for n in nodes(video)):
        print("The Google calendar did not offer Meet below the guests.", file=sys.stderr)
        sys.exit(2)
    if find_first(lambda role, name: name == "Add Microsoft Teams Meeting") is not None:
        print("The Google calendar offered a Teams meeting.", file=sys.stderr)
        sys.exit(2)
    more = find_first(lambda role, name: role in ACTS and name == "More")
    if more is None or not activate(more):
        print("No 'More' row in the editor.", file=sys.stderr)
        sys.exit(2)
    settle()
    walk_view("Editor")
    repeats = find_first(lambda role, name: role in ACTS and name.startswith("Repeats"))
    if repeats is None or not activate(repeats):
        print("No 'Repeats' row in the editor.", file=sys.stderr)
        sys.exit(2)
    # The choices are a dropdown's own rows: each is a nameless "list
    # item" wrapping a "label", not a button, so it is found and read by
    # that label's text.
    if not wait_until(
        lambda: find_first(lambda role, name: role == "label" and name == "Custom…") is not None,
        5.0,
    ):
        print("The Repeats row offered no 'Custom…' choice.", file=sys.stderr)
        sys.exit(2)
    # The popover keeps settling a moment after the label lands, and its
    # row offers only a scroll-to action, which `activate` would call
    # and call the row picked; picking one takes a real click.
    time.sleep(0.5)
    custom_label = find_first(lambda role, name: role == "label" and name == "Custom…")
    custom_row = custom_label
    while custom_row is not None and custom_row.get_role_name() != "list item":
        custom_row = custom_row.get_parent()
    if custom_row is None:
        print("No 'list item' row held the 'Custom…' choice.", file=sys.stderr)
        sys.exit(2)
    box = custom_row.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    keys.click(box.x + box.width // 2, box.y + box.height // 2)
    if not wait_until(
        lambda: find_first(lambda role, name: name == "Custom Repeat") is not None, 5.0
    ):
        print("The Custom Repeat page never showed.", file=sys.stderr)
        sys.exit(2)
    settle()
    walk_view("Custom Repeat")
    back = button_named(r"^Back$")
    if back is None or not activate(back):
        print("No back button on the Custom Repeat page.", file=sys.stderr)
        sys.exit(2)
    settle()

    # Out of office, picked from the Type row, shows the rows that ask
    # which meetings to decline and with what message.
    kind = find_first(lambda role, name: role in ACTS and name.startswith("Type"))
    if kind is None or not activate(kind):
        print("No 'Type' row in the editor.", file=sys.stderr)
        sys.exit(2)
    if not wait_until(
        lambda: find_first(lambda role, name: role == "label" and name == "Out of office") is not None,
        5.0,
    ):
        print("The Type row offered no 'Out of office' choice.", file=sys.stderr)
        sys.exit(2)
    time.sleep(0.5)

    # The week's own out-of-office block has a label of the same words,
    # so the choice is the one inside a list item.
    def in_list_item(node):
        while node is not None and node.get_role_name() != "list item":
            node = node.get_parent()
        return node

    away_row = None
    for app in penguins()[0]:
        for node in nodes(app):
            try:
                if node.get_role_name() == "label" and (node.get_name() or "") == "Out of office":
                    away_row = in_list_item(node)
            except Exception:
                continue
            if away_row is not None:
                break
        if away_row is not None:
            break
    if away_row is None:
        print("No 'list item' row held the 'Out of office' choice.", file=sys.stderr)
        sys.exit(2)
    box = away_row.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    keys.click(box.x + box.width // 2, box.y + box.height // 2)
    if not wait_until(
        lambda: find_first(lambda role, name: role in ACTS and name.startswith("Decline")) is not None, 5.0
    ):
        print("Out of office showed no 'Decline' row.", file=sys.stderr)
        sys.exit(2)
    settle()
    walk_view("Editor, Out of office")
    if find_first(lambda role, name: name.startswith("Message")) is None:
        print("Out of office showed no 'Message' row.", file=sys.stderr)
        sys.exit(2)
    cancel = button_named(r"^Cancel$")
    if cancel is None or not activate(cancel):
        print("No 'Cancel' button in the editor.", file=sys.stderr)
        sys.exit(2)
    settle()

    unnamed = [row for row in calendar_found if not row[1]]
    print("calendar: %d controls in four views, two popovers, the editor with out of office and its Custom page, %d unnamed"
          % (len(calendar_found), len(unnamed)))
    for role, _, path in unnamed:
        print("  %s" % path)
    return len(unnamed)


def walk_composer(table_only=False):
    """Answers the open conversation with Reply and with Forward, and walks
    each composer twice: with its history folded behind the "•••" button,
    and after that button has put a reply's quote in the body or shown the
    forwarded message under the editor, in a web view of its own. Each
    composer closes without saving before the next step.

    Reports the composer's own line and gives back how many of its
    controls came back with no name, counting as one each a history
    button or a forwarded page that could not be found by its name."""

    def named(role, name, under=None):
        for node in nodes(under) if under is not None else (
            n for app in penguins()[0] for n in nodes(app)
        ):
            try:
                if node.get_role_name() == role and (node.get_name() or "").strip() == name:
                    return node
            except Exception:
                continue
        return None

    def frame_starting(prefix):
        for app in penguins()[0]:
            for index in range(app.get_child_count()):
                window = app.get_child_at_index(index)
                try:
                    if window is not None and (window.get_name() or "").startswith(prefix):
                        return window
                except Exception:
                    continue
        return None

    def press(node):
        node.get_action_iface().do_action(0)

    def close(window, prefix):
        # The header's close button, then Discard when the composer asks
        # whether to keep a draft.
        button = named("button", "Close", window)
        if button is None:
            print("The composer has no Close button by name.", file=sys.stderr)
            return False
        press(button)
        wait_until(lambda: named("button", "Discard", window) is not None, 3.0)
        discard = named("button", "Discard", window)
        if discard is not None:
            press(discard)
        return wait_until(lambda: frame_starting(prefix) is None, 5.0)

    composer_found = []
    missing = 0

    def complain(message):
        nonlocal missing
        print(message, file=sys.stderr)
        missing += 1

    def exercise_table(window):
        """Inserts a grid in the Reply composer and reads its cells and
        dividers while a header changes, then opens the cell's context
        menu with the keyboard, activates each structure row it offers
        and reads the grid again once it is back at its starting shape.
        AT-SPI carries the editing here: the GTK checks drive the
        keyboard and drag controllers, and XTest coordinates inside the
        composer's embedded window do not line up under Xvfb."""
        nonlocal missing
        table_errors = missing

        def button_named(name):
            # A GtkMenuButton arrives as a toggle, while GTK plain buttons
            # have appeared under both button spellings. Pick the acting
            # control before a wrapper that happens to carry its name.
            for role in ("toggle button", "push button", "button"):
                node = named(role, name, window)
                if node is not None:
                    return node
            return None

        def text_named(name):
            return named("text", name, window)

        def require(role, name):
            node = named(role, name, window)
            if node is None:
                complain("The composer's table has no %s named %r." % (role, name))
            return node

        def require_button(name):
            node = button_named(name)
            if node is None:
                complain("The composer's table has no button named %r." % name)
            return node

        def insert_is_ready():
            return button_named("Insert") is not None

        table_button = button_named("Insert Table")
        if table_button is None:
            complain("The composer has no Insert Table button by name.")
            return
        press(table_button)
        if not wait_until(insert_is_ready, 5.0):
            # A composer writing Markdown cannot mount a grid. Use the
            # formatting menu's own route back to rich text, then try the
            # same button once more.
            more = button_named("More Formatting")
            if more is not None:
                press(more)
                item = named("menu item", "Turn Markdown into Formatting", window)
                if item is not None:
                    press(item)
                    time.sleep(0.5)
            table_button = button_named("Insert Table")
            if table_button is not None:
                press(table_button)
        if not wait_until(insert_is_ready, 5.0):
            complain("Insert Table never offered an Insert button.")
            return
        insert = button_named("Insert")
        press(insert)

        def insert_dialog_gone():
            try:
                return not insert.get_state_set().contains(Atspi.StateType.SHOWING)
            except Exception:
                return True

        wait_until(insert_dialog_gone, 5.0)
        row1_name = "Row 1, column 1"
        row2_name = "Row 2, column 1"
        row2_q_name = "Row 2, column 1, q"
        row1_col2_name = "Row 1, column 2"
        if not wait_until(lambda: text_named(row1_name) is not None, 5.0):
            complain("Insert did not mount a table cell named %r." % row1_name)
            return
        row1 = require("text", row1_name)
        row2 = require("text", row2_name)
        column = require_button("Resize column 1")
        row_handle = require_button("Resize row 1")
        second = require("text", row1_col2_name)
        if any(node is None for node in (row1, row2, column, row_handle, second)):
            return

        Atspi.EditableText.set_text_contents(row1, "q")
        if not wait_until(lambda: text_named(row2_q_name) is not None, 5.0):
            complain("Setting the header to q did not rename the column %r." % row2_q_name)
        Atspi.EditableText.set_text_contents(row1, "")
        if not wait_until(lambda: text_named(row2_name) is not None, 5.0):
            complain("Clearing the header did not restore the bare column name %r." % row2_name)

        table_found = []
        walk(window, ["Composer Reply, table"], table_found)
        table_unnamed = [row for row in table_found if not row[1]]
        print(
            "composer table walk: %d controls including the editable grid, %d unnamed"
            % (len(table_found), len(table_unnamed))
        )
        for role, _, path in table_unnamed:
            print("  %s" % path)
        missing += len(table_unnamed)

        # The cell menu's structure rows, exercised with the keyboard:
        # Shift+F10 opens the cell's context menu and its items are
        # activated through the bus, never by coordinates, for the reason
        # the docstring gives. The real right-click path is the GTK
        # harness's, so this script never clicks inside the composer.
        structure_items = [
            "Insert Row Above", "Insert Row Below",
            "Insert Column Before", "Insert Column After",
            "Delete Row", "Delete Column",
        ]
        keys = Input()

        def menu_item_named(name):
            # GTK does not always parent a context menu under the window
            # it opened from in the accessible tree, so the search covers
            # the whole application.
            for app in penguins()[0]:
                for node in nodes(app):
                    try:
                        if (node.get_name() or "").strip() != name:
                            continue
                        if not node.get_state_set().contains(Atspi.StateType.SHOWING):
                            continue
                        if node.get_action_iface() is not None:
                            return node
                    except Exception:
                        continue
            return None

        def open_cell_menu():
            # Activation closes the menu; Escape is the fallback for an
            # activation that did not, so the key never lands in a menu
            # left open.
            if showing_menus():
                keys.escape()
                wait_until(lambda: not showing_menus(), 1.0)
            keys.key(0xFFC7, held=(0xFFE1,))
            if wait_until(showing_menus, 3.0):
                return True
            print("cell menu diag: focus is %r" % focused_name(), file=sys.stderr)
            roles = {}
            for node in nodes(window):
                try:
                    roles[node.get_role_name()] = roles.get(node.get_role_name(), 0) + 1
                except Exception:
                    continue
            print("cell menu diag: roles under the composer: %s" % sorted(roles.items()),
                  file=sys.stderr)
            for app in penguins()[0]:
                for index in range(app.get_child_count()):
                    top = app.get_child_at_index(index)
                    try:
                        print("cell menu diag: top-level %s %r"
                              % (top.get_role_name(), (top.get_name() or "")[:40]), file=sys.stderr)
                    except Exception:
                        continue
            return False

        def activate_item(name):
            node = menu_item_named(name)
            if node is None:
                complain("The table cell menu showed no item named %r." % name)
                return False
            node.get_action_iface().do_action(0)
            return True

        def require_focus(name, when):
            if wait_until(lambda: focused_name() == name, 3.0):
                return True
            complain("After %s the focus is on %r, not on %r." % (when, focused_name(), name))
            return False

        def cell_place(name):
            found = re.match(r"^Row (\d+), column (\d+)", name)
            return (int(found.group(1)), int(found.group(2))) if found else None

        def focus_cell(name):
            """Steps the focus through the grid with Tab and Shift+Tab
            until `name` is the focused cell, choosing the direction by
            reading order. The bus's grab_focus on a cell raises instead
            of moving the focus, so the keyboard is the only way in: the
            walk relies on the insertion having put the cursor in the
            first cell, and a focus outside the grid fails the exercise."""
            for _ in range(6):
                current = focused_name()
                if current == name:
                    return True
                here, there = cell_place(current), cell_place(name)
                if here is None or there is None:
                    return False
                keys.key(TAB, held=() if there > here else (SHIFT,))
                wait_until(lambda: focused_name() != current, 1.0)
            return focused_name() == name

        def edit_structure():
            nonlocal missing
            # The composer window is smaller than the mail window behind
            # it, so the focus goes to the topmost window, not the biggest.
            keys.focus_topmost()
            if not require_focus(row1_name, "the table's insertion"):
                return
            if not focus_cell(row2_name):
                complain("Tab never put the focus on the cell %r; it is on %r."
                         % (row2_name, focused_name()))
                return
            if not open_cell_menu():
                complain("Shift+F10 opened no menu on the table cell.")
                return
            six_named = lambda: all(menu_item_named(item) is not None for item in structure_items)
            if not wait_until(six_named, 4.0):
                complain("The table cell menu did not name all six structure rows.")
                return
            record("composer table cell")

            row3_name = "Row 3, column 1"
            if not activate_item("Insert Row Below"):
                return
            if not wait_until(lambda: text_named(row3_name) is not None, 5.0):
                complain("Insert Row Below added no cell named %r." % row3_name)
                return
            if not require_focus(row3_name, "Insert Row Below"):
                return

            if not open_cell_menu():
                complain("Shift+F10 did not reopen the cell menu for Delete Row.")
                return
            if not activate_item("Delete Row"):
                return
            if not wait_until(lambda: text_named(row3_name) is None, 5.0):
                complain("Delete Row kept a cell named %r." % row3_name)
                return
            if not require_focus(row2_name, "deleting the last row"):
                return

            last_column = "Row 1, column 2"
            if text_named(last_column) is None:
                complain("The composer's table has no cell named %r." % last_column)
                return
            if not focus_cell(last_column):
                complain("Tab never put the focus on the cell %r; it is on %r."
                         % (last_column, focused_name()))
                return

            if not open_cell_menu():
                complain("Shift+F10 did not reopen the cell menu for Insert Column After.")
                return
            new_column = "Row 1, column 3"
            if not activate_item("Insert Column After"):
                return
            if not wait_until(lambda: text_named(new_column) is not None, 5.0):
                complain("Insert Column After added no cell named %r." % new_column)
                return
            if not require_focus(new_column, "Insert Column After"):
                return

            if not open_cell_menu():
                complain("Shift+F10 did not reopen the cell menu for Delete Column.")
                return
            if not activate_item("Delete Column"):
                return
            if not wait_until(lambda: text_named(new_column) is None, 5.0):
                complain("Delete Column kept a cell named %r." % new_column)
                return
            if not require_focus(last_column, "deleting the last column"):
                return

            edited = []
            walk(window, ["Composer Reply, table after structure editing"], edited)
            edited_unnamed = [row for row in edited if not row[1]]
            print(
                "composer table re-walk: %d controls after the structure edits, %d unnamed"
                % (len(edited), len(edited_unnamed))
            )
            for role, _, path in edited_unnamed:
                print("  %s" % path)
            missing += len(edited_unnamed)
            positions = set()
            for node in nodes(window):
                try:
                    if node.get_role_name() == "text":
                        spoken = (node.get_name() or "").strip()
                        if re.match(r"^Row \d+, column \d+", spoken):
                            positions.add(spoken)
                except Exception:
                    continue
            expected = {
                "Row 1, column 1", "Row 1, column 2",
                "Row 2, column 1", "Row 2, column 2",
            }
            if positions != expected:
                complain(
                    "After the structure edits the cells read %s, not the four original positions."
                    % sorted(positions)
                )

        edit_structure()
        if missing == table_errors:
            print("composer table: names, renaming and structure editing passed")

    for action, prefix, drop in (
        ("Reply", "Re:", "Remove Quoted Text"),
        ("Forward", "Fwd:", "Do Not Forward the Original"),
    ):
        button = named("button", action)
        if button is None:
            print("No %s button in the open conversation." % action, file=sys.stderr)
            missing += 1
            continue
        press(button)
        if not wait_until(lambda: frame_starting(prefix) is not None, 20.0):
            print("%s opened no composer." % action, file=sys.stderr)
            missing += 1
            continue
        window = frame_starting(prefix)
        if table_only:
            exercise_table(window)
            if not close(window, prefix):
                complain("The table composer would not close.")
            return missing
        wait_until(lambda: named("button", "Show trimmed content", window) is not None, 10.0)
        pill = named("button", "Show trimmed content", window)
        if pill is None or named("button", drop, window) is None:
            print("The %s composer showed no folded history by name." % action, file=sys.stderr)
            missing += 1
        walk(window, ["Composer %s, folded" % action], composer_found)
        if pill is not None:
            press(pill)
            if action == "Reply":
                wait_until(lambda: named("button", "Show trimmed content", window) is None, 5.0)
            else:
                # The page reaches the bus a moment after its box does.
                def shown():
                    group = named("grouping", "Forwarded Message", window)
                    return group is not None and named("document web", "Forwarded Message", group) is not None
                if not wait_until(shown, 15.0):
                    print("The forwarded message showed no named page.", file=sys.stderr)
                    missing += 1
            walk(window, ["Composer %s, unfolded" % action], composer_found)
        if not close(window, prefix):
            print("The %s composer would not close." % action, file=sys.stderr)
            missing += 1
    unnamed = [row for row in composer_found if not row[1]]
    print("composer: %d controls in a reply and a forward, folded and unfolded, %d unnamed"
          % (len(composer_found), len(unnamed)))
    for role, _, path in unnamed:
        print("  %s" % path)
    return len(unnamed) + missing


def walk_add_account(keys):
    """Opens Add Account from the main menu and walks its first page, the
    provider tiles, then the address page behind the Other tile, into a
    list of its own. The dialog closes with Escape before the calendar
    walk.

    Reports the dialog's own line and gives back how many of its controls
    came back with no name, counting as one each page that did not open."""

    def named(role, name):
        for app in penguins()[0]:
            for node in nodes(app):
                try:
                    if node.get_role_name() == role and (node.get_name() or "").strip() == name:
                        return node
                except Exception:
                    continue
        return None

    def showing(node):
        try:
            return node.get_state_set().contains(Atspi.StateType.SHOWING)
        except Exception:
            return False

    def dialog_of(node):
        while node is not None and node.get_role_name() != "dialog":
            node = node.get_parent()
        return node

    added_found = []
    menu = named("toggle button", "Main Menu")
    if menu is None or not menu.get_action_iface().do_action(0):
        print("The main menu would not open for Add Account.", file=sys.stderr)
        return 1
    # A popover's items answer do_action without the SHOWING state.
    wait_until(lambda: named("menu item", "Add Account…") is not None, 3.0)
    item = named("menu item", "Add Account…")
    if item is None:
        print("The main menu has no Add Account item.", file=sys.stderr)
        close(keys)
        return 1
    item.get_action_iface().do_action(0)
    google = "Google, Gmail, Workspace, signs in through your browser"
    if not wait_until(lambda: (lambda n: n is not None and showing(n))(named("button", google)), 10.0):
        print("Add Account showed no provider tiles by name.", file=sys.stderr)
        return 1
    time.sleep(1.0)
    dialog = dialog_of(named("button", google))
    walk(dialog, ["Add Account, tiles"], added_found)
    other = named("button", "Other, Any server")
    missing = 0
    if other is None:
        print("Add Account has no Other tile by name.", file=sys.stderr)
        missing += 1
    else:
        other.get_action_iface().do_action(0)
        if wait_until(lambda: (lambda n: n is not None and showing(n))(named("text", "Email Address")), 10.0):
            time.sleep(1.0)
            walk(dialog, ["Add Account, Other"], added_found)
        else:
            print("The Other tile opened no address page.", file=sys.stderr)
            missing += 1
    for _ in range(3):
        keys.escape()
        time.sleep(0.4)
        if named("button", google) is None:
            break
    unnamed = [row for row in added_found if not row[1]]
    print("add account: %d controls on the tiles and the Other page, %d unnamed"
          % (len(added_found), len(unnamed)))
    for role, _, path in unnamed:
        print("  %s" % path)
    return len(unnamed) + missing


def walk_switch_jmap(keys):
    """Opens Switch to JMAP from the demo's Fastmail account menu and walks
    the dialog into a list of its own, then closes it with Escape.

    Reports the dialog's own line and gives back how many of its controls
    came back with no name, counting as one a dialog that did not open."""

    def named(role, name):
        for app in penguins()[0]:
            for node in nodes(app):
                try:
                    if node.get_role_name() == role and (node.get_name() or "").strip() == name:
                        return node
                except Exception:
                    continue
        return None

    def dialog_of(node):
        while node is not None and node.get_role_name() != "dialog":
            node = node.get_parent()
        return node

    # The menu opens only from a button the sidebar has in view, and the
    # Fastmail account sits below the fold.
    for app in penguins()[0]:
        for pane in nodes(app):
            if pane.get_role_name() == "scroll pane":
                box = pane.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
                if box.width > 0 and box.height > 0:
                    for _ in range(PAGES):
                        keys.scroll_down(box.x + box.width // 2, box.y + box.height // 2)
    time.sleep(0.5)
    options = named("toggle button", "Options for dana@fastmail.example")
    if options is None or not options.get_action_iface().do_action(0):
        print("The Fastmail account menu would not open for Switch to JMAP.", file=sys.stderr)
        return 1
    # The walk of every menu above can leave this toggle pressed, and then
    # the press closes the menu rather than opening it.
    if not wait_until(lambda: named("menu item", "Switch to JMAP…") is not None, 2.0):
        options.get_action_iface().do_action(0)
        wait_until(lambda: named("menu item", "Switch to JMAP…") is not None, 3.0)
    item = named("menu item", "Switch to JMAP…")
    if item is None:
        print("The Fastmail account menu has no Switch to JMAP item.", file=sys.stderr)
        close(keys)
        return 1
    item.get_action_iface().do_action(0)
    if not wait_until(lambda: named("password text", "API Token") is not None, 10.0):
        print("Switch to JMAP showed no API Token field by name.", file=sys.stderr)
        return 1
    time.sleep(1.0)
    switch_found = []
    walk(dialog_of(named("password text", "API Token")), ["Switch to JMAP"], switch_found)
    for _ in range(3):
        keys.escape()
        time.sleep(0.4)
        if named("password text", "API Token") is None:
            break
    unnamed = [row for row in switch_found if not row[1]]
    print("switch to jmap: %d controls, %d unnamed" % (len(switch_found), len(unnamed)))
    for role, _, path in unnamed:
        print("  %s" % path)
    return len(unnamed)


RETURN, TAB, LEFT, ALT, CONTROL, KEY_L = 0xFF0D, 0xFF09, 0xFF51, 0xFFE9, 0xFFE3, 0x6C
SHIFT = 0xFFE1
OWN_HEADINGS = [
    "Your own Google project", "Make a project", "Turn on Gmail, Calendar and Contacts",
    "Name the sign-in screen", "Publish it", "Make the key for Penguin Mail",
    "Give the file to Penguin Mail",
]
DESKTOP_KEY = ('{"installed":{"client_id":"123-abc.apps.googleusercontent.com",'
               '"project_id":"penguin-mail-4711","client_secret":"GOCSPX-abc"}}')


def find_node(role, name, showing_only=True):
    for app in penguins()[0]:
        for node in nodes(app):
            try:
                if node.get_role_name() != role or (node.get_name() or "").strip() != name:
                    continue
                if showing_only and not node.get_state_set().contains(Atspi.StateType.SHOWING):
                    continue
                return node
            except Exception:
                continue
    return None


def focused():
    """The control with the keyboard focus. A window or a panel that holds
    it says FOCUSED too, so a control a person acts on comes first."""
    holders = []
    for app in penguins()[0]:
        for node in nodes(app):
            try:
                if node.get_state_set().contains(Atspi.StateType.FOCUSED):
                    if node.get_role_name() in ACTS:
                        return node
                    holders.append(node)
            except Exception:
                continue
    return holders[0] if holders else None


def focused_name():
    node = focused()
    try:
        return (node.get_name() or "").strip() if node is not None else ""
    except Exception:
        return ""


def walk_own_project(keys):
    """Goes through the own Google project setup with the keyboard alone:
    Start, then Next on each step, the key file through the file chooser,
    then Alt+Left back to the intro, the focus on a named control on every
    page. Gives back how many problems it met, unnamed controls included."""
    import os

    problems = 0
    seen = []

    def read_page():
        for app in penguins()[0]:
            walk(app, ["own project"], seen)

    def showing_labels():
        """The last labels on screen, which are the dialog's, for a failure
        to print."""
        said = []
        for app in penguins()[0]:
            for node in nodes(app):
                try:
                    if (node.get_role_name() == "label"
                            and node.get_state_set().contains(Atspi.StateType.SHOWING)
                            and node.get_name()):
                        said.append(node.get_name())
                except Exception:
                    continue
        return said[-25:]

    def heading_shows(name):
        return wait_until(lambda: find_node("heading", name) is not None, 8.0)

    if not wait_until(lambda: find_node("button", "Start") is not None, 30):
        print("The setup did not open on its intro.", file=sys.stderr)
        return 1
    time.sleep(1.0)
    read_page()
    keys.key(RETURN)
    for index, heading in enumerate(OWN_HEADINGS[1:], start=1):
        if not heading_shows(heading):
            print("own project: no page %r" % heading, file=sys.stderr)
            return problems + 1
        time.sleep(0.6)
        read_page()
        if index == len(OWN_HEADINGS) - 1:
            break
        for _ in range(30):
            if focused_name() == "Next":
                break
            keys.key(TAB)
            time.sleep(0.15)
        if focused_name() != "Next":
            print("own project: Tab never reached Next on %r" % heading, file=sys.stderr)
            return problems + 1
        keys.key(RETURN)
    # Step 6: the key file, through GTK's own chooser.
    # A folder of the walk's own, removed when the walk ends, so a run
    # outside the sandbox leaves nothing in the home folder.
    import atexit
    import shutil
    import tempfile
    folder = tempfile.mkdtemp(prefix="penguin-a11y-")
    atexit.register(shutil.rmtree, folder, True)
    path = os.path.join(folder, "client_secret_123.json")
    with open(path, "w") as out:
        out.write(DESKTOP_KEY)
    if focused_name() != "Choose File…":
        print("own project: step 6 opened with the focus on %r" % focused_name(), file=sys.stderr)
        problems += 1
    keys.key(RETURN)
    if not wait_until(lambda: find_node("button", "Open") is not None, 10):
        print("own project: Choose File… opened no chooser", file=sys.stderr)
        return problems + 1
    time.sleep(0.8)
    keys.key(KEY_L, held=(CONTROL,))
    time.sleep(0.6)
    entry = None
    for app in penguins()[0]:
        for node in nodes(app):
            try:
                if (node.get_role_name() == "text"
                        and node.get_state_set().contains(Atspi.StateType.SHOWING)
                        and node.get_state_set().contains(Atspi.StateType.EDITABLE)
                        and node.get_state_set().contains(Atspi.StateType.FOCUSED)):
                    entry = node
            except Exception:
                continue
    if entry is None:
        print("own project: the chooser took no typed path", file=sys.stderr)
        return problems + 1
    Atspi.EditableText.set_text_contents(entry, path)
    time.sleep(0.4)
    find_node("button", "Open").get_action_iface().do_action(0)
    # GTK 4.22 crashes the app when it is asked for the child of something
    # in a window that is closing (GetChildAtIndex, with no path to answer),
    # and find_node asks that of the whole tree. Let the chooser go first.
    time.sleep(2)
    if not wait_until(lambda: find_node("label", "Ready: Penguin Mail project") is not None, 10):
        # A chooser still open never took the path; a closed one handed the
        # app a file, and the focus says where the app went with it.
        print("own project: the key file was not taken; chooser open: %s, focus on %r"
              % (find_node("button", "Open") is not None, focused_name()), file=sys.stderr)
        # The app says on the page why it refused a file. With no such line
        # the chooser closed without handing one over.
        print("own project: the page says %r" % showing_labels(), file=sys.stderr)
        return problems + 1
    # The chooser was a window of its own; the display has no window
    # manager to hand the focus back to the main window once it closed.
    keys.focus_largest()
    time.sleep(0.6)
    if focused_name() != "Sign in with Google":
        print("own project: after the file the focus is on %r" % focused_name(), file=sys.stderr)
        problems += 1
    read_page()
    # Back to the intro, one page at a time, never losing the focus.
    for heading in reversed(OWN_HEADINGS[:-1]):
        keys.key(LEFT, held=(ALT,))
        if not heading_shows(heading):
            print("own project: Alt+Left did not reach %r" % heading, file=sys.stderr)
            return problems + 1
        time.sleep(0.6)
        if not focused_name():
            print("own project: no named focus on %r" % heading, file=sys.stderr)
            problems += 1
    unnamed = sorted({row[2] for row in seen if not row[1]})
    print("own project: %d controls, %d unnamed" % (len(seen), len(unnamed)))
    for path_seen in unnamed:
        print("  %s" % path_seen)
    return problems + len(unnamed)


calendar_unnamed = conversation_unnamed = composer_unnamed = added_unnamed = switch_unnamed = 0
own_problems = 0
if sys.argv[1:] == ["--own-project"]:
    own_problems = walk_own_project(Input())
if sys.argv[1:] == ["--own-denied"]:
    # A sign-in through the person's project that Google turned down
    # offers the step that fixes it, by name, and the button goes there.
    if not wait_until(lambda: find_node("button", "Go to Step 4") is not None, 30):
        sys.exit("The failed sign-in offered no Go to Step 4.")
    find_node("button", "Go to Step 4").get_action_iface().do_action(0)
    if not wait_until(lambda: find_node("heading", "Publish it") is not None, 8):
        sys.exit("Go to Step 4 did not open Publish it.")
if sys.argv[1:] == ["--calendar-page"]:
    # The demo opens Add Account on its calendar page a moment after the
    # window has settled. A dialog that never opened has no unnamed
    # control either, so the walk fails aloud when the page is not there.
    def page_read():
        controls()
        return any(row[0] == "text" and row[1] == "User Name" for row in found)

    if not wait_until(page_read, 20):
        sys.exit("Add Account did not open on its calendar page.")
    print("calendar page: " + ", ".join(sorted({row[1] for row in found if row[1]})[:12]))
if sys.argv[1:2] == ["--shown"]:
    # A stage the demo opens on its own: a page, a sheet or a banner. The
    # walk waits for the control named in the arguments (role, then
    # name), and fails aloud when it never comes, since a stage that did
    # not open has no unnamed control either.
    want_role, want_name = sys.argv[2], sys.argv[3]

    def stage_read():
        controls()
        return any(row[0] == want_role and row[1] == want_name for row in found)

    if not wait_until(stage_read, 30):
        sys.exit("The demo did not show %s %r." % (want_role, want_name))
if sys.argv[1:] == ["--composer-table"]:
    conversation_unnamed = walk_conversation(Input())
    composer_unnamed = walk_composer(table_only=True)
if sys.argv[1:] == ["--menus"]:
    conversation_unnamed = walk_conversation(Input())
    composer_unnamed = walk_composer()
    # Out of the search, if the conversation walk opened one, so the menu
    # walk sees every thread.
    keys = Input()
    keys.focus_largest()
    keys.escape()
    time.sleep(0.5)
    open_menus()
    switch_unnamed = walk_switch_jmap(Input())
    added_unnamed = walk_add_account(Input())
    calendar_unnamed = walk_calendar(Input())

unnamed = [row for row in found if not row[1]]
print("%d controls, %d named, %d unnamed" % (len(found), len(found) - len(unnamed), len(unnamed)))
for role, _, path in unnamed:
    print("  %s" % path)
sys.exit(1 if (unnamed or calendar_unnamed or conversation_unnamed or composer_unnamed or added_unnamed
             or switch_unnamed or own_problems) else 0)
PYTHON

if [ "$here" = --here ]; then
    exec python3 "$walk"
fi

if [ -n "$here" ]; then
    echo "a11y-names.sh takes --here or nothing" >&2
    exit 2
fi

for tool in Xvfb xvfb-run dbus-run-session python3; do
    if ! command -v "$tool" >/dev/null; then
        echo "a11y-names.sh needs $tool; see the comment at the top" >&2
        exit 2
    fi
done
. scripts/at-spi.sh
find_at_spi a11y-names.sh

cargo build --quiet -p mailrs

# The demo store, so the run touches no account and no real mail. Its own
# home and runtime directory keep the settings of the copy you use out of
# it, and a memory backend keeps this run's out of yours.
sandbox=$(mktemp -d)
trap 'rm -f "$walk"; take_down; rm -rf "$sandbox"' EXIT

# The registry forks and leaves the pid it was started under behind, so
# killing that pid kills nothing and an orphan lives on against a display
# that has gone. Everything this run started inherited the sandbox path
# and nothing else on the machine carries it, which is what says who to
# take down without reaching the daemons of the desktop you are sitting
# at.
take_down() {
    for proc in /proc/[0-9]*; do
        pid=${proc#/proc/}
        [ "$pid" = "$$" ] && continue
        if tr '\0' '\n' 2>/dev/null <"$proc/environ" |
            grep -qxF "XDG_RUNTIME_DIR=$sandbox/run"; then
            # One that ended since the list was read fails no run.
            kill "$pid" 2>/dev/null || true
        fi
    done
}
export HOME="$sandbox/home"
export XDG_RUNTIME_DIR="$sandbox/run"
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
# A GnuPG home of the run's own. With only HOME moved, gpg still takes
# $HOME/.gnupg for the default home and talks to the agent already running
# for the person's own keys, so a secret key the run imports would land in
# their keyring. A home by another name gets an agent of its own.
export GNUPGHOME="$sandbox/gnupg"
mkdir -m 700 "$GNUPGHOME"
export GSETTINGS_BACKEND=memory
export PENGUIN_MAIL_LOCALE_DIR="$PWD/target/locale"
# Run from a Wayland desktop, GDK_BACKEND=wayland would keep GTK off the
# hidden X display, and the demo would end before it reached the bus.
export GDK_BACKEND=x11
unset WAYLAND_DISPLAY

app=$PWD/target/debug/penguin-mail

# WebKit runs its helpers, including the proxy that carries the
# accessibility bus into a page, inside bubblewrap. An unprivileged
# container, which is what CI runs in, cannot make the namespaces that
# needs, and WebKit then aborts the app the moment the walk opens a
# conversation. There, and only there, the demo runs without WebKit's
# sandbox: it shows its own sample mail with remote images blocked.
webkit=
if ! bwrap --ro-bind / / true 2>/dev/null; then
    echo "bubblewrap cannot start here, so the demo runs without WebKit's sandbox" >&2
    webkit=WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
fi
# New events start on the demo's Google Workspace calendar, whose editor
# has the Type row the walk opens. The demo's first account plays a
# personal Gmail one, which makes events alone.
export MAILRS_SETTINGS="$sandbox/settings.toml"
inside="
$launcher --launch-immediately &
sleep 1
$registry &
sleep 1
# Starts the demo with \$1 in its environment and walks it as the other arguments say.
walk_demo() {
    # Each start gets fresh settings: the calendar walk leaves the app in
    # the calendar space, where the mail window and its banner do not show.
    # \$WALK_SPACE, when set, names the space the app starts in.
    printf 'last_calendar_account = \"dana@fernwood.example\"\n' >$sandbox/settings.toml
    if [ -n \"\${WALK_SPACE:-}\" ]; then
        printf 'space = \"%s\"\n' \"\$WALK_SPACE\" >>$sandbox/settings.toml
    fi
    env $webkit \$1 $app --demo >$sandbox/app.log 2>&1 &
    window=\$!
    python3 $walk \"\${@:2}\"
    status=\$?
    kill \$window 2>/dev/null
    wait \$window 2>/dev/null
    return \$status
}
# The demo's calendar account shows only when asked for. The walk asks, so
# the button on its heading in the calendar's sidebar is read with the
# rest. The page that adds a calendar without mail sits behind a row, and
# a row answers no AT-SPI action; the demo opens Add Account on that page
# when asked, as it does for the screenshots, so a second start reads it.
walk_demo MAILRS_DEMO_CALENDAR_ACCOUNT=1 --menus && WALK_SPACE=calendar walk_demo MAILRS_DEMO_ADD_ACCOUNT=calendar --calendar-page \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=exchange --shown 'button' 'Sign In' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=routes --shown 'list item' 'Use the Google account on this computer' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=consent --shown 'button' 'Continue to Google' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=gmail-password-filled --shown 'link' 'Open App passwords' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=gmail-password-help --shown 'button' 'Use another way to sign in' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=gmail-password-refused --shown 'button' 'Open App passwords' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=goa-use --shown 'button' 'Use This Account' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=goa-add --shown 'button' 'Open Online Accounts' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=goa-waiting --shown 'button' 'Other ways to sign in' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=goa-other --shown 'button' 'Use It' \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=goa-snap --shown 'button' 'Copy' \
    && walk_demo 'MAILRS_DEMO_ADD_ACCOUNT=own-intro GDK_DEBUG=no-portals' --own-project \
    && walk_demo MAILRS_DEMO_ADD_ACCOUNT=own-denied --own-denied \
    && walk_demo MAILRS_DEMO_CALENDAR_ACCOUNT=1 --composer-table
status=\$?
# A failed run says why the app did what it did: a crash or a warning in
# its log is often the whole answer, and CI keeps nothing else.
if [ \$status -ne 0 ]; then
    echo '--- the end of the app log ---' >&2
    tail -n 60 $sandbox/app.log >&2
fi
exit \$status
"
xvfb-run -a --server-args="-screen 0 1400x900x24" \
    dbus-run-session -- bash -c "$inside"
