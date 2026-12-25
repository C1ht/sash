#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# ONLY THE OWNER RUNS THIS, by hand, at this computer. No helper, script, test or other
# tool runs it: it asks for a password and works on the computer's real terminals.
#
# Checks, without a login, that sash-dm can get a terminal for a session on this computer:
# with its real code it reserves one, hangs it up, makes it black and gives it back, three
# times in a row (docs/sash-dm.md, "Which terminal"). It switches to no terminal, starts
# no login screen and no session, touches no login service, and only uses terminals from 7
# up that nobody has open and that are not in front.
#
# Usage: tools/check-terminals.sh, from a text console or a terminal window, not as root:
# it asks first, builds as you, then asks for your password (sudo) to run that one check.
set -euo pipefail

if [ "$(id -u)" = 0 ]; then
    echo "Run this as yourself: only the check itself runs as root." >&2
    exit 1
fi
# Before anything is built or started: a person at a terminal has to say yes.
if [ ! -t 0 ] || [ ! -t 1 ]; then
    echo "Only the owner runs this, by hand in a terminal. Nothing was done." >&2
    exit 1
fi
echo "Only the owner of this computer should run this."
echo "It builds one check as you, then asks for your password (sudo) and tries free"
echo "terminals from 7 up. It switches to none, and starts and stops no login or session."
read -r -p "Type yes to go on: " answer
if [ "$answer" != yes ]; then
    echo "Nothing was done."
    exit 1
fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

# The tests of sash-dm's program: the check is one of them (sash-dm/src/vt.rs).
program="$(cargo test --locked -p sash-dm --bin sash-dm --no-run --message-format=json |
    sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n 1)"
if [ ! -x "$program" ]; then
    echo "The check could not be built." >&2
    exit 1
fi

exec sudo env SASH_DM_CHECK_TERMINALS=1 "$program" \
    --exact vt::tests::real_terminals --ignored --nocapture --test-threads=1
