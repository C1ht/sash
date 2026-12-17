#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Crate boundaries (owner, M17; zbus, 2026-12-12): sash-wm never depends on sash-ui as a normal or build
# dependency (a dev-dependency used by tests only is allowed); sash-ui never depends on
# sash-wm; sash-text and sash-theme (owner, M18b) are the only crates they share.
#
# CLIENT_ONLY lists the crates (name@version) only sash-ui's normal and build tree brings
# in, i.e. what sash-wm does not use already. None of them may be in sash-wm's normal
# and build tree. Every crate of sash-ui's tree must be either in sash-wm's tree or on
# the list, so a new sash-ui dependency fails here until it is classified.
# Run by tools/check-release.sh and tools/check-all.sh. Usage: tools/check-deps.sh

set -euo pipefail
cd "$(dirname "$0")/.."

CLIENT_ONLY=(
    sash-ui@v0.1.0
    smithay-client-toolkit@v0.21.1
    calloop-wayland-source@v0.4.1
    wayland-protocols-experimental@v20251230.0.3
    tiny-skia@v0.12.0
    tiny-skia-path@v0.12.0
    resvg@v0.49.0
    usvg@v0.49.0
    roxmltree@v0.21.2
    svgtypes@v0.16.2
    simplecss@v0.2.2
    kurbo@v0.13.1
    polycool@v0.4.0
    float-cmp@v0.9.0
    data-url@v0.3.2
    imagesize@v0.15.0
    rgb@v0.8.53
    siphasher@v1.0.4
    pico-args@v0.5.0
    strict-num@v0.1.1
    arrayref@v0.3.9
    arrayvec@v0.7.8
    # JPEG wallpapers (owner, 2026-12-12).
    zune-jpeg@v0.5.15
    zune-core@v0.5.4
)

tree() {
    cargo tree --locked -p "$1" -e "$2" --prefix none --format '{p}' | awk '{print $1 "@" $2}' | sort -u
}
wm=$(tree sash-wm normal,build)
ui=$(tree sash-ui normal,build)
ui_all=$(tree sash-ui normal,build,dev)

failed=0
for crate in "${CLIENT_ONLY[@]}"; do
    if grep -qxF -- "$crate" <<< "$wm"; then
        echo "FAIL: sash-wm's normal or build tree contains the client-only crate $crate"
        failed=1
    fi
done
while read -r crate; do
    if ! grep -qxF -- "$crate" <<< "$wm" && ! printf '%s\n' "${CLIENT_ONLY[@]}" | grep -qxF -- "$crate"; then
        echo "FAIL: $crate is in sash-ui's tree but neither in sash-wm's nor in CLIENT_ONLY (classify it)"
        failed=1
    fi
done <<< "$ui"
if grep -q '^sash-wm@' <<< "$ui_all"; then
    echo "FAIL: sash-ui depends on sash-wm"
    failed=1
fi
# D-Bus (CLAUDE.md, "Wallpapers and D-Bus"): only sash-shell and sash-settings connect;
# sash-wm's normal and build tree holds neither them nor zbus or its runtime. PipeWire
# (screen sharing, owner 2026-12-17): only sash-shell; sash-wm never connects.
for crate in sash-shell sash-settings sash-files sash-software sash-text-editor sash-gallery sash-system-monitor sash-calculator zbus zbus_names zvariant async-io async-executor pipewire pipewire-sys libspa libspa-sys; do
    if grep -q "^$crate@" <<< "$wm"; then
        echo "FAIL: sash-wm's normal or build tree contains $crate"
        failed=1
    fi
done
# Control: zbus is in sash-shell's tree, so the check above is not vacuous.
# (Each tree is read whole first: under pipefail, grep -q stopping at the first match
# could end the pipe early and fail the check by chance.)
shell_tree=$(tree sash-shell normal,build)
if ! grep -q '^zbus@' <<< "$shell_tree"; then
    echo "FAIL: control: sash-shell has no zbus, the D-Bus check is stale"
    failed=1
fi
if ! grep -q '^pipewire@' <<< "$shell_tree"; then
    echo "FAIL: control: sash-shell has no pipewire, the PipeWire check is stale"
    failed=1
fi
# Control: the dev-dependency is there, so the edge check above is not vacuous.
wm_dev=$(tree sash-wm normal,build,dev)
if ! grep -q '^sash-ui@' <<< "$wm_dev"; then
    echo "FAIL: control: sash-wm has no sash-ui dev-dependency, the check is stale"
    failed=1
fi
# The shipped binaries (the trixie build) are each built with -p and one package (the
# shell and Settings since the usable desktop step, Files since F1, Software since W1): sash-wm with -p sash-wm, the
# configuration this check covers; a workspace build would unify features with sash-ui's.
if grep -E '^cargo build' tools/vm/build-iso.sh | grep -vqE -- '-p (sash-wm|sash-shell|sash-settings|sash-files|sash-software|sash-text-editor|sash-gallery|sash-system-monitor|sash-calculator)( |$)'; then
    echo "FAIL: tools/vm/build-iso.sh has a cargo build that is not -p of one package"
    failed=1
fi
if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo "ok: sash-wm's normal and build tree holds no sash-ui and none of its ${#CLIENT_ONLY[@]} client-only crates, no sash-shell, no sash-files, no sash-software, no sash-text-editor, no sash-gallery, no sash-system-monitor, no zbus and no pipewire; sash-ui does not depend on sash-wm"
