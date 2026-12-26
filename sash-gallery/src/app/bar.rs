// SPDX-License-Identifier: Apache-2.0

//! Gallery's things in the window's bar (docs/design.md, "WINDOW BAR" and "GALLERY"): the
//! library's search, thumbnail size and Select; a picture's name and what is done with it;
//! the editor's Cancel, Reset and Save a copy; and the menu behind the three dots.

use sash_ui::{
    Node, NodeId, Size, Symbol, Text, TextLevel, TextStyle,
    sidebar::SidebarMode,
    tree::Align,
    window_bar::{self, Bar, Built, Button, Entry, Field, Row, Thing},
};

use super::{GalleryApp, Pick, ROW_HEIGHTS, Screen, Target, ZOOM_SLIDER, client, insets};
use crate::{dates, library};

const SEARCH: &str = "Search by date, folder or file name";
const SEARCH_WIDTH: i32 = 420;
/// The thumbnail size: two glyphs of 15 (each a button 25 wide), the slider 3 from both.
const SIZE_GLYPH: i32 = 15;
const SIZE_BUTTON: i32 = 25;
const SIZE_WIDTH: i32 = 5 + SIZE_BUTTON + 3 + ZOOM_SLIDER + 3 + SIZE_BUTTON + 5;
/// The picture's name: 13 after the button, 8 to the time; given up under 55 (PROPOSAL).
const TITLE_LEFT: i32 = 10;
const TITLE_GAP: i32 = 8;
const TITLE_LEAST: i32 = 55;
/// The picture's name after "Edit" is left out under this (as the bar's own names).
const NAME_LEAST: i32 = 34;

/// The name in the bar and the quieter words after it; which of them is cut.
struct Title {
    strong: Text,
    quiet: Text,
    keeps_quiet: bool,
}

impl GalleryApp {
    /// The bar, into its place at the window's top (built again alone while a slider of
    /// the editor is dragged).
    pub(super) fn build_bar(&mut self) {
        let Some(place) = self.bar_place else {
            return;
        };
        let old = self.ui.tree().get(place).map(|n| n.children().to_vec());
        for c in old.unwrap_or_default() {
            self.ui.remove(c);
        }
        let tree = self.ui.tree();
        let live = |n: &NodeId| tree.get(*n).is_some();
        self.targets.retain(|(n, _)| live(n));
        let (bar, title) = match self.screen {
            Screen::Library => (self.library_bar(), None),
            Screen::Viewer => self.viewer_bar(),
            Screen::Edit => self.editor_bar(),
        };
        let mut built = self.add_bar(place, &bar);
        if self.screen == Screen::Library {
            built = self.library_search(place, bar, built);
        }
        self.targets.append(&mut built.controls.clone());
        for (node, target) in built.own.clone() {
            match (target, &title) {
                (Target::ZoomSlider, _) => self.build_size(node),
                (Target::Title, Some(title)) => self.build_title(node, title),
                _ => {}
            }
        }
        self.moved = std::mem::take(&mut built.moved);
        self.built_bar = Some(built);
    }

    fn add_bar(&mut self, place: NodeId, bar: &Bar<Target>) -> Built<Target> {
        let icons = self.icons.clone();
        window_bar::add(&mut self.ui, place, &icons, bar, self.bar)
    }

    fn bar_of(&self, left: Vec<Thing<Target>>, right: Vec<Thing<Target>>) -> Bar<Target> {
        Bar {
            from: 0,
            left,
            middle: None,
            right,
            menu: Target::Menu,
            has_menu: true,
            menu_open: self.menu == Some(Pick::Bar),
        }
    }

    // ---- The library ---------------------------------------------------------------

    fn library_bar(&self) -> Bar<Target> {
        let mut left = Vec::new();
        if !self.sidebar.docked() {
            left.push(Thing::Button(window_bar::sidebar_button(
                &self.sidebar,
                Target::Sidebar,
            )));
        }
        let mut right = vec![Thing::Own(SIZE_WIDTH, Target::ZoomSlider)];
        if self.selecting {
            let n = self.selected.len();
            if n > 0 {
                let name = format!("Add {} to Favourites", library::thousands(n));
                let b = Button::both(Symbol::Heart, name, Target::FavouriteSelected);
                right.push(Thing::Button(b));
            }
            right.push(Thing::Button(Button::words("Done", Target::Select)));
        } else {
            let b = Button::words("Select", Target::Select).disabled(self.items.is_empty());
            right.push(Thing::Button(b));
        }
        let mut bar = self.bar_of(left, right);
        bar.middle = Some(self.search_thing());
        bar
    }

    fn search_thing(&self) -> Thing<Target> {
        let (typed, open) = (Target::Search, Target::OpenSearch);
        let field = Field::search(SEARCH, &self.search, SEARCH_WIDTH, typed, open);
        Thing::Field(field)
    }

    /// Where the search has no room it is a button, and while it is used it has the bar to
    /// itself; the rest waits in the menu.
    fn library_search(
        &mut self,
        place: NodeId,
        mut bar: Bar<Target>,
        built: Built<Target>,
    ) -> Built<Target> {
        self.search_docked = !built.fields.is_empty();
        if self.search_docked {
            self.searching = false;
        }
        if self.search_docked || !self.search_open() {
            return built;
        }
        let mut moved = built.moved;
        for thing in bar.left.drain(..).chain(bar.right.drain(..)) {
            if let Thing::Button(b) = thing
                && moved.iter().all(|r| r.action != b.action)
            {
                moved.push(Row {
                    glyph: b.glyph,
                    keys: b.keys,
                    checked: b.on,
                    ..Row::new(b.name, b.action).disabled(b.disabled)
                });
            }
        }
        let close = Button::glyph(Symbol::Search, "Close search", Target::OpenSearch);
        bar.right = vec![Thing::Button(close.on(true).keys("Esc"))];
        self.ui.remove(built.row);
        let mut built = self.add_bar(place, &bar);
        built.moved = moved;
        built
    }

    /// The search has no field of its own in the bar but is being used.
    pub(super) fn search_open(&self) -> bool {
        self.searching || !self.search.is_empty()
    }

    /// The magnifier in a narrow bar: the search opens, or is over and shows everything.
    pub(super) fn open_search(&mut self) {
        if self.search_open() {
            self.searching = false;
            self.search.clear();
            self.top = 0;
            self.focus_after = Some(Target::OpenSearch);
        } else {
            self.searching = true;
            self.focus_after = Some(Target::Search);
        }
        self.rebuild();
    }

    /// Ctrl+F: the search field, opened first where the bar has no room for it.
    pub(super) fn find(&mut self) {
        self.sidebar.close_over();
        if !self.search_docked {
            self.searching = true;
        }
        self.focus_after = Some(Target::Search);
        self.rebuild();
        if let Some(field) = self.search_field {
            self.ui.select_all_field(field);
        }
    }

    fn quiet(&self) -> TextLevel {
        if self.bar.focused {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        }
    }

    pub(super) fn size_level(&self, enabled: bool) -> TextLevel {
        if enabled {
            self.quiet()
        } else {
            TextLevel::Secondary
        }
    }

    pub(super) fn can_size(&self) -> [(Target, bool); 2] {
        [
            (Target::ZoomOut, self.zoom > 0),
            (Target::ZoomIn, self.zoom + 1 < ROW_HEIGHTS.len()),
        ]
    }

    /// The thumbnail size: smaller, the slider, larger.
    fn build_size(&mut self, own: NodeId) {
        let row = self.ui.add(
            own,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, 5, 0, 5))
                .spacing(3)
                .align(Align::Center),
        );
        let looks = [
            (Symbol::ZoomOut, "Smaller thumbnails"),
            (Symbol::ZoomIn, "Larger thumbnails"),
        ];
        for ((symbol, name), (target, enabled)) in looks.into_iter().zip(self.can_size()) {
            if target == Target::ZoomIn {
                let slider = Node::slider(self.zoom as u16, ROW_HEIGHTS.len() as u16)
                    .named("Thumbnail size")
                    .width(Size::Fixed(ZOOM_SLIDER));
                let slider = self.ui.add(row, slider);
                self.zoom_slider = Some(slider);
                self.targets.push((slider, Target::ZoomSlider));
            }
            let side = (SIZE_BUTTON - SIZE_GLYPH) / 2;
            let button = Node::row()
                .width(Size::Fixed(SIZE_BUTTON))
                .height(Size::Fixed(window_bar::CONTROL))
                .padding(insets(0, side, 0, side))
                .align(Align::Center)
                .radius(window_bar::RADIUS)
                .pressable(name)
                .disabled(!enabled);
            let id = self.ui.add(row, button);
            let glyph = Node::icon(self.symbol(symbol)).icon_size(SIZE_GLYPH);
            let level = self.size_level(enabled);
            self.ui.add(id, glyph.level(level));
            self.targets.push((id, target));
        }
    }

    // ---- A picture, the editor -----------------------------------------------------

    fn viewer_bar(&self) -> (Bar<Target>, Option<Title>) {
        let Some(item) = self.current() else {
            return (self.bar_of(Vec::new(), Vec::new()), None);
        };
        let title = Title {
            strong: client(&item.name()),
            quiet: dates::when(item.taken, self.today).into(),
            keeps_quiet: false,
        };
        let fav = self.is_favourite(item);
        let heart = if fav {
            Symbol::HeartFilled
        } else {
            Symbol::Heart
        };
        let back = Button::glyph(Symbol::Back, "Back to the library", Target::Back);
        let edit = Button::both(Symbol::Sliders, "Edit", Target::Edit);
        let details = Button::glyph(Symbol::DetailsPane, "Details", Target::Info);
        let bar = self.bar_of(
            vec![Thing::Button(back), Thing::Own(TITLE_LEAST, Target::Title)],
            vec![
                Thing::Button(Button::glyph(heart, "Favourite", Target::Favourite).on(fav)),
                Thing::Button(edit.disabled(item.is_video())),
                Thing::Button(details.on(self.info_shown()).disabled(!self.info_fits())),
            ],
        );
        (bar, Some(title))
    }

    fn editor_bar(&self) -> (Bar<Target>, Option<Title>) {
        let title = self.current().map(|item| Title {
            strong: "Edit".into(),
            quiet: client(&item.name()),
            keeps_quiet: true,
        });
        let changed = !self.edit.is_identity();
        let saving = self.saving.is_some();
        let save = if saving {
            "Saving\u{2026}"
        } else {
            "Save a copy"
        };
        let bar = self.bar_of(
            vec![
                Thing::Button(Button::words("Cancel", Target::Cancel)),
                Thing::Own(TITLE_LEAST, Target::Title),
            ],
            vec![
                Thing::Button(Button::words("Reset", Target::Reset).disabled(!changed)),
                Thing::Button(
                    Button::words(save, Target::Save)
                        .accent()
                        .disabled(!changed || saving),
                ),
            ],
        );
        (bar, title)
    }

    fn build_title(&mut self, own: NodeId, title: &Title) {
        let row = self.ui.add(
            own,
            Node::row()
                .height(Size::Flex(1))
                .padding(insets(0, 0, 0, TITLE_LEFT))
                .spacing(TITLE_GAP)
                .align(Align::Center),
        );
        let label = |text: &Text| Node::label(text.clone());
        let level = self.quiet();
        let strong = label(&title.strong).text_style(TextStyle::HEADER);
        let strong = self.ui.add(row, strong.level(level));
        let quiet = label(&title.quiet).level(TextLevel::Secondary);
        let quiet = self.ui.add(row, quiet);
        self.title = Some((own, row, strong, quiet, title.keeps_quiet));
    }

    /// After the layout: the name as wide as there is room for, 55 left to drag beside
    /// it, and what in the bar is Gallery's (the name drags the window like the bar).
    pub(super) fn settle_bar(&mut self) {
        let Some(built) = self.built_bar.take() else {
            self.bar_items = Vec::new();
            return;
        };
        if let Some((own, row, strong, quiet, keeps_quiet)) = self.title.take() {
            let rect = |n: NodeId| self.ui.tree().get(n).map(|n| n.rect());
            let at = rect(own).unwrap_or_default().x;
            let after = built.controls.iter().filter_map(|(n, _)| rect(*n));
            let end = after.map(|r| r.x).filter(|x| *x > at).min();
            let end = end.unwrap_or(self.size.0 - window_bar::END);
            let room = (end - at - window_bar::DRAG).max(TITLE_LEAST);
            let all = self.ui.natural_size_of(row).0;
            let alone = all - self.ui.natural_size_of(quiet).0 - TITLE_GAP;
            let mut width = all.min(room);
            self.ui.begin_batch();
            if all > room && keeps_quiet && room - alone - TITLE_GAP >= NAME_LEAST {
                self.ui.set_width(row, Size::Flex(1));
                self.ui.set_width(quiet, Size::Flex(1));
            } else if all > room {
                // The time goes before any of the name does.
                self.ui.remove(quiet);
                if alone > room {
                    self.ui.set_width(row, Size::Flex(1));
                    self.ui.set_width(strong, Size::Flex(1));
                } else {
                    width = alone;
                }
            }
            self.ui.set_width(own, Size::Fixed(width));
            self.ui.end_batch();
        }
        let over = self.screen == Screen::Library && self.sidebar.mode() == SidebarMode::Over;
        let covered = self.menu.is_some() || over;
        self.bar_items = Built {
            own: built
                .own
                .iter()
                .filter(|(_, t)| *t != Target::Title)
                .cloned()
                .collect(),
            ..built
        }
        .items(&self.ui, self.bar, covered);
    }

    // ---- The menu ------------------------------------------------------------------

    /// What is behind the three dots: what did not fit, then what the bar does not show.
    pub(super) fn bar_menu(&self) -> Vec<Entry<Target>> {
        let row = |name: &'static str, symbol, target| Row::new(name, target).glyph(symbol);
        let mut own = Vec::new();
        match self.screen {
            Screen::Library => {
                let [(out, smaller), (in_, larger)] = self.can_size();
                let r = row("Smaller thumbnails", Symbol::ZoomOut, out);
                own.push(Entry::Row(r.disabled(!smaller)));
                let r = row("Larger thumbnails", Symbol::ZoomIn, in_);
                own.push(Entry::Row(r.disabled(!larger)));
                own.extend(window_bar::sidebar_entries(&self.sidebar, Target::Sidebar));
            }
            Screen::Viewer => {
                let r = row("Show in Files", Symbol::Folder, Target::ShowInFiles);
                own.push(Entry::Row(r));
                if self.current().is_some_and(|i| !i.is_video()) {
                    let r = row("Set as wallpaper", Symbol::Photo, Target::Wallpaper);
                    own.push(Entry::Row(r.disabled(!self.wallpaper_works())));
                }
            }
            Screen::Edit => {
                own.push(Entry::Row(row(
                    "Rotate",
                    Symbol::RotateRight,
                    Target::Rotate,
                )));
                own.push(Entry::Row(row("Flip", Symbol::Flip, Target::Flip)));
            }
        }
        window_bar::entries(&self.moved, own)
    }

    /// The menu over the page; the keyboard goes through the rows that can be chosen.
    pub(super) fn build_bar_menu(&mut self, layer: NodeId) {
        let anchor = self
            .node_of(&Target::Menu)
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
            .unwrap_or_default();
        let entries = self.bar_menu();
        let icons = self.icons.clone();
        let (menu, rows) =
            window_bar::add_menu(&mut self.ui, layer, anchor, false, "Menu", &entries, &icons);
        self.menu_node = Some(menu);
        for (node, target) in rows {
            self.targets.push((node, target));
            if self.ui.tree().is_focusable(node) {
                self.menu_rows.push(node);
            }
        }
    }
}
