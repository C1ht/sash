# Settings rows that need the system: investigation (2026-12-16)

The new Settings mockups add rows that touch system state: the firewall, a Wi-Fi
hotspot, VPN, disk encryption, other users and "Ask for the password to change settings
like these". For each row, this covers what Debian 13 trixie ships, whether a normal user
may do it without a polkit prompt, what the agent adds, the risks, and a recommendation.
No code.

How the facts were gathered:
- On the host (Arch, polkit 128, NetworkManager 1.58, accountsservice 26), only read-only
  steps: policy files, `nmcli general permissions`, `systemctl show`, `busctl introspect`,
  /sys. /etc/polkit-1/rules.d is not readable without root, so local rules on the host
  are unknown.
- For trixie, Debian's sources at the versions trixie ships, from sources.debian.org:
  polkitd 126-2 (source policykit-1), network-manager 1.52.1-1, accountsservice
  23.13.9-7, firewalld 2.3.1-1+deb13u1, ufw 0.36.2-9, nftables 1.1.3-1 and user-setup
  1.107 (the installer's user creation).
- Nothing was called that changes state. No connection was added and no service touched.

**The agent already exists.** The brief calls the polkit agent a pending investigation,
but docs/polkit-investigation.md was written (2026-12-13) and P1 (the agent and its
prompt, sash-shell/src/polkit/) and P2 (Date and time, the computer name) are built
(docs/plan.md, "P1" and "P2"). It has never run against a real polkitd 126 or 128
(plan.md: "Not verified"). Below, "after the agent" means "through the existing agent,
once it is verified on trixie". It does not mean "build an agent first".

## The trixie defaults that decide most rows

- **polkitd 126-2** is built with `-Dos_type=debian -Dprivileged_group=sudo`
  (debian/rules). Administrators are the `sudo` group (50-default.rules), so `auth_admin`
  asks a member of `sudo` (or root) for their own password.
- **network-manager 1.52.1-1** ships debian/org.freedesktop.NetworkManager.rules. It
  answers YES to `settings.modify.system` for a subject that is local and active and in
  group `sudo` or `netdev`. It is built with `-Dmodify_system=false`, so for anyone else
  the action's default is `auth_admin_keep`.
- **The installer's first user** (user-setup 1.107):
  - user-setup-apply runs `adduser USER GROUP || true` for each group of
    `passwd/user-default-groups`, which includes `netdev`. It adds the user to `sudo`
    only when root login is disabled (an empty root password).
  - `netdev` is not a base-passwd group. network-manager's postinst creates it
    (`addgroup --system netdev`).
  - So the first user is in `netdev` only if that group already exists when the user is
    created. A failed `adduser` is silently ignored, so if NetworkManager arrives later
    with tasksel, they are not in it.
  - **Not verified** (needs an install or the d-i step order). A user created later with
    `adduser` is in neither group.
  - Rows that depend on it say "users outside `sudo` and `netdev`".
- **The host differs.** Arch's NM rule gives the same YES to `wheel`, and polkit's
  admin group there is `wheel`. That is why `nmcli general permissions` on the host shows
  `settings.modify.system yes`. That is not a trixie default.
- "Local and active" needs a logind session. Sash's session from sash-dm should have one
  through pam_systemd (libpam-systemd is Recommended by network-manager). This was not
  checked on a trixie install. A nested run is inside the host's session.
- systemd's policy (manage-units and so on) was read on the host. It is the upstream
  file and assumed the same on trixie (not re-read).
- **For the .deb notes (packaging is paused):** the Users page needs `accountsservice`
  and the hotspot needs `dnsmasq-base`. Neither comes with sash-dm or with
  network-manager's Depends (dnsmasq-base is only a Recommends).

## 1. Firewall ("Blocks connections you did not start")

**What trixie ships.**
- `nftables` is Priority: important (installed by a standard install), but
  `nftables.service` is installed `--no-enable --no-start` (debian/rules). The shipped
  /etc/nftables.conf has an `inet filter` table with empty chains and no drop policy, so
  it blocks nothing even when started. Out of the box, trixie has no firewall.
- `ufw` (0.36.2-9) and `firewalld` (2.3.1) are both in trixie, and neither is installed
  by default.
  - ufw has no D-Bus API. Its state is `ENABLED=no|yes` in /etc/ufw/ufw.conf (shipped as
    `ENABLED=no`). The file's mode was not checked: ufw is not installed on the host, so
    confirm it is world-readable when built. Rules and status (`ufw status`) need root.
  - ufw's debian/rules installs the unit with `--no-start` but **without
    `--no-enable`**, so `ufw.service` is enabled (and active after a boot) while
    `ENABLED=no`. The unit state therefore says nothing about ufw. Its status comes only
    from ufw.conf.
  - firewalld has a D-Bus API (`org.fedoraproject.FirewallD1`). Debian registers both
    polkit policy variants as alternatives and the **server** one wins (priority 20
    over 10, debian/firewalld.postinst).

**firewalld's polkit actions** (upstream v2.3.1 config/*.policy.in):

| Action | server (trixie default) | desktop |
|---|---|---|
| FirewallD1.info | yes | yes |
| FirewallD1.config.info, direct.info, policies.info | auth_admin_keep | yes |
| FirewallD1.all, config, direct, policies | auth_admin_keep | auth_admin_keep |

**What "off" would call.** firewalld has no on/off switch of its own. "Off" means one of
these, and all of them need a password:
- stopping and disabling the unit (`org.freedesktop.systemd1.manage-units` and
  `manage-unit-files`, `auth_admin_keep` while active; read on the host, systemd's
  policy is the same upstream file on trixie);
- changing the default zone to `trusted` (FirewallD1.config);
- panic mode, which blocks everything and is not "off".

For ufw it means running `ufw enable` or `ufw disable` as root, which only works through
pkexec or a helper (no polkit action of its own). For nftables it means writing
/etc/nftables.conf and starting the unit as root.

**Read-only status without a password.**
- `ActiveState` and `UnitFileState` of `firewalld.service` and `nftables.service` from
  systemd's D-Bus API (works on the host as a user). Not `ufw.service` (see above).
- firewalld: whether it is running, and its runtime state, from calls in the `.info`
  class. Which calls are `.info` and which are `.config.info` is to be confirmed in
  firewalld/server/firewalld.py when built.
- ufw: the `ENABLED` line of /etc/ufw/ufw.conf.
- The live nftables ruleset is not readable: `nft list ruleset` needs CAP_NET_ADMIN
  ("Operation not permitted" on the host). So "nftables.service active" does not prove
  that anything is blocked (the default file blocks nothing).

**Risks.**
- A switch that says "Blocks connections you did not start" while only a service is
  running, or while the ruleset accepts everything, is a false promise.
- Turning on a firewall Sash did not configure can cut off things the owner set up
  (ssh, KDE Connect).
- Writing firewall rules is a root operation, and no trixie service offers it to a
  user.

**Recommendation: read-only.** Show "Firewall: firewalld active (zone X)", "ufw on",
"nftables service on" or "No firewall installed", from the unit states and ufw.conf,
with no switch. A working switch needs firewalld (not installed by default) plus the
agent, and its semantics would be "default zone public or trusted". If the owner wants
the switch later, propose it as its own step: "after the agent, only when firewalld is
installed".

## 2. Wi-Fi hotspot

**Backend.** NetworkManager: `AddAndActivateConnection` with an 802-11-wireless
connection, `mode=ap`, `ipv4.method=shared` (and `ipv6.method=shared` or ignore), WPA2
(`wifi-sec.key-mgmt=wpa-psk`), `connection.permissions=user:NAME:` and
`autoconnect=false`. This is what `nmcli device wifi hotspot` builds, except for the
permissions, which nmcli does not set and Sash adds.

**Polkit on trixie (NM 1.52.1 policy, read from the source):**
- `settings.modify.own`: yes (active). A connection restricted to the user is "own". The
  Wi-Fi code in sash-shell/src/system/wifi.rs already relies on this.
- `wifi.share.protected` and `wifi.share.open`: yes (active), no (inactive).
- `network-control` (activating it): yes (active).

So a user-owned, WPA-protected hotspot needs **no password** in an active local session,
for every user. Without the `user:` permission it becomes a system connection, which
prompts for users outside `sudo` and `netdev`.

**What the system must have.**
- Shared mode runs dnsmasq for DHCP and DNS on the hotspot side (`-Ddnsmasq=/usr/sbin/dnsmasq`).
  `dnsmasq-base` is only a Recommends of network-manager.
- It needs NAT through nft (`nftables`, priority important) or iptables (only a
  Suggests), whichever NM's firewall backend picks. Check NetworkManager.conf(5) of 1.52
  when building.
- The Wi-Fi device must support AP mode: NM's `WirelessCapabilities` or nmcli's
  `WIFI-PROPERTIES.AP`.
- Most single-radio cards drop their client connection while serving a hotspot. The
  uplink must then be Ethernet, so the row must say so.

**Risks.**
- The machine serves DHCP and DNS and routes for whoever joins, so the hotspot password
  is the only guard.
- The PSK is stored in a root-only keyfile under /etc/NetworkManager/system-connections
  (psk-flags 0, as for Wi-Fi today).
- The SSID is shown to others, so it must not default to the login name: propose a
  picker-free fixed form, e.g. "Sash hotspot" plus the computer name (asked).
- It was not tested on the host: adding a connection would change the owner's system.

**Recommendation: build now, as the user.** Use only user-owned, WPA2 connections. Grey
the row out with a reason when the device has no AP mode or dnsmasq is missing.

## 3. VPN

**Turning existing connections on and off.** `ActivateConnection` and
`DeactivateConnection` need `network-control`: yes (active). A user only sees and
activates connections whose permissions are empty (system-wide) or name them.

The catch is **secrets.** VPN connections usually keep their password, OTP or key
passphrase as agent-owned (flag 1) or not-saved (flag 2). NetworkManager then asks a
registered **secret agent** (`org.freedesktop.NetworkManager.SecretAgent`, the user's
session registers it). Sash has none today, so such connections would fail with
"no secrets". A secret agent is zbus plus Sash's own code, much like the polkit agent:
- a D-Bus object;
- a prompt drawn by sash-shell;
- `GetSecrets`, `CancelGetSecrets`, `SaveSecrets` and `DeleteSecrets`.

The method names and secret flags are from memory of NM's D-Bus reference and were not
re-read for this report. Confirm them in that investigation.

It is its own step and its own trust question: the secrets prompt can be spoofed just
like the polkit prompt. Connections with every secret saved (flag 0, e.g. WireGuard keys
in the keyfile) work without it.

**Plugins on trixie.**
- No NM VPN plugin is installed with network-manager alone.
- trixie has these as separate packages: network-manager-openvpn, -openconnect, -vpnc,
  -l2tp, -pptp, -sstp, -strongswan, -iodine and -ssh, each with a -gnome GTK editor.
  Desktop tasks pull some of them (not checked per task).
- **WireGuard is built into NetworkManager** (connection type `wireguard`, no plugin), as
  long as the kernel has the wireguard module. Debian's kernels have it since bullseye;
  not re-checked for trixie here.

**"Add a VPN" (import).** Import is client-side only, and there is no D-Bus import
method (nmcli connections.c, `do_connection_import`):
- WireGuard: `nm_conn_wireguard_import()` in libnm.
- Other types: the plugin's editor library (`nm_vpn_editor_plugin_import`, a .so loaded
  into the importing process).

`nmcli connection import` then calls `AddConnection` with no permissions, which makes a
system connection. That prompts on trixie for users outside sudo and netdev. Import has
no `--offline` mode in 1.52 (only add and modify).

Options:
- **WireGuard:**
  - Sash parses the .conf itself. It is a small INI: [Interface] PrivateKey, Address,
    DNS, ListenPort, MTU; [Peer] PublicKey, PresharedKey, AllowedIPs, Endpoint,
    PersistentKeepalive.
  - The file is untrusted, with size and count caps. Keys are base64 of 32 bytes,
    checked. The contents are user secrets, never logged or recorded.
  - Sash sends `AddConnection` itself with `connection.permissions=user:NAME:`, which is
    `settings.modify.own`: no prompt.
  - The private key is stored in the root-only keyfile (flag 0), so no secret agent is
    needed.
- **OpenVPN and others:**
  - Parsing .ovpn ourselves is large (inline certificates, dozens of directives) and
    duplicates the plugin. Not proposed.
  - Running `/usr/bin/nmcli connection import type openvpn file F`, then
    `nmcli connection modify` to restrict it to the user, works only when the plugin is
    installed. The import is a system connection: no prompt for members of `sudo` or
    `netdev`, an agent prompt for everyone else. The bigger blockers are the plugin
    (not installed by default) and the secret agent, which almost every OpenVPN profile
    needs for its password.

**Risks.**
- A VPN profile can route all traffic and set DNS, so importing a hostile file
  redirects the user's traffic. Show the endpoint and "routes all traffic" before saving.
- WireGuard `PostUp` and `PreUp` lines are wg-quick shell hooks that NM ignores. Sash
  must ignore them too and say so: never run them.
- Connection names are client text.

**Recommendation.**
- On and off for existing connections: build now (no prompt). Connections that need
  secrets say "Needs a password: not supported yet" until a secret agent exists.
- WireGuard import as a user-owned connection: build now.
- OpenVPN and other imports, and VPNs that need a password: after a secret agent (its
  own investigation) and the agent; until then, hide the other import types or show them
  as unavailable with the reason.

## 4. Disk encryption status (read-only)

**No backend needed.** Everything is in sysfs, readable by any user:
1. Find the root filesystem's block device from /proc/self/mountinfo (the `/` line's
   major:minor field and source). Do not use `stat("/").st_dev`: on btrfs it is an
   anonymous device (major 0) that is not in /sys/dev/block. Then go to
   `/sys/dev/block/MAJ:MIN`.
2. If it is a device-mapper device (`dm/` exists), read `dm/uuid`. Then walk `slaves/*`
   recursively, with a depth cap and each node visited once, because LVM on LUKS puts
   the crypt device below the LVM one. For btrfs over several devices, check every
   device of the filesystem (/sys/fs/btrfs/<uuid>/devices/*).
3. Encrypted means: some node's uuid starts with `CRYPT-` and is not `CRYPT-VERITY-`
   or `CRYPT-INTEGRITY-` (integrity, not secrecy). cryptsetup names the type after the
   prefix: LUKS1, LUKS2, PLAIN, BITLK, TCRYPT, LOOPAES, FVAULT2 and so on. The list is
   from memory, so check it against cryptsetup's lib/setup.c when built. Show the type
   only as "LUKS" or "other".

On the host, the root filesystem sits on a dm device with a `CRYPT-LUKS2-` uuid, and the
walk sees it. `lsblk -o TYPE` reports the same (`crypt`) from the same sysfs and udev
data, but it is not needed.

**Limits.**
- fscrypt (per-directory) and systemd-homed's encrypted homes are not visible this way.
- An unencrypted swap or /home beside an encrypted root still leaks data. Propose: check
  `/`, the device holding $HOME, and active swap (/proc/swaps), and say "Partly
  encrypted" when they differ.
- Turning encryption on is a reinstall-class operation: never offered.

**Recommendation: build now, read-only**, with the walk as pure code tested on fake
sysfs trees. Device and mapper names are not shown (UUIDs are not personal data, but
there is no reason to show or log them).

## 5. Users

**Backend.** AccountsService (`org.freedesktop.Accounts`). trixie ships 23.13.9-7. It
is not on a minimal install: desktop environments and display managers pull it in.
Sash's greeter already reads user pictures from it. Debian builds it with
`-Dadmin_group=sudo` (debian/rules), so account type "Administrator" means membership of
`sudo`. Patch 0002 changes how groups are created and managed; it was not read in full.

**Methods and actions** (src/user.c and src/daemon.c, 23.13.9-7):

| Call | Action (caller is that user) | Action (another user) |
|---|---|---|
| ListCachedUsers, FindUserByName, FindUserById, user properties | none | none |
| SetRealName, SetIconFile, SetEmail, SetLanguage(s), SetSession, SetLocation, SetPasswordHint | change-own-user-data | user-administration |
| SetPassword, SetPasswordMode | change-own-password | user-administration |
| SetUserName, SetAccountType, SetLocked, SetShell, SetHomeDirectory, SetAutomaticLogin | user-administration | user-administration |
| CreateUser, DeleteUser, CacheUser, UncacheUser | user-administration | (n/a) |

Defaults from trixie's org.freedesktop.accounts.policy:
- `change-own-user-data`: yes.
- `change-own-password`: auth_admin, even for your own password.
- `user-administration`: auth_admin_keep (active).
- `set-login-option`: auth_admin_keep. The installed sources do not use this action:
  automatic login checks user-administration.

**SetIconFile** (user.c):
- A regular file of at most 1 MiB (`size > 1048576` is refused).
- When it is not world-readable or is outside the daemon's own directories, it is copied
  by spawning /bin/cat with `become_user` **as the caller**, so a user cannot make the
  daemon read a file they cannot read.

**What this means.**
- Listing users: no password.
- Changing your own name and picture: no password.
- Changing your own password through AccountsService asks for an administrator. Other
  desktops change it through PAM instead (`passwd`, old password then new). In Sash that
  would be a separate step: sash-shell already has PAM FFI, but changing a password is
  not authentication. Proposed: leave it out for now.
- Adding and removing users, account type, locking, and other people's pictures: the
  agent, `auth_admin_keep`. Removing asks first (destructive) and offers to keep or
  delete the home folder (`DeleteUser(uid, remove_files)`).

**Risks.**
- User names and real names are client text.
- Deleting a user with its files cannot be undone.
- A new administrator account is the most powerful thing Settings could do. Creating one
  should show who the polkit prompt asks for.
- Without accountsservice installed, the page shows "Not available" (as the greeter's
  fallback already does).

**Recommendation.**
- List users, your own name and your own picture: build now.
- Add or remove users, change type, and other users' pictures and names: after the
  agent (verified on trixie).
- Passwords: leave out (own password: a later PAM step, asked).

## 6. "Ask for the password to change settings like these"

Polkit decides when a password is asked, from root-owned policy and rules. A program
running as the user **cannot make polkit stricter**. An action that defaults to `yes`
(hotspot, the user's own Wi-Fi, own picture, a VPN on or off) stays `yes` for any
program in the session, whatever Settings shows. Only a root-owned rules file in
/etc/polkit-1/rules.d can change that.

The possible meanings:

| Option | What it does | Honest? |
|---|---|---|
| A. A gate in Settings | Settings asks for the user's own password (PAM through sash-shell's existing FFI, as the lock screen does) before applying rows on system pages, and keeps the unlock for 5 minutes (like `auth_admin_keep`) | It protects against someone at an unlocked, unattended desktop using Settings. It does nothing against a program, or that person using nmcli. Must not be called "security". |
| B. A packaged polkit rule | A rule shipped with Sash's package (packaging is paused) or written by an administrator, turning chosen `yes` actions into `auth_self_keep` or `auth_admin_keep` (and overriding Debian's netdev and sudo YES for modify.system) | Real, system-wide. It needs root to install and change, so the switch cannot be a user setting: at most a read-only "the system asks for a password" line. |
| C. Leave it out | polkit's defaults already ask for every system-wide change (users, system connections for users outside netdev and sudo, firewall, time) | Nothing misleading. |

This is the macOS "Require an administrator password to access system-wide settings"
idea, which works there because the OS enforces it. Sash cannot enforce it from the
session.

**Proposal: C now. If the owner wants the row, A** with the wording "Ask for my password
before changing system settings in Settings". It would be a new key on the closed
settings list (e.g. `settings.ask_password`, off by default: a question for the owner).
B is recorded for when packaging resumes.

## 7. The polkit agent (pointer)

- Covered by docs/polkit-investigation.md and built as P1 in sash-shell/src/polkit/
  (docs/plan.md "P1").
- `org.freedesktop.PolicyKit1.AuthenticationAgent` on the system bus, registered for the
  session.
- Passwords go only to polkit-agent-helper-1: setuid on trixie's 126, and a socket at
  /run/polkit/agent-helper.socket from 127.
- The prompt is a full-screen overlay layer surface with exclusive keyboard. Only clients
  sash-wm starts get layer-shell (M13a), so no ordinary app can draw over it or read its
  keys.
- Spoofing stays a known limit: an app can draw a window that looks like the prompt.
  The full-screen dim over the dock and naming the requesting process are the
  mitigations.

What is new here:
- **Verifying the agent against trixie's polkitd 126** (the VM, with a throwaway user) is
  now on the critical path for rows 1, 3 and 5. The owner's note says no VM tests until
  asked, so this is a question.
- **Crates:** none needed (zbus plus Sash's own code, as built). crates.io has
  `polkit-agent` / `polkit-agent-rs` (bindings to libpolkit-agent-1, GObject),
  `zbus-polkit-agent` 0.6.0 (young, little use) and `zbus_polkit` (an Authority client
  for checking actions, not an agent). Adopting any of them would be an owner decision;
  not proposed.
- **A NetworkManager secret agent** (row 3) is a second, similar trust question. It
  belongs in its own investigation.

## Summary

| Row | Backend (trixie) | Without polkit? | Recommendation |
|---|---|---|---|
| Firewall status | firewalld and nftables unit states; firewalld `.info`; ufw only from /etc/ufw/ufw.conf | Yes (read) | **Read-only** now |
| Firewall on/off | firewalld (not default) or ufw (not default); nftables installed but its service is disabled and empty | No: systemd1 manage-units or FirewallD1.config, auth_admin_keep | Leave out, or after the agent and only with firewalld (asked) |
| Wi-Fi hotspot | NetworkManager, user-owned WPA2 AP, `ipv4.method=shared`; needs dnsmasq-base and AP support | Yes: modify.own, wifi.share.protected and network-control are all yes (active) | **Build now** as the user |
| VPN on/off | NetworkManager ActivateConnection | Yes: network-control. Secrets need a secret agent | **Build now**; connections that need secrets wait for a secret agent |
| Add VPN: WireGuard | Native in NM; Sash parses .conf, AddConnection with `user:NAME` | Yes: modify.own | **Build now** |
| Add VPN: OpenVPN and others | Plugin packages (none by default); import only via nmcli or the plugin .so | A system connection: yes for sudo and netdev, an agent prompt for others | After a secret agent (and the agent for users outside sudo and netdev); unavailable until then |
| Disk encryption | sysfs: dm uuid `CRYPT-*`, walking `slaves/` | Yes (read) | **Build now**, read-only |
| Users: list | AccountsService ListCachedUsers (not on a minimal install) | Yes | **Build now** (read-only) |
| Users: own name and picture | AccountsService SetRealName and SetIconFile | Yes: change-own-user-data | **Build now** |
| Users: add, remove, type, others' data | AccountsService, user-administration | No: auth_admin_keep | After the agent (verified on trixie) |
| Users: passwords | AccountsService change-own-password (auth_admin), or PAM | No | Leave out for now |
| "Ask for the password..." | None can enforce it from the session; a polkit rule needs root | n/a | Leave out (C); if wanted, a Settings-only gate (A) as a new setting, asked |
| polkit agent | Built (P1); not verified against polkitd 126 | n/a | Verify on trixie (a VM run, asked) |

## Sources

- **Host (read only):**
  - /usr/share/polkit-1/actions/org.freedesktop.NetworkManager.policy,
    org.freedesktop.accounts.policy and org.freedesktop.systemd1.policy;
  - /usr/share/polkit-1/rules.d/50-default.rules and org.freedesktop.NetworkManager.rules;
  - `nmcli general permissions`;
  - `busctl --system introspect org.freedesktop.Accounts /org/freedesktop/Accounts`;
  - `systemctl show` for the three firewall units;
  - /sys/block/dm-*/dm/uuid and `nft list ruleset` (refused without root).
- **Debian sources** (sources.debian.org, trixie versions):
  - policykit-1 126-2 debian/rules and polkitd.install;
  - network-manager 1.52.1-1:
    - debian/rules and debian/org.freedesktop.NetworkManager.rules;
    - data/org.freedesktop.NetworkManager.policy.in.in and meson_options.txt;
    - src/nmcli/connections.c (`do_connection_import`).
  - accountsservice 23.13.9-7 src/user.c, src/daemon.c, data/org.freedesktop.accounts.policy.in
    and debian/patches/series;
  - firewalld 2.3.1-1+deb13u1 debian/firewalld.postinst;
  - nftables 1.1.3-1 debian/control, debian/rules and debian/nftables.conf;
  - ufw 0.36.2-9 conf/ufw.conf;
  - user-setup 1.107 debian/user-setup-udeb.templates and user-setup-apply.
- **Debian package pages:** packages.debian.org/trixie/network-manager (Depends,
  Recommends, Suggests); the trixie package search for `network-manager-*`.
- **Upstream:**
  - firewalld v2.3.1 config/org.fedoraproject.FirewallD1.{server,desktop}.policy.in;
  - NetworkManager's D-Bus API reference for SecretAgent (from memory, not re-read;
    see row 3);
  - crates.io search for "polkit" (2026-12-16).
- **Sash:** docs/polkit-investigation.md; docs/plan.md "P1" and "P2";
  sash-shell/src/system/wifi.rs (user-owned connections).
