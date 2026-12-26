// SPDX-License-Identifier: Apache-2.0

//! One app: its page, its screenshots large, all its reviews, and what it can reach.

use std::rc::Rc;

use sash_text::ClientText;
use sash_ui::{
    Symbol, Text,
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Node, NodeId, Paint, Size, TextStyle},
};

use super::{
    BAR, Fetched, Job, LIST, Menu, Outcome, Page, SoftwareApp, Target, insets,
    parts::{self, Pill, SMALL, STAR, count, date, hairline, size_text, space, time_left},
};
use crate::{
    catalog::Listing,
    flatpak::{Files, Permissions, Reach},
    online::{Review, Stars},
};

const BAND: i32 = 233;
const PADDING: i32 = 44;
const ICON: i32 = 144;
/// The row of screenshots.
const SHOT: i32 = 350;
const SHOT_WIDTH: i32 = 560;
const SHOT_GAP: i32 = 21;
const ARROW: i32 = 44;
/// The two columns.
const REACH_COLUMN: i32 = 386;
const COLUMNS_GAP: i32 = 55;
/// Under this width everything is one column.
const ONE_COLUMN: i32 = 866;
const RATED_COLUMN: i32 = 280;
/// Reviews on the app's page, and the most lines of one there and on their own page.
const REVIEWS: usize = 4;
const REVIEW_LINES: (usize, usize) = (5, 34);
const AVERAGE: TextStyle = TextStyle::new(55.0, 600);
/// The shown screenshot, large, and the small ones under it.
const LARGE: (i32, i32) = (1200, 750);
const THUMB: (i32, i32) = (97, 61);

/// The orders of the reviews.
pub(super) const REVIEW_SORTS: [&str; 3] = ["Newest first", "Best first", "Worst first"];

/// The switches of "What it can reach".
const SWITCHES: [(Reach, Symbol, &str); 4] = [
    (Reach::Files, Symbol::Folder, "Your files"),
    (Reach::Sound, Symbol::Microphone, "Sound and microphone"),
    (Reach::Devices, Symbol::Camera, "Camera and other devices"),
    (Reach::Network, Symbol::World, "The internet"),
];

/// "Pictures, Videos and Downloads".
fn places(p: &Permissions) -> String {
    let Files::Folders(folders) = &p.files else {
        return String::new();
    };
    let names: Vec<&str> = folders.iter().map(|f| f.title()).collect();
    match names.as_slice() {
        [] => "Some folders".into(),
        [one] => (*one).into(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// What the app may do, in rows: a glyph, a title and a sentence.
fn reaches(p: &Permissions) -> Vec<(Symbol, &'static str, String)> {
    let mut rows = Vec::new();
    rows.push(match &p.files {
        Files::Host => (
            Symbol::Folder,
            "Your files",
            "It can open and save anywhere on this computer you can.".into(),
        ),
        Files::Home => (
            Symbol::Folder,
            "Your files",
            "It can open and save anywhere in your home folder.".into(),
        ),
        Files::Folders(_) => (
            Symbol::Folder,
            "Some of your files",
            format!("It can open {}.", places(p)),
        ),
        Files::None => (
            Symbol::Folder,
            "Only files you pick",
            "It sees a file once you open it there yourself.".into(),
        ),
    });
    rows.push((
        Symbol::Desktop,
        "Your screen",
        "It can take a picture of it after asking you.".into(),
    ));
    rows.push(if p.network {
        (
            Symbol::World,
            "The internet",
            "It can go online on its own.".into(),
        )
    } else {
        (
            Symbol::World,
            "No internet",
            "It works without a connection.".into(),
        )
    });
    rows.push(match (p.sound, p.allows(Reach::Devices)) {
        (false, false) => (
            Symbol::Microphone,
            "No microphone or camera",
            "It has not asked for either.".into(),
        ),
        (true, false) => (
            Symbol::Microphone,
            "Sound and microphone",
            "It can play sound and listen.".into(),
        ),
        (false, true) => (
            Symbol::Camera,
            "Camera and other devices",
            "It can use what is plugged in.".into(),
        ),
        (true, true) => (
            Symbol::Camera,
            "Microphone, camera and devices",
            "It can listen and use what is plugged in.".into(),
        ),
    });
    rows
}

impl SoftwareApp {
    /// What is said under the name while something happens, or went wrong.
    pub(super) fn happening(&self, id: &str) -> Option<String> {
        if let Some((Some(first), job)) = self.jobs.first()
            && first == id
        {
            let what = match job {
                Job::Install => "Installing.",
                Job::Update => "Updating.",
                _ => return Some("Removing.".into()),
            };
            let size = self
                .updates
                .iter()
                .find(|u| u.id == id)
                .and_then(|u| u.size)
                .or_else(|| self.sizes.get(id).copied());
            let Some((percent, size)) = self.running.as_ref().and_then(|r| r.percent).zip(size)
            else {
                return Some(what.into());
            };
            let done = size_text(size * u64::from(percent.min(100)) / 100);
            let mut text = format!("{what} {done} of {}", size_text(size));
            if let Some(left) = self.left() {
                text.push_str(", ");
                text.push_str(&left);
            }
            text.push('.');
            return Some(text);
        }
        if self.checking.as_deref() == Some(id) {
            return Some("Looking at what it asks for.".into());
        }
        if self.jobs.iter().any(|(j, _)| j.as_deref() == Some(id)) {
            return Some("Waiting for another app.".into());
        }
        self.failed.get(id).map(|(_, outcome)| {
            match outcome {
                Outcome::Offline => {
                    "It failed because the connection was lost. Retry starts it again."
                }
                Outcome::NoSpace => "It failed because the disk is full.",
                _ => "That did not work. Retry starts it again.",
            }
            .into()
        })
    }

    /// The time the running job still takes, judged from how fast it has gone.
    pub(super) fn left(&self) -> Option<String> {
        let running = self.running.as_ref()?;
        let (since, from) = running.since?;
        let percent = running.percent?;
        let took = since.elapsed().as_secs_f64();
        let done = percent.checked_sub(from).filter(|d| *d >= 5)?;
        (took >= 3.0).then(|| time_left(took / f64::from(done) * f64::from(100 - percent.min(100))))
    }

    pub(super) fn build_app(&mut self, content: NodeId, id: &str) {
        let listing = self.listing(id).cloned();
        let narrow = self.narrow();
        let pad = if narrow { 17 } else { PADDING };
        let width = self.column_width(pad);
        self.app_band(content, id, listing.as_ref(), width);
        let page = self.ui.add(
            content,
            Node::column()
                .width(Size::Fixed(width))
                .padding(insets(0, 0, PADDING, 0)),
        );
        self.facts(page, id, listing.as_ref(), width);
        let Some(l) = listing else {
            let text = "This app is not in Flathub's catalogue.";
            self.ui.add(page, space(21));
            self.say(page, text, TextStyle::BODY, TextLevel::Secondary);
            return;
        };
        if self.online_shown() && !l.screenshots.is_empty() {
            self.shot_row(page, &l, width);
        }
        let one = width < ONE_COLUMN;
        let row = self.ui.add(
            page,
            if one {
                Node::column()
            } else {
                Node::row().spacing(COLUMNS_GAP).align(Align::Start)
            }
            .width(Size::Flex(1)),
        );
        let left_width = if one {
            width
        } else {
            width - COLUMNS_GAP - REACH_COLUMN
        };
        let left = self
            .ui
            .add(row, Node::column().width(Size::Fixed(left_width)));
        self.about(left, &l, left_width);
        let right_width = if one { width } else { REACH_COLUMN };
        let right = self
            .ui
            .add(row, Node::column().width(Size::Fixed(right_width)));
        self.reach_rows(right, id, right_width);
        if self.online_shown() {
            self.ratings_and_reviews(page, &l, width);
        }
        let title = match l.categories.first() {
            Some(crate::catalog::Category::Games) => "More to play",
            _ if l.has_tag(&["Photography"]) => "More for photos",
            _ => "More like this",
        };
        self.similar(page, &l, title, 3, width);
    }

    /// The top of the page, edge to edge in the app's colour.
    fn app_band(&mut self, content: NodeId, id: &str, l: Option<&Listing>, width: i32) {
        let brand = self.brand(id);
        let small = width < 620;
        let band = self.ui.add(
            content,
            Node::column()
                .width(Size::Flex(1))
                .fill(Paint::Token(brand.fill))
                .radius(0.0)
                .align(Align::Center)
                .padding(if small {
                    insets(21, 0, 21, 0)
                } else {
                    insets(0, 0, 0, 0)
                }),
        );
        let mut row = Node::row()
            .width(Size::Fixed(width))
            .spacing(if small { 13 } else { 29 })
            .align(Align::Center);
        if !small {
            row = row.height(Size::Fixed(BAND));
        }
        let row = self.ui.add(band, row);
        self.app_icon(row, id, if small { 72 } else { ICON });
        let names = self.ui.add(row, Node::column().width(Size::Flex(1)));
        let (ink, soft) = (TextLevel::Fixed(brand.ink), TextLevel::Fixed(brand.soft));
        self.title(names, self.name_of(id));
        if let Some(t) = self.ui.tree().get(names).and_then(|n| n.children().last()) {
            let t = *t;
            self.ui.set_level(t, ink);
        }
        if let Some(l) = l {
            self.ui.add(names, space(5));
            self.say(names, l.summary.clone(), TextStyle::BODY, ink);
        }
        self.ui.add(names, space(8));
        if let Some(text) = self.happening(id) {
            self.say(names, text, SMALL, soft);
        } else if let Some(l) = l {
            let line = self
                .ui
                .add(names, Node::row().spacing(13).align(Align::Center));
            if let Some(maker) = &l.developer {
                let link = self.ui.add(
                    line,
                    Node::row()
                        .radius(5.0)
                        .pressable(Text::Client(maker.prefixed("Apps by"))),
                );
                self.say(link, maker.clone(), SMALL, soft);
                self.targets
                    .push((link, Target::Go(Page::Maker(id.to_owned()))));
            }
            if l.verified {
                let mark = self
                    .ui
                    .add(line, Node::row().spacing(5).align(Align::Center));
                self.glyph(mark, Symbol::Verified, 15, soft);
                self.say(mark, "Verified", SMALL, soft);
            }
        }
        let actions = if small {
            self.ui.add(band, space(13));
            self.ui
                .add(band, Node::row().width(Size::Fixed(width)).spacing(13))
        } else {
            self.ui.add(row, Node::row().spacing(29))
        };
        let busy = self.jobs.iter().any(|(j, _)| j.as_deref() == Some(id));
        if self.installed.contains_key(id) && !busy {
            let remove = self.ui.add(
                actions,
                Node::stack()
                    .height(Size::Fixed(44))
                    .padding(insets(0, 21, 0, 21))
                    .align(Align::Center)
                    .radius(22.0)
                    .fill(Paint::Token(brand.quiet))
                    .pressable(self.named("Remove", id)),
            );
            self.say(remove, "Remove", TextStyle::CLOCK, ink);
            self.targets
                .push((remove, Target::AskRemove(id.to_owned())));
        }
        self.pill(actions, id, Pill::Big(brand));
    }

    /// The strip of facts: rating, size, version, files, licence.
    fn facts(&mut self, page: NodeId, id: &str, l: Option<&Listing>, width: i32) {
        let now = self.now();
        let mut facts: Vec<(Text, bool, String)> = Vec::new();
        if self.online_shown() {
            let stars = self.stars_of(l);
            facts.push(match (&self.ratings, stars) {
                (_, Some(s)) if s.total() > 0 => (
                    format!("{:.1}", s.average().unwrap_or(0.0)).into(),
                    true,
                    count(s.total() as usize, "rating", "ratings"),
                ),
                (Fetched::Waiting, _) => ("\u{2026}".into(), false, "ratings".into()),
                (Fetched::Failed, _) => ("Not known".into(), false, "ratings".into()),
                _ => ("None yet".into(), false, "ratings".into()),
            });
        }
        let on_disk = self.installed.get(id).and_then(|a| a.size);
        facts.push(match (on_disk, self.sizes.get(id)) {
            (Some(b), _) => (size_text(b).into(), false, "on your disk".into()),
            (None, Some(b)) => (size_text(*b).into(), false, "to download".into()),
            _ => ("\u{2026}".into(), false, "to download".into()),
        });
        let version = self
            .installed
            .get(id)
            .map(|a| a.version.clone())
            .filter(|v| !v.is_empty())
            .or_else(|| l.and_then(|l| l.version.clone()));
        let when = l
            .and_then(|l| l.updated)
            .and_then(|t| date(t, now))
            .unwrap_or_else(|| "version".into());
        facts.push((
            version.map_or_else(|| Text::from("Not known"), Text::Client),
            false,
            when,
        ));
        let files = match self.permissions.get(id) {
            Some(Some((p, _))) => match p.files {
                Files::None => ("Only files you pick", "can be opened"),
                Files::Folders(_) => ("Some folders", "can be opened"),
                _ => ("Your files", "can be opened"),
            },
            Some(None) => ("Not known", "files"),
            None => ("\u{2026}", "files"),
        };
        facts.push((files.0.into(), false, files.1.into()));
        let free = l.is_some_and(|l| l.free);
        facts.push((
            l.and_then(|l| l.license.clone())
                .map_or_else(|| Text::from("Not known"), Text::Client),
            false,
            if free { "open source" } else { "licence" }.into(),
        ));

        let across = match width {
            ..340 => 2,
            340..620 => 3,
            _ => facts.len(),
        };
        let strip = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .spacing(13)
                .padding(insets(21, 0, 21, 0)),
        );
        let cell = width / across as i32;
        for line in facts.chunks(across) {
            let row = self.ui.add(strip, Node::row().width(Size::Flex(1)));
            for (value, star, note) in line {
                let fact = self.ui.add(
                    row,
                    Node::column()
                        .width(Size::Fixed(cell))
                        .spacing(1)
                        .padding(insets(0, 13, 0, 0)),
                );
                let top = self
                    .ui
                    .add(fact, Node::row().spacing(5).align(Align::Center));
                self.say(top, value.clone(), parts::NAME, TextLevel::Primary);
                if *star {
                    let level = TextLevel::Fixed(self.theme.tokens.star);
                    self.glyph(top, Symbol::Star, 15, level);
                }
                self.say(fact, note.clone(), SMALL, TextLevel::Secondary);
            }
        }
        self.ui.add(page, hairline());
    }

    /// The screenshots in a row that runs out of the page at the right; the arrows move
    /// it.
    fn shot_row(&mut self, page: NodeId, l: &Listing, width: i32) {
        let total = l.screenshots.len();
        let height = SHOT.min(width * 5 / 8);
        // Every one is asked for: the large view and the arrows are ready.
        let raws: Vec<_> = l.screenshots.iter().map(|u| self.shot(u)).collect();
        // Each as wide as its own shape makes it.
        let widths: Vec<i32> = raws
            .iter()
            .map(|r| {
                let w = r.as_ref().map_or(SHOT_WIDTH * height / SHOT, |r| {
                    (height as f32 * r.size.0 as f32 / r.size.1.max(1) as f32) as i32
                });
                w.clamp(144, (height * 2).max(144)).min(width.max(144))
            })
            .collect();
        // Never further than the last one's end.
        let last = (0..total)
            .find(|&i| widths[i..].iter().sum::<i32>() + (total - i - 1) as i32 * SHOT_GAP <= width)
            .unwrap_or(total - 1);
        let first = self.seen.shot.min(last);
        self.seen.shot = first;
        self.ui.add(page, space(26));
        let stack = self.ui.add(
            page,
            Node::stack()
                .width(Size::Fixed(width))
                .height(Size::Fixed(height))
                .align(Align::Start),
        );
        let row = self.ui.add(
            stack,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .spacing(SHOT_GAP),
        );
        let mut x = 0;
        for i in first..total {
            let shown = widths[i].min(width - x);
            if shown <= 0 {
                break;
            }
            let name = match l.captions.get(i) {
                Some(Some(c)) => {
                    Text::Client(c.prefixed(&format!("Screenshot {} of {total}:", i + 1)))
                }
                _ => format!("Screenshot {} of {total}", i + 1).into(),
            };
            let mut node = Node::stack()
                .width(Size::Fixed(shown))
                .height(Size::Flex(1))
                .align(Align::Center)
                .radius(13.0)
                .pressable(name);
            let failed = matches!(self.shots.get(&l.screenshots[i]), Some(Fetched::Failed));
            match &raws[i] {
                Some(raw) => {
                    let url = l.screenshots[i].clone();
                    // Fitted by its width; one of an extreme shape in the middle.
                    let h = raw.height_at(widths[i]);
                    let w = if h > height {
                        widths[i] * height / h
                    } else {
                        widths[i]
                    };
                    let at = ((widths[i] - w) / 2, (height - raw.height_at(w)) / 2, w);
                    let raw: Rc<_> = raw.clone();
                    let picture = self.compose(None, (shown, height), vec![(url, raw, at)], false);
                    node = node.radius(0.0).picture(picture);
                }
                None => node = node.fill(Paint::Overlay(Overlay::Pressed)),
            }
            let id = self.ui.add(row, node);
            if failed {
                self.say(id, "Not available", SMALL, TextLevel::Tertiary);
            }
            self.targets.push((id, Target::Shot(i)));
            x += shown + SHOT_GAP;
        }
        let top = (height - ARROW) / 2;
        if first > 0 {
            self.arrow(stack, false, (13, top), "Previous screenshots");
        }
        if first < last {
            self.arrow(stack, true, (width - ARROW, top), "More screenshots");
        }
    }

    fn arrow(&mut self, stack: NodeId, on: bool, at: (i32, i32), name: &'static str) {
        let id = self.round_arrow(stack, on, Some(at), name);
        self.targets.push((id, Target::Shots(on)));
    }

    fn round_arrow(
        &mut self,
        parent: NodeId,
        on: bool,
        at: Option<(i32, i32)>,
        name: &'static str,
    ) -> NodeId {
        let mut node = Node::stack()
            .width(Size::Fixed(ARROW))
            .height(Size::Fixed(ARROW))
            .align(Align::Center)
            .radius(ARROW as f32 / 2.0)
            .fill(Paint::Token(sash_theme::SHOT_ARROW))
            .pressable(name);
        if let Some((x, y)) = at {
            node = node.at(x, y);
        }
        let id = self.ui.add(parent, node);
        let symbol = if on {
            Symbol::ChevronRight
        } else {
            Symbol::ChevronLeft
        };
        self.glyph(id, symbol, 21, TextLevel::Fixed(sash_theme::WHITE));
        id
    }

    fn about(&mut self, parent: NodeId, l: &Listing, width: i32) {
        self.heading(parent, "About", 34, None);
        let text = self.ui.add(parent, Node::column().spacing(13));
        for (i, p) in l.description.iter().enumerate() {
            let level = if i == 0 {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            self.paragraph(text, p, TextStyle::BODY, level, width, 21, 5);
        }
        let Some(version) = l.version.as_ref().filter(|_| !l.notes.is_empty()) else {
            return;
        };
        self.heading(parent, version.prefixed("New in"), 29, None);
        let text = self.ui.add(parent, Node::column().spacing(8));
        for p in &l.notes {
            self.paragraph(text, p, TextStyle::BODY, TextLevel::Secondary, width, 8, 5);
        }
    }

    fn reach_rows(&mut self, parent: NodeId, id: &str, width: i32) {
        // Only an installed app's can be changed.
        let change = self.installed.contains_key(id).then(|| {
            (
                "Change".to_owned(),
                "Change what it can reach".to_owned(),
                Target::Go(Page::Reach(id.to_owned())),
            )
        });
        self.heading(parent, "What it can reach", 34, change);
        let rows = match self.permissions.get(id) {
            Some(Some((p, _))) => reaches(p),
            Some(None) => {
                self.say(parent, "Not known.", SMALL, TextLevel::Secondary);
                return;
            }
            None => {
                self.say(parent, "Reading\u{2026}", SMALL, TextLevel::Secondary);
                return;
            }
        };
        for (glyph, title, sentence) in rows {
            self.ui.add(parent, hairline());
            let row = self.ui.add(
                parent,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(13)
                    .padding(insets(12, 0, 12, 0)),
            );
            self.glyph(row, glyph, 21, TextLevel::Primary);
            let words = self.ui.add(row, Node::column().spacing(1));
            self.say(words, title, TextStyle::HEADER, TextLevel::Primary);
            let sentence = ClientText::from(sentence.as_str());
            let quiet = TextLevel::Secondary;
            self.paragraph(words, &sentence, SMALL, quiet, width - 34, 3, 1);
        }
    }

    // ---- Ratings and reviews -------------------------------------------------------

    /// The average, how many, and a bar for each number of stars; the bars are pressed
    /// on the reviews' own page.
    fn rated(&mut self, parent: NodeId, stars: &Stars, width: i32, own: bool) {
        let average = stars.average().unwrap_or(0.0);
        let column = self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(width))
                .named(format!("{average:.1} out of 5 stars")),
        );
        self.say(column, format!("{average:.1}"), AVERAGE, TextLevel::Primary);
        let total = count(stars.total() as usize, "rating", "ratings");
        self.say(
            column,
            format!("out of 5, from {total}"),
            SMALL,
            TextLevel::Secondary,
        );
        self.ui.add(column, space(if own { 16 } else { 13 }));
        let shares = stars.shares();
        for n in (1..=5u8).rev() {
            let i = usize::from(n - 1);
            let fill = Paint::Token(self.theme.tokens.text);
            if own {
                let chosen = self.seen.stars == Some(n);
                let label = count(n.into(), "star", "stars");
                let mut row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(34))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(13)
                    .align(Align::Center)
                    .radius(8.0)
                    .pressable(format!("{label}, {}", stars.counts[i]))
                    .checked(chosen);
                if chosen {
                    row = row.fill(Paint::Overlay(Overlay::Strong));
                }
                let row = self.ui.add(column, row);
                self.ui.add(
                    row,
                    Node::label(label)
                        .text_style(TextStyle::LABEL)
                        .width(Size::Fixed(50)),
                );
                self.bar(row, width - 20 - 50 - 34 - 26, shares[i], fill);
                self.ui.add(
                    row,
                    Node::label(stars.counts[i].to_string())
                        .level(TextLevel::Secondary)
                        .width(Size::Fixed(34)),
                );
                self.targets.push((row, Target::Stars(n)));
            } else {
                let row = self.ui.add(
                    column,
                    Node::row()
                        .height(Size::Fixed(21))
                        .spacing(10)
                        .align(Align::Center),
                );
                self.ui.add(
                    row,
                    Node::label(n.to_string())
                        .level(TextLevel::Secondary)
                        .width(Size::Fixed(9)),
                );
                self.bar(row, width - 19, shares[i], fill);
            }
        }
    }

    fn bar(&mut self, parent: NodeId, width: i32, share: f32, fill: Paint) {
        let track = self.ui.add(
            parent,
            Node::row()
                .width(Size::Fixed(width))
                .height(Size::Fixed(5))
                .radius(3.0)
                .fill(Paint::Overlay(Overlay::Strong)),
        );
        let filled = (width as f32 * share).round() as i32;
        if share > 0.0 {
            self.ui.add(
                track,
                Node::row()
                    .width(Size::Fixed(filled.clamp(5, width)))
                    .height(Size::Fixed(5))
                    .radius(3.0)
                    .fill(fill),
            );
        }
    }

    fn review(&mut self, parent: NodeId, r: &Review, width: i32, lines: usize, version: bool) {
        self.ui.add(parent, hairline());
        let article = self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(width))
                .padding(insets(16, 0, 16, 0)),
        );
        let head = self
            .ui
            .add(article, Node::row().spacing(10).align(Align::Center));
        if !r.summary.is_empty() {
            let stars = 5 * STAR + 4 * 2 + 10;
            let title = self
                .ui
                .wrap(&r.summary, TextStyle::HEADER, width - stars, 1);
            for line in title {
                self.say(head, line, TextStyle::HEADER, TextLevel::Primary);
            }
        }
        self.stars(head, r.stars);
        self.ui.add(article, space(5));
        self.paragraph(article, &r.text, SMALL, TextLevel::Primary, width, lines, 3);
        self.ui.add(article, space(5));
        let mut who = String::new();
        if let Some(when) = r.date.and_then(|d| date(d, self.now())) {
            who.push_str(&when);
        }
        let mut line = match &r.author {
            Some(a) if who.is_empty() => a.clone(),
            Some(a) => a.suffixed(&format!(", {who}")),
            None => ClientText::from(who.as_str()),
        };
        if let Some(v) = r.version.as_ref().filter(|_| version) {
            line = line.joined(&v.prefixed(", version"));
        }
        self.say(article, line, SMALL, TextLevel::Secondary);
    }

    fn ratings_and_reviews(&mut self, page: NodeId, l: &Listing, width: i32) {
        let reviews = match self.reviews.get(&l.id) {
            Some(Fetched::Got(r)) => r.clone(),
            _ => Rc::default(),
        };
        let stars = self.stars_of(Some(l));
        if stars.is_none() && reviews.is_empty() {
            return;
        }
        let all = (!reviews.is_empty()).then(|| {
            (
                format!("See all {}", reviews.len()),
                "See all reviews".to_owned(),
                Target::Go(Page::Reviews(l.id.clone())),
            )
        });
        self.heading(page, "Ratings and reviews", 34, all);
        let one = width < ONE_COLUMN;
        let row = self.ui.add(
            page,
            if one {
                Node::column().spacing(21)
            } else {
                Node::row().spacing(COLUMNS_GAP).align(Align::Start)
            }
            .width(Size::Flex(1)),
        );
        if let Some(stars) = &stars {
            self.rated(row, stars, RATED_COLUMN.min(width), false);
        }
        let room = if one || stars.is_none() {
            width
        } else {
            width - RATED_COLUMN - COLUMNS_GAP
        };
        let columns = if one { 1 } else { 2 };
        let cell = (room - (columns - 1) * 34) / columns;
        let list = self.ui.add(
            row,
            Node::column()
                .width(Size::Fixed(room))
                .named("Reviews")
                .access_role(AccessRole::List),
        );
        let first: Vec<Review> = reviews.iter().take(REVIEWS).cloned().collect();
        for line in first.chunks(columns as usize) {
            let pair = self
                .ui
                .add(list, Node::row().spacing(34).align(Align::Start));
            for r in line {
                let place = self.ui.add(pair, Node::column().width(Size::Fixed(cell)));
                self.review(place, r, cell, REVIEW_LINES.0, false);
            }
        }
    }

    /// The head of an app's own further pages: its icon, the title, its name.
    fn sub_head(&mut self, page: NodeId, id: &str, title: &'static str) -> NodeId {
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .spacing(21)
                .align(Align::Center)
                .padding(insets(0, 0, 29, 0)),
        );
        self.app_icon(head, id, 72);
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.title(names, title);
        self.say(
            names,
            self.name_of(id),
            TextStyle::BODY,
            TextLevel::Secondary,
        );
        head
    }

    pub(super) fn build_reviews(&mut self, content: NodeId, id: &str) {
        const LEFT: i32 = 300;
        let (page, width) = self.page_column(content);
        let head = self.sub_head(page, id, "Ratings and reviews");
        let sort = REVIEW_SORTS.get(self.seen.sort).copied().unwrap_or("");
        let menu = Target::Menu(Menu::Sort);
        self.button(head, sort, Some(Symbol::ChevronDown), menu);
        let one = width < ONE_COLUMN;
        let row = self.ui.add(
            page,
            if one {
                Node::column().spacing(21)
            } else {
                Node::row().spacing(COLUMNS_GAP).align(Align::Start)
            }
            .width(Size::Flex(1)),
        );
        let stars = self.stars_of(self.listing(id));
        if let Some(stars) = &stars {
            self.rated(row, stars, LEFT.min(width), true);
        }
        let room = if one || stars.is_none() {
            width
        } else {
            width - LEFT - COLUMNS_GAP
        };
        let list = self.ui.add(row, Node::column().width(Size::Fixed(room)));
        let (mut reviews, note) = match self.reviews.get(id) {
            Some(Fetched::Got(r)) => (r.to_vec(), ""),
            Some(Fetched::Failed) => (Vec::new(), "The reviews could not be fetched."),
            _ => (Vec::new(), "Getting the reviews\u{2026}"),
        };
        if !note.is_empty() {
            self.say(list, note, TextStyle::BODY, TextLevel::Secondary);
            return;
        }
        if let Some(n) = self.seen.stars {
            reviews.retain(|r| r.stars == n);
        }
        reviews.sort_by_key(|r| {
            let newest = std::cmp::Reverse(r.date);
            match self.seen.sort {
                1 => (5 - r.stars, newest),
                2 => (r.stars, newest),
                _ => (0, newest),
            }
        });
        let mut title = count(reviews.len(), "review", "reviews");
        if let Some(n) = self.seen.stars {
            title.push_str(&format!(" with {}", count(n.into(), "star", "stars")));
        }
        self.ui.add(
            list,
            Node::label(title)
                .text_style(parts::NAME)
                .access_role(AccessRole::Heading(2)),
        );
        self.ui.add(list, space(13));
        for r in reviews.iter().take(LIST * 2) {
            self.review(list, r, room, REVIEW_LINES.1, true);
        }
    }

    // ---- What it can reach ---------------------------------------------------------

    pub(super) fn build_reach(&mut self, content: NodeId, id: &str) {
        let (page, width) = self.page_column(content);
        let head = self.sub_head(page, id, "What it can reach");
        let known = self.permissions.get(id).cloned().flatten();
        let Some((now, came)) = known.filter(|_| self.installed.contains_key(id)) else {
            let text = if !self.installed.contains_key(id) {
                "This can be changed once the app is installed."
            } else if self.permissions.contains_key(id) {
                "Flatpak could not say what this app can reach."
            } else {
                "Reading\u{2026}"
            };
            self.say(page, text, TextStyle::BODY, TextLevel::Secondary);
            return;
        };
        if now != came {
            self.button(head, "Back to how it came", None, Target::AsItCame);
        }
        let width = width.min(820);
        let list = self.ui.add(page, Node::column().width(Size::Fixed(width)));
        let name = self.name_of(id);
        for (reach, glyph, title) in SWITCHES {
            let on = now.allows(reach);
            let sentence: ClientText = match reach {
                Reach::Files if on => {
                    let what = match &now.files {
                        Files::Host => "Everything you can open yourself".into(),
                        Files::Home => "Your home folder".into(),
                        _ => places(&now),
                    };
                    format!("{what}. Turn it off and it can only open files you pick.")
                        .as_str()
                        .into()
                }
                Reach::Files => "It can only open files you pick.".into(),
                Reach::Sound => {
                    "Flatpak hands these out together, so there is one switch for both.".into()
                }
                Reach::Devices => "Everything that is plugged in, controllers too.".into(),
                Reach::Network => name.prefixed("Without it,").suffixed(" cannot connect."),
            };
            let row = self.reach_row(list, glyph, title, &sentence, width - 42 - 16);
            let toggle = self
                .ui
                .add(row, Node::toggle(on).named(title).description(sentence));
            self.targets.push((toggle, Target::Allow(reach, !on)));
        }
        let head = self.ui.add(list, Node::row().padding(insets(29, 0, 8, 0)));
        self.ui.add(
            head,
            Node::label("Asks every time")
                .text_style(parts::NAME)
                .access_role(AccessRole::Heading(2)),
        );
        self.reach_row(
            list,
            Symbol::Desktop,
            "Your screen",
            &"You pick the window or the screen.".into(),
            width,
        );
        let place = if self.value("privacy.location") == "off" {
            "Turned off for all apps in Settings, under Privacy."
        } else {
            "You are asked before it learns your location."
        };
        self.reach_row(
            list,
            Symbol::Location,
            "Where you are",
            &place.into(),
            width,
        );
        self.ui.add(list, hairline());
        let foot = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .spacing(16)
                .align(Align::Center)
                .padding(insets(21, 0, 0, 0)),
        );
        let next = "Changes count from the next time the app starts.";
        let open = self.running_apps.contains(id);
        let text = if open {
            name.prefixed(next).suffixed(" is open now.")
        } else {
            ClientText::from(next)
        };
        let words = self.ui.add(foot, Node::column().width(Size::Flex(1)));
        let room = if open { width - 220 } else { width };
        self.paragraph(words, &text, SMALL, TextLevel::Secondary, room, 3, 1);
        if open {
            let label = self.named("Restart", id);
            self.button(foot, label, None, Target::AskRestart(id.to_owned()));
        }
    }

    fn reach_row(
        &mut self,
        parent: NodeId,
        glyph: Symbol,
        title: &'static str,
        sentence: &ClientText,
        room: i32,
    ) -> NodeId {
        self.ui.add(parent, hairline());
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .spacing(16)
                .align(Align::Center)
                .padding(insets(12, 0, 12, 0)),
        );
        self.glyph(row, glyph, 21, TextLevel::Primary);
        let words = self
            .ui
            .add(row, Node::column().width(Size::Flex(1)).spacing(2));
        self.say(words, title, TextStyle::CLOCK, TextLevel::Primary);
        let quiet = TextLevel::Secondary;
        self.paragraph(words, sentence, SMALL, quiet, room - 21 - 16, 3, 2);
        row
    }

    // ---- Screenshots, large --------------------------------------------------------

    pub(super) fn build_shots(&mut self, layer: NodeId, i: usize) {
        let Page::App(id) = self.page.clone() else {
            return;
        };
        let Some(l) = self.listing(&id).cloned() else {
            return;
        };
        let (w, h) = self.size;
        self.ui.add(
            layer,
            Node::row()
                .at(0, BAR)
                .width(Size::Fixed(w))
                .height(Size::Fixed((h - BAR).max(1)))
                .radius(0.0)
                .fill(Paint::Token(sash_theme::SHOTS_SCRIM)),
        );
        let total = l.screenshots.len();
        let thumbs = h >= 480 && total > 1;
        let caption = l.captions.get(i).cloned().flatten();
        // What is under the picture: its caption, then the small ones.
        let under = if caption.is_some() { 55 } else { 21 } + if thumbs { THUMB.1 + 21 } else { 0 };
        let room = (
            LARGE.0.min(w - 2 * (ARROW + 26)).max(1),
            LARGE.1.min(h - 55 - under).max(1),
        );
        let url = l.screenshots[i].clone();
        let raw = self.shot(&url);
        // As large as fits, in its own shape, never over twice its size.
        let (sw, sh) = raw.as_ref().map_or((16, 10), |r| r.size);
        let k = (room.0 as f32 / sw.max(1) as f32).min(room.1 as f32 / sh.max(1) as f32);
        let k = if raw.is_some() { k.min(2.0) } else { k };
        let size = (
            ((sw as f32 * k) as i32).max(1),
            ((sh as f32 * k) as i32).max(1),
        );
        let top = 55 + (room.1 - size.1) / 2;
        let name = Text::from(format!("Screenshot {} of {total}", i + 1));
        let mut node = Node::stack()
            .at((w - size.0) / 2, top)
            .width(Size::Fixed(size.0))
            .height(Size::Fixed(size.1))
            .align(Align::Center)
            .named(name);
        match raw {
            Some(raw) => {
                let picture = self.compose(None, size, vec![(url, raw, (0, 0, size.0))], false);
                node = node.picture(picture);
            }
            None => {
                node = node
                    .radius(13.0)
                    .fill(Paint::Token(sash_theme::WHITE.at(8)));
            }
        }
        self.ui.add(layer, node);
        let middle = 55 + (room.1 - ARROW) / 2;
        for (on, there, x, name) in [
            (false, i > 0, 13, "Previous screenshot"),
            (true, i + 1 < total, w - ARROW - 13, "Next screenshot"),
        ] {
            if there {
                let id = self.round_arrow(layer, on, Some((x, middle)), name);
                self.targets
                    .push((id, Target::Shot(if on { i + 1 } else { i - 1 })));
            }
        }
        let close = self.ui.add(
            layer,
            Node::stack()
                .at(w - 34 - 13, BAR + 13)
                .width(Size::Fixed(34))
                .height(Size::Fixed(34))
                .align(Align::Center)
                .radius(17.0)
                .fill(Paint::Token(sash_theme::SHOT_ARROW))
                .pressable("Close"),
        );
        let white = TextLevel::Fixed(sash_theme::WHITE);
        self.glyph(close, Symbol::Close, 17, white);
        self.targets.push((close, Target::Close));
        let mut y = 55 + room.1 + 16;
        if let Some(caption) = caption {
            let line = self.ui.add(
                layer,
                Node::row()
                    .at(13, y)
                    .width(Size::Fixed(w - 26))
                    .height(Size::Fixed(26)),
            );
            self.ui.add(line, Node::spacer().height(Size::Fixed(1)));
            self.say(line, caption, TextStyle::BODY, white);
            self.ui.add(line, Node::spacer().height(Size::Fixed(1)));
            y += 34;
        }
        if !thumbs {
            return;
        }
        // The small ones around the one shown.
        let fit = (((w - 26 + 8) / (THUMB.0 + 8)).max(1) as usize).min(total);
        let from = i.saturating_sub(fit / 2).min(total - fit);
        let line = fit as i32 * (THUMB.0 + 8) - 8;
        for (n, j) in (from..from + fit).enumerate() {
            let url = l.screenshots[j].clone();
            let mut node = Node::row()
                .at((w - line) / 2 + n as i32 * (THUMB.0 + 8), y)
                .width(Size::Fixed(THUMB.0))
                .height(Size::Fixed(THUMB.1))
                .radius(5.0)
                .fill(Paint::Token(sash_theme::WHITE.at(8)))
                .pressable(format!("Show screenshot {}", j + 1))
                .checked(j == i);
            if j == i {
                node = node.ring(Paint::Token(sash_theme::WHITE), 2.0);
            }
            if let Some(raw) = self.shot(&url) {
                // Covers the small frame.
                let h = raw.height_at(THUMB.0);
                let width = if h < THUMB.1 {
                    THUMB.0 * THUMB.1 / h + 1
                } else {
                    THUMB.0
                };
                let at = (
                    (THUMB.0 - width) / 2,
                    (THUMB.1 - raw.height_at(width)) / 2,
                    width,
                );
                node = node.picture(self.compose(None, THUMB, vec![(url, raw, at)], false));
            }
            let id = self.ui.add(layer, node);
            self.targets.push((id, Target::Shot(j)));
        }
    }
}
