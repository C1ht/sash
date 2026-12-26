// SPDX-License-Identifier: Apache-2.0

//! The pill (docs/design.md, "FILES"): the one place where Files says something, over
//! the bottom of the files: a question, work, what was done, what is selected. Nothing
//! to say, no pill. No file's name is in it but an archive's (client text).

use std::{path::PathBuf, rc::Rc, time::Instant};

use sash_text::ClientText;
use sash_ui::{
    Symbol,
    theme::{Overlay, TextLevel},
    tree::{Align, Node, NodeId, Paint, Size, TextStyle},
};

use super::{FilesApp, GAP, GLYPH, Target, WORK_AFTER, actions::Message, insets, view::Shadow};
use crate::{
    format, io,
    listing::{Kind, MAX_ENTRIES},
    notices::{Board, Say},
    search::MAX_FOUND,
};

const HEIGHT: i32 = 44;
const RADIUS: f32 = 22.0;
const LINE: i32 = 17;
const SIDE: i32 = 17;
/// Around a button at the end, and between two.
const BUTTONS_GAP: i32 = 5;
const BUTTON: i32 = 34;
const BUTTON_SIDE: i32 = 13;
/// How far above the files' bottom, and from their sides.
const MARGIN: i32 = 13;
const SHADOW: &[(i32, f32)] = &[(8, 34.0)];
/// How far the shadow reaches.
const REACH: i32 = 60;
/// The bar of a job.
const BAR: (i32, i32, f32) = (144, 5, 3.0);

/// A notification's bar moves at most this often.
const NOTICE_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
/// Work this old says how long it still takes.
const LEFT_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// A job on the operations thread, and how far it is.
#[derive(Clone)]
pub(super) struct Work {
    /// "Copying 38 items", "Extracting Scans 2025.zip" (an archive's name is client text).
    pub text: String,
    /// How many it was asked for, and how many are finished.
    pub asked: usize,
    pub items: usize,
    /// Bytes, for a copy (0 of 0 before the first report).
    pub done: u64,
    pub total: u64,
    pub started: Instant,
    /// It took long enough to be said.
    pub shown: bool,
    /// The timer that shows it is running.
    pub armed: bool,
    /// Its notification says how long it still takes.
    pub timed: bool,
}

impl Work {
    pub fn of(job: &io::Job) -> Self {
        // An archive goes by its bytes, whatever is in it.
        let asked = if job.is_archive() { 1 } else { job.count() };
        Self {
            timed: job.is_archive(),
            ..Self::new(job.says().0, asked)
        }
    }

    /// "about 10 seconds left", once there is something to go by.
    pub fn left(&self) -> Option<String> {
        let (part, so_far) = (self.part(), self.started.elapsed());
        (self.timed && part >= 0.05 && so_far >= LEFT_AFTER)
            .then(|| format::time_left(so_far.as_secs_f32() * (1.0 - part) / part))
    }

    pub fn new(text: String, asked: usize) -> Self {
        Self {
            text,
            asked,
            items: 0,
            done: 0,
            total: 0,
            started: Instant::now(),
            shown: false,
            armed: false,
            timed: false,
        }
    }

    /// How much of it is done, 0 to 1.
    pub fn part(&self) -> f32 {
        let part = if self.total > 0 {
            self.done as f64 / self.total as f64
        } else {
            self.items as f64 / self.asked.max(1) as f64
        };
        part.clamp(0.0, 1.0) as f32
    }

    /// "16 of 38", or for one item "62 of 148 MB".
    pub fn count(&self) -> String {
        if self.asked > 1 {
            format!("{} of {}", self.items.min(self.asked), self.asked)
        } else if self.total > 0 {
            format::part(self.done, self.total)
        } else {
            String::new()
        }
    }
}

/// What the pill says.
struct Says {
    text: String,
    bar: Option<f32>,
    count: String,
    /// The buttons: the danger one last.
    buttons: Vec<(&'static str, Target, bool)>,
    /// A cross at the end instead: Cancel.
    cancel: bool,
}

impl Says {
    fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bar: None,
            count: String::new(),
            buttons: Vec::new(),
            cancel: false,
        }
    }

    fn with(mut self, label: &'static str, target: Target, danger: bool) -> Self {
        self.buttons.push((label, target, danger));
        self
    }
}

impl FilesApp {
    fn says(&self) -> Option<Says> {
        if let Message::Confirm { text, job } = &self.message {
            let yes = match job {
                io::Job::EmptyTrash { .. } => "Empty Trash",
                _ => "Delete",
            };
            return Some(
                Says::text(text)
                    .with("Cancel", Target::ConfirmNo, false)
                    .with(yes, Target::ConfirmYes, true),
            );
        }
        if let Some(work) = self.work.front().filter(|w| w.shown) {
            return Some(Says {
                bar: Some(work.part()),
                count: work.count(),
                cancel: true,
                ..Says::text(&work.text)
            });
        }
        match &self.message {
            Message::Done { text, undo } => {
                let says = Says::text(text);
                return Some(if *undo && self.can_undo() {
                    says.with("Undo", Target::Undo, false)
                } else {
                    says
                });
            }
            Message::Error { text } => {
                return Some(Says::text(*text).with("OK", Target::Dismiss, false));
            }
            Message::Idle | Message::Confirm { .. } => {}
        }
        if !self.selected.is_empty() {
            return Some(Says::text(self.selection_text()));
        }
        if self.in_trash() && !self.shown.is_empty() && !self.searching() {
            return Some(Says::text(self.contents_text()).with(
                "Empty Trash",
                Target::EmptyTrash,
                false,
            ));
        }
        let first = if self.searching() {
            self.search_capped.then_some(MAX_FOUND)
        } else {
            self.truncated.then_some(MAX_ENTRIES)
        };
        first.map(|n| Says::text(format!("Showing the first {}", format::thousands(n))))
    }

    /// "1 selected, 1.2 MB"; with folders among it "3 selected, 6 items".
    pub(super) fn selection_text(&self) -> String {
        let n = self.selected.len();
        let rest = self.amount(self.selected.iter().filter_map(|&i| self.item(i)));
        if rest.is_empty() {
            format!("{n} selected")
        } else {
            format!("{n} selected, {rest}")
        }
    }

    /// The Trash's "3 items, 11 MB".
    fn contents_text(&self) -> String {
        let items = (0..self.shown.len()).filter_map(|i| self.item(i));
        let folders = items.clone().any(|i| i.entry.kind == Kind::Folder);
        let n = format::items(self.shown.len());
        if folders {
            // What is in the folders is not counted.
            n
        } else {
            format!("{n}, {}", self.amount(items))
        }
    }

    /// Files alone: their size; with folders: how many are in them, and the files.
    pub(super) fn amount<'a>(&self, items: impl Iterator<Item = &'a io::Item> + Clone) -> String {
        let folders = items.clone().any(|i| i.entry.kind == Kind::Folder);
        if !folders {
            let size = items
                .filter(|i| i.entry.kind == Kind::File)
                .map(|i| i.entry.size)
                .sum();
            return format::size(size);
        }
        let (mut n, mut more) = (0, false);
        for item in items {
            match (item.entry.kind, item.count) {
                (Kind::Folder, Some(c)) => {
                    more |= c > io::COUNT_CAP;
                    n += c.min(io::COUNT_CAP);
                }
                // Not counted (it cannot be read).
                (Kind::Folder, None) => {}
                _ => n += 1,
            }
        }
        if more {
            format!("{n}+ items")
        } else {
            format::items(n)
        }
    }

    /// The pill's words (tests), None while it says nothing.
    pub fn pill_text(&self) -> Option<String> {
        self.says().map(|s| {
            if s.count.is_empty() {
                s.text
            } else {
                format!("{}, {}", s.text, s.count)
            }
        })
    }

    pub(super) fn pill_button(
        &mut self,
        parent: NodeId,
        label: &'static str,
        target: Target,
        danger: bool,
    ) {
        let button = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, BUTTON_SIDE, 0, BUTTON_SIDE))
                .align(Align::Center)
                .radius(BUTTON as f32 / 2.0)
                .fill(if danger {
                    Paint::DangerAt(16)
                } else {
                    Paint::Overlay(Overlay::Hover)
                })
                .pressable(label),
        );
        let text = Node::label(label);
        self.ui.add(
            button,
            if danger {
                text.text_style(TextStyle::HEADER).level(TextLevel::Danger)
            } else {
                text.text_style(TextStyle::LABEL)
            },
        );
        self.targets.push((button, target));
    }

    /// Over the files' bottom, in the middle; on a narrow window its words take more
    /// lines.
    pub(super) fn build_pill(&mut self, files: NodeId) {
        let Some(says) = self.says() else {
            return;
        };
        let (width, height) = self.content_size();
        // The width of everything but the words.
        let mut rest = SIDE;
        if says.bar.is_some() {
            rest += GAP + BAR.0;
        }
        if !says.count.is_empty() {
            rest += GAP + self.words_width(&says.count.clone().into(), TextStyle::SMALL);
        }
        if says.cancel {
            rest += GAP + BUTTON + BUTTONS_GAP;
        } else if says.buttons.is_empty() {
            rest += SIDE;
        } else {
            rest += GAP;
            for &(label, _, danger) in &says.buttons {
                let style = if danger {
                    TextStyle::HEADER
                } else {
                    TextStyle::LABEL
                };
                rest += self.words_width(&label.into(), style) + 2 * BUTTON_SIDE + BUTTONS_GAP;
            }
        }
        let text = ClientText::from(says.text.as_str());
        let words = self.ui.text_width(&text, TextStyle::LABEL).ceil() as i32;
        let room = (width - 2 * MARGIN - rest).max(1);
        let lines = if words <= room {
            vec![sash_ui::Text::from(says.text.clone())]
        } else {
            let lines = self.ui.wrap(&text, TextStyle::LABEL, room, 4);
            lines.into_iter().map(sash_ui::Text::from).collect()
        };
        let words = words.min(room);
        let w = rest + words;
        let h = HEIGHT + (lines.len() as i32 - 1) * LINE;
        let (x, y) = ((width - w) / 2, height - MARGIN - h);
        // The shadow needs room around it, as far as there is any.
        let pad = [
            x.clamp(0, REACH),
            y.clamp(0, REACH),
            x.clamp(0, REACH),
            MARGIN,
        ];
        let look = self.tokens().files();
        let around = self.ui.add(
            files,
            Node::row()
                .width(Size::Fixed(w + pad[0] + pad[2]))
                .height(Size::Fixed(h + pad[1] + pad[3]))
                .padding(insets(pad[1], pad[2], pad[3], pad[0]))
                .painter(Rc::new(Shadow {
                    size: None,
                    pad,
                    radius: RADIUS,
                    layers: SHADOW,
                    color: sash_ui::theme::color(look.pill_shadow),
                }))
                .at(x - pad[0], y - pad[1]),
        );
        let end = if says.cancel || !says.buttons.is_empty() {
            BUTTONS_GAP
        } else {
            SIDE
        };
        let pill = self.ui.add(
            around,
            Node::row()
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .padding(insets(0, end, 0, SIDE))
                .spacing(GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Token(look.pill))
                .ring(Paint::Token(look.pill_line), 1.0)
                .group()
                .named("Status"),
        );
        self.pill_node = Some(pill);
        let column = self.ui.add(pill, Node::column().width(Size::Fixed(words)));
        for line in lines {
            self.ui.add(
                column,
                Node::label(line)
                    .text_style(TextStyle::LABEL)
                    .height(Size::Fixed(LINE)),
            );
        }
        if let Some(part) = says.bar {
            let (width, height, radius) = BAR;
            let track = self.ui.add(
                pill,
                Node::row()
                    .width(Size::Fixed(width))
                    .height(Size::Fixed(height))
                    .radius(radius)
                    .fill(Paint::Overlay(Overlay::Strong)),
            );
            let done = (width as f32 * part).round() as i32;
            if done > 0 {
                self.ui.add(
                    track,
                    Node::row()
                        .width(Size::Fixed(done.max(height)))
                        .height(Size::Fixed(height))
                        .radius(radius)
                        .fill(Paint::Accent),
                );
            }
        }
        if !says.count.is_empty() {
            self.ui.add(
                pill,
                Node::label(says.count)
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary),
            );
        }
        if says.cancel {
            let cross = self.ui.add(
                pill,
                Node::stack()
                    .width(Size::Fixed(BUTTON))
                    .height(Size::Fixed(BUTTON))
                    .align(Align::Center)
                    .radius(BUTTON as f32 / 2.0)
                    .fill(Paint::Overlay(Overlay::Hover))
                    .pressable("Cancel"),
            );
            self.ui.add(
                cross,
                Node::icon(self.symbol(Symbol::Close))
                    .icon_size(GLYPH)
                    .level(TextLevel::Primary),
            );
            self.targets.push((cross, Target::Cancel));
        } else if !says.buttons.is_empty() {
            let row = self
                .ui
                .add(pill, Node::row().spacing(BUTTONS_GAP).align(Align::Center));
            for (label, target, danger) in says.buttons {
                self.pill_button(row, label, target, danger);
            }
        }
    }

    /// Whether (x, y) is on the pill (what is under it gets nothing).
    pub(super) fn on_pill(&self, x: f64, y: f64) -> bool {
        self.pill_node
            .and_then(|n| self.ui.tree().get(n))
            .is_some_and(|n| super::within(n.rect(), x, y))
    }

    /// What is under (x, y), the pill's own buttons where the pill is.
    pub(super) fn target_at(&self, x: f64, y: f64) -> Option<Target> {
        let node = self.ui.hit(x, y)?;
        if self.on_pill(x, y) && !self.pill_node.is_some_and(|p| self.ui.is_within(node, p)) {
            return None;
        }
        self.target(node)
    }

    /// What was done or went wrong has been read: the user went on.
    pub(super) fn told(&mut self) {
        if matches!(self.message, Message::Done { .. } | Message::Error { .. }) {
            self.message = Message::Idle;
        }
    }

    /// The timer: work that still runs is said now.
    pub(super) fn work_due(&mut self) {
        if let Some(w) = self.work.front_mut()
            && !w.shown
            // Another job's timer: this one's own comes later.
            && w.started.elapsed() + std::time::Duration::from_millis(20) >= WORK_AFTER
        {
            w.shown = true;
            self.rebuild();
        }
    }

    /// The window has the keyboard: what is said is read there.
    fn looked_at(&self) -> bool {
        self.front && !self.closing
    }

    /// Work that goes on while Files is behind another window or closed is said in a
    /// notification; back in front, the pill says it.
    pub(super) fn notice_work(&mut self) {
        let work = self.work.front().filter(|w| w.shown);
        let say = match work {
            Some(w) if !self.looked_at() => Say::Work {
                text: w.text.clone(),
                count: match w.left() {
                    Some(left) if !w.count().is_empty() => format!("{}, {left}", w.count()),
                    _ => w.count(),
                },
                percent: (w.part() * 100.0) as i32,
            },
            _ => Say::Nothing,
        };
        if self.noticed.as_ref().is_some_and(|(s, _)| *s == say)
            || (self.noticed.is_none() && say == Say::Nothing)
        {
            return;
        }
        // Not more often than a bar needs; the last one always follows (a job's end).
        if let (Say::Work { text, .. }, Some((Say::Work { text: old, .. }, at))) =
            (&say, &self.noticed)
            && text == old
            && at.elapsed() < NOTICE_EVERY
        {
            return;
        }
        self.notice(say);
    }

    fn notice(&mut self, say: Say) {
        self.noticed = match say {
            Say::Work { .. } => Some((say.clone(), Instant::now())),
            _ => None,
        };
        if let Some(board) = &mut self.board {
            board.say(say);
        }
    }

    /// A job that took a while ended: when nobody looks, a notification says how.
    pub(super) fn notice_end(&mut self, work: Option<Work>, made: Option<&PathBuf>) {
        let long = work.is_some_and(|w| w.shown || w.started.elapsed() >= WORK_AFTER);
        let text = match &self.message {
            Message::Done { text, .. } => text.clone(),
            Message::Error { text } => (*text).to_owned(),
            _ => return,
        };
        if long && !self.looked_at() {
            let made = made.cloned();
            self.notice(Say::Done { text, made });
        }
    }

    /// The window is behind another one, or in front again (tests).
    pub fn set_front(&mut self, front: bool) {
        self.front = front;
        self.notice_work();
    }

    /// Where notifications go (main.rs: the session's; tests: a list).
    pub fn with_board(mut self, board: Box<dyn Board>) -> Self {
        self.board = Some(board);
        self
    }

    /// Shows a job in the pill as if it had run for a while (tests).
    pub fn work_for_tests(
        &mut self,
        text: &str,
        (items, asked): (usize, usize),
        bytes: (u64, u64),
    ) {
        let mut w = Work::new(text.into(), asked);
        w.items = items;
        (w.done, w.total) = bytes;
        w.shown = true;
        self.work.push_back(w);
        self.rebuild();
    }
}
