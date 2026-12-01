#!/usr/bin/env python3
"""A stand-in org.freedesktop.Notifications for tests on a private bus.

It accepts every notification except one titled "reject", which it
answers with an error, and clicks the first button of one titled
"accept" half a second later."""
import sys
from gi.repository import Gio, GLib

XML = """<node><interface name="org.freedesktop.Notifications">
<method name="Notify">
 <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
 <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
 <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/>
</method>
<method name="CloseNotification"><arg type="u" direction="in"/></method>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
</interface></node>"""
counter = [0]
PATH = "/org/freedesktop/Notifications"
IFACE = "org.freedesktop.Notifications"


def call(conn, _sender, _path, _iface, method, params, invocation):
    if method == "CloseNotification":
        invocation.return_value(None)
        return
    summary, actions = params.unpack()[3], params.unpack()[5]
    if summary == "reject":
        invocation.return_dbus_error(
            "org.gtk.Notifications.Error.InvalidApp", "The app could not be found")
        return
    counter[0] += 1
    number = counter[0]
    invocation.return_value(GLib.Variant("(u)", (number,)))
    if summary == "accept" and actions:
        GLib.timeout_add(500, lambda: conn.emit_signal(
            None, PATH, IFACE, "ActionInvoked", GLib.Variant("(us)", (number, actions[0]))) and False)


def acquired(conn, _name):
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    conn.register_object(PATH, node.interfaces[0], call, None, None)
    print("ready", flush=True)


Gio.bus_own_name(Gio.BusType.SESSION, IFACE, Gio.BusNameOwnerFlags.NONE, acquired, None, lambda *a: sys.exit(1))
GLib.MainLoop().run()
