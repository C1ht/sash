#!/usr/bin/python3
# SPDX-License-Identifier: Apache-2.0
#
# Runs in the test guest only (desktop.py, step 6): a made-up tray item. Either a raw
# org.kde.StatusNotifierItem through Gio (no GTK), registered by its bus name, whose
# icon is a plain magenta square (easy to find in a screendump) and which writes the
# calls it gets to LOG ("token <length>", "activate"); or, with "ayatana", an
# AppIndicator (libayatana-appindicator, the library most apps use), which registers
# by object path. Each writes its own process id first (to PIDFILE), so the scenario
# stops exactly the processes it started.
# Usage: tray-item.py raw PIDFILE LOG | tray-item.py ayatana PIDFILE LOG
# (the AppIndicator writes "chosen" to LOG when its menu entry is chosen)

import os
import sys

import gi
from gi.repository import Gio, GLib

XML = """<node><interface name="org.kde.StatusNotifierItem">
<property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/>
<property name="Category" type="s" access="read"/>
<property name="Status" type="s" access="read"/>
<property name="IconName" type="s" access="read"/>
<property name="IconPixmap" type="a(iiay)" access="read"/>
<property name="ItemIsMenu" type="b" access="read"/>
<method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
<method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
<method name="ProvideXdgActivationToken"><arg type="s" direction="in"/></method>
<signal name="NewStatus"><arg type="s"/></signal>
</interface></node>"""


def raw(log):
    side = 32
    pixmap = GLib.Variant("a(iiay)", [(side, side, bytes([255, 255, 0, 255]) * (side * side))])
    props = {
        "Id": GLib.Variant("s", "example"),
        "Title": GLib.Variant("s", "Example"),
        "Category": GLib.Variant("s", "ApplicationStatus"),
        "Status": GLib.Variant("s", "Active"),
        "IconName": GLib.Variant("s", ""),
        "IconPixmap": pixmap,
        "ItemIsMenu": GLib.Variant("b", False),
    }

    def note(line):
        with open(log, "a") as f:
            f.write(line + "\n")

    def call(conn, sender, path, iface, method, args, invocation):
        if method == "ProvideXdgActivationToken":
            note(f"token {len(args.unpack()[0])}")
        elif method == "Activate":
            note("activate")
        invocation.return_value(None)

    def get(conn, sender, path, iface, name):
        return props[name]

    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    bus.register_object("/StatusNotifierItem", node.interfaces[0], call, get, None)
    bus.call_sync("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                  "org.kde.StatusNotifierWatcher", "RegisterStatusNotifierItem",
                  GLib.Variant("(s)", (bus.get_unique_name(),)), None,
                  Gio.DBusCallFlags.NONE, 5000, None)
    note("registered")
    GLib.MainLoop().run()


def ayatana(log):
    gi.require_version("Gtk", "3.0")
    gi.require_version("AyatanaAppIndicator3", "0.1")
    from gi.repository import AyatanaAppIndicator3 as AppIndicator
    from gi.repository import Gtk

    indicator = AppIndicator.Indicator.new(
        "example-indicator", "dialog-information",
        AppIndicator.IndicatorCategory.APPLICATION_STATUS)
    indicator.set_status(AppIndicator.IndicatorStatus.ACTIVE)
    menu = Gtk.Menu()
    entry = Gtk.MenuItem(label="_Example")
    entry.set_use_underline(True)

    def chosen(_item):
        with open(log, "a") as f:
            f.write("chosen\n")

    entry.connect("activate", chosen)
    menu.append(entry)
    menu.show_all()
    indicator.set_menu(menu)
    Gtk.main()


with open(sys.argv[2], "w") as f:
    f.write(f"{os.getpid()}\n")
if sys.argv[1] == "raw":
    raw(sys.argv[3])
else:
    ayatana(sys.argv[3])
