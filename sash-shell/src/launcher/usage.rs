// SPDX-License-Identifier: Apache-2.0

//! When each app was first seen and how often it was started (design 78: a new app is
//! first under All apps for a day with "New" under its name; search puts the most used
//! first). Desktop file ids only, in `$XDG_STATE_HOME/sash/apps-seen` (0600, through the
//! shell's state writer). The first time, every app there is already known, not new.

use std::collections::{BTreeMap, HashSet};

use crate::recents::valid_id;

pub const FILE: &str = "apps-seen";
/// How long an app is new.
pub const NEW_FOR: i64 = 86_400;
/// Apps kept (PROPOSAL).
const MAX_APPS: usize = 2048;
pub const MAX_FILE: u64 = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Seen {
    /// Seconds since the epoch; 0: before the list was kept.
    first: i64,
    starts: u32,
    /// More about it (a newer Sash's), written back.
    more: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    apps: BTreeMap<String, Seen>,
    /// Lines not known here (a newer Sash's), written back.
    others: Vec<String>,
}

impl Usage {
    pub fn parse(text: &str) -> Self {
        let seen = |line: &str| {
            let mut parts = line.splitn(4, '\t');
            let (id, first, starts) = (parts.next()?, parts.next()?, parts.next()?);
            let seen = Seen {
                first: first.parse().ok()?,
                starts: starts.parse().ok()?,
                more: parts.next().unwrap_or_default().to_owned(),
            };
            Some((id.to_owned(), seen))
        };
        let mut usage = Self::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            match seen(line) {
                Some((id, seen)) if valid_id(&id) && usage.apps.len() < MAX_APPS => {
                    usage.apps.insert(id, seen);
                }
                Some(_) => {}
                None => usage.others.push(line.to_owned()),
            }
        }
        usage
    }

    pub fn text(&self) -> String {
        let line = |(id, s): (&String, &Seen)| {
            let more = if s.more.is_empty() { "" } else { "\t" };
            format!("{id}\t{}\t{}{more}{}\n", s.first, s.starts, s.more)
        };
        let others = self.others.iter().map(|l| format!("{l}\n"));
        self.apps.iter().map(line).chain(others).collect()
    }

    /// Notes the installed apps; true when the list changed. An app that is gone is
    /// forgotten, so it is new again when it comes back.
    pub fn note<'a>(&mut self, installed: impl Iterator<Item = &'a str>, now: i64) -> bool {
        let before = self.apps.clone();
        let first = if self.apps.is_empty() { 0 } else { now };
        let ids: HashSet<&str> = installed.filter(|id| valid_id(id)).take(MAX_APPS).collect();
        self.apps.retain(|id, _| ids.contains(id.as_str()));
        for id in ids {
            self.apps.entry(id.to_owned()).or_insert_with(|| Seen {
                first,
                ..Seen::default()
            });
        }
        self.apps != before
    }

    pub fn started(&mut self, id: &str) {
        if let Some(seen) = self.apps.get_mut(id) {
            seen.starts = seen.starts.saturating_add(1);
        }
    }

    pub fn starts(&self, id: &str) -> u32 {
        self.apps.get(id).map_or(0, |s| s.starts)
    }

    pub fn is_new(&self, id: &str, now: i64) -> bool {
        self.apps
            .get(id)
            .is_some_and(|s| s.first > 0 && (0..NEW_FOR).contains(&(now - s.first)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_new_for_a_day_but_not_the_first_ones() {
        let mut u = Usage::default();
        assert!(u.note(["a.desktop", "b.desktop"].into_iter(), 1000));
        assert!(!u.is_new("a.desktop", 1000), "there from the start");
        assert!(!u.note(["b.desktop", "a.desktop"].into_iter(), 2000));
        assert!(u.note(["a.desktop", "b.desktop", "c.desktop"].into_iter(), 3000));
        assert!(u.is_new("c.desktop", 3000) && u.is_new("c.desktop", 3000 + NEW_FOR - 1));
        assert!(!u.is_new("c.desktop", 3000 + NEW_FOR));
        assert!(!u.is_new("c.desktop", 10), "a clock set back");
        u.started("a.desktop");
        u.started("a.desktop");
        u.started("nobody.desktop");
        assert_eq!((u.starts("a.desktop"), u.starts("b.desktop")), (2, 0));
        assert_eq!(Usage::parse(&u.text()), u);
        assert_eq!(Usage::parse("y\t1\t2\n\n"), Usage::default());
        // What a newer Sash wrote is still there after a change.
        let newer = "a.desktop\t0\t1\tpinned\t3\n#format 2\n";
        let mut u = Usage::parse(newer);
        u.started("a.desktop");
        assert_eq!(u.text(), newer.replace("\t1\t", "\t2\t"));
    }
}
