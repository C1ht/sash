// SPDX-License-Identifier: Apache-2.0

//! What is on the computer: Installed and Updates, and what lies over the window: the
//! small menus and the dialogs.

use sash_text::ClientText;
use sash_ui::{
    Rect, Symbol, Text,
    controls::{Tone, add_button, add_dialog, add_dialog_buttons},
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use super::{
    Job, Menu, Over, Page, SoftwareApp, Target,
    browse::SEARCH_SORTS,
    details::REVIEW_SORTS,
    insets,
    parts::{NAME, Pill, SMALL, count, days_ago, hairline, size_text, space},
};

const ROW: i32 = 60;
const ICON: i32 = 44;
const INDENT: i32 = ICON + 13;
/// The columns after the name.
const VERSION: i32 = 130;
const SPACE: i32 = 110;
const OPENED: i32 = 140;
const ACTIONS: i32 = 123;
const MENU_WIDTH: i32 = 208;

/// The orders of the installed list; the dialog about a full disk picks the second.
pub(super) const BY_SPACE: usize = 1;
const INSTALLED_SORTS: [&str; 3] = ["Sort by name", "Sort by space", "Sort by last opened"];

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// "Today", "Yesterday", "3 days ago", "Last week", "2 weeks ago".
fn ago(days: i64) -> String {
    match days {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => format!("{days} days ago"),
        7..=13 => "Last week".into(),
        14..=59 => format!("{} weeks ago", days / 7),
        _ => format!("{} months ago", days / 30),
    }
}

impl SoftwareApp {
    /// "Today", "Yesterday", a weekday within a week, then "2 weeks ago".
    fn day_name(&self, days: u32) -> String {
        match days {
            2..=6 => sash_ui::clock::local(self.now() as i64)
                .and_then(|l| WEEKDAYS.get(((l.weekday + 7 - days) % 7) as usize))
                .map_or_else(|| ago(days.into()), |d| (*d).to_owned()),
            _ => ago(days.into()),
        }
    }

    /// A page's title and the line under it; the row, for its buttons.
    fn page_head(&mut self, page: NodeId, title: &'static str, line: String) -> NodeId {
        let head = self.ui.add(
            page,
            if self.narrow() {
                Node::column().spacing(13)
            } else {
                Node::row().align(Align::Center)
            }
            .width(Size::Flex(1))
            .padding(insets(0, 0, 16, 0)),
        );
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.title(names, title);
        if !line.is_empty() {
            self.say(names, line, TextStyle::BODY, TextLevel::Secondary);
        }
        self.ui.add(head, Node::row().spacing(8))
    }

    // ---- Installed -----------------------------------------------------------------

    pub(super) fn build_installed(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        let total: u64 = self.installed.values().filter_map(|a| a.size).sum();
        let mut line = count(self.installed.len(), "app", "apps");
        if total > 0 {
            line.push_str(&format!(", using {}", size_text(total)));
        }
        let tools = self.page_head(page, "Installed", line);
        let icon = self.symbol(Symbol::Search);
        let field = self.ui.add(
            tools,
            Node::text_field("Find an installed app", Some(icon))
                .small()
                .width(Size::Fixed(233.min(width - 144).max(1))),
        );
        self.find_field = Some(field);
        self.targets.push((field, Target::Find));
        if !self.seen.find.is_empty() {
            let text = self.seen.find.clone();
            self.ui.set_field_text(field, &text);
        }
        let sort = INSTALLED_SORTS.get(self.seen.sort).copied().unwrap_or("");
        self.button(tools, sort, None, Target::Menu(Menu::Sort));

        let find = self.seen.find.trim().to_owned();
        let mut ids: Vec<String> = self
            .installed
            .keys()
            .filter(|id| self.name_of(id).contains_caseless(&find))
            .cloned()
            .collect();
        ids.sort_by(|a, b| {
            let by_name = || self.name_of(a).cmp_caseless(&self.name_of(b));
            let size = |id: &String| self.installed.get(id).and_then(|a| a.size);
            let at = |id: &String| self.opened_at.get(id).copied();
            match self.seen.sort {
                BY_SPACE => size(b).cmp(&size(a)).then_with(by_name),
                2 => at(b).cmp(&at(a)).then_with(by_name),
                _ => by_name(),
            }
            .then_with(|| a.cmp(b))
        });
        if ids.is_empty() {
            let text = if self.installed.is_empty() {
                "No apps from Flathub are installed yet."
            } else {
                "No installed app has that name."
            };
            self.ui.add(page, space(13));
            self.say(page, text, TextStyle::BODY, TextLevel::Secondary);
        } else {
            self.installed_table(page, &ids, width);
        }
        if self.unused > 0 {
            self.clean_up_row(page, width);
        }
    }

    fn installed_table(&mut self, page: NodeId, ids: &[String], width: i32) {
        // The columns that leave the name 144.
        let mut left = width - INDENT - ACTIONS - 144;
        let mut fits = |w: i32| {
            let fits = left >= w;
            left -= if fits { w } else { left.max(0) };
            fits
        };
        let columns = [
            ("Space used", SPACE, fits(SPACE)),
            ("Version", VERSION, fits(VERSION)),
            ("Last opened", OPENED, fits(OPENED)),
        ];
        // Shown in the design's order: version, space, last opened.
        let shown: Vec<(&str, i32)> = [1, 0, 2]
            .into_iter()
            .map(|i| columns[i])
            .filter(|c| c.2)
            .map(|c| (c.0, c.1))
            .collect();
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(34))
                .padding(insets(0, ACTIONS, 0, INDENT))
                .align(Align::Center),
        );
        let quiet = TextLevel::Secondary;
        self.ui
            .add(head, Node::label("Name").level(quiet).width(Size::Flex(1)));
        for (title, w) in &shown {
            self.ui.add(
                head,
                Node::label(*title).level(quiet).width(Size::Fixed(*w)),
            );
        }
        let now = self.now();
        let list = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .named("Installed apps")
                .access_role(AccessRole::List),
        );
        for id in ids {
            self.ui.add(list, hairline());
            let row = self.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .align(Align::Center)
                    .access_role(AccessRole::ListItem),
            );
            let name = self.name_of(id);
            let first = self.ui.add(
                row,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ICON + 8))
                    .spacing(13)
                    .align(Align::Center)
                    .radius(8.0)
                    .pressable(Text::Client(name.clone())),
            );
            self.app_icon(first, id, ICON);
            self.ui.add(
                first,
                Node::label(name)
                    .text_style(TextStyle::CLOCK)
                    .width(Size::Flex(1)),
            );
            self.targets
                .push((first, Target::Go(Page::App(id.clone()))));
            for (title, w) in &shown {
                let app = self.installed.get(id);
                let text: Text = match *title {
                    "Version" => app.map_or_else(|| "".into(), |a| Text::Client(a.version.clone())),
                    "Space used" => app
                        .and_then(|a| a.size)
                        .map_or_else(String::new, size_text)
                        .into(),
                    _ => self
                        .opened_at
                        .get(id)
                        .and_then(|t| days_ago(*t, now))
                        .map_or_else(|| "Not recently".to_owned(), ago)
                        .into(),
                };
                self.ui
                    .add(row, Node::label(text).level(quiet).width(Size::Fixed(*w)));
            }
            let actions = self
                .ui
                .add(row, Node::row().spacing(8).align(Align::Center));
            self.pill(actions, id, Pill::Row);
            let more = self.ui.add(
                actions,
                Node::stack()
                    .width(Size::Fixed(34))
                    .height(Size::Fixed(29))
                    .align(Align::Center)
                    .radius(8.0)
                    .pressable(self.named("More for", id)),
            );
            self.glyph(more, Symbol::More, 17, quiet);
            self.targets
                .push((more, Target::Menu(Menu::App(id.clone()))));
        }
        self.ui.add(list, hairline());
    }

    fn clean_up_row(&mut self, page: NodeId, width: i32) {
        let row = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(16, 0, 0, 0))
                .align(Align::Center),
        );
        let words = self
            .ui
            .add(row, Node::column().width(Size::Flex(1)).spacing(1));
        let title = ClientText::from("Shared parts that nothing uses any more");
        let room = width - 96;
        self.paragraph(
            words,
            &title,
            TextStyle::HEADER,
            TextLevel::Primary,
            room,
            2,
            1,
        );
        let line = format!(
            "Left behind by apps you removed. {}.",
            size_text(self.unused)
        );
        self.say(words, line, SMALL, TextLevel::Secondary);
        if self.jobs.iter().any(|(_, j)| *j == Job::CleanUp) {
            self.say(row, "Cleaning up\u{2026}", SMALL, TextLevel::Secondary);
        } else {
            self.button(row, "Clean up", None, Target::CleanUp);
        }
    }

    // ---- Updates -------------------------------------------------------------------

    pub(super) fn build_updates(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        let updating = self.jobs.iter().any(|(_, j)| *j == Job::Update);
        if self.updates.is_empty() && !updating {
            return self.build_up_to_date(page, width);
        }
        let line = match (updating, self.batch) {
            (true, batch) => {
                let mut line = match batch {
                    Some((done, all)) if done < all => {
                        format!("Updating {} of {all}", done + 1)
                    }
                    Some(_) => "Updating the parts apps share".into(),
                    None => "Updating".into(),
                };
                if let Some(left) = self.left() {
                    line.push_str(", ");
                    line.push_str(&left);
                }
                line
            }
            _ => {
                let size: u64 = self.updates.iter().filter_map(|u| u.size).sum();
                let mut line = count(self.updates.len(), "update", "updates");
                if size > 0 {
                    line.push_str(&format!(", {}", size_text(size)));
                }
                line
            }
        };
        let tools = self.page_head(page, "Updates", line);
        if updating {
            self.button(tools, "Stop", None, Target::StopAll);
        } else {
            self.button(tools, "Check again", None, Target::CheckAgain);
            let all = add_button(&mut self.ui, tools, "Update all", Tone::Accent, None);
            self.targets.push((all, Target::UpdateAll));
        }
        let mut updates = self.updates.clone();
        updates.sort_by(|a, b| {
            let place = |id: &str| {
                self.jobs
                    .iter()
                    .position(|(j, _)| j.as_deref() == Some(id))
                    .unwrap_or(usize::MAX)
            };
            place(&a.id)
                .cmp(&place(&b.id))
                .then_with(|| self.name_of(&a.id).cmp_caseless(&self.name_of(&b.id)))
        });
        for u in updates {
            self.update_row(page, &u, width);
        }
        self.updated_earlier(page, width);
        self.auto_update_row(page);
    }

    fn update_row(&mut self, page: NodeId, u: &crate::flatpak::Update, width: i32) {
        let icon = if self.narrow() { ICON } else { 72 };
        let id = &u.id;
        self.ui.add(page, hairline());
        let row = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .spacing(21)
                .padding(insets(21, 0, 21, 0))
                .align(Align::Start),
        );
        let head = self.ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .spacing(21)
                .align(Align::Start)
                .radius(8.0)
                .pressable(Text::Client(self.name_of(id))),
        );
        self.targets.push((head, Target::Go(Page::App(id.clone()))));
        self.app_icon(head, id, icon);
        let words = self.ui.add(head, Node::column().width(Size::Flex(1)));
        let line = self.ui.add(
            words,
            if self.narrow() {
                Node::column()
            } else {
                Node::row().spacing(10).align(Align::Center)
            },
        );
        self.say(line, self.name_of(id), NAME, TextLevel::Primary);
        let running = self
            .jobs
            .first()
            .is_some_and(|(j, _)| j.as_deref() == Some(id));
        let percent = self
            .running
            .as_ref()
            .and_then(|r| r.percent)
            .filter(|_| running);
        let size = u.size.map(|size| match percent {
            Some(p) => format!(
                "{} of {}",
                size_text(size * u64::from(p.min(100)) / 100),
                size_text(size)
            ),
            None => size_text(size),
        });
        let facts = match (u.version.is_empty(), size) {
            (false, Some(size)) => u.version.suffixed(&format!(", {size}")),
            (false, None) => u.version.clone(),
            (true, size) => ClientText::from(size.unwrap_or_default().as_str()),
        };
        self.say(line, facts, SMALL, TextLevel::Secondary);
        let room = (width - icon - 21 - 21 - 81).min(760);
        let failed = self.failed.contains_key(id).then(|| self.happening(id));
        let notes = match failed.flatten() {
            Some(why) => Some(ClientText::from(why.as_str())),
            None => self.listing(id).and_then(|l| l.notes.first().cloned()),
        };
        if let Some(notes) = notes {
            self.ui.add(words, space(5));
            self.paragraph(words, &notes, SMALL, TextLevel::Secondary, room, 3, 3);
        }
        self.pill(row, id, Pill::Row);
    }

    fn updated_earlier(&mut self, page: NodeId, width: i32) {
        const SHOWN: usize = 8;
        let list: Vec<(String, u32)> = self
            .updated
            .iter()
            .filter(|(id, _)| self.installed.contains_key(id))
            .take(SHOWN)
            .cloned()
            .collect();
        if list.is_empty() {
            return;
        }
        self.heading(page, "Updated earlier", 34, None);
        for (id, days) in list {
            self.ui.add(page, hairline());
            let row = self.ui.add(
                page,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .spacing(13)
                    .align(Align::Center),
            );
            let head = self.ui.add(
                row,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ICON))
                    .spacing(13)
                    .align(Align::Center)
                    .radius(8.0)
                    .pressable(Text::Client(self.name_of(&id))),
            );
            self.targets.push((head, Target::Go(Page::App(id.clone()))));
            self.app_icon(head, &id, 34);
            let name_width = 170.min(width / 3);
            self.ui.add(
                head,
                Node::label(self.name_of(&id))
                    .text_style(TextStyle::HEADER)
                    .width(Size::Fixed(name_width)),
            );
            let day = self.day_name(days);
            let version = self
                .installed
                .get(&id)
                .map(|a| a.version.clone())
                .filter(|v| !v.is_empty());
            let line = match version {
                Some(v) => v.prefixed(&format!("{day}, version")),
                None => ClientText::from(day.as_str()),
            };
            self.ui.add(
                head,
                Node::label(line)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            self.pill(row, &id, Pill::Row);
        }
    }

    /// "Update apps by themselves" (off at first): the shell does it, once a day.
    fn auto_update_row(&mut self, page: NodeId) {
        const TITLE: &str = "Update apps by themselves";
        const LINE: &str = "When you are on Wi-Fi or a cable and the app is closed.";
        let on = self.value(super::AUTO_UPDATE) == "on";
        self.ui.add(page, hairline());
        let row = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(16, 0, 16, 0))
                .spacing(13)
                .align(Align::Center),
        );
        let words = self.ui.add(row, Node::column().width(Size::Flex(1)));
        self.ui
            .add(words, Node::label(TITLE).text_style(TextStyle::HEADER));
        self.say(words, LINE, SMALL, TextLevel::Secondary);
        let toggle = self
            .ui
            .add(row, Node::toggle(on).named(TITLE).description(LINE));
        self.targets.push((toggle, Target::AutoUpdate(!on)));
    }

    fn build_up_to_date(&mut self, page: NodeId, width: i32) {
        self.ui.add(page, space(89));
        let middle = self.ui.add(
            page,
            Node::column().width(Size::Flex(1)).align(Align::Center),
        );
        self.ui.add(
            middle,
            Node::label("Everything is up to date")
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(1)),
        );
        self.ui.add(middle, space(5));
        let clock = |secs: u64| sash_ui::clock::local(i64::try_from(secs).ok()?);
        let line = match self.checked.and_then(clock) {
            Some(l) => {
                let days = self.checked.and_then(|c| days_ago(c, self.now()));
                let day = ago(days.unwrap_or(0)).to_lowercase();
                format!("Last checked {day} at {:02}:{:02}", l.hour, l.minute)
            }
            None => "Not checked yet".into(),
        };
        self.say(middle, line, SMALL, TextLevel::Secondary);
        self.ui.add(middle, space(16));
        self.button(middle, "Check again", None, Target::CheckAgain);
        self.updated_earlier(page, width);
        self.auto_update_row(page);
    }

    // ---- Over the window -----------------------------------------------------------

    pub(super) fn build_over(&mut self, layer: NodeId, over: Over, anchor: Option<Rect>) {
        let (title, message, action, tone): (Text, Text, &str, Tone) = match &over {
            Over::Menu(Menu::Bar) => return self.build_bar_menu(layer),
            Over::Menu(menu) => return self.build_menu(layer, menu, anchor.unwrap_or_default()),
            Over::Shots(i) => return self.build_shots(layer, *i),
            Over::Install(id) => (
                Text::Client(self.name_of(id).suffixed(" can open all your files")),
                "Most apps only see the files you hand them. This one asks for your whole \
                 home folder."
                    .into(),
                "Install",
                Tone::Accent,
            ),
            Over::Remove(id, _) => {
                let frees = self
                    .installed
                    .get(id)
                    .and_then(|a| a.size)
                    .map_or_else(String::new, |b| format!("This frees {}. ", size_text(b)));
                (
                    Text::Client(self.name_of(id).prefixed("Remove").suffixed("?")),
                    format!("{frees}Its data and settings stay unless you delete them too.").into(),
                    "Remove",
                    Tone::Danger,
                )
            }
            Over::Restart(id) => (
                Text::Client(self.name_of(id).prefixed("Restart").suffixed("?")),
                "It closes and opens again. What you have not saved in it is lost.".into(),
                "Restart",
                Tone::Danger,
            ),
            Over::NoSpace(id) => {
                let name = self.name_of(id);
                let message = match (self.sizes.get(id), self.free) {
                    (Some(size), Some(free)) => name.suffixed(&format!(
                        " needs {} and there is {} left on this disk.",
                        size_text(*size),
                        size_text(free)
                    )),
                    _ => name.suffixed(" does not fit on this disk."),
                };
                (
                    "Not enough space".into(),
                    Text::Client(message),
                    "OK",
                    Tone::Accent,
                )
            }
        };
        let dialog = add_dialog(&mut self.ui, layer, title, Some(message));
        if let Over::NoSpace(_) = over {
            // OK changes nothing; the other one shows what could go.
            let show = add_button(
                &mut self.ui,
                dialog.buttons,
                "Show large apps",
                Tone::Plain,
                None,
            );
            self.targets.push((show, Target::Confirm));
            let ok = add_button(&mut self.ui, dialog.buttons, action, tone, Some(96));
            self.targets.push((ok, Target::Close));
            return;
        }
        if let Over::Remove(_, data) = over {
            let row = self.ui.add(
                dialog.body,
                Node::row().width(Size::Flex(1)).align(Align::Center),
            );
            self.ui.add(
                row,
                Node::label("Also delete its data")
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            let toggle = self
                .ui
                .add(row, Node::toggle(data).named("Also delete its data"));
            self.targets.push((toggle, Target::WithData));
        }
        let (cancel, act) = add_dialog_buttons(&mut self.ui, &dialog, "Cancel", action, tone);
        self.targets.push((cancel, Target::Close));
        self.targets.push((act, Target::Confirm));
    }

    /// A small menu under the button at `anchor`, or over it when there is no room.
    fn build_menu(&mut self, layer: NodeId, menu: &Menu, anchor: Rect) {
        // The text, what it does, whether it is the choice now, whether it destroys.
        let items: Vec<(&'static str, Target, Option<bool>, bool)> = match menu {
            Menu::Bar => Vec::new(),
            Menu::Sort => {
                let titles: &[&'static str] = match self.page {
                    Page::Installed => &INSTALLED_SORTS,
                    Page::Reviews(_) => &REVIEW_SORTS,
                    _ => &SEARCH_SORTS,
                };
                let chosen = self.seen.sort;
                titles
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (*t, Target::Sort(i), Some(i == chosen), false))
                    .collect()
            }
            Menu::App(id) => {
                let app = |page: fn(String) -> Page| Target::Go(page(id.clone()));
                let mut items = vec![
                    ("Show details", app(Page::App), None, false),
                    ("What it can reach", app(Page::Reach), None, false),
                ];
                if !self.pinned(id) {
                    items.push(("Pin to the dock", Target::Pin(id.clone()), None, false));
                }
                items.push(("Remove", Target::AskRemove(id.clone()), None, true));
                items
            }
        };
        let height = items.len() as i32 * 34 + 10;
        let (w, h) = self.size;
        let x = (anchor.x + anchor.w - MENU_WIDTH).clamp(8, (w - MENU_WIDTH - 8).max(8));
        let below = anchor.y + anchor.h + 5;
        let y = if below + height + 8 <= h {
            below
        } else {
            (anchor.y - height - 5).max(8)
        };
        let list = self.ui.add(
            layer,
            Node::column()
                .at(x, y)
                .width(Size::Fixed(MENU_WIDTH))
                .padding(Insets::all(5))
                .fill(Paint::Popover)
                .radius(13.0)
                .ring(Paint::Hairline, 1.0)
                .named("Menu")
                .access_role(AccessRole::Menu),
        );
        let chosen = items.iter().position(|i| i.2 == Some(true)).unwrap_or(0);
        for (n, (title, target, on, danger)) in items.into_iter().enumerate() {
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(34))
                .padding(insets(0, 10, 0, 10))
                .align(Align::Center)
                .radius(8.0)
                .pressable(title)
                .access_role(if on.is_some() {
                    AccessRole::MenuItemRadio
                } else {
                    AccessRole::MenuItem
                });
            if let Some(on) = on {
                node = node.checked(on);
                if on {
                    node = node.fill(Paint::Overlay(Overlay::Pressed));
                }
            }
            let row = self.ui.add(list, node);
            self.ui.add(
                row,
                Node::label(title)
                    .text_style(TextStyle::LABEL)
                    .level(if danger {
                        TextLevel::Danger
                    } else {
                        TextLevel::Primary
                    })
                    .width(Size::Flex(1)),
            );
            if on == Some(true) {
                self.glyph(row, Symbol::Check, 15, TextLevel::Accent);
            }
            // Just opened: the keyboard starts on the choice there is.
            if n == chosen && matches!(self.focus_after, Some(Target::Menu(_))) {
                self.focus_after = Some(target.clone());
            }
            self.rows.push(row);
            self.targets.push((row, target));
        }
    }
}
