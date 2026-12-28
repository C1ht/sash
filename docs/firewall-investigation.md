<!-- SPDX-License-Identifier: Apache-2.0 -->

# A firewall switch that works: investigation (2026-12-28)

Settings > Privacy has a Firewall row that only shows a state. This is how it can become a
working switch, "Blocks connections you did not start", on Arch and systems based on it. It
follows docs/system-settings-investigation.md, section 1 (Debian 13, read-only). No code yet.

Marks: **[S]** read in a source or package, listed at the end. **[I]** follows from those
sources, not tried. Nothing was switched, started or tried, and no firewall state of any real
computer is in this document.

> **Built (2026-12-28), the owner said yes to all five questions:** steps 1 to 3. What was tried
> and where it differs from this document: docs/plan.md, "The firewall switch, as built". The two
> differences: an ufw that is installed but not turned on is used too (part 6 says Sash's rules),
> and Settings asks systemd over D-Bus instead of running `systemctl`.

## The short answer

One switch, three possible firewalls behind it:

1. **ufw is set up:** the switch turns ufw on and off.
2. **firewalld is installed:** the switch turns firewalld on and off.
3. **Neither:** the switch turns on a small fixed set of rules that comes with Sash.
4. **The person has written rules of their own:** no switch. The row says so.

Settings runs `/usr/bin/systemctl enable --now` or `disable --now` on one of three fixed names.
systemd does the work as root, after a password in Sash's own prompt. There is no root program of
Sash's, no new package and no new crate.

## 1. What people have today

| System | Firewall after installing | |
|---|---|---|
| Arch | none, unless chosen; archinstall offers ufw or firewalld and switches the chosen one on | [S] |
| CachyOS | **ufw, on**: blocks incoming, allows outgoing; KDE Connect allowed if installed | [S] |
| EndeavourOS | **firewalld, on**, zone `public`; can be left out while installing | [S] |
| Debian 13 | none on | [S, earlier report] |

So "another firewall is already on" is the normal case on CachyOS and EndeavourOS. A switch that
only knew Sash's own rules would do nothing useful there.

| Package | Version | Licence | Installed size | Needs |
|---|---|---|---|---|
| nftables | 1.1.7 | GPL-2.0-only | 1.2 MB | small C libraries |
| ufw | 0.36.2 | GPL-3 | 0.5 MB | iptables, python |
| firewalld | 2.5.2 | GPL-2.0-or-later | 2.1 MB, and python-firewall 4.4 MB | python, python-dbus, python-gobject, python-capng, nftables |

`nft` is on practically every Arch system already: `base` needs iproute2, which needs iptables'
library, and Arch's iptables package needs nftables [S]. `sash-core` should still name nftables.
Sash would only run these programs, not link to them.

### Mistakes in today's row

- **nftables looks off when it is on.** Arch's `nftables.service` loads its rules and ends, with no
  `RemainAfterExit`, so systemd calls it inactive afterwards [S]. The row then says "No firewall
  running" [I].
- **ufw can look on when it is off.** The row reads only `ENABLED=yes` in `/etc/ufw/ufw.conf`. If
  `ufw.service` is not enabled, nothing loads the rules after a restart [S].

## 2. The three ways compared

| | firewalld, over D-Bus | ufw | Sash's fixed rules |
|---|---|---|---|
| Runs as root | a Python service, all the time | a script, when switched and at start | `nft`, once, when switched and at start |
| What a program of the user's can do without the password | read the zones; change nothing [S] | nothing | nothing |
| What it can do if the person types the password for it | with `FirewallD1.all`: any rule [S] | what the prompt was for | what the prompt was for |
| New on plain Arch | firewalld and its Python packages | ufw | one unit, one rules file |
| After a restart | yes, if the unit is enabled | yes, if the unit is enabled **and** `ENABLED=yes` | yes, if the unit is enabled |
| IPv4 and IPv6 | both | both (`IPV6=yes` as shipped) [S] | both, in one table |
| Forwarded traffic (hotspot, containers, virtual machines) | understands it best | **dropped** as shipped [S] | not touched |
| Single exceptions | very good | good | only what we write |
| Good for a person who knows nothing | yes, but large | yes | yes |

- **firewalld for everyone** is the most complete, but it means a permanent root service and four
  more packages for one switch. It has no off switch of its own; off means stopping the service.
- **ufw for everyone** is well known, but its dropped forwarding gets in the way of the hotspot,
  virtual machines and containers.
- **Sash's rules for everyone** would mean two firewalls, or replacing the one the distribution
  chose. Neither is acceptable.

Hence: use what is there, and Sash's rules only where there is nothing.

## 3. Sash's own rules

A draft. **It has not been loaded or checked by `nft`.** The path would be
`/usr/lib/sash/firewall.nft`, root's file, never written by Settings:

```nft
destroy table inet sash_firewall
table inet sash_firewall {
  chain input {
    type filter hook input priority filter; policy drop;
    ct state { established, related } accept
    iif lo accept
    ct state invalid drop
    meta l4proto { icmp, ipv6-icmp } accept
    udp sport 67 udp dport 68 accept
    ip6 saddr fe80::/10 udp dport 546 accept
    ip daddr 224.0.0.251 udp dport 5353 accept
    ip6 daddr ff02::fb udp dport 5353 accept
    udp dport 67 accept
    ip saddr 10.42.0.0/16 meta l4proto { tcp, udp } th dport 53 accept
    iifname "virbr*" meta l4proto { tcp, udp } th dport 53 accept
    iifname "podman*" meta l4proto { tcp, udp } th dport 53 accept
    iifname "docker0" meta l4proto { tcp, udp } th dport 53 accept
    iifname "br-*" meta l4proto { tcp, udp } th dport 53 accept
  }
}
```

In words: answers to what this computer asked for come in. So do ping and the messages IPv6 cannot
work without, getting an address, and finding printers. The last six lines let the hotspot, virtual
machines and containers get an address and look up names. NetworkManager gives a hotspot
10.42.x.1/24 by default [S]. Everything else that starts outside is dropped. What this computer
sends, and what it passes on for others, is not touched.

The whole file is loaded at once or not at all, and only Sash's own table is ever named, never
`flush ruleset`.

```ini
[Unit]
Description=Sash's firewall
After=ufw.service firewalld.service nftables.service iptables.service ip6tables.service
Wants=network-pre.target
Before=network-pre.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecCondition=(steps aside when another firewall is enabled)
ExecStart=/usr/bin/nft -f /usr/lib/sash/firewall.nft
ExecStop=/usr/bin/nft destroy table inet sash_firewall

[Install]
WantedBy=multi-user.target
```

- `RemainAfterExit` makes "active" mean "these rules were loaded". It is not proof that they are
  still there: another root program can remove them, and only root can look.
- **No `Conflicts=`.** With it, switching Sash's firewall on would stop the person's own.
- `ExecCondition` is one fixed line of shell: it looks whether ufw, firewalld, nftables or
  iptables is enabled. If the person sets up a firewall later, Sash's steps aside at the next
  start. Until then both run, which blocks more, never less.
- For Debian the path of `nft` is `/usr/sbin/nft`; on Arch that path works too [S].

## 4. The password, and what a hostile program could do

`systemctl enable --now` first asks polkit for `manage-unit-files`. That action includes the right
to start and reload [S], so there should be **one prompt**, not three [I; the first thing to try].

- **The words are systemd's:** "Authentication is required to manage system service or unit
  files." They do not mention a firewall. The row should say before the press that a password
  follows. Exact words would need a root program or polkit file of ours.
- **polkit remembers the answer** for a few minutes, but only for the process that asked [S, polkit
  128]. That process is `systemctl`, which ends at once, so nothing is left for Settings or
  another program to use [I]. This is better than Settings calling systemd itself. It also avoids
  a zbus limit noted in `sash-shell/src/system/host.rs`: the call that allows a prompt cannot
  have a time limit.
- **Without the password** a hostile program can change nothing. It can start the same command,
  so that Sash's real prompt appears at a moment it chooses. If the person types the password, the
  firewall goes off. That is true of every system service today.
- **Nothing from the user reaches root:** no address, port, path or rule, only one of three names
  written in Settings' code.
- **It does not stop a program already on the computer** from sending things out. The row must not
  suggest that it does.

## 5. What stops working

"Sash" is the draft above; "ufw" is ufw as shipped. firewalld here is its `public` zone as shipped.
All [I], from the rules and ports [S].

| | Sash | ufw | firewalld |
|---|---|---|---|
| Browsing, mail, games, calls you start | works | works | works |
| Wi-Fi hotspot | works | **blocked**: addresses, names and forwarding | needs trying |
| WireGuard or VPN you connect | works | works | works |
| This computer as a VPN server | blocked | blocked | blocked |
| New connections coming in through a VPN | blocked | blocked | blocked |
| Virtual machines (libvirt) | works | guests may lose the network | libvirt has a zone for it |
| Docker, or podman as root: containers' own network | works | may be blocked | Docker adds its own zone |
| **Ports published by Docker, or by podman as root** | **stay reachable from outside** | the same, says Docker [S] | the same as shipped (`StrictForwardPorts=no`) |
| Ports published by podman without root | blocked | blocked | blocked |
| Finding printers (mDNS) and printing | works | works | finding them may fail |
| KDE Connect (1714 to 1764) | blocked, unless this computer connects first | blocked; CachyOS allows it | blocked |
| LocalSend (53317) | cannot receive | cannot receive | cannot receive |
| Steam from this computer to another (27031 to 27036) | blocked | blocked | blocked |
| SSH into this computer | **blocked** | blocked unless allowed | allowed |

Two things to know:

- **The hotspot in Settings probably does not work on CachyOS today.** NetworkManager uses `nft`
  when it is there and puts its permissions in a table of its own [S]. In nftables, "accept" in one
  table does not overrule "drop" in another; NetworkManager's own source says so [S]. Other people
  report the same with ufw. This is a separate fault, worth a test of its own.
- **Published container ports stay open.** Only advanced users have them, but the row's promise is
  not true for them.

An SSH connection that is open while the switch is pressed should go on [I, to try]; the next one
is refused. Someone who sits elsewhere could lock themselves out.

## 6. When the person has a firewall or rules already

| Found | What Settings does |
|---|---|
| ufw with `ENABLED=yes` | switches `ufw.service`; its rules and `ufw.conf` are never written |
| ufw installed, `ENABLED=no` | ufw counts as not set up: Sash's rules are used |
| firewalld installed | switches `firewalld.service`; zones are never changed |
| `nftables.service`, `iptables.service` or `ip6tables.service` enabled | no switch: "Your own rules" |
| Both ufw and firewalld enabled | no switch: "Two firewalls are on" |
| Another product, or rules loaded by hand | cannot be seen without root; Sash's table is added beside it and only blocks more |

Limits:

- After "off" in Settings, a person may run `sudo ufw enable` in a terminal. ufw then loads its
  rules without its unit [I], and the row says off although it is on. That is the harmless way to
  be wrong.
- `ENABLED=no` can also mean that someone turned ufw off for a while. Sash's rules then do not
  know that person's exceptions. Their file is untouched and `sudo ufw enable` brings them back.

## 7. What the row shows

The switch shows the state read back from systemd, never what was pressed.

| State | Line under "Firewall" | Switch |
|---|---|---|
| Off, nothing set up | Blocks connections you did not start. Asks for your password. | off |
| On, Sash's rules | Blocks connections you did not start | on |
| On, ufw or firewalld | On, through ufw. Its own rules decide what may come in. | on |
| Off, ufw or firewalld | Turns on ufw, which is already set up on this computer | off |
| ufw or firewalld on, but set to let everything in | On, through ufw, but it lets everything in | on |
| Own rules (nftables, iptables) | This computer has firewall rules of its own. Sash leaves them alone. | none |
| Two on | Two firewalls are on: Sash's and ufw. | on; off removes Sash's |
| Waiting for the password, or working | Waiting for your password | disabled |
| Cancelled, or wrong password | back to the state before, no error | as before |
| Failed | Could not be switched on. Restart the computer and try again. | off |
| systemd does not answer | Not available | none |

- "Lets everything in" is `DEFAULT_INPUT_POLICY="ACCEPT"` in `/etc/default/ufw` (readable by all
  [S]) or firewalld's default zone `trusted` (readable without a password [S]).
- "Restart" is the likely cure on Arch: after a kernel update the running kernel's modules are gone
  from the disk, so `nft` may not find what it needs [I].
- If the SSH service is enabled and Sash's rules would be used, one more line: "Other computers can
  no longer log in to this one with SSH."
- While Sash's rules are on: "Phones, LocalSend and Steam on your network cannot reach this
  computer."
- No port, address, rule or zone name is shown or logged.

The drawing should be on a board first, as the rule for new parts asks.

## 8. Single apps and ports: wait

Yes, wait. A first version without them is honest and small, and ufw and firewalld already have
their own ways. But KDE Connect, LocalSend, Steam and SSH will be missed quickly.

The second step should be a few fixed switches with plain names ("Phone and nearby sharing",
"Steam on my network", "Log in from another computer"), each a fixed rules file and unit like the
first. A free list of ports would need a root program that reads what a user typed; that is a much
larger question. "Allow this app?" pop-ups are not proposed.

## 9. Removing Sash

- Switched off first: nothing is left.
- Removed while on: the rules stay until the next restart, then are gone, because the unit and its
  file are gone. Sash's install scripts never stop anything, and this does not change that.
- systemd's link in `/etc` stays behind and points to nothing. **If Sash is installed again, its
  firewall comes back on by itself.** The removal instructions should say "turn the firewall off in
  Settings first".
- ufw and firewalld stay in the state they were left in, with all their rules.
- `tools/switch-to-packages.sh` and `tools/install-sash.sh` must handle the two new files.

## 10. Testing in the guest

The Arch guest (`tools/vm/arch.py`) is enough, without a second machine: a network namespace in the
guest, joined by a virtual cable, plays "another computer on the network", over IPv4 and IPv6.
Each test starts from the guest's clean disk.

| | How |
|---|---|
| Sash's rules | the neighbour tries an ordinary TCP and UDP port, SSH, ping, mDNS; before, on, off, after a restart |
| Outgoing | the guest connects to the neighbour while it is on |
| ufw | from Arch's package, set up as CachyOS's script does it; a rule of the person's own is still there after off and on |
| firewalld | from Arch's package; the same, with an exception in the zone |
| Own nftables rules | the row has no switch and their rules are unchanged |
| Second firewall later | ufw enabled while Sash's is on; after a restart only ufw's rules are there |
| One prompt | count polkit's questions for on and for off; cancel; wrong password |
| Hotspot | a shared connection on a virtual Wi-Fi card (`mac80211_hwsim`), or on the virtual cable; with each firewall |
| Containers, virtual machines | a rootful and a rootless podman container with a published port; libvirt's default network |
| Open SSH connection | goes on when the switch is pressed |
| Failure | a broken rules file: nothing loaded, the row says so |
| Removal | remove the packages while it is on, restart, look for the table |

Settings' own tests use a stand-in for `systemctl` and made-up files, never the real ones. The
rules file is also checked with `nft --check` in the guest.

Not testable there: real phones, printers, Steam, and a real Wi-Fi card. Those are for a try by
hand.

## 11. Recommendation and steps

**Build the switch as in "The short answer".** Main reason: it works on CachyOS, EndeavourOS and
plain Arch, never fights a firewall that is there, and adds no root program.

**Main risk:** something the person uses stops working and they do not connect it with the switch.
The lines in part 7 and the second step are the answer to that.

1. **Tell the truth first:** the row reads all the states in part 6, and the two mistakes in part 1
   are fixed. Read-only, no password.
2. **ufw and firewalld:** the switch for those already set up, the prompt, all row states; the guest
   tests for them. This is the step to try on CachyOS.
3. **Sash's rules:** the unit and the rules file in `sash-core` (dependency: nftables), in
   `tools/install-sash.sh` and the PKGBUILD, never enabled by an install script; the rest of the
   guest tests; docs/trust.md and the removal instructions.
4. **Later, its own yes:** the few fixed exceptions of part 8.

A stop after each. The hotspot under ufw is looked at in step 2's tests and reported, not fixed
there.

What it adds: no crate; `nftables` as a named dependency of `sash-core`; `/usr/bin/systemctl` run
by Settings with fixed arguments; two installed files. ufw and firewalld are never installed by
Sash. The switch is the system's state, not a Sash setting, so the closed settings list does not
change.

## 12. Questions for the owner

1. Should the switch use ufw or firewalld when they are there, and Sash's own rules only when there
   is nothing? *Recommended: yes.*
2. May the switch also turn **off** a firewall Sash did not set up, such as CachyOS's ufw, with its
   rules kept? *Recommended: yes, after the password.*
3. On a computer with no firewall, should it stay off until the person turns it on? *Recommended:
   yes.*
4. Should Sash's own rules block SSH into the computer too, with a line that says so?
   *Recommended: yes.*
5. Can switches for single things (phone, LocalSend, Steam, SSH) wait for a second step?
   *Recommended: yes.*

## Sources

Read on 2026-12-28.

- Arch's packages from geo.mirror.pkgbuild.com: nftables 1:1.1.7-3 (`nftables.conf`,
  `nftables.service`), ufw 0.36.2-7 (`ufw.conf`, `/etc/default/ufw`, `before.rules`,
  `before6.rules`, `ufw-init`, `ufw-init-functions`, `ufw.service`), firewalld 2.5.2-2
  (`firewalld.conf`, `public.xml`, the service files for KDE Connect and Steam, polkit policies,
  unit). Sizes, licences and dependencies: archlinux.org's package pages for these and for base,
  iproute2, iptables and python-firewall.
- CachyOS: github.com/CachyOS/cachyos-calamares, `src/scripts/enable-ufw`;
  CachyOS/New-Cli-Installer, `gucc/src/firewall.cpp`; CachyOS/wiki, `post_install_setup.mdx`.
- archinstall: `archinstall/applications/firewall.py` and its application menu.
- EndeavourOS: endeavouros-team/discovery.endeavouros.com, `firewalld.mdx`.
- NetworkManager 1.58.1: `src/core/nm-firewall-utils.c`, `nm-setting-ip4-config.c`.
- systemd v263: `src/core/dbus-util.c`, `src/core/dbus-unit.c`, `src/systemctl/systemctl-enable.c`,
  `systemctl-util.c`; the installed `org.freedesktop.systemd1.policy`.
- polkit 128: `polkitbackendinteractiveauthority.c`.
- firewalld v2.5.2: `src/firewall/server/firewalld.py`.
- libvirt v12.10.0: `src/network/network_nftables.c`, `src/network/meson.build`. netavark:
  `src/firewall/nft.rs`. Docker's documentation: "Packet filtering and firewalls", "Docker with
  nftables".
- LocalSend's README (port 53317).
- Reports of hotspots without addresses under ufw: a web search only (Launchpad, the Arch forum);
  the reports themselves were not opened.
- Not read: the Arch wiki, the nftables wiki and Arch's GitLab, which refuse automated reading.
  Manjaro and Garuda were not looked up.
