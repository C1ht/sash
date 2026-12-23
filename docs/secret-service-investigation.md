<!-- SPDX-License-Identifier: Apache-2.0 -->
# A Secret Service for Sash: investigation (2026-12-22)

The owner asked (2026-12-22) for a Secret Service: the place where apps keep passwords and
keys (`org.freedesktop.secrets`). No code; nothing is built until the owner answers the
questions at the end. Host facts were read from files, systemd and package lists; no
stored secret was read and nothing was called on the owner's session bus. oo7 facts come
from the source of oo7-daemon 0.7.3 unless marked.

## 1. What is there today

| Piece | On the owner's machine | State |
| --- | --- | --- |
| The service | oo7 0.7.3 (Rust, MIT), `oo7-daemon.service`, enabled and running | works |
| Unlock at login | `pam_oo7.so` in `/etc/pam.d/ly` (auth and session) | set up; the journal shows no error, the unlock itself was not tested |
| Unlock and "new keyring" dialog | the daemon calls `org.gnome.keyring.SystemPrompter`; nothing provides it (no gcr, no GNOME Shell) | **missing** |
| Changing the login password | `pam_oo7.so` is in no `password` stack (`ly`, `passwd`) | **the keyring keeps the old password**, so the next login cannot open it, and there is no dialog to ask |
| Passwordless login (`ly-autologin`) | no `pam_oo7.so` | the keyring would stay locked, with no dialog |
| Sash's login screen (sash-dm) | data/pam.d/sash-dm opens oo7's or GNOME Keyring's keyring (owner, 2026-12-23) | built, not run for real |
| Flatpak apps (the Secret portal) | `oo7-portal` is installed, but says `UseIn=gnome`, and sash-portals.conf sends every unnamed portal to gtk, which has no Secret portal | **missing** |
| VPN and Wi-Fi passwords | no NetworkManager secret agent | **missing** (a known limit) |
| Seeing or removing what is stored | nothing in Settings | **missing** |
| Locking the screen | the daemon has no code that follows the session lock | the keyring stays open |

So apps can store passwords in Sash now, as long as the login password opens the keyring.
What is missing is everything the desktop itself is expected to bring.

**Debian 13:** ships gnome-keyring 48.0 and only oo7's library (0.3.3), not its daemon.
gnome-keyring uses the same dialog interface, so work on that serves both systems.

**Chromium and Electron.** Chromium 140 and current main use the Secret Service on a
desktop they do not know, so "Sash" is no problem there. Electron's documentation says its
older `safeStorage` calls answer `basic_text` (a fixed key, so no real protection) when the
desktop is not recognised. Which installed apps still use those was not checked.

## 2. What any Secret Service does and does not protect

- It protects the file on the disk: a stolen disk or a copied home folder.
- It does not protect against a program already running as the user. Once unlocked, any of
  the user's programs that can reach the session bus can ask for any secret. The
  specification has no per-app permission, and gnome-keyring, KWallet and oo7 share this.
  Only sandboxed (Flatpak) apps are separated, each getting its own key from the portal.
- Our own daemon would not change that without breaking apps.

## 3. Options

| | a. Sash completes the installed service | b. Sash's own daemon |
| --- | --- | --- |
| What we build | the dialog, the portal line, login set-up, the VPN agent, a Settings page | all of that, plus the service, the encrypted file format, a PAM module, migration from existing keyrings |
| Encryption at rest | oo7 or gnome-keyring, used by many | ours to get right; a bug can lose every saved password |
| Works on Arch and trixie | yes, both | yes |
| New crates | crypto for the dialog's key exchange (below) | those, plus the file format's |
| New Sash crate or binary | none | at least a daemon and a PAM module (C ABI, loaded into the root login process) |
| Own pieces, not GNOME's | the parts the user sees are ours; the store is oo7 | everything |

**Recommended: a.** The gaps the user meets are all on the desktop's side, and option b
needs every one of them too. Nothing in a is thrown away if b follows later. oo7 is young
(0.7.0 came out in November 2026), and its release notes still fix migration and unlock
bugs, which is a reason not to start an even younger store beside it.

## 4. Option a in steps (a report and a STOP after each)

- **K1, the dialog.** sash-shell serves `org.gnome.keyring.SystemPrompter`, asking for the
  name without replacing another owner, in the polkit prompt's look: unlock, choose a
  password for a new keyring, confirm. Only the owner of `org.freedesktop.secrets` may
  open it. Texts are client text; the password is zeroed after use, never logged or
  recorded. One dialog at a time, the rest queued with a cap; none while locked. Tests use
  a private bus.
  The interface sends the password encrypted ("sx-aes-1": a Diffie-Hellman exchange,
  HKDF-SHA256, AES-128-CBC). `sha2` is in the tree; `aes`, `cbc`, `hkdf` and a big-number
  crate (`num-bigint-dig` or `crypto-bigint`) are not. Exact crates and licences would be
  listed for approval before use.
- **K2, login and Flatpak.** The Secret portal line in sash-portals.conf (oo7-portal, then
  gnome-keyring); the PAM lines for Sash's login screen; a guide for the `password` line,
  so that changing the login password also changes the keyring's. Files in /etc/pam.d are
  edited by the owner only: a mistake there can lock them out.
- **K3, network passwords.** A NetworkManager secret agent in sash-shell: asks for VPN and
  Wi-Fi passwords in the same dialog and can keep them in the keyring. VPNs that need a
  password can then be switched on in Settings.
- **K4, Settings.** Under Privacy: which service runs, whether it is open, the stored
  entries by name (never the secret itself), remove, and lock now.

Not in a: locking the keyring with the screen. Apps that sync in the background would fail
or ask while locked; GNOME and KDE leave it open by default too (from memory, not checked).

## 5. Questions for the owner

1. Option a or b? (Recommended: a; b stays possible later.)
2. If a: may K1 use new crypto crates, named and approved first? (Recommended: yes; writing
   AES ourselves is worse.)
3. Keep the keyring open while the screen is locked? (Recommended: yes.)
4. Start with K1? (Recommended: yes, then K2.)

## Sources

oo7-daemon and oo7 0.7.3 (static.crates.io); github.com/linux-credentials/oo7 (README,
server, pam, releases); Chromium 140.0.7339.80 and main,
`components/os_crypt/async/browser/freedesktop_secret_key_provider.cc`;
electronjs.org/docs/latest/api/safe-storage; packages.debian.org/trixie/gnome-keyring;
tracker.debian.org/pkg/rust-oo7; specifications.freedesktop.org/secret-service.
