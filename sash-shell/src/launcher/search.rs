// SPDX-License-Identifier: Apache-2.0

//! What a search shows (design 78): one best match, then three apps, three files and
//! three settings; a sum's answer; or, when nothing matches, where else to look.
//!
//! The order: names that start with what is typed, then other names (a later word, the
//! initials, the generic name), then keywords; the most used first in each. The best
//! match is an app or a setting (an app first when they are equal); a file only when
//! neither matches, once the search for files is done: what comes later never changes
//! what Enter opens.

use std::cmp::Reverse;

use sash_text::ClientText;
use sash_ui::apps::Apps;

use super::{
    find::{Found, StoreApp},
    settings_list,
    sums::Answer,
    usage::Usage,
};

/// Apps and settings under the best match.
const SHOWN: usize = 3;

/// One thing found.
#[derive(Clone)]
pub enum Hit {
    App(usize),
    Setting(settings_list::Hit),
    File(Found),
    Sum(Answer),
    /// "Open in Calculator".
    Calculator,
    /// The app of the catalogue on the computer.
    Store(StoreApp),
    /// "Look in every folder", and whether that was done already.
    Everywhere,
    /// "Search the web".
    Web,
}

#[derive(Default)]
pub struct Results {
    /// What Enter opens.
    pub best: Option<Hit>,
    pub sections: Vec<(&'static str, Vec<Hit>)>,
    /// Nothing matched (the design's page for it).
    pub nothing: bool,
    /// Still looking for files, with nothing else to show.
    pub looking: bool,
}

impl Results {
    /// Every hit in the order shown.
    pub fn hits(&self) -> impl Iterator<Item = &Hit> {
        self.best
            .iter()
            .chain(self.sections.iter().flat_map(|(_, hits)| hits))
    }
}

/// What came from the search thread for this query.
#[derive(Default)]
pub struct Looked {
    pub files: Vec<Found>,
    /// The search for files is over (or there is none).
    pub done: bool,
    /// Every folder was, or is being, looked in.
    pub wide: bool,
    pub store: Option<StoreApp>,
}

/// How well app `i` matches: its class (0 the name starts with it, 1 another name, 2 a
/// keyword), then the most used, how it matches, launched last, the shorter name.
pub type Rank = (u8, bool, Reverse<u32>, u8, usize, usize, usize);

pub fn rank(apps: &Apps, i: usize, query: &str, launched: &[String], used: &Usage) -> Option<Rank> {
    let e = apps.entries.get(i)?;
    let name = e.name.match_rank(query);
    let generic = e
        .generic_name
        .as_ref()
        .and_then(|g| g.match_rank(query))
        .filter(|&r| r <= 4)
        .map(|r| 10 + r);
    // Only at a word's start: one that merely contains the letters says nothing.
    let keyword = e
        .keywords
        .iter()
        .filter_map(|k| k.match_rank(query))
        .filter(|&r| r <= 2)
        .min()
        .map(|r| 20 + r);
    let how = [name, generic, keyword].into_iter().flatten().min()?;
    let class = match how {
        0 | 1 => 0,
        2..20 => 1,
        _ => 2,
    };
    let last = launched
        .iter()
        .position(|id| *id == e.id)
        .unwrap_or(usize::MAX);
    // The whole name is that app, however often another is used.
    Some((
        class,
        how != 0,
        Reverse(used.starts(&e.id)),
        how,
        last,
        e.name.len(),
        i,
    ))
}

/// The apps that match, the best first.
pub fn apps_for(apps: &Apps, query: &str, launched: &[String], used: &Usage) -> Vec<Rank> {
    let mut found: Vec<Rank> = apps
        .listed()
        .into_iter()
        .filter_map(|i| rank(apps, i, query, launched, used))
        .collect();
    found.sort();
    found
}

/// What to show for `query`.
pub fn results(
    apps: &Apps,
    query: &str,
    launched: &[String],
    used: &Usage,
    sum: Option<Answer>,
    looked: &Looked,
) -> Results {
    if let Some(sum) = sum {
        let also = if apps.calculator.is_some() {
            vec![("Also", vec![Hit::Calculator])]
        } else {
            Vec::new()
        };
        return Results {
            best: Some(Hit::Sum(sum)),
            sections: also,
            ..Results::default()
        };
    }
    let mut ranked = apps_for(apps, query, launched, used).into_iter().peekable();
    let mut settings = if apps.settings.is_some() {
        settings_list::search(query)
    } else {
        Vec::new()
    }
    .into_iter()
    .peekable();
    let mut files = looked.files.clone().into_iter();
    let best = match (ranked.peek(), settings.peek()) {
        (Some(app), Some((class, _))) if app.0 <= *class => ranked.next().map(|r| Hit::App(r.6)),
        (_, Some(_)) => settings.next().map(|(_, h)| Hit::Setting(h)),
        (Some(_), None) => ranked.next().map(|r| Hit::App(r.6)),
        (None, None) if looked.done => files.next().map(Hit::File),
        (None, None) => None,
    };
    let mut sections = Vec::new();
    let mut section = |name, hits: Vec<Hit>| {
        if !hits.is_empty() {
            sections.push((name, hits));
        }
    };
    section("Apps", ranked.take(SHOWN).map(|r| Hit::App(r.6)).collect());
    section("Files", files.map(Hit::File).collect());
    section(
        "Settings",
        settings.take(SHOWN).map(|(_, h)| Hit::Setting(h)).collect(),
    );
    let nothing = best.is_none() && sections.is_empty();
    if nothing && looked.done {
        let mut hits: Vec<Hit> = looked.store.iter().cloned().map(Hit::Store).collect();
        if !looked.wide {
            hits.push(Hit::Everywhere);
        }
        hits.push(Hit::Web);
        sections.push(("Look somewhere else", hits));
    }
    Results {
        best,
        nothing: nothing && looked.done,
        looking: nothing && !looked.done,
        sections,
    }
}

/// What is left of the best match's name after what is typed.
pub fn completion(apps: &Apps, best: &Hit, typed: &str) -> Option<ClientText> {
    let name = match best {
        Hit::App(i) => apps.name(*i),
        Hit::Setting(h) => ClientText::from(h.name()),
        Hit::File(f) => f.name.clone(),
        _ => return None,
    };
    name.rest_after(typed).filter(|rest| !rest.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::desktop;

    fn app(id: &str, name: &str, extra: &str) -> desktop::DesktopEntry {
        let text =
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/true\n{extra}");
        desktop::parse(text.as_bytes(), id, "", None).unwrap()
    }

    fn order(apps: &Apps, query: &str, launched: &[String]) -> Vec<String> {
        apps_for(apps, query, launched, &Usage::default())
            .into_iter()
            .map(|r| apps.entries[r.6].id.clone())
            .collect()
    }

    /// The owner's examples (2026-12-20): "fi" put Calculator before Files and "se"
    /// put Discord before Settings, because every app whose name or keywords held
    /// the letters was listed alphabetically.
    #[test]
    fn names_that_start_with_the_query_come_first() {
        let apps = Apps::from_entries(vec![
            app("calc.desktop", "Calculator", "Keywords=finance;math;\n"),
            app(
                "discord.desktop",
                "Discord",
                "GenericName=Internet Messenger\nKeywords=chat;voip;user;\n",
            ),
            app("files.desktop", "Files", ""),
            app("settings.desktop", "Settings", "Keywords=preferences;\n"),
            app("monitor.desktop", "System monitor", ""),
        ]);
        assert_eq!(order(&apps, "fi", &[])[0], "files.desktop");
        assert_eq!(order(&apps, "fi", &[]), ["files.desktop", "calc.desktop"]);
        assert_eq!(order(&apps, "se", &[])[0], "settings.desktop");
        assert_eq!(order(&apps, "mon", &[]), ["monitor.desktop"]);
        assert_eq!(order(&apps, "symo", &[]), ["monitor.desktop"]);
        // A keyword that only contains the letters does not match at all.
        assert!(!order(&apps, "nan", &[]).contains(&"calc.desktop".to_owned()));
    }

    #[test]
    fn equal_matches_prefer_the_app_used_last() {
        let apps = Apps::from_entries(vec![
            app("a.desktop", "Signal", ""),
            app("b.desktop", "Sigil", ""),
        ]);
        assert_eq!(order(&apps, "si", &[]), ["b.desktop", "a.desktop"]);
        assert_eq!(
            order(&apps, "si", &["a.desktop".into()]),
            ["a.desktop", "b.desktop"]
        );
    }

    #[test]
    fn the_most_used_come_first_in_their_class() {
        let apps = Apps::from_entries(vec![
            app("a.desktop", "Signal", ""),
            app("b.desktop", "Sigil", ""),
            app("c.desktop", "Big Sig", ""),
            app("d.desktop", "Sig", ""),
        ]);
        let mut used = Usage::default();
        used.note(
            ["a.desktop", "b.desktop", "c.desktop", "d.desktop"].into_iter(),
            1,
        );
        for _ in 0..9 {
            used.started("c.desktop");
        }
        used.started("a.desktop");
        let ids: Vec<usize> = apps_for(&apps, "sig", &[], &used)
            .iter()
            .map(|r| r.6)
            .collect();
        // The whole name; the used one; the other; only then a later word.
        assert_eq!(ids, [3, 0, 1, 2]);
    }

    #[test]
    fn a_file_is_best_only_when_nothing_else_is_and_the_search_is_over() {
        let apps = Apps::from_entries(vec![app("a.desktop", "Camera", "")]);
        let file = Found {
            path: "/x/cat.png".into(),
            name: "cat.png".into(),
            folder: "x".into(),
            at: 0,
        };
        let mut looked = Looked {
            files: vec![file],
            ..Looked::default()
        };
        let find =
            |q: &str, looked: &Looked| results(&apps, q, &[], &Usage::default(), None, looked);
        assert!(matches!(find("ca", &looked).best, Some(Hit::App(0))));
        assert!(find("cat", &looked).best.is_none(), "it may still change");
        looked.done = true;
        assert!(matches!(find("cat", &looked).best, Some(Hit::File(_))));
        looked.files.clear();
        let nothing = find("cat", &looked);
        assert!(nothing.nothing && nothing.best.is_none());
        assert_eq!(nothing.hits().count(), 2, "every folder, and the web");
    }
}
