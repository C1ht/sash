# Other people's code, kept here

Not Sash's own code. It is not a member of the workspace, so it is not formatted, linted or
tested with it. `[patch.crates-io]` in the root `Cargo.toml` puts it in the place of the crate
on crates.io, for every crate in the tree.

## zbus 5.19.0

**Why.** zbus 5 ends its connection for good when a D-Bus message has a header field or a flag it
does not know. Any program that may send a message can so cut another off from the bus
([RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724)). It is fixed in 6.9.0
only, and the screen reader support (`accesskit_unix`, `atspi`) needs zbus 5. This one copy covers
Sash and AccessKit.

**Where it is from.** `zbus-5.19.0.crate` from crates.io, sha256
`5db4be7c075cb421e4b7ee645541604239bd243ba7c357511f4ff3a74b555907`: its `src`, `Cargo.toml`,
`LICENSE` (MIT) and `README.md`. The commit that added them has them unchanged; the commit after
it has the changes, so `git log -p third_party/zbus` shows them.

**What was changed.**

- `src/message/unknown_fields.rs` (new, Sash's own, Apache-2.0): takes fields with an unknown code
  out of a received message before anything reads its header. Their values are walked over, never
  stored; one that is not well formed is still an error, and so is code 0.
- `src/connection/socket/mod.rs`: calls it when a whole message has been received.
- `src/message/header.rs`: unknown flags are ignored.
- `src/message/mod.rs`: names the new file.
- `Cargo.toml`: without the tests, examples, benchmarks and what only they need; the licence names
  the new file's too.

What must hold was read in upstream's fix for version 6
([z-galaxy/zbus#2251](https://github.com/z-galaxy/zbus/pull/2251)); no code was taken from it.

**Not covered.** `Message::from_bytes`, which Sash does not use, still answers such a message with
an error. The version number is the real one, 5.19.0.

**Tests.** `sash-shell/tests/dbus_unknown_fields.rs`.

**When to remove it.** As soon as a zbus 5 with the fix is on crates.io, or AccessKit has moved to
zbus 6.9 or later and Sash with it. Then delete `third_party/zbus`, the `[patch.crates-io]` entry,
the entry in `NOTICE` and the comment in `deny.toml`; keep the tests.

**Until then.** `cargo deny` compares only crates from crates.io with the advisories, so it says
nothing about this copy, now or later. Look at <https://rustsec.org/packages/zbus.html> before each
release.
