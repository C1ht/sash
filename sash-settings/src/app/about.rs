// SPDX-License-Identifier: Apache-2.0

//! The About page (mockup 41, "About"): Sash and its version with Copy details, this
//! computer in plain words (its name with Rename, the processor, memory, graphics and
//! the system drive), the software it runs, and the licences.
//!
//! The quick facts come from sources::about (read when the page opens); the graphics
//! name and the drive from crate::probe::hardware, on the worker.

#[allow(unused_imports)]
use super::system::*;
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::sources::{memory_size, size};

use super::jobs::Ask;

/// The licences sub-page (Target::Sub).
const SUB_LICENCES: u16 = 1;

/// What Sash bundles, with its licence (NOTICE has the full texts).
const CREDITS: [(&str, &str); 5] = [
    ("Sash", "Apache License 2.0"),
    ("Manrope typeface", "SIL Open Font License 1.1"),
    ("DM Sans typeface", "SIL Open Font License 1.1"),
    ("JetBrains Mono typeface", "SIL Open Font License 1.1"),
    ("Tabler Icons", "MIT License"),
];

/// Sash's version as shown.
const VERSION: &str = env!("CARGO_PKG_VERSION");

impl SettingsApp {
    /// This computer's facts, in order: (title, value).
    fn computer_facts(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let a = self.about.clone().unwrap_or_default();
        let hw = self.jobs.facts.hardware.clone();
        if let Some(p) = a.processor {
            out.push(("Processor", p));
        }
        if let Some(m) = a.memory {
            out.push(("Memory", memory_size(m)));
        }
        match hw.as_ref().and_then(|h| h.graphics.clone()) {
            Some(g) => out.push(("Graphics", g)),
            None if !a.graphics.is_empty() => out.push(("Graphics", a.graphics.join(", "))),
            None => {}
        }
        if let Some((bytes, solid)) = hw.as_ref().and_then(|h| h.drive) {
            let kind = if solid { "solid state" } else { "hard disk" };
            out.push(("Storage", format!("{}, {kind}", size(bytes))));
        }
        out
    }

    /// The software facts: (title, value).
    fn software_facts(&self) -> Vec<(&'static str, String)> {
        let a = self.about.clone().unwrap_or_default();
        let mut out = vec![("Desktop", format!("Sash {VERSION}"))];
        if let Some(s) = a.system {
            out.push(("System", s));
        }
        if let Some(k) = a.kernel {
            out.push(("Kernel", format!("Linux {k}")));
        }
        out.push(("Windowing", "Wayland".to_owned()));
        out
    }

    /// The text Copy details puts on the clipboard.
    fn details_text(&self) -> String {
        let mut out = String::new();
        let name = self.about.as_ref().and_then(|a| a.name.clone());
        if let Some(n) = name {
            out.push_str(&format!("Name: {n}\n"));
        }
        for (t, v) in self
            .computer_facts()
            .into_iter()
            .chain(self.software_facts())
        {
            out.push_str(&format!("{t}: {v}\n"));
        }
        out
    }

    /// The page: Sash, this computer, the software.
    pub(super) fn about_page(&mut self, column: NodeId) {
        if self.sub == Some(SUB_LICENCES) {
            return self.licences_page(column);
        }
        self.ui.add(column, space(21));
        let group = self.group(column);
        let row = self.ui.add(
            group,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(GROUP_ROW + 55))
                .padding(insets(0, 21, 0, 21))
                .spacing(21)
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label("sash").text_style(TextStyle::DISPLAY));
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(format!("Version {VERSION}")).text_style(TextStyle::LABEL),
        );
        self.ui.add(
            text,
            Node::label("A Wayland desktop. Licensed under Apache-2.0.")
                .level(TextLevel::Secondary),
        );
        let copy = self.ui.add(row, Node::button("Copy details"));
        self.targets
            .push((copy, Target::Act(PageAction::About(Action::Copy))));
        if self.own.about.copied {
            self.ui.add(column, space(10));
            self.ui.add(
                column,
                Node::label("The details are on the clipboard.").level(TextLevel::Secondary),
            );
        }

        self.section(column, "This computer", None);
        let group = self.group(column);
        let mut first = !self.computer_name(column, group);
        // Without hostnamed the name still shows, read only.
        if first && let Some(name) = self.about.as_ref().and_then(|a| a.name.clone()) {
            self.fact(group, &mut first, "Name", name);
        }
        for (t, v) in self.computer_facts() {
            self.fact(group, &mut first, t, v);
        }
        if first {
            self.note_row(group, "Nothing could be read.");
        }

        self.section(column, "Software", None);
        let group = self.group(column);
        let mut first = true;
        for (t, v) in self.software_facts() {
            self.fact(group, &mut first, t, v);
        }
        self.ui.add(group, hairline());
        self.sub_row(
            group,
            "Licences and credits",
            None,
            None,
            Target::Sub(Some(SUB_LICENCES)),
        );
    }

    /// What Sash bundles and under which licence.
    fn licences_page(&mut self, column: NodeId) {
        self.sub_header(column, Target::Sub(None), "Licences and credits");
        self.ui.add(column, space(21));
        let group = self.group(column);
        let mut first = true;
        for (t, v) in CREDITS {
            self.fact(group, &mut first, t, v.to_owned());
        }
        self.ui.add(column, space(10));
        self.ui.add(
            column,
            Node::label(
                "The full licence texts are in the NOTICE file that comes with Sash. The Rust libraries Sash is built with keep their own licences (MIT and Apache-2.0).",
            )
            .level(TextLevel::Secondary)
            .width(Size::Flex(1)),
        );
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::About,
    "About",
    Symbol::About,
    "This computer and what it runs.",
    SettingsApp::about_page,
)
.enter(enter)
.terms("version licence computer name hostname processor memory graphics kernel storage")
.rows(&[
    find("Name", "computer name hostname rename"),
    find("This computer", "processor memory graphics storage"),
    find("Software", "version kernel wayland system"),
    find("Licences and credits", "licence notice fonts icons"),
]);

/// What this page's own controls do (`Target::Act(PageAction::About(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Copy details to the clipboard.
    Copy,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Copy => {
            out.copy = Some(app.details_text());
            app.own.about.copied = true;
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::About(
                Action::Copy,
            ))));
            true
        }
    }
}

/// The page's own state (`SettingsApp::own.about`).
#[derive(Default)]
pub(super) struct State {
    /// Copy details was pressed (a line says so).
    pub copied: bool,
}

/// Opening the page reads the graphics name and the drive (once).
fn enter(app: &mut SettingsApp, _: Page, _: &mut Reaction) {
    app.own.about.copied = false;
    if app.jobs.offered() && app.jobs.facts.hardware.is_none() {
        app.ask(Ask::Hardware);
    }
}
