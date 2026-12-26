# shellcheck shell=bash
# SPDX-License-Identifier: Apache-2.0
#
# run-probe.sh's cases for Sash's icon theme (owner, 2026-12-25; docs/plan.md, "The window
# buttons' icon theme"): what GTK 3, GTK 4 and libadwaita read, which file each window
# button comes from, and that every other icon is still Adwaita's. Run it so:
#   PROBE_CASES=tools/gtk-theme/icon-cases.sh tools/gtk-theme/run-probe.sh OUT_DIR
# Sourced by run-probe.sh (run_case, fd 7 to the stand-in portal, $home).
icons() { echo "set org.gnome.desktop.interface icon-theme $1" >&7; sleep 0.3; }
# A theme the user picked: one icon of its own, the rest from Adwaita.
picked="$home/data/icons/Picked"
mkdir -p "$picked/symbolic/ui"
sed -e 's/^Name=.*/Name=Picked/' "$home/data/icons/Sash/index.theme" > "$picked/index.theme"
echo '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M4 4H12V12H4Z"/></svg>' \
    > "$picked/symbolic/ui/folder-symbolic.svg"
for major in 3 4 adw; do
    run_case "icons-$major-silent" "$major" 2 PROBE_ICONS=1 GTK_USE_PORTAL=1 GDK_DEBUG=portals
done
icons Sash
for major in 3 4 adw; do
    run_case "icons-$major-sash" "$major" 3 PROBE_ICONS=1 GTK_USE_PORTAL=1 GDK_DEBUG=portals
done
# A name nobody installed: GTK 3 falls back to Adwaita, GTK 4 to nothing (so the shell never
# names a theme that is not there).
icons NotInstalled
for major in 3 4 adw; do
    run_case "icons-$major-missing" "$major" 2 PROBE_ICONS=1 GTK_USE_PORTAL=1 GDK_DEBUG=portals
done
# Live, as Settings' picker changes it, and back.
icons Sash
(sleep 2; icons Picked; sleep 2; icons Sash) &
run_case icons-adw-live adw 7 PROBE_ICONS=1 GTK_USE_PORTAL=1 GDK_DEBUG=portals
# Still open when run-probe.sh stops the harness, so its window is written as a picture.
run_case icons-adw-picture adw 8 PROBE_ICONS=1 GTK_USE_PORTAL=1 GDK_DEBUG=portals &
sleep 5
