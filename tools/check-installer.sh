#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# tools/get-sash.sh trusts the committed public key and no other, and holds no address.
# Usage: tools/check-installer.sh   (reads files only)
set -euo pipefail
. "$(dirname "$0")/release-common.sh"
script=$ROOT/tools/get-sash.sh
bash -n "$script"
[ "$(grep -xE 'FINGERPRINT=[0-9A-F]{40}' "$script")" = "FINGERPRINT=$(main_fingerprint "$PUBLIC")" ] ||
    stop "the fingerprint in tools/get-sash.sh is not that of packaging/arch/keyring/sash.gpg"
grep -qxF "ADDRESS=''" "$script" || stop "tools/get-sash.sh holds a server's address, take it out"
echo "ok: get-sash.sh has the key's fingerprint and no address"
