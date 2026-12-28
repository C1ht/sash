// SPDX-License-Identifier: Apache-2.0

//! Who may answer a request: polkitd's identities expanded to users, with their names
//! from /etc/passwd and /etc/group (pure functions over the files' text, so tests use
//! made-up files), and the other small facts the agent reads (the requesting process's
//! name, the current user, the locale). Names stay plain strings here; the agent turns
//! them into client text at its boundary and never logs them.

/// At most this many identities are offered.
pub const MAX_IDENTITIES: usize = 16;
/// The requester's process name is read up to this many bytes.
pub const MAX_COMM: usize = 64;

/// One identity polkitd listed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Raw {
    User(u32),
    Group(u32),
}

/// A line of /etc/passwd that the agent uses.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswdEntry {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

/// A line of /etc/group that the agent uses.
#[derive(Clone, PartialEq, Eq)]
pub struct GroupEntry {
    pub gid: u32,
    pub members: Vec<String>,
}

/// Whether `name` can be written to the helper as one line.
pub fn usable_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= super::MAX_LINE && !name.contains(['\n', '\0'])
}

/// The entries of /etc/passwd (`name:password:uid:gid:gecos:home:shell`). Comments,
/// NIS lines (`+`, `-`), malformed lines and unusable names are skipped.
pub fn parse_passwd(text: &str) -> Vec<PasswdEntry> {
    text.lines()
        .filter_map(|line| {
            if line.starts_with(['#', '+', '-']) {
                return None;
            }
            let mut f = line.split(':');
            let name = f.next()?;
            let _password = f.next()?;
            let uid = f.next()?.parse().ok()?;
            let gid = f.next()?.parse().ok()?;
            usable_name(name).then(|| PasswdEntry {
                name: name.to_owned(),
                uid,
                gid,
            })
        })
        .collect()
}

/// The entries of /etc/group (`name:password:gid:member,member`).
pub fn parse_group(text: &str) -> Vec<GroupEntry> {
    text.lines()
        .filter_map(|line| {
            if line.starts_with(['#', '+', '-']) {
                return None;
            }
            let mut f = line.split(':');
            let _name = f.next()?;
            let _password = f.next()?;
            let gid = f.next()?.parse().ok()?;
            let members = f
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
                .collect();
            Some(GroupEntry { gid, members })
        })
        .collect()
}

/// The users who may answer, as (uid, name): users in the order polkitd gave them,
/// groups expanded to their listed members and then the users whose primary group it
/// is (in /etc/passwd's order); each user once; the current user (`me`) first if
/// present; at most [`MAX_IDENTITIES`]. A uid with no name in /etc/passwd is left out
/// (the helper needs a name), except root, which is always "root".
pub fn expand(
    raw: &[Raw],
    passwd: &[PasswdEntry],
    groups: &[GroupEntry],
    me: Option<u32>,
) -> Vec<(u32, String)> {
    let name_of = |uid: u32| {
        passwd
            .iter()
            .find(|p| p.uid == uid)
            .map(|p| p.name.clone())
            .or_else(|| (uid == 0).then(|| "root".to_owned()))
    };
    let mut out: Vec<(u32, String)> = Vec::new();
    let mut push = |uid: u32, name: String| {
        if !out.iter().any(|(u, _)| *u == uid) {
            out.push((uid, name));
        }
    };
    for r in raw {
        match *r {
            Raw::User(uid) => {
                if let Some(name) = name_of(uid) {
                    push(uid, name);
                }
            }
            Raw::Group(gid) => {
                for g in groups.iter().filter(|g| g.gid == gid) {
                    for member in &g.members {
                        if let Some(p) = passwd.iter().find(|p| &p.name == member) {
                            push(p.uid, p.name.clone());
                        }
                    }
                }
                for p in passwd.iter().filter(|p| p.gid == gid) {
                    push(p.uid, p.name.clone());
                }
            }
        }
    }
    if let Some(me) = me
        && let Some(at) = out.iter().position(|(u, _)| *u == me)
    {
        let mine = out.remove(at);
        out.insert(0, mine);
    }
    out.truncate(MAX_IDENTITIES);
    out
}

/// The requesting process's name: `details["polkit.subject-pid"]` (decimal), then
/// `/proc/<pid>/comm` through `read` (at most [`MAX_COMM`] bytes, trimmed). None when
/// anything is missing or empty.
pub fn requester(
    pid: Option<&str>,
    read: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Option<sash_text::ClientText> {
    let pid: u32 = pid?.trim().parse().ok()?;
    let mut bytes = read(pid)?;
    bytes.truncate(MAX_COMM);
    let trimmed = bytes.trim_ascii();
    (!trimmed.is_empty()).then(|| sash_text::ClientText::new(trimmed))
}

/// Whether the process that asked polkit is systemd or one of its services, by its name:
/// they wait for the answer for a limited time only.
pub fn is_systemd(pid: Option<&str>, read: &dyn Fn(u32) -> Option<Vec<u8>>) -> bool {
    pid.and_then(|p| p.parse().ok())
        .and_then(read)
        .is_some_and(|comm| comm.starts_with(b"systemd"))
}

/// Reads `/proc/<pid>/comm` (the real system; tests inject their own reader).
pub fn read_comm(pid: u32) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(format!("/proc/{pid}/comm")).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_COMM as u64).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The current user: the real uid on the "Uid:" line of /proc/self/status (std
/// only; sash-shell does not depend on nix).
pub fn current_uid() -> Option<u32> {
    uid_from_status(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// The real uid (the first number) of a /proc status file's "Uid:" line.
pub fn uid_from_status(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The locale polkitd is told: LC_ALL, else LC_MESSAGES, else LANG, else
/// "en_US.UTF-8"; empty values count as unset.
pub fn locale(get: &dyn Fn(&str) -> Option<String>) -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(get)
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "en_US.UTF-8".to_owned())
}

/// The action id as shown: ASCII letters, digits, '.', '_' and '-', at most 256
/// bytes; anything else gives an empty id.
pub fn action_id(id: &str) -> String {
    let ok = id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok { id.to_owned() } else { String::new() }
}
