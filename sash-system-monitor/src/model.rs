// SPDX-License-Identifier: Apache-2.0

//! From a reading's processes to what the processes page lists: apps (a process
//! matched to an installed app, with the processes it started) and background
//! processes; sorted busiest first by the chosen column; filtered by the search (names
//! only) and the All / Apps / Background choice. Also the processes the desktop needs,
//! with the warning shown before ending one.
//!
//! Which processes are listed: the user's own and the system's (uids below 1000, and
//! nobody); other people's are left out ("Everyone" needs privileges, owner
//! 2026-12-15). Only the user's own can be ended, paused or reprioritised.

use std::collections::HashMap;

use sash_text::ClientText;
use sash_ui::apps::Apps;

use crate::{os::Target, system::Process};

/// The first uid of a person's account (Debian's FIRST_UID); below it, the system's.
pub const FIRST_UID: u32 = 1000;
/// nobody.
pub const NOBODY: u32 = 65534;

/// Program names that say nothing about the app they run (an interpreter, a sandbox):
/// never matched to an app by name.
const GENERIC: &[&str] = &[
    "sh", "bash", "dash", "zsh", "fish", "env", "flatpak", "bwrap", "python", "python3", "perl",
    "ruby", "node", "java", "gjs", "electron", "xdg-open", "sudo", "systemd",
];

/// The listed groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Apps,
    Background,
}

/// All, Apps or Background (the toolbar's choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Apps,
    Background,
}

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::All, Filter::Apps, Filter::Background];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Apps => "Apps",
            Filter::Background => "Background",
        }
    }

    fn shows(self, group: Group) -> bool {
        match self {
            Filter::All => true,
            Filter::Apps => group == Group::Apps,
            Filter::Background => group == Group::Background,
        }
    }
}

/// The columns, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Column {
    #[default]
    Cpu,
    Memory,
    Disk,
    Network,
    Graphics,
}

impl Column {
    pub const ALL: [Column; 5] = [
        Column::Cpu,
        Column::Memory,
        Column::Disk,
        Column::Network,
        Column::Graphics,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::Cpu => "CPU",
            Column::Memory => "Memory",
            Column::Disk => "Disk",
            Column::Network => "Network",
            Column::Graphics => "Graphics",
        }
    }

    /// Whether a list can be sorted by it (each process's network use cannot be read
    /// without privileges).
    pub fn sortable(self) -> bool {
        self != Column::Network
    }
}

/// What names a row from one reading to the next.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// An installed app, by its desktop file id.
    App(String),
    /// A process on its own.
    Process(Target),
}

/// One process inside an app's row (shown when the row is opened).
#[derive(Clone)]
pub struct Member {
    pub target: Target,
    pub name: ClientText,
    pub cpu: f64,
    pub memory: u64,
    pub disk: Option<f64>,
    pub graphics: Option<f64>,
}

/// A listed row.
#[derive(Clone)]
pub struct Row {
    pub key: RowKey,
    pub group: Group,
    /// The app's name, the friendly name of a background process, or its program.
    pub name: ClientText,
    /// A background process with a friendly name: its program, shown after it.
    pub program: Option<ClientText>,
    /// The app's index in `Apps`.
    pub entry: Option<usize>,
    /// The process the row stands for (the app's first process).
    pub main: Target,
    /// Every process of the row, the main one first.
    pub members: Vec<Member>,
    pub cpu: f64,
    pub memory: u64,
    pub disk: Option<f64>,
    pub graphics: Option<f64>,
    /// Every process of it is paused.
    pub paused: bool,
    /// It is the user's own (it can be ended, paused, reprioritised).
    pub own: bool,
    pub uid: u32,
    /// What the desktop loses when it ends (a warning first).
    pub needed: Option<&'static Needed>,
    pub threads: u32,
    pub nice: i32,
    pub started_at: Option<i64>,
    pub command: ClientText,
    pub exe: Option<std::path::PathBuf>,
    pub flatpak: Option<String>,
    /// The main process's program and command line as they are, for Copy details
    /// (the clipboard; never logged).
    pub program_bytes: Vec<u8>,
    pub command_bytes: Vec<u8>,
}

impl Row {
    pub fn value(&self, column: Column) -> Option<f64> {
        match column {
            Column::Cpu => Some(self.cpu),
            Column::Memory => Some(self.memory as f64),
            Column::Disk => self.disk,
            Column::Network => None,
            Column::Graphics => self.graphics,
        }
    }

    pub fn targets(&self) -> Vec<Target> {
        self.members.iter().map(|m| m.target).collect()
    }
}

/// A process the desktop needs, and the warning before ending it (mockup 28).
#[derive(Debug, PartialEq, Eq)]
pub struct Needed {
    pub program: &'static str,
    pub title: &'static str,
    pub text: &'static str,
    pub button: &'static str,
}

/// The processes the desktop needs (owner, 2026-12-15: "ending what the desktop needs
/// asks first"), by program name.
pub const NEEDED: &[Needed] = &[
    Needed {
        program: "sash-wm",
        title: "End the window manager?",
        text: "It draws every window on the screen. Ending it closes all your apps and \
               logs you out, and anything unsaved is lost.",
        button: "End it and log out",
    },
    Needed {
        program: "sash-shell",
        title: "End the dock and launcher?",
        text: "They disappear, with the lock screen and notifications, until Sash starts \
               them again a moment later.",
        button: "End it",
    },
    Needed {
        program: "Xwayland",
        title: "End X11 apps?",
        text: "Every app that runs through X11 closes at once, and anything unsaved in \
               them is lost.",
        button: "End it",
    },
    Needed {
        program: "pipewire",
        title: "End the sound service?",
        text: "Sound stops in every app until you log in again.",
        button: "End it",
    },
    Needed {
        program: "pipewire-pulse",
        title: "End the sound service?",
        text: "Sound stops in apps that use it until you log in again.",
        button: "End it",
    },
    Needed {
        program: "wireplumber",
        title: "End the sound service?",
        text: "Sound devices stop being set up until you log in again.",
        button: "End it",
    },
    Needed {
        program: "systemd",
        title: "End your session's services?",
        text: "It runs every background service of your session. Ending it logs you out, \
               and anything unsaved is lost.",
        button: "End it and log out",
    },
    Needed {
        program: "dbus-daemon",
        title: "End the message bus?",
        text: "Apps use it to talk to each other and to the desktop. Many stop working \
               until you log in again.",
        button: "End it",
    },
    Needed {
        program: "dbus-broker",
        title: "End the message bus?",
        text: "Apps use it to talk to each other and to the desktop. Many stop working \
               until you log in again.",
        button: "End it",
    },
    Needed {
        program: "xdg-desktop-portal",
        title: "End the desktop portal?",
        text: "Apps in a sandbox can no longer open files or share the screen until it \
               starts again.",
        button: "End it",
    },
];

/// What the desktop loses when a program ends, if anything.
pub fn needed(program: &[u8]) -> Option<&'static Needed> {
    NEEDED.iter().find(|n| n.program.as_bytes() == program)
}

/// Friendly names of background programs (mockup 26), by program name.
const FRIENDLY: &[(&str, &str)] = &[
    ("sash-wm", "Window manager"),
    ("sash-shell", "Dock and launcher"),
    ("Xwayland", "X11 apps"),
    ("pipewire", "Sound"),
    ("pipewire-pulse", "Sound for older apps"),
    ("wireplumber", "Sound devices"),
    ("systemd", "Session services"),
    ("dbus-daemon", "Message bus"),
    ("dbus-broker", "Message bus"),
    ("dbus-broker-launch", "Message bus"),
    ("xdg-desktop-portal", "Desktop portal"),
    ("xdg-document-portal", "Desktop portal files"),
    ("xdg-permission-store", "App permissions"),
    ("NetworkManager", "Network"),
    ("wpa_supplicant", "Wi-Fi"),
    ("iwd", "Wi-Fi"),
    ("bluetoothd", "Bluetooth"),
    ("systemd-logind", "Logins"),
    ("systemd-journald", "System log"),
    ("systemd-udevd", "Devices"),
    ("systemd-resolved", "Name lookup"),
    ("systemd-timesyncd", "Clock"),
    ("polkitd", "Permissions"),
    ("udisksd", "Drives"),
    ("upowerd", "Power"),
    ("packagekitd", "Software updates"),
    ("cupsd", "Printing"),
    ("sshd", "Remote login"),
    ("gvfsd", "Files service"),
    ("gnome-keyring-daemon", "Passwords"),
    ("rtkit-daemon", "Sound priority"),
    ("avahi-daemon", "Local network"),
    ("cron", "Scheduled tasks"),
    ("crond", "Scheduled tasks"),
    ("accounts-daemon", "Accounts"),
];

pub fn friendly(program: &[u8]) -> Option<&'static str> {
    FRIENDLY
        .iter()
        .find(|(p, _)| p.as_bytes() == program)
        .map(|(_, f)| *f)
}

/// Whether a process is listed: the user's own and the system's.
pub fn listed(uid: u32, own: u32) -> bool {
    uid == own || uid < FIRST_UID || uid == NOBODY
}

/// Matches processes to installed apps.
pub struct Matcher {
    by_program: HashMap<String, usize>,
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Matcher {
    pub fn new(apps: &Apps) -> Self {
        let mut by_program: HashMap<String, usize> = HashMap::new();
        for (i, e) in apps.entries.iter().enumerate() {
            if e.hidden {
                continue;
            }
            let argv = e.command(&[]);
            let mut names: Vec<String> = Vec::new();
            if let Some(p) = argv.first() {
                names.push(base_name(p).to_owned());
            }
            if let Some(t) = &e.try_exec {
                names.push(base_name(t).to_owned());
            }
            if let Some(c) = &e.startup_wm_class {
                names.push(c.clone());
            }
            for n in names {
                let n = n.to_ascii_lowercase();
                if n.is_empty() || GENERIC.contains(&n.as_str()) {
                    continue;
                }
                // The first entry that names a program keeps it (a visible app before
                // one hidden from the launcher).
                let visible = !e.no_display;
                match by_program.get(&n) {
                    Some(&j) if visible && apps.entries[j].no_display => {
                        by_program.insert(n, i);
                    }
                    Some(_) => {}
                    None => {
                        by_program.insert(n, i);
                    }
                }
            }
        }
        Self { by_program }
    }

    /// The app a process is, by its Flatpak id or its program.
    pub fn app_of(&self, apps: &Apps, p: &Process) -> Option<usize> {
        if let Some(id) = &p.flatpak
            && let Some(i) = apps.for_app_id(id)
        {
            return Some(i);
        }
        let program = String::from_utf8_lossy(&p.program()).to_ascii_lowercase();
        if GENERIC.contains(&program.as_str()) {
            return None;
        }
        self.by_program.get(&program).copied()
    }
}

/// The rows of a reading: apps first, then background processes; each process in one
/// row.
pub fn rows(processes: &[Process], apps: &Apps, matcher: &Matcher, own: u32) -> Vec<Row> {
    let listed_ps: Vec<&Process> = processes.iter().filter(|p| listed(p.uid, own)).collect();
    let by_pid: HashMap<i32, &Process> = listed_ps.iter().map(|p| (p.pid, *p)).collect();
    // Each own process's app: its own match, else the nearest matched ancestor's
    // (the processes an app started belong to it).
    let own_match: HashMap<i32, usize> = listed_ps
        .iter()
        .filter(|p| p.uid == own)
        .filter_map(|p| matcher.app_of(apps, p).map(|i| (p.pid, i)))
        .collect();
    let mut app_of: HashMap<i32, usize> = HashMap::new();
    for p in &listed_ps {
        if p.uid != own {
            continue;
        }
        let mut at = Some(*p);
        let mut steps = 0;
        while let Some(q) = at {
            if let Some(i) = own_match.get(&q.pid) {
                app_of.insert(p.pid, *i);
                break;
            }
            steps += 1;
            if steps > 64 || q.ppid <= 1 || q.ppid == q.pid {
                break;
            }
            at = by_pid.get(&q.ppid).copied().filter(|r| r.uid == own);
        }
    }
    let mut apps_rows: HashMap<usize, Vec<&Process>> = HashMap::new();
    let mut out = Vec::new();
    for p in &listed_ps {
        match app_of.get(&p.pid) {
            Some(i) => apps_rows.entry(*i).or_default().push(p),
            None => {
                if let Some(row) = background_row(p, own) {
                    out.push(row);
                }
            }
        }
    }
    let mut app_rows: Vec<Row> = apps_rows
        .into_iter()
        .filter_map(|(i, mut ps)| {
            // The first process (the one whose parent is not in the app), earliest
            // started, leads.
            let pids: std::collections::HashSet<i32> = ps.iter().map(|p| p.pid).collect();
            ps.sort_by_key(|p| (pids.contains(&p.ppid), p.start, p.pid));
            app_row(i, &ps, apps)
        })
        .collect();
    app_rows.append(&mut out);
    app_rows
}

fn member(p: &Process) -> Option<Member> {
    Some(Member {
        target: Target::new(p.pid, p.start)?,
        name: ClientText::new(&p.program()),
        cpu: p.cpu,
        memory: p.memory,
        disk: p.disk,
        graphics: p.graphics,
    })
}

fn sum_opt(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.fold(None, |a, v| match (a, v) {
        (None, v) => v,
        (a, None) => a,
        (Some(a), Some(v)) => Some(a + v),
    })
}

fn app_row(entry: usize, ps: &[&Process], apps: &Apps) -> Option<Row> {
    let main = ps.first()?;
    let members: Vec<Member> = ps.iter().filter_map(|p| member(p)).collect();
    if members.is_empty() {
        return None;
    }
    Some(Row {
        key: RowKey::App(apps.entries.get(entry)?.id.clone()),
        group: Group::Apps,
        name: apps.entries[entry].name.clone(),
        program: None,
        entry: Some(entry),
        main: members[0].target,
        cpu: ps.iter().map(|p| p.cpu).sum(),
        memory: ps.iter().map(|p| p.memory).sum(),
        disk: sum_opt(ps.iter().map(|p| p.disk)),
        graphics: sum_opt(ps.iter().map(|p| p.graphics)),
        paused: ps.iter().all(|p| p.state == b'T'),
        own: true,
        uid: main.uid,
        needed: None,
        threads: ps.iter().map(|p| p.threads).sum(),
        nice: main.nice,
        started_at: main.started_at,
        command: ClientText::new(&main.cmdline),
        exe: main.exe.clone(),
        flatpak: main.flatpak.clone(),
        program_bytes: main.program(),
        command_bytes: main.cmdline.clone(),
        members,
    })
}

/// A process's own row: a background process, or one process of an app (its row
/// opened).
pub fn process_row(p: &Process, own: u32) -> Option<Row> {
    background_row(p, own)
}

fn background_row(p: &Process, own: u32) -> Option<Row> {
    let m = member(p)?;
    let program = p.program();
    let friendly = friendly(&program);
    Some(Row {
        key: RowKey::Process(m.target),
        group: Group::Background,
        name: friendly.map_or_else(|| ClientText::new(&program), ClientText::from),
        program: friendly.map(|_| ClientText::new(&program)),
        entry: None,
        main: m.target,
        cpu: p.cpu,
        memory: p.memory,
        disk: p.disk,
        graphics: p.graphics,
        paused: p.state == b'T',
        own: p.uid == own,
        uid: p.uid,
        needed: if p.uid == own { needed(&program) } else { None },
        threads: p.threads,
        nice: p.nice,
        started_at: p.started_at,
        command: ClientText::new(&p.cmdline),
        exe: p.exe.clone(),
        flatpak: p.flatpak.clone(),
        program_bytes: program.clone(),
        command_bytes: p.cmdline.clone(),
        members: vec![m],
    })
}

/// Busiest first by `column`, ties by name; apps before background processes.
pub fn sort(rows: &mut [Row], column: Column) {
    rows.sort_by(|a, b| {
        let group = |r: &Row| r.group == Group::Background;
        group(a).cmp(&group(b)).then_with(|| {
            let v = |r: &Row| r.value(column).unwrap_or(-1.0);
            v(b).total_cmp(&v(a))
                .then_with(|| a.name.cmp_caseless(&b.name))
        })
    });
    for r in rows.iter_mut() {
        if r.members.len() > 1 {
            let lead = r.members.remove(0);
            r.members.sort_by(|a, b| {
                let v = |m: &Member| match column {
                    Column::Cpu => m.cpu,
                    Column::Memory => m.memory as f64,
                    Column::Disk => m.disk.unwrap_or(-1.0),
                    Column::Network => 0.0,
                    Column::Graphics => m.graphics.unwrap_or(-1.0),
                };
                v(b).total_cmp(&v(a))
            });
            r.members.insert(0, lead);
        }
    }
}

/// Whether a row matches the search: its name or program (never what it does).
pub fn matches(row: &Row, query: &str) -> bool {
    let query = query.trim();
    query.is_empty()
        || row.name.contains_caseless(query)
        || row
            .program
            .as_ref()
            .is_some_and(|p| p.contains_caseless(query))
        || row.members.iter().any(|m| m.name.contains_caseless(query))
}

/// The rows shown, and how many processes they hold of how many listed.
pub struct Shown {
    pub rows: Vec<Row>,
    pub processes: usize,
    pub of: usize,
}

pub fn shown(all: &[Row], filter: Filter, query: &str) -> Shown {
    let of = all.iter().map(|r| r.members.len()).sum();
    let rows: Vec<Row> = all
        .iter()
        .filter(|r| filter.shows(r.group) && matches(r, query))
        .cloned()
        .collect();
    let processes = rows.iter().map(|r| r.members.len()).sum();
    Shown {
        rows,
        processes,
        of,
    }
}

/// "3 of 398 processes match." / "1 of 398 processes matches."
pub fn match_line(n: usize, of: usize) -> String {
    format!(
        "{n} of {of} processes {}. The totals above are for the whole system.",
        if n == 1 { "matches" } else { "match" }
    )
}

#[cfg(test)]
mod tests;
