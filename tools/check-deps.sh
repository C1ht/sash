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
    "sash-ui@v$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)" # the workspace's version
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
    # Accessibility (owner, 2026-12-20): AccessKit, AT-SPI and the zbus stack they run on.
    accesskit_atspi_common@v0.21.2
    accesskit_consumer@v0.39.3
    accesskit_unix@v0.24.2
    accesskit@v0.25.2
    async-broadcast@v0.7.2
    async-channel@v2.5.0
    async-executor@v1.14.1
    async-io@v2.6.0
    async-lock@v3.5.0
    async-process@v2.6.0
    async-recursion@v1.2.0
    async-signal@v0.2.15
    async-task@v4.8.0
    async-trait@v0.1.92
    atomic-waker@v1.1.2
    atspi-common@v0.13.0
    atspi-proxies@v0.13.0
    atspi@v0.29.0
    blocking@v1.7.0
    concurrent-queue@v2.5.0
    crossbeam-utils@v0.8.23
    endi@v1.1.1
    enumflags2_derive@v0.7.12
    enumflags2@v0.7.12
    event-listener-strategy@v0.5.4
    event-listener@v5.4.2
    foldhash@v0.2.0
    futures-core@v0.3.34
    futures-io@v0.3.34
    futures-lite@v2.7.0
    futures-macro@v0.3.34
    futures-task@v0.3.34
    futures-util@v0.3.34
    hex@v0.4.3
    ordered-stream@v0.2.0
    parking@v2.2.1
    phf_generator@v0.14.0
    phf_macros@v0.14.0
    phf_shared@v0.14.0
    phf@v0.14.0
    piper@v0.2.5
    proc-macro-crate@v3.5.0
    serde_core@v1.0.229
    serde_derive@v1.0.229
    serde_repr@v0.1.21
    serde@v1.0.229
    signal-hook-registry@v1.4.9
    static_assertions@v1.1.0
    toml_datetime@v1.1.2+spec-1.1.0
    toml_edit@v0.25.17+spec-1.1.0
    toml_parser@v1.1.5+spec-1.1.0
    uuid@v1.29.3
    winnow@v1.0.4
    zbus-lockstep-macros@v0.5.2
    zbus-lockstep@v0.5.2
    zbus_macros@v5.19.0
    zbus_names@v4.3.5
    zbus@v5.19.0
    zbus_xml@v5.2.1
    zcheapstr@v1.4.0
    zvariant_derive@v5.15.1
    zvariant_utils@v4.2.0
    zvariant@v5.15.1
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
# (screen sharing, owner 2026-12-17): only sash-shell; sash-wm never connects. The
# keyring dialog's cryptography (owner, 2026-12-22): only sash-shell.
for crate in sash-shell sash-settings sash-files sash-software sash-text-editor sash-gallery sash-system-monitor sash-calculator sash-calendar sash-terminal sash-dm zbus zbus_names zvariant async-io async-executor pipewire pipewire-sys libspa libspa-sys aes cbc crypto-bigint alacritty_terminal vte; do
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
if ! grep -q '^crypto-bigint@' <<< "$shell_tree"; then
    echo "FAIL: control: sash-shell has no crypto-bigint, the keyring check is stale"
    failed=1
fi
# sash-dm runs as root and takes passwords (owner, 2026-12-23): its whole normal and build
# tree is this list; anything more fails here until the owner approved it.
dm_only=$(tree sash-dm normal,build | sed 's/@.*//' | LC_ALL=C sort | tr '\n' ' ')
if [ "$dm_only" != "bitflags cfg-if cfg_aliases libc nix sash-dm " ]; then
    echo "FAIL: sash-dm's tree changed: $dm_only"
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
if grep -E '^cargo build' tools/vm/build-iso.sh | grep -vqE -- '-p (sash-wm|sash-shell|sash-settings|sash-files|sash-software|sash-text-editor|sash-gallery|sash-system-monitor|sash-calculator|sash-calendar|sash-terminal|sash-dm)( |$)'; then
    echo "FAIL: tools/vm/build-iso.sh has a cargo build that is not -p of one package"
    failed=1
fi
if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo "ok: sash-wm's normal and build tree holds no sash-ui and none of its ${#CLIENT_ONLY[@]} client-only crates, no sash-shell, no sash-files, no sash-software, no sash-text-editor, no sash-gallery, no sash-system-monitor, no sash-dm, no zbus and no pipewire; sash-ui does not depend on sash-wm; sash-dm depends on libc and nix only"
