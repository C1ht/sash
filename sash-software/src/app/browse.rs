// SPDX-License-Identifier: Apache-2.0

//! Finding apps: Discover, a category, New and updated, the list under the search
//! field, the results, a maker, and the page while the catalogue loads or cannot be had.

use sash_text::ClientText;
use sash_ui::{
    Symbol, Text,
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use super::{
    LIST, Menu, Page, SoftwareApp, Status, Target, insets,
    parts::{self, Pill, SMALL, TILE, day_group, space},
};
use crate::catalog::{CHAT, Category, Listing};

/// The tiles of a category's page, and the best match of a search.
const CATEGORY_TILE: i32 = 424;
const BAND: i32 = 280;
const BAND_TEXT: i32 = 480;
/// "New and updated" on Discover: this many of the newest are looked at for the best
/// known ones.
const NEWEST: usize = 144;

/// The orders of a search's results.
pub(super) const SEARCH_SORTS: [&str; 4] = ["Best match", "Most rated", "Newest", "Name"];

impl SoftwareApp {
    /// Apps that `keep` takes, the most rated first (without ratings the newest).
    fn popular(&self, keep: impl Fn(&Listing) -> bool) -> Vec<usize> {
        let apps = self.catalog.as_ref().map_or(&[][..], |c| c.apps());
        let mut list: Vec<usize> = (0..apps.len()).filter(|&i| keep(&apps[i])).collect();
        let rated = |i: usize| self.rated.get(i).copied().unwrap_or(0);
        list.sort_by_key(|&i| std::cmp::Reverse((rated(i), apps[i].updated)));
        list
    }

    pub(super) fn build_discover(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        // Every app shows once.
        let mut seen: Vec<usize> = Vec::new();
        // Flathub's app of the day when online, else the newest one with its own colour.
        let apps = self.catalog.as_ref().map_or(&[][..], |c| c.apps());
        let day = self
            .pick
            .as_deref()
            .and_then(|id| apps.iter().position(|a| a.id == id && Self::presentable(a)))
            .or_else(|| {
                (0..apps.len())
                    .filter(|&i| Self::presentable(&apps[i]))
                    .max_by_key(|&i| (apps[i].updated, std::cmp::Reverse(i)))
            });
        if let Some(day) = day {
            seen.push(day);
            for id in self.ids([day]) {
                self.feature(page, &id, width);
            }
        }

        let mut newest = self
            .catalog
            .as_ref()
            .map(|c| c.recently_updated(NEWEST))
            .unwrap_or_default();
        newest.retain(|i| !seen.contains(i));
        let mut known = newest.clone();
        known.sort_by_key(|&i| std::cmp::Reverse(self.rated.get(i).copied().unwrap_or(0)));
        known.truncate(6);
        newest.retain(|i| known.contains(i));
        seen.extend(&newest);
        self.shelf(page, "New and updated", &newest, Page::New, 34, width);

        let mut take = |app: &Self, n: usize, keep: &dyn Fn(&Listing) -> bool| {
            let list: Vec<usize> = app
                .popular(keep)
                .into_iter()
                .filter(|i| !seen.contains(i))
                .take(n)
                .collect();
            seen.extend(&list);
            list
        };
        let film = take(self, 2, &|l| {
            Self::presentable(l) && l.categories.contains(&Category::AudioVideo)
        });
        let chat = take(self, 3, &|l| l.has_tag(CHAT));
        let making = take(self, 2, &|l| {
            Self::presentable(l) && l.categories.contains(&Category::Develop)
        });
        let sound = Page::Category(Category::AudioVideo);
        self.shelf_of_tiles(page, "For film and sound", &film, sound, 0, width);
        let internet = Page::Category(Category::Internet);
        self.shelf(page, "Keep in touch", &chat, internet, 34, width);
        let develop = Page::Category(Category::Develop);
        self.shelf_of_tiles(
            page,
            "For making games and apps",
            &making,
            develop,
            1,
            width,
        );
    }

    fn see_all(&self, title: &str, to: Page) -> Option<(String, String, Target)> {
        Some((
            "See all".into(),
            format!("See all: {title}"),
            Target::Go(to),
        ))
    }

    fn shelf(
        &mut self,
        page: NodeId,
        title: &'static str,
        apps: &[usize],
        all: Page,
        above: i32,
        width: i32,
    ) {
        if apps.is_empty() {
            return;
        }
        let more = self.see_all(title, all);
        self.heading(page, title, above, more);
        let ids = self.ids(apps.iter().copied());
        self.grid(page, &ids, width, title);
    }

    fn shelf_of_tiles(
        &mut self,
        page: NodeId,
        title: &'static str,
        apps: &[usize],
        all: Page,
        wide: usize,
        width: i32,
    ) {
        if apps.is_empty() {
            return;
        }
        let more = self.see_all(title, all);
        self.heading(page, title, 34, more);
        let ids = self.ids(apps.iter().copied());
        self.tiles(page, &ids, width, TILE, wide);
    }

    /// A list that may be long: LIST rows, and "Show more".
    fn long_grid(&mut self, page: NodeId, ids: &[String], width: i32, name: &'static str) {
        let shown = (LIST * (1 + self.seen.more)).min(ids.len());
        self.grid(page, &ids[..shown], width, name);
        self.show_more(page, ids.len() - shown);
    }

    pub(super) fn show_more(&mut self, page: NodeId, left: usize) {
        if left == 0 {
            return;
        }
        let row = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 0, 0)),
        );
        self.button(row, "Show more", None, Target::More);
    }

    /// A page's title with its segmented choice (under it in a narrow window).
    fn title_row(&mut self, page: NodeId, title: &'static str, segments: &[&'static str]) {
        let wide = !self.narrow();
        let row = self.ui.add(
            page,
            if wide {
                Node::row().align(Align::Center)
            } else {
                Node::column().spacing(13)
            }
            .width(Size::Flex(1))
            .padding(insets(0, 0, 21, 0)),
        );
        self.title(row, title);
        if segments.len() < 2 {
            return;
        }
        if wide {
            self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        }
        self.segments(row, "Show", segments);
    }

    pub(super) fn build_category(&mut self, content: NodeId, category: Category) {
        let (page, width) = self.page_column(content);
        let kinds = category.kinds();
        let mut titles = vec!["All"];
        titles.extend(kinds.iter().map(|(t, _)| *t));
        self.title_row(page, category.title(), &titles);
        let kind = self
            .seen
            .filter
            .checked_sub(1)
            .and_then(|i| kinds.get(i))
            .map(|(_, tags)| *tags);
        let mut list = self.popular(|l| {
            l.categories.contains(&category) && kind.is_none_or(|tags| l.has_tag(tags))
        });
        let apps = self.catalog.as_ref().map_or(&[][..], |c| c.apps());
        let picks: Vec<usize> = list
            .iter()
            .copied()
            .filter(|&i| Self::presentable(&apps[i]))
            .take(2)
            .collect();
        if picks.len() == 2 {
            list.retain(|i| !picks.contains(i));
            let ids = self.ids(picks.iter().copied());
            self.tiles(page, &ids, width, CATEGORY_TILE, 0);
        }
        if list.is_empty() {
            self.say(page, "No apps here.", TextStyle::BODY, TextLevel::Secondary);
            return;
        }
        let above = if picks.len() == 2 { 34 } else { 0 };
        self.heading(page, "All apps", above, None);
        let ids = self.ids(list);
        self.long_grid(page, &ids, width, "All apps");
    }

    pub(super) fn build_new(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        self.title_row(page, "New and updated", &["Everything", "New", "Updated"]);
        let now = self.now();
        let filter = self.seen.filter;
        let Some(catalog) = &self.catalog else {
            return;
        };
        let mut list = catalog.recently_updated(catalog.len());
        let apps = catalog.apps();
        list.retain(|&i| match filter {
            1 => apps[i].is_new(now),
            2 => !apps[i].is_new(now),
            _ => true,
        });
        let shown = (LIST * (1 + self.seen.more)).min(list.len());
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for &i in &list[..shown] {
            let title = day_group(apps[i].updated.unwrap_or(0), now);
            match groups.last_mut() {
                Some((t, group)) if *t == title => group.push(i),
                _ => groups.push((title, vec![i])),
            }
        }
        if groups.is_empty() {
            self.say(page, "No apps here.", TextStyle::BODY, TextLevel::Secondary);
        }
        for (n, (title, group)) in groups.into_iter().enumerate() {
            self.heading(page, title, if n == 0 { 0 } else { 16 }, None);
            let ids = self.ids(group);
            self.grid(page, &ids, width, "Apps");
        }
        self.show_more(page, list.len() - shown);
    }

    // ---- Search --------------------------------------------------------------------

    /// While you type: the best three apps, then words to search for.
    pub(super) fn build_suggestions(&mut self, layer: NodeId) {
        const APPS: usize = 3;
        const WORDS: usize = 3;
        let Some(catalog) = &self.catalog else {
            return;
        };
        let query = self.search.trim().to_owned();
        let apps = self.ids(catalog.search(&query).into_iter().take(APPS));
        let words = catalog.words(&query, WORDS);
        if apps.is_empty() && words.is_empty() {
            return;
        }
        let Some(place) = self.list_place() else {
            return;
        };
        let list = self.ui.add(
            layer,
            Node::column()
                .at(place.x, place.y)
                .width(Size::Fixed(place.w))
                .padding(Insets::all(5))
                .fill(Paint::Popover)
                .radius(13.0)
                .ring(Paint::Hairline, 1.0)
                .named("Suggestions")
                .access_role(AccessRole::List),
        );
        let row = |height: i32, name: Text| {
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .padding(insets(0, 10, 0, 10))
                .spacing(13)
                .align(Align::Center)
                .radius(8.0)
                .pressable(name)
        };
        let line = !apps.is_empty() && !words.is_empty();
        for id in apps {
            let name = self.name_of(&id);
            let node = self.ui.add(list, row(55, self.named("Show", &id)));
            self.app_icon(node, &id, 34);
            let names = self.ui.add(node, Node::column().width(Size::Flex(1)));
            self.say(names, name, TextStyle::HEADER, TextLevel::Primary);
            if let Some(summary) = self.listing(&id).map(|l| l.summary.clone()) {
                self.say(names, summary, SMALL, TextLevel::Secondary);
            }
            self.rows.push(node);
            self.targets.push((node, Target::Suggestion(id)));
        }
        if line {
            let gap = self.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(insets(5, 10, 5, 10)),
            );
            self.ui.add(gap, parts::hairline());
        }
        for word in words {
            let name = Text::Client(ClientText::from(word.as_str()).prefixed("Search for"));
            let node = self.ui.add(list, row(34, name));
            let place = self.ui.add(
                node,
                Node::stack()
                    .width(Size::Fixed(34))
                    .height(Size::Fixed(15))
                    .align(Align::Center),
            );
            self.glyph(place, Symbol::Search, 15, TextLevel::Secondary);
            let text = ClientText::from(word.as_str());
            self.say(node, text, TextStyle::LABEL, TextLevel::Primary);
            self.rows.push(node);
            self.targets.push((node, Target::Word(word)));
        }
    }

    pub(super) fn build_search(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        let query = self.query.clone();
        let Some(catalog) = &self.catalog else {
            return;
        };
        let mut found = catalog.ranked(&query);
        if found.is_empty() {
            return self.build_nothing(page, width, &query);
        }
        let apps = catalog.apps();
        let rated = |i: usize| self.rated.get(i).copied().unwrap_or(0);
        match self.seen.sort {
            1 => found.sort_by_key(|&(_, i)| std::cmp::Reverse(rated(i))),
            2 => found.sort_by_key(|&(_, i)| std::cmp::Reverse(apps[i].updated)),
            3 => found.sort_by(|a, b| apps[a.1].name.cmp_caseless(&apps[b.1].name)),
            // As good a match: the one more people know.
            _ => found.sort_by_key(|&(rank, i)| (rank, std::cmp::Reverse(rated(i)))),
        }
        let mut ids = self.ids(found.into_iter().map(|(_, i)| i));
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .spacing(13)
                .align(Align::Center)
                .padding(insets(0, 0, 13, 0)),
        );
        let title = quoted(&parts::count(ids.len(), "app for", "apps for"), &query);
        self.ui.add(
            head,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .width(Size::Flex(1))
                .access_role(AccessRole::Heading(1)),
        );
        let sort = SEARCH_SORTS.get(self.seen.sort).copied().unwrap_or("");
        let menu = Target::Menu(Menu::Sort);
        self.button(head, sort, Some(Symbol::ChevronDown), menu);
        // The first one large, when it is the best match and has its own colour.
        if self.seen.sort == 0
            && let Some(first) = ids.first().cloned()
            && self.listing(&first).is_some_and(Self::presentable)
        {
            ids.remove(0);
            self.band(page, &first, width);
            self.ui.add(page, space(13));
        }
        let shown = (LIST * (1 + self.seen.more)).min(ids.len());
        self.single_rows(page, &ids[..shown], width);
        self.show_more(page, ids.len() - shown);
    }

    /// Rows in one column whatever the window's width.
    fn single_rows(&mut self, page: NodeId, ids: &[String], width: i32) {
        let list = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .named("Apps")
                .access_role(AccessRole::List),
        );
        for (n, id) in ids.iter().enumerate() {
            self.app_row(list, id, width, n > 0);
        }
    }

    /// The best match, with two of its screenshots.
    fn band(&mut self, page: NodeId, id: &str, width: i32) {
        const SHOT: i32 = 430;
        let places = [(560, 34, SHOT), (560 + SHOT + 21, 34, SHOT)];
        let fit = if width < 560 + 144 { 0 } else { places.len() };
        let block = self.brand_block(page, id, (width, BAND), &places[..fit]);
        let brand = self.brand(id);
        let text = (BAND_TEXT).min(width - 58);
        let side = self.ui.add(
            block,
            Node::column()
                .width(Size::Fixed(text + 58))
                .height(Size::Flex(1))
                .padding(insets(26, 29, 26, 29)),
        );
        self.ui.add(side, Node::spacer());
        let head = self.ui.add(
            side,
            Node::row()
                .width(Size::Flex(1))
                .spacing(21)
                .align(Align::Center),
        );
        self.app_icon(head, id, 89);
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        let ink = TextLevel::Fixed(brand.ink);
        self.say(names, self.name_of(id), TextStyle::TITLE, ink);
        if let Some(summary) = self.listing(id).map(|l| l.summary.clone()) {
            let soft = TextLevel::Fixed(brand.soft);
            self.paragraph(names, &summary, SMALL, soft, text - 89 - 21, 3, 2);
        }
        self.ui.add(side, space(21));
        self.pill(side, id, Pill::Big(brand));
        self.ui.add(side, Node::spacer());
    }

    fn build_nothing(&mut self, page: NodeId, width: i32, query: &str) {
        self.ui.add(
            page,
            Node::label(quoted("Nothing for", query))
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(1)),
        );
        let near = self.catalog.as_ref().and_then(|c| c.did_you_mean(query));
        let Some((word, name)) = near else {
            self.ui.add(page, space(5));
            self.say(
                page,
                "Try another word.",
                TextStyle::BODY,
                TextLevel::Secondary,
            );
            return;
        };
        let row = self
            .ui
            .add(page, Node::row().spacing(5).padding(insets(5, 0, 13, 0)));
        let quiet = TextLevel::Secondary;
        self.say(row, "Did you mean", TextStyle::BODY, quiet);
        let text = ClientText::from(word.as_str());
        // The mark right after the word.
        let row = self.ui.add(row, Node::row());
        let link = self.ui.add(
            row,
            Node::row()
                .radius(5.0)
                .pressable(Text::Client(text.prefixed("Search for"))),
        );
        self.say(link, text, TextStyle::CLOCK, TextLevel::Accent);
        self.targets.push((link, Target::Word(word.clone())));
        let rest = if name {
            "?"
        } else {
            "? It is not on Flathub, but these do the same kind of work."
        };
        if self.narrow() && !name {
            self.say(row, "?", TextStyle::BODY, quiet);
            let line = self.ui.add(page, Node::row().padding(insets(0, 0, 13, 0)));
            let text = ClientText::from(&rest[2..]);
            self.paragraph(line, &text, TextStyle::BODY, quiet, width, 2, 2);
        } else {
            self.say(row, rest, TextStyle::BODY, quiet);
        }
        let close = self
            .catalog
            .as_ref()
            .map(|c| c.search(&word))
            .unwrap_or_default();
        let ids = self.ids(close.into_iter().take(8));
        self.single_rows(page, &ids, width);
    }

    // ---- A maker -------------------------------------------------------------------

    pub(super) fn build_maker(&mut self, content: NodeId, id: &str) {
        let (page, width) = self.page_column(content);
        let Some(l) = self.listing(id).cloned() else {
            return;
        };
        let Some(maker) = l.developer.clone() else {
            return;
        };
        let theirs = self
            .catalog
            .as_ref()
            .map(|c| c.by_maker(&maker))
            .unwrap_or_default();
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .spacing(13)
                .align(Align::Center)
                .padding(insets(0, 0, 21, 0)),
        );
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.title(names, maker);
        let count = match theirs.len() {
            1 => "One app on Flathub".to_owned(),
            n => format!("{n} apps on Flathub"),
        };
        let line = match &l.website {
            Some(host) => format!("{count}, verified as {host}"),
            None if l.verified => format!("{count}, verified"),
            None => count,
        };
        let line = ClientText::from(line.as_str());
        self.say(names, line, TextStyle::BODY, TextLevel::Secondary);
        if let Some(host) = l.website.clone() {
            let label = Text::Client(ClientText::from(host.as_str()).prefixed("Open"));
            let glyph = Some(Symbol::ExternalLink);
            self.button(head, label, glyph, Target::Website(host));
        }
        let mut ids = self.ids(theirs);
        // The app one came from first, large when it has its own colour.
        ids.retain(|i| i != id);
        if Self::presentable(&l) {
            self.feature(page, id, width);
        } else {
            ids.insert(0, id.to_owned());
        }
        if !ids.is_empty() {
            let above = if Self::presentable(&l) { 34 } else { 0 };
            self.heading(page, "Apps", above, None);
            self.long_grid(page, &ids, width, "Apps");
        }
        self.similar(page, &l, "Similar apps", 6, width);
    }

    /// Apps like `l`, the best known of the closest ones.
    pub(super) fn similar(
        &mut self,
        page: NodeId,
        l: &Listing,
        title: &'static str,
        n: usize,
        width: i32,
    ) {
        let mut close = self
            .catalog
            .as_ref()
            .map(|c| c.similar(l))
            .unwrap_or_default();
        close.truncate(34);
        close.sort_by_key(|&i| std::cmp::Reverse(self.rated.get(i).copied().unwrap_or(0)));
        close.truncate(n);
        if close.is_empty() {
            return;
        }
        self.heading(page, title, 34, None);
        let ids = self.ids(close);
        self.grid(page, &ids, width, title);
    }

    // ---- Without a catalogue -------------------------------------------------------

    pub(super) fn build_status(&mut self, content: NodeId) {
        let (glyph, title, detail) = match self.status {
            Status::NoFlatpak => (
                Symbol::Apps,
                "Flatpak is not installed",
                "Software installs apps with Flatpak. Install the flatpak package first.",
            ),
            Status::Offline => (
                Symbol::CloudOff,
                "No connection",
                "You can still open and remove the apps you have. The rest comes back when \
                 you are online.",
            ),
            _ => (
                Symbol::CloudOff,
                "Flatpak did not work",
                "The list of apps could not be read. You can still open and remove the apps \
                 you have.",
            ),
        };
        let (page, width) = self.page_column(content);
        self.ui.add(page, Node::spacer());
        let column = self.ui.add(
            page,
            Node::column().width(Size::Flex(1)).align(Align::Center),
        );
        self.glyph(column, glyph, 55, TextLevel::Secondary);
        self.ui.add(column, space(21));
        self.ui.add(
            column,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(1)),
        );
        self.ui.add(column, space(5));
        self.centred(column, detail, width.min(420));
        if self.status != Status::NoFlatpak {
            self.ui.add(column, space(21));
            let buttons = self.ui.add(column, Node::row().spacing(8));
            let show = sash_ui::controls::add_button(
                &mut self.ui,
                buttons,
                "Show installed apps",
                sash_ui::controls::Tone::Accent,
                None,
            );
            self.targets.push((show, Target::Go(Page::Installed)));
            self.button(buttons, "Try again", None, Target::TryAgain);
        }
        self.ui.add(page, Node::spacer());
    }

    /// A sentence in centred lines (17, 62%).
    pub(super) fn centred(&mut self, parent: NodeId, text: &'static str, width: i32) {
        let lines = self
            .ui
            .wrap(&ClientText::from(text), TextStyle::BODY, width, 4);
        for line in lines {
            self.say(parent, line, TextStyle::BODY, TextLevel::Secondary);
        }
    }

    /// The shapes of Discover while the catalogue loads the first time.
    pub(super) fn build_skeleton(&mut self, content: NodeId) {
        let (page, width) = self.page_column(content);
        let block = |w: i32, h: i32, radius: f32| {
            Node::row()
                .width(Size::Fixed(w.max(1)))
                .height(Size::Fixed(h))
                .radius(radius)
                .fill(Paint::Overlay(Overlay::Pressed))
        };
        self.ui.add(
            page,
            block(width, TILE, 21.0).named("Getting the list of apps"),
        );
        self.ui.add(page, space(37));
        self.ui.add(page, block(180, 21, 5.0));
        self.ui.add(page, space(13));
        let columns = self.columns() as i32;
        let cell = (width - (columns - 1) * 34) / columns;
        for _ in 0..2 {
            let row = self
                .ui
                .add(page, Node::row().height(Size::Fixed(81)).spacing(34));
            for _ in 0..columns {
                let app = self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(cell.max(1)))
                        .height(Size::Flex(1))
                        .spacing(13)
                        .align(Align::Center),
                );
                self.ui.add(app, block(55, 55, 13.0));
                let names = self
                    .ui
                    .add(app, Node::column().width(Size::Flex(1)).spacing(8));
                let room = cell - 55 - 81 - 26;
                self.ui.add(names, block(room * 40 / 100, 13, 5.0));
                self.ui.add(names, block(room * 75 / 100, 11, 5.0));
                self.ui.add(app, block(81, 29, 14.5));
            }
        }
        self.ui.add(page, space(34));
        let pair = self.ui.add(page, Node::row().spacing(21));
        let large = (width - 21) * 694 / 1177;
        self.ui.add(pair, block(large, TILE, 21.0));
        self.ui.add(pair, block(width - 21 - large, TILE, 21.0));
    }
}

/// `what “query”`: the query is what the user typed.
fn quoted(what: &str, query: &str) -> Text {
    let query: String = query.chars().take(55).collect();
    Text::Client(ClientText::from(
        format!("{what} \u{201c}{query}\u{201d}").as_str(),
    ))
}
