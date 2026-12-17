#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
#
# The GTK side of the theme probe (docs/gtk-theme-investigation.md, step 1). Run only by
# run-probe.sh, on the headless harness's Wayland socket, with a throwaway HOME and XDG
# folders, GSettings in memory and a private bus: nothing reaches the owner's display,
# dconf or session bus.
#
# Usage: probe.py GTK_MAJOR SECONDS [CSS_FILE...]
# Prints the GtkSettings values the theme depends on (at start and on every change),
# the CSS parse errors of each CSS_FILE, and opens two windows: "plain" (GTK's own
# title bar, or Sash's bar if the compositor offers server-side decorations) and
# "headerbar" (a custom title bar: always drawn by GTK).
import os
import sys

major = sys.argv[1]
seconds = int(sys.argv[2])
css_files = sys.argv[3:]

import gi  # noqa: E402

gi.require_version("Gtk", f"{major}.0")
gi.require_version("Gdk", f"{major}.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

if major == "3":
    Gtk.init(None)
else:
    Gtk.init()

settings = Gtk.Settings.get_default()
KEYS = [
    "gtk-theme-name",
    "gtk-decoration-layout",
    "gtk-font-name",
    "gtk-application-prefer-dark-theme",
]
if major == "4":
    for extra in ("gtk-interface-color-scheme", "gtk-accent-color"):
        if settings.find_property(extra) is not None:
            KEYS.append(extra)


def show(prefix):
    for key in KEYS:
        print(f"gtk{major} {prefix} {key} = {settings.get_property(key)!r}", flush=True)


show("start")
for key in KEYS:
    settings.connect(
        f"notify::{key}",
        lambda s, p: print(f"gtk{major} changed {p.name} = {s.get_property(p.name)!r}", flush=True),
    )

for path in css_files:
    provider = Gtk.CssProvider()
    errors = []

    def on_error(_provider, section, error, errors=errors):
        loc = section.get_start_location() if major == "4" else None
        where = f"line {loc.lines + 1}" if loc else f"line {section.get_start_line() + 1}"
        errors.append(f"{where}: {error.message}")

    provider.connect("parsing-error", on_error)
    try:
        provider.load_from_path(path)
    except GLib.Error as e:
        errors.append(str(e))
    print(f"gtk{major} css {path}: {len(errors)} errors", flush=True)
    for e in errors:
        print(f"gtk{major} css error {path}: {e}", flush=True)

# PROBE_EXTRA_CSS: CSS applied on top of the theme (to try a change before making it).
extra = os.environ.get("PROBE_EXTRA_CSS")
if extra:
    provider = Gtk.CssProvider()
    if major == "3":
        provider.load_from_data(extra.encode())
        Gtk.StyleContext.add_provider_for_screen(
            Gdk.Screen.get_default(),
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
    else:
        provider.load_from_string(extra)
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(),
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
        )

windows = []
for name, header in (("plain", False), ("headerbar", True)):
    w = Gtk.Window()
    w.set_title(f"probe {name}")
    w.set_default_size(420, 160)
    if header:
        bar = Gtk.HeaderBar()
        if major == "3":
            bar.set_show_close_button(True)
            bar.set_title(f"probe {name}")
        w.set_titlebar(bar)
    label = Gtk.Label(label=name)
    if major == "3":
        w.add(label)
        w.show_all()
    else:
        w.set_child(label)
        w.present()
    windows.append(w)



def heights(widget, depth=0):
    """The header bar's widgets and their heights (GTK 3), to check the bar's metrics."""
    name = type(widget).__name__
    node = widget.get_style_context().get_path().to_string().split(" ")[-1]
    a = widget.get_allocation()
    ctx = widget.get_style_context()
    state = ctx.get_state()
    edges = [
        (n, getattr(ctx, f"get_{n}")(state))
        for n in ("margin", "border", "padding")
    ]
    sides = " ".join(f"{n} {b.top},{b.right},{b.bottom},{b.left}" for n, b in edges)
    print(f"gtk{major} size {'  ' * depth}{name} {node} {a.width}x{a.height} {sides}", flush=True)
    if isinstance(widget, Gtk.Container):
        # Internal children too (the title and the button boxes).
        widget.forall(lambda child: heights(child, depth + 1))


def report():
    for w in windows:
        bar = w.get_titlebar()
        if bar is not None and major == "3":
            heights(bar)
    return False


loop = GLib.MainLoop()
GLib.timeout_add_seconds(2, report)
GLib.timeout_add_seconds(seconds, loop.quit)
loop.run()
show("end")
