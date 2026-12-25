// SPDX-License-Identifier: Apache-2.0

//! The launcher's widgets, built from its state (design 78; docs/design.md, "LAUNCHER").

use super::*;
use sash_ui::{
    Paint, Text, TextStyle,
    theme::{Overlay, TextLevel},
};

const BUTTON: i32 = 34;
const BUTTON_RADIUS: f32 = 8.0;
const RADIUS_ROW: f32 = 13.0;
const HEADER: i32 = 34;
/// A name under its icon is cut past this.
const NAME: i32 = 120;
const NAME_LINE: i32 = 20;
/// A new app's name and "New" under it share the cell's last 30 (PROPOSAL).
const NEW_NAME_LINE: i32 = 17;
const NEW_LINE: i32 = 13;
const BEST: i32 = 72;
const BEST_ICON: i32 = 47;
const SUM: i32 = 144;
const NOTHING: i32 = 200;
const FILE_ICON: i32 = 34;
const GLYPH: i32 = 21;
const FOOTER_BUTTON: i32 = 44;
const AVATAR: i32 = 34;
/// Your name on its button is cut past this (PROPOSAL).
const ACCOUNT_NAME: i32 = 233;
/// The folder's card.
const CARD: i32 = 460;
const CARD_PAD: (i32, i32) = (21, 26);
const CARD_NAME: i32 = 35;
/// A file's folder in a row's second line is cut past this (PROPOSAL).
const FOLDER_NAME: i32 = 233;

/// What stands before a row's name.
enum Mark {
    Icon(Rc<dyn IconSource>),
    /// A glyph, 21 in the icon's place, quiet.
    Glyph(Symbol),
}

/// A row's second line.
enum Detail {
    None,
    Own(String),
    Client(ClientText),
    /// A folder's name, and when.
    File(ClientText, String),
}

struct Row {
    mark: Mark,
    name: Text,
    detail: Detail,
    side: Option<&'static str>,
    lit: bool,
    best: bool,
}

fn fixed(w: i32, h: i32) -> Node {
    Node::stack()
        .width(Size::Fixed(w))
        .height(Size::Fixed(h))
        .align(Align::Center)
}

impl Launcher {
    /// Rebuilds everything that follows from the state (one layout for all of it).
    pub fn rebuild(&mut self, apps: &Apps) {
        self.ui.begin_batch();
        self.rebuild_now(apps);
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self, apps: &Apps) {
        let focused = self.ui.focused();
        let on = focused.and_then(|f| self.target(f));
        self.targets.clear();
        self.cells.clear();
        self.card = None;
        for parent in [self.ends, self.content, self.files, self.footer, self.over] {
            let children = self
                .ui
                .tree()
                .get(parent)
                .map(|n| n.children().to_vec())
                .unwrap_or_default();
            for c in children {
                self.ui.remove(c);
            }
        }
        let searching = !self.query().is_empty();
        self.search_ends(!self.search_text().is_empty());
        if searching {
            self.found(apps);
        } else {
            match self.screen {
                Screen::Pinned => self.pinned(apps),
                Screen::All => self.all_apps(apps),
            }
        }
        // The recent files belong to the pinned apps; the panel keeps its height.
        let files = !searching && self.screen == Screen::Pinned && !self.recent.is_empty();
        let height = if files { RECENT } else { 0 };
        self.ui.set_height(self.files, Size::Fixed(height));
        if files {
            self.recent_files();
        }
        self.footer_row(apps);
        if searching {
            self.completion(apps);
        }
        let folder = self.folder.is_some() || self.about.is_some();
        // What is under an open card is still drawn, not reached.
        self.ui.set_inert(self.content, folder);
        self.ui.set_inert(self.files, folder);
        if self.folder.is_some() {
            self.folder_card(apps);
        } else if let Some((app, store)) = self.about {
            self.about_card(app, store, apps);
        }
        self.draw_held(apps);
        // The keyboard stays on the same control while that is there.
        if let Some(t) = on {
            let again = self.node_of(t).unwrap_or(self.field);
            self.ui.refocus(Some(again));
        }
    }

    /// Pinned and All apps, or Clear while there is something typed.
    fn search_ends(&mut self, typed: bool) {
        if typed {
            let clear = self.ui.add(
                self.ends,
                fixed(BUTTON, BUTTON)
                    .radius(BUTTON_RADIUS)
                    .pressable("Clear"),
            );
            let glyph = Node::icon(self.symbol(Symbol::Close)).icon_size(17);
            self.ui.add(clear, glyph.level(TextLevel::Secondary));
            self.targets.push((clear, Target::Clear));
            return;
        }
        for (screen, label) in [(Screen::Pinned, "Pinned"), (Screen::All, "All apps")] {
            let chosen = self.screen == screen;
            let mut node = Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .align(Align::Center)
                .radius(BUTTON_RADIUS)
                .checked(chosen)
                .pressable(label);
            if chosen {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let button = self.ui.add(self.ends, node);
            let level = if chosen {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            let label = Node::label(label).text_style(TextStyle::LABEL);
            self.ui.add(button, label.level(level));
            self.targets.push((button, Target::Show(screen)));
        }
    }

    /// The scrolling part between the lines.
    fn scroller(&mut self, key: &'static str, pad: Insets) -> NodeId {
        let flex = Size::Flex(1);
        let scroll = self.ui.add(
            self.content,
            Node::column().width(flex).height(flex).scrolls(key),
        );
        self.ui.add(scroll, Node::column().width(flex).padding(pad))
    }

    /// The rows of a grid of cells: one tab stop, a list to a screen reader.
    fn grid(&mut self, key: &'static str) -> NodeId {
        let pad = insets(PADDING, 0, PADDING, PADDING);
        let parent = self.scroller(key, pad);
        self.across = self.columns;
        self.ui.add(
            parent,
            Node::column()
                .group()
                .named("Apps")
                .access_role(AccessRole::List),
        )
    }

    fn pinned(&mut self, apps: &Apps) {
        let grid = self.grid(SCROLL_PINNED);
        let items = self.items(apps);
        if items.is_empty() {
            self.quiet(grid, "Nothing is pinned. An app's menu pins it here.");
        }
        for row in items.chunks(self.columns) {
            let r = self.ui.add(grid, Node::row());
            for (at, cell) in row {
                let node = match cell {
                    Cell::App(i) => self.app_cell(r, apps, *i, false),
                    Cell::Folder(name, inside) => self.folder_cell(r, apps, name, inside),
                };
                self.targets.push((node, Target::Item(*at)));
                self.cells.push(node);
            }
        }
    }

    /// Every app from A to Z, those installed today first.
    fn all_apps(&mut self, apps: &Apps) {
        let grid = self.grid(SCROLL_ALL);
        let now = self.clock_now();
        let mut listed: Vec<(bool, usize)> = apps
            .listed()
            .into_iter()
            .filter_map(|i| Some((self.usage.is_new(&apps.entries.get(i)?.id, now), i)))
            .collect();
        listed.sort_by_key(|(new, _)| !new);
        if listed.is_empty() {
            self.quiet(grid, "No apps");
        }
        for row in listed.chunks(self.columns) {
            let r = self.ui.add(grid, Node::row());
            for (new, i) in row {
                let node = self.app_cell(r, apps, *i, *new);
                self.targets.push((node, Target::App(*i)));
                self.cells.push(node);
            }
        }
    }

    fn quiet(&mut self, parent: NodeId, text: &'static str) {
        let row = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(CELL.1))
                .padding(insets(0, PADDING, 0, PADDING))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
    }

    /// A cell's box: 136 x 123, radius 13, what is in it 13 from its top.
    fn cell(&mut self, parent: NodeId, name: Text) -> NodeId {
        self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(CELL.0))
                .height(Size::Fixed(CELL.1))
                .padding(insets(13, 0, 0, 0))
                .align(Align::Center)
                .radius(RADIUS_ROW)
                .pressable(name)
                .access_role(AccessRole::ListItem),
        )
    }

    fn app_cell(&mut self, parent: NodeId, apps: &Apps, i: usize, new: bool) -> NodeId {
        let name = Text::Client(apps.name(i));
        let cell = self.cell(parent, name.clone());
        let icon = Node::icon(self.icon(apps, i)).icon_size(ICON);
        self.ui.add(cell, icon);
        self.cell_name(cell, name, new);
        cell
    }

    fn folder_cell(&mut self, parent: NodeId, apps: &Apps, name: &str, inside: &[usize]) -> NodeId {
        let name = Text::Client(ClientText::from(name));
        let cell = self.cell(parent, name.clone());
        let about = match inside.len() {
            1 => "Folder with 1 app".to_owned(),
            n => format!("Folder with {n} apps"),
        };
        // (The description is read after the name.)
        let plate = self.ui.add(
            cell,
            Node::column()
                .width(Size::Fixed(ICON))
                .height(Size::Fixed(ICON))
                .padding(Insets::all((ICON - 2 * FOLDER_ICON - FOLDER_GAP) / 2))
                .spacing(FOLDER_GAP)
                .fill(Paint::Overlay(Overlay::Strong))
                .radius(PLATE_RADIUS)
                .named(about),
        );
        for pair in inside.iter().take(4).collect::<Vec<_>>().chunks(2) {
            let r = self.ui.add(plate, Node::row().spacing(FOLDER_GAP));
            for &&i in pair {
                let icon = Node::icon(self.icon(apps, i)).icon_size(FOLDER_ICON);
                self.ui.add(r, icon);
            }
        }
        self.cell_name(cell, name, false);
        cell
    }

    fn cell_name(&mut self, cell: NodeId, name: Text, new: bool) {
        let line = if new { NEW_NAME_LINE } else { NAME_LINE };
        self.ui.add(
            cell,
            Node::row().width(Size::Fixed(1)).height(Size::Fixed(8)),
        );
        let row = |h| Node::row().height(Size::Fixed(h)).align(Align::Center);
        let under = self.ui.add(cell, row(line));
        self.cut_label(under, Node::label(name).text_style(TextStyle::LABEL), NAME);
        if new {
            let under = self.ui.add(cell, row(NEW_LINE));
            let label = Node::label("New").text_style(TextStyle::TINY);
            self.ui.add(under, label.level(TextLevel::Accent));
        }
    }

    /// A label at its own width, cut past `most`.
    fn cut_label(&mut self, parent: NodeId, label: Node, most: i32) {
        let label = self.ui.add(parent, label);
        if self.ui.natural_size_of(label).0 > most {
            self.ui.set_width(label, Size::Fixed(most));
        }
    }

    fn header(&mut self, parent: NodeId, text: &'static str) {
        let row = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(HEADER))
                .padding(insets(0, 13, 0, 13))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary)
                .access_role(AccessRole::Heading(2)),
        );
    }

    /// A row: 47 high (the best match 72), its icon, name and second line, what is said
    /// at its end.
    fn row(&mut self, parent: NodeId, row: Row) -> NodeId {
        let height = if row.best { BEST } else { ROW };
        let icon = if row.best { BEST_ICON } else { FILE_ICON };
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(height))
            .padding(insets(0, 13, 0, 13))
            .spacing(13)
            .align(Align::Center)
            .radius(RADIUS_ROW)
            .pressable(row.name.clone())
            .access_role(AccessRole::ListItem);
        if row.lit {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, node);
        match row.mark {
            Mark::Icon(source) => {
                self.ui.add(id, Node::icon(source).icon_size(icon));
            }
            Mark::Glyph(symbol) => {
                let place = self.ui.add(id, fixed(icon, icon));
                let glyph = Node::icon(self.symbol(symbol)).icon_size(GLYPH);
                self.ui.add(place, glyph.level(TextLevel::Secondary));
            }
        }
        let texts = self.ui.add(id, Node::column().width(Size::Flex(1)));
        let line = |h| {
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(h))
                .align(Align::Center)
        };
        let (style, high) = if row.best {
            (TextStyle::CLOCK, 22)
        } else {
            (TextStyle::LABEL, 17)
        };
        let first = self.ui.add(texts, line(high));
        self.ui.add(
            first,
            Node::label(row.name).text_style(style).width(Size::Flex(1)),
        );
        let quiet = |text: Text| {
            Node::label(text)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
        };
        match row.detail {
            Detail::None => {}
            Detail::Own(_) | Detail::Client(_) => {
                let text = match row.detail {
                    Detail::Client(text) => Text::Client(text),
                    Detail::Own(text) => text.into(),
                    _ => "".into(),
                };
                let second = self.ui.add(texts, line(17));
                self.ui.add(second, quiet(text).width(Size::Flex(1)));
            }
            Detail::File(folder, when) => {
                let second = self.ui.add(texts, line(17));
                self.cut_label(second, quiet(Text::Client(folder)), FOLDER_NAME);
                self.ui.add(
                    second,
                    quiet(format!(", {when}").into()).width(Size::Flex(1)),
                );
            }
        }
        if let Some(side) = row.side {
            self.ui.add(id, quiet(side.into()));
        }
        id
    }

    /// The recent files, two to a row.
    fn recent_files(&mut self) {
        let now = self.clock_now();
        look::line(&mut self.ui, self.files, 0, 0, PADDING);
        let part = self.ui.add(
            self.files,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(5, PADDING, PADDING, PADDING)),
        );
        self.header(part, "Recent files");
        let list = self.ui.add(
            part,
            Node::column()
                .width(Size::Flex(1))
                .group()
                .named("Recent files")
                .access_role(AccessRole::List),
        );
        for first in (0..self.recent.len()).step_by(2) {
            let r = self.ui.add(list, Node::row().width(Size::Flex(1)));
            for i in first..first + 2 {
                let Some(shown) = self.recent.get(i) else {
                    let room = Node::row().width(Size::Flex(1)).height(Size::Fixed(1));
                    self.ui.add(r, room);
                    continue;
                };
                let (file, opens) = (shown.file.clone(), shown.app.is_some());
                let icon = self.file_icon(&file.mime);
                let node = self.row(
                    r,
                    Row {
                        mark: Mark::Icon(icon),
                        name: Text::Client(file.name),
                        detail: Detail::File(file.folder, when(file.at, now)),
                        side: None,
                        lit: false,
                        best: false,
                    },
                );
                self.targets.push((node, Target::File(i)));
                // Nothing opens it: shown, not pressed.
                self.ui.set_disabled(node, !opens);
            }
        }
    }

    fn file_icon(&self, mime: &str) -> Rc<dyn IconSource> {
        let folder = mime == sash_files::mime::FOLDER;
        sash_files::app::type_icon(&self.loader, self.mime.as_ref(), folder, mime)
    }

    /// What the search found.
    fn found(&mut self, apps: &Apps) {
        let pad = insets(8, PADDING, 8, PADDING);
        let page = self.scroller(SCROLL_FOUND, pad);
        let list = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .group()
                .named("Results")
                .access_role(AccessRole::List),
        );
        self.across = 1;
        if self.results.nothing {
            self.nothing(list);
        }
        if self.results.looking {
            let text = if self.looked.wide {
                "Looking in every folder\u{2026}"
            } else {
                "Looking in your folders\u{2026}"
            };
            self.quiet(list, text);
        }
        let mut n = 0;
        if let Some(best) = self.results.best.clone() {
            let node = match &best {
                Hit::Sum(answer) => self.sum(list, answer),
                _ => self.hit(list, apps, &best, true, false),
            };
            self.targets.push((node, Target::Hit(n)));
            self.cells.push(node);
            n += 1;
        }
        for (name, hits) in self.results.sections.clone() {
            self.header(list, name);
            for hit in hits {
                // With nothing found Enter opens the first row when the store has it.
                let lit = n == 0 && matches!(hit, Hit::Store(_));
                let node = self.hit(list, apps, &hit, false, lit);
                self.targets.push((node, Target::Hit(n)));
                self.cells.push(node);
                n += 1;
            }
        }
    }

    fn hit(&mut self, parent: NodeId, apps: &Apps, hit: &Hit, best: bool, lit: bool) -> NodeId {
        let own = |text: &str| Detail::Own(text.to_owned());
        let mut side = best.then_some("Enter opens");
        let (mark, name, detail) = match hit {
            Hit::App(i) => (
                Mark::Icon(self.icon(apps, *i)),
                Text::Client(apps.name(*i)),
                if best { own("App") } else { Detail::None },
            ),
            Hit::Setting(h) => {
                let page = &settings_list::PAGES[h.page];
                let detail = match h.option {
                    Some(_) => format!("Settings, {}", page.title),
                    None => "Settings".to_owned(),
                };
                (
                    Mark::Glyph(page.glyph),
                    h.name().into(),
                    Detail::Own(detail),
                )
            }
            Hit::File(f) => {
                let mime = self.mime_of(f);
                (
                    Mark::Icon(self.file_icon(&mime)),
                    Text::Client(f.name.clone()),
                    Detail::File(f.folder.clone(), when(f.at, self.clock_now())),
                )
            }
            Hit::Calculator => {
                let icon = match apps.calculator {
                    Some(i) => self.icon(apps, i),
                    None => self.symbol(Symbol::App),
                };
                (Mark::Icon(icon), "Open in Calculator".into(), Detail::None)
            }
            Hit::Store(app) => {
                if lit {
                    side = Some("Enter shows it");
                }
                let icon = match apps.software {
                    Some(i) => Mark::Icon(self.icon(apps, i)),
                    None => Mark::Glyph(Symbol::App),
                };
                (
                    icon,
                    Text::Client(app.name.clone()),
                    // Its summary is the listing's own words.
                    if app.summary.is_empty() {
                        own("Store")
                    } else {
                        Detail::Client(app.summary.prefixed("Store,"))
                    },
                )
            }
            Hit::Everywhere => (
                match apps.files_app {
                    Some(i) => Mark::Icon(self.icon(apps, i)),
                    None => Mark::Glyph(Symbol::Folder),
                },
                "Look in every folder".into(),
                own("Slower, also inside other drives"),
            ),
            Hit::Web => {
                let entry = |i: usize| (i, apps.entries.get(i));
                match self.browser.map(entry) {
                    Some((i, Some(browser))) => (
                        Mark::Icon(self.icon(apps, i)),
                        "Search the web".into(),
                        Detail::Client(browser.name.prefixed("Opens in")),
                    ),
                    _ => (
                        Mark::Glyph(Symbol::World),
                        "Search the web".into(),
                        own("No browser is set"),
                    ),
                }
            }
            Hit::Sum(_) => (Mark::Glyph(Symbol::App), "".into(), Detail::None),
        };
        self.row(
            parent,
            Row {
                mark,
                name,
                detail,
                side,
                lit: best || lit,
                best,
            },
        )
    }

    /// A sum's answer: what was understood, the result, and what Enter does.
    fn sum(&mut self, parent: NodeId, answer: &sums::Answer) -> NodeId {
        let card = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SUM))
                .padding(insets(0, 21, 0, 21))
                .spacing(13)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Strong))
                .radius(RADIUS_ROW)
                .pressable(format!("{}, {}", answer.sum, answer.shown))
                .access_role(AccessRole::ListItem),
        );
        let quiet = |text: String| {
            Node::label(text)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
        };
        let texts = self.ui.add(card, Node::column().width(Size::Flex(1)));
        self.ui
            .add(texts, quiet(answer.sum.clone()).width(Size::Flex(1)));
        self.ui.add(
            texts,
            Node::label(answer.shown.clone())
                .text_style(TextStyle::new(47.0, 500))
                .width(Size::Flex(1)),
        );
        if let Some(note) = &answer.note {
            self.ui.add(texts, quiet(note.clone()).width(Size::Flex(1)));
        }
        self.ui.add(card, quiet("Enter copies it".to_owned()));
        card
    }

    /// "Nothing here is called ..." over the places to look next.
    fn nothing(&mut self, parent: NodeId) {
        let block = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(NOTHING))
                .spacing(5)
                .align(Align::Center),
        );
        self.ui.add(block, Node::spacer());
        let said = format!("Nothing here is called \u{201c}{}\u{201d}", self.query());
        let most = 2 * PADDING + self.columns as i32 * CELL.0 - 4 * PADDING;
        let title = Node::label(said)
            .text_style(TextStyle::TITLE)
            .access_role(AccessRole::Heading(1));
        self.cut_label(block, title, most);
        let next = match (&self.looked.store, self.looked.wide) {
            (Some(_), _) => "But the store has it.",
            (None, true) => "Not in any folder either.",
            (None, false) => "It may be somewhere else.",
        };
        self.ui.add(
            block,
            Node::label(next)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        self.ui.add(block, Node::spacer());
    }

    /// The rest of the best match's name, after the caret.
    fn completion(&mut self, apps: &Apps) {
        let typed = self.search_text();
        let Some(rest) = self
            .results
            .best
            .as_ref()
            .and_then(|b| search::completion(apps, b, &typed))
        else {
            return;
        };
        let shaped = ClientText::from(typed.as_str());
        let wide = self.ui.text_width(&shaped, TextStyle::LARGE).ceil() as i32;
        // The field's text starts at 5 + 21 + 21 + 13; the caret is 2 wide, 1 clear.
        let at = 60 + wide + 3;
        let most = 2 * PADDING + self.columns as i32 * CELL.0 - 17 - BUTTON - 13 - at;
        if most < PADDING {
            return;
        }
        let line = self.ui.add(
            self.over,
            Node::row()
                .height(Size::Fixed(FOOTER))
                .align(Align::Center)
                .at(at, (SEARCH - FOOTER) / 2),
        );
        // White 62% either way (off the glass that is the secondary token).
        let level = if self.ui.glass() {
            TextLevel::Tertiary
        } else {
            TextLevel::Secondary
        };
        let label = Node::label(Text::Client(rest))
            .text_style(TextStyle::LARGE)
            .level(level);
        self.cut_label(line, label, most);
        // The best match itself is read; this is only its drawing.
        self.ui.set_inert(line, true);
    }

    fn footer_row(&mut self, apps: &Apps) {
        let (left, gap) = match self.footer_state {
            Footer::Normal => (PADDING, 13),
            _ => (26, 8),
        };
        let row = self.ui.add(
            self.footer,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(FOOTER))
                .padding(insets(0, PADDING, 0, left))
                .spacing(gap)
                .align(Align::Center)
                .group(),
        );
        match self.footer_state {
            Footer::Normal => {
                self.account_button(row);
                self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
                self.power_button(row);
            }
            Footer::Ask(question) => self.ask_row(row, question, apps),
            Footer::Note(text, undo) => {
                let label = Node::label(text).text_style(TextStyle::LABEL);
                self.ui.add(row, label.width(Size::Flex(1)));
                if undo {
                    self.footer_button(row, "Undo", false, Target::Undo);
                }
                self.power_button(row);
            }
        }
    }

    /// Your picture (else your initials) and name; its menu opens over it.
    fn account_button(&mut self, row: NodeId) {
        let (display, initials) = self.account.clone();
        let name = if self.login_name.is_empty() {
            display
        } else {
            ClientText::from(self.login_name.as_str())
        };
        let mut node = Node::row()
            .height(Size::Fixed(FOOTER_BUTTON))
            .padding(insets(0, 13, 0, 5))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS_ROW)
            .checked(self.account_open)
            .pressable(Text::Client(name.suffixed(", your account")));
        if self.account_open {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let account = self.ui.add(row, node);
        self.targets.push((account, Target::Account));
        let avatar = fixed(AVATAR, AVATAR).radius(AVATAR as f32 / 2.0);
        match self.account_picture.clone() {
            Some(picture) => {
                self.ui.add(account, avatar.picture(picture));
            }
            None => {
                let avatar = self.ui.add(account, avatar.fill(Paint::AccentAt(20)));
                let label = Node::label(initials).text_style(TextStyle::HEADER);
                self.ui.add(avatar, label.level(TextLevel::Accent));
            }
        }
        let label = Node::label(Text::Client(name)).text_style(TextStyle::LABEL);
        self.cut_label(account, label, ACCOUNT_NAME);
    }

    fn power_button(&mut self, row: NodeId) {
        let mut node = fixed(FOOTER_BUTTON, FOOTER_BUTTON)
            .radius(RADIUS_ROW)
            .checked(self.power_open)
            .pressable("Power");
        if self.power_open {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let power = self.ui.add(row, node);
        let glyph = Node::icon(self.symbol(Symbol::Power)).icon_size(19);
        self.ui.add(power, glyph);
        self.targets.push((power, Target::Power));
    }

    /// A question in the footer's place: Cancel, and the answer that does it.
    fn ask_row(&mut self, row: NodeId, question: Question, apps: &Apps) {
        let (ask, more, verb): (Text, _, _) = match question {
            // The shell cannot know what is not saved, so it does not say so.
            Question::Power(Power::Restart) => (
                "Restart now?".into(),
                "Open windows close. Save your work first.",
                "Restart",
            ),
            Question::Power(_) => (
                "Shut down now?".into(),
                "Open windows close. Save your work first.",
                "Shut down",
            ),
            Question::Remove(i) => {
                let name = apps.entries.get(i).map(|e| e.name.clone());
                let name = name.unwrap_or_default().prefixed("Remove").suffixed("?");
                (Text::Client(name), "What you made with it stays.", "Remove")
            }
        };
        let bold = Node::label(ask).text_style(TextStyle::HEADER);
        self.cut_label(row, bold, ACCOUNT_NAME);
        let more = Node::label(more)
            .text_style(TextStyle::SMALL)
            .level(TextLevel::Secondary);
        self.ui.add(row, more.width(Size::Flex(1)));
        self.footer_button(row, "Cancel", false, Target::Cancel);
        self.footer_button(row, verb, true, Target::Yes(question));
    }

    fn footer_button(&mut self, row: NodeId, label: &'static str, danger: bool, target: Target) {
        let (fill, style, level) = if danger {
            (Paint::DangerAt(16), TextStyle::HEADER, TextLevel::Danger)
        } else {
            (
                Paint::Overlay(Overlay::Hover),
                TextStyle::LABEL,
                TextLevel::Primary,
            )
        };
        let button = self.ui.add(
            row,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 16, 0, 16))
                .align(Align::Center)
                .fill(fill)
                .radius(BUTTON_RADIUS)
                .pressable(label),
        );
        self.ui
            .add(button, Node::label(label).text_style(style).level(level));
        self.targets.push((button, target));
    }

    /// An open folder: its card over the dimmed content, the name, the apps three to a
    /// row (more than three rows scroll).
    fn folder_card(&mut self, apps: &Apps) {
        let Some(at) = self.folder else {
            return;
        };
        let found = self.items(apps).into_iter().find(|(a, _)| *a == at);
        let Some((_, Cell::Folder(name, inside))) = found else {
            self.folder = None;
            self.ui.set_inert(self.content, false);
            self.ui.set_inert(self.files, false);
            return;
        };
        let rows = inside.len().div_ceil(FOLDER_COLUMNS) as i32;
        let room = (self.middle().h - 2 * PADDING - 2 * CARD_PAD.0 - CARD_NAME) / CELL.1;
        let grid = rows.min(room.max(1)) * CELL.1;
        let card = self.lay_card("Folder", 2 * CARD_PAD.0 + CARD_NAME + grid);
        self.folder_name(card, &name);
        let scroll = self.ui.add(
            card,
            Node::column()
                .width(Size::Fixed(CARD - 2 * CARD_PAD.1))
                .height(Size::Fixed(grid))
                .scrolls(SCROLL_FOLDER),
        );
        let list = self.ui.add(
            scroll,
            Node::column()
                .width(Size::Flex(1))
                .group()
                .named("Apps in the folder")
                .access_role(AccessRole::List),
        );
        self.cells.clear();
        self.across = FOLDER_COLUMNS;
        for row in inside.chunks(FOLDER_COLUMNS) {
            let r = self.ui.add(list, Node::row());
            for &i in row {
                let node = self.app_cell(r, apps, i, false);
                self.targets.push((node, Target::Inside(i)));
                self.cells.push(node);
            }
        }
    }

    /// Between the search line and the footer.
    fn middle(&self) -> Rect {
        let (w, h) = self.size();
        Rect::new(0, SEARCH + 1, w as i32, h as i32 - SEARCH - FOOTER - 2)
    }

    /// A card `high` over the dimmed content, in its middle.
    fn lay_card(&mut self, name: &'static str, high: i32) -> NodeId {
        let middle = self.middle();
        let box_of = |r: Rect| {
            Node::column()
                .width(Size::Fixed(r.w))
                .height(Size::Fixed(r.h))
                .at(r.x, r.y)
        };
        self.ui.add(
            self.over,
            box_of(middle)
                .fill(Paint::Token(sash_theme::LAUNCHER_SCRIM))
                .radius(0.0),
        );
        let wide = CARD.min(middle.w - 2 * PADDING);
        let place = Rect::new(
            (middle.w - wide) / 2,
            middle.y + (middle.h - high) / 2,
            wide,
            high,
        );
        // Its room is the dimmed part: a painter never draws outside its own box.
        let shadow = CardShadow {
            card: place,
            made: RefCell::default(),
        };
        self.ui
            .add(self.over, box_of(middle).painter(Rc::new(shadow)));
        let card = self.ui.add(
            self.over,
            box_of(place)
                .padding(insets(CARD_PAD.0, CARD_PAD.1, CARD_PAD.0, CARD_PAD.1))
                .align(Align::Center)
                .fill(Paint::Popover)
                .ring(Paint::Hairline, 1.0)
                .radius(look::CARD_RADIUS)
                .named(name),
        );
        self.card = Some(card);
        card
    }

    /// "About this app": what it calls itself, what it does, where it comes from
    /// (PROPOSAL: the design has the row, not what it opens).
    fn about_card(&mut self, index: usize, store: bool, apps: &Apps) {
        let Some(entry) = apps.entries.get(index) else {
            self.about = None;
            return;
        };
        let lines: Vec<Text> = [
            entry.generic_name.clone().map(Text::Client),
            entry.comment.clone().map(Text::Client),
            store.then(|| "From the store, for you only".into()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let name = Text::Client(entry.name.clone());
        let line = |h| Node::row().height(Size::Fixed(h)).align(Align::Center);
        let high = 2 * CARD_PAD.0 + ICON + CARD_NAME + lines.len() as i32 * NAME_LINE + 13 + BUTTON;
        let card = self.lay_card("About this app", high);
        self.ui
            .add(card, Node::icon(self.icon(apps, index)).icon_size(ICON));
        let most = CARD - 2 * CARD_PAD.1;
        let row = self.ui.add(card, line(CARD_NAME));
        self.cut_label(row, Node::label(name).text_style(TextStyle::SUBTITLE), most);
        for text in lines {
            let row = self.ui.add(card, line(NAME_LINE));
            let label = Node::label(text).text_style(TextStyle::SMALL);
            self.cut_label(row, label.level(TextLevel::Secondary), most);
        }
        self.ui.add(card, line(13).width(Size::Fixed(1)));
        self.footer_button(card, "Close", false, Target::CloseAbout);
    }

    /// The folder's name: a press on it changes it.
    fn folder_name(&mut self, card: NodeId, name: &str) {
        let row = Node::row()
            .height(Size::Fixed(CARD_NAME - 13))
            .align(Align::Center)
            .radius(5.0);
        let style = TextStyle::SUBTITLE;
        let most = CARD - 2 * CARD_PAD.1 - 2 * PADDING;
        let text = |t: &str| Node::label(Text::Client(ClientText::from(t))).text_style(style);
        let node = match self.renaming.clone() {
            None => {
                let node = self.ui.add(
                    card,
                    row.padding(insets(0, 8, 0, 8)).pressable(Text::Client(
                        ClientText::from(name).prefixed("Change the name"),
                    )),
                );
                self.cut_label(node, text(name), most);
                node
            }
            Some((typed, all)) => {
                let node = self.ui.add(
                    card,
                    row.padding(insets(0, 8, 0, 8))
                        .editable("Folder name")
                        .description(Text::Client(ClientText::from(typed.as_str()))),
                );
                let mut part = Node::row().align(Align::Center);
                if all {
                    part = part.fill(Paint::AccentAt(35)).radius(0.0);
                }
                let part = self.ui.add(node, part);
                if !typed.is_empty() {
                    self.cut_label(part, text(&typed), most);
                }
                self.ui.add(
                    node,
                    Node::row()
                        .width(Size::Fixed(2))
                        .height(Size::Fixed(20))
                        .fill(Paint::Accent)
                        .radius(1.0),
                );
                node
            }
        };
        self.targets.push((node, Target::FolderName));
        self.ui.add(
            card,
            Node::row().width(Size::Fixed(1)).height(Size::Fixed(13)),
        );
    }
}

/// The folder card's shadow (0 13 34, black 45%), outside the card; made once a size.
struct CardShadow {
    /// The card, in the panel.
    card: Rect,
    made: RefCell<Option<(u32, Rect, sash_ui::canvas::ShadowMask)>>,
}

impl sash_ui::tree::Painter for CardShadow {
    fn paint(&self, canvas: &mut sash_ui::Canvas, _: Rect) {
        let s = canvas.scale();
        let px = |v: i32| (v as f32 * s).round() as i32;
        let (x, y) = (px(self.card.x), px(self.card.y));
        let (right, bottom) = (px(self.card.right()), px(self.card.bottom()));
        let rect = Rect::new(x, y, right - x, bottom - y);
        let radius = look::CARD_RADIUS * s;
        let mut made = self.made.borrow_mut();
        if made
            .as_ref()
            .is_none_or(|m| (m.0, m.1) != (s.to_bits(), rect))
        {
            let mask =
                sash_ui::canvas::ShadowMask::new(rect, radius, (13.0 * s).round() as i32, 34.0 * s);
            *made = Some((s.to_bits(), rect, mask));
        }
        if let Some((_, _, mask)) = &*made {
            let color = sash_ui::theme::color(sash_theme::LAUNCHER_CARD_SHADOW);
            canvas.shadow(mask, rect, radius, color);
        }
    }
}
