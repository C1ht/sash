#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
#
# A stand-in for xdg-desktop-portal's Settings interface, for the GTK theme probe
# (docs/gtk-theme-investigation.md, step 1). It serves org.freedesktop.portal.Desktop on
# whatever bus DBUS_SESSION_BUS_ADDRESS names: run-probe.sh points it at a private
# dbus-daemon, never the session bus.
#
# Answers org.gnome.desktop.interface gtk-theme and font-name,
# org.gnome.desktop.wm.preferences button-layout, and org.freedesktop.appearance
# color-scheme, as sash-shell's backend does. Arguments: the theme name and the
# color-scheme (1 dark, 2 light), then optionally an icon-theme. A line "set NAMESPACE KEY VALUE" on stdin
# changes a string value and emits SettingChanged.
import sys

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

XML = """
<node>
  <interface name="org.freedesktop.portal.Settings">
    <method name="ReadAll">
      <arg type="as" name="namespaces" direction="in"/>
      <arg type="a{sa{sv}}" name="value" direction="out"/>
    </method>
    <method name="Read">
      <arg type="s" name="namespace" direction="in"/>
      <arg type="s" name="key" direction="in"/>
      <arg type="v" name="value" direction="out"/>
    </method>
    <method name="ReadOne">
      <arg type="s" name="namespace" direction="in"/>
      <arg type="s" name="key" direction="in"/>
      <arg type="v" name="value" direction="out"/>
    </method>
    <signal name="SettingChanged">
      <arg type="s" name="namespace"/>
      <arg type="s" name="key"/>
      <arg type="v" name="value"/>
    </signal>
    <property name="version" type="u" access="read"/>
  </interface>
</node>
"""

SETTINGS = {
    "org.gnome.desktop.interface": {
        "gtk-theme": GLib.Variant("s", sys.argv[1] if len(sys.argv) > 1 else "Sash-dark"),
        "font-name": GLib.Variant("s", "DM Sans 9.75"),
    },
    "org.gnome.desktop.wm.preferences": {
        "button-layout": GLib.Variant("s", "close,maximize,minimize:"),
    },
    "org.freedesktop.appearance": {
        "color-scheme": GLib.Variant("u", int(sys.argv[2]) if len(sys.argv) > 2 else 1),
    },
}
if len(sys.argv) > 3 and sys.argv[3]:
    SETTINGS["org.gnome.desktop.interface"]["icon-theme"] = GLib.Variant("s", sys.argv[3])
calls = []


def matches(pattern, namespace):
    if pattern == "":
        return True
    if pattern.endswith("*"):
        return namespace.startswith(pattern[:-1])
    return pattern == namespace


def on_call(conn, sender, path, iface, method, params, invocation):
    if method == "ReadAll":
        (patterns,) = params.unpack()
        calls.append(("ReadAll", tuple(patterns)))
        out = {
            ns: {k: v for k, v in keys.items()}
            for ns, keys in SETTINGS.items()
            if not patterns or any(matches(p, ns) for p in patterns)
        }
        invocation.return_value(GLib.Variant("(a{sa{sv}})", (out,)))
    elif method in ("Read", "ReadOne"):
        ns, key = params.unpack()
        calls.append((method, ns, key))
        value = SETTINGS.get(ns, {}).get(key)
        if value is None:
            invocation.return_dbus_error(
                "org.freedesktop.portal.Error.NotFound", "Requested setting not found"
            )
        elif method == "Read":
            invocation.return_value(GLib.Variant("(v)", (GLib.Variant("v", value),)))
        else:
            invocation.return_value(GLib.Variant("(v)", (value,)))
    print("portal call:", calls[-1], flush=True)


def on_get(conn, sender, path, iface, prop):
    return GLib.Variant("u", 2)


def on_stdin(channel, condition, conn):
    line = channel.readline()
    if not line:
        return False
    parts = line.split(maxsplit=3)
    if len(parts) == 4 and parts[0] == "set":
        _, ns, key, value = parts
        value = GLib.Variant("s", value.strip())
        SETTINGS.setdefault(ns, {})[key] = value
        conn.emit_signal(
            None,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "SettingChanged",
            GLib.Variant("(ssv)", (ns, key, value)),
        )
        conn.flush_sync(None)
        print("portal: SettingChanged", ns, key, flush=True)
    return True


def main():
    loop = GLib.MainLoop()
    conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    info = Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0]
    conn.register_object("/org/freedesktop/portal/desktop", info, on_call, on_get, None)

    def acquired(*_):
        print("portal: ready", flush=True)

    Gio.bus_own_name_on_connection(
        conn, "org.freedesktop.portal.Desktop", Gio.BusNameOwnerFlags.NONE, acquired, None
    )
    channel = GLib.IOChannel.unix_new(sys.stdin.fileno())
    GLib.io_add_watch(channel, GLib.IO_IN | GLib.IO_HUP, on_stdin, conn)
    loop.run()


if __name__ == "__main__":
    main()
