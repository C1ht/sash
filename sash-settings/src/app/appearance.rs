// SPDX-License-Identifier: Apache-2.0

//! The Appearance page (mockup 41): the theme cards, the accent swatches, the glass,
//! the icon theme, the interface font and the wallpaper ("Choose a picture" opens its
//! gallery, shared with the Lock screen page).

use sash_ui::controls::{self, MenuItem};

#[allow(unused_imports)]
use super::*;

/// The blur strengths (sash-wm's glass.blur; owner, 2026-12-15: three choices, not a
/// slider; medium is the mockups' 55 px, soft and strong a PROPOSAL).
pub(super) const BLUR: Choice = Choice {
    key: "glass.blur",
    title: "Blur strength",
    detail: "How much the glass blurs what is behind it",
    options: &[("34", "Soft"), ("55", "Medium"), ("89", "Strong")],
};

/// Pictures in the wallpaper row besides the default (the mockup's five tiles).
const ROW_PICTURES: usize = 4;

pub(super) const TRANSPARENCY: Choice = Choice {
    key: "transparency",
    title: "Transparency",
    detail: "How much shows through the glass",
    options: &[("low", "Low"), ("medium", "Medium"), ("high", "High")],
};

impl SettingsApp {
    pub(super) fn appearance(&mut self, column: NodeId) {
        // Theme: three cards.
        self.section(column, "Theme", None);
        let cards = self.ui.add(
            column,
            Node::row()
                .spacing(21)
                .width(Size::Flex(1))
                .group()
                .named("Theme"),
        );
        let chosen = match self.value("appearance") {
            "light" => "light",
            "dark" => "dark",
            _ => "automatic",
        };
        for (value, label) in [
            ("light", "Light"),
            ("dark", "Dark"),
            ("automatic", "Automatic"),
        ] {
            self.theme_card(cards, value, label, value == chosen);
        }
        // Accent colour: the swatches.
        self.section(
            column,
            "Accent colour",
            Some("Used for buttons, selection and the focused window indicator".into()),
        );
        let swatches = self.ui.add(
            column,
            Node::row().spacing(13 - 8).group().named("Accent colour"),
        );
        let mode = self.theme.tokens.mode;
        let current = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        for accent in sash_theme::Accent::ALL {
            let selected = accent == current;
            let colour = accent.color(mode);
            let mut outer = Node::stack()
                .width(Size::Fixed(SWATCH + 8))
                .height(Size::Fixed(SWATCH + 8))
                .align(Align::Center)
                .radius((SWATCH + 8) as f32 / 2.0)
                .pressable(accent.name())
                .checked(selected);
            if selected {
                outer = outer.ring(Paint::Token(colour), 2.0);
            }
            let id = self.ui.add(swatches, outer);
            let dot = self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(SWATCH))
                    .height(Size::Fixed(SWATCH))
                    .align(Align::Center)
                    .fill(Paint::Token(colour))
                    .radius(SWATCH as f32 / 2.0),
            );
            if selected {
                self.ui.add(
                    dot,
                    Node::icon(self.symbol(Symbol::Check))
                        .icon_size(GLYPH)
                        .level(TextLevel::OnAccent),
                );
            }
            self.targets
                .push((id, Target::Set("accent", accent.key().to_owned())));
        }
        // Effects and type.
        self.section(column, "Effects and type", None);
        let group = self.group(column);
        let glass = Switch {
            key: "effects.glass",
            title: "Glass effect",
            detail: "Blur behind the dock, launcher and sidebars",
        };
        self.switch(group, &glass);
        self.ui.add(group, hairline());
        self.choice(group, &BLUR);
        self.ui.add(group, hairline());
        self.choice(group, &TRANSPARENCY);
        self.ui.add(group, hairline());
        let theme_name = self.value("icon_theme").to_owned();
        let current: Text = if theme_name.is_empty() {
            "System (Adwaita)".into()
        } else {
            ClientText::from(theme_name.as_str()).into()
        };
        let mut options: Vec<(String, Text)> = vec![(String::new(), "System (Adwaita)".into())];
        options.extend(
            self.icon_themes
                .iter()
                .filter(|t| t.as_str() != sash_ui::icon::loader::SYSTEM_THEME)
                .take(ICON_THEMES)
                .map(|t| (t.clone(), ClientText::from(t.as_str()).into())),
        );
        self.picker(group, "icon_theme", "Icon theme", None, current, options);
        self.ui.add(group, hairline());
        // The interface font: Manrope (the only family: no choice to make) and its
        // size as a dropdown (the mockup's two dropdowns; owner kept the one font).
        let size = self.value("font.size").parse::<u32>().unwrap_or(13);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Interface font", None);
        self.ui
            .add(row, Node::label("Manrope").level(TextLevel::Secondary));
        let items = FONT_SIZES
            .iter()
            .map(|s| MenuItem::new(format!("{s} px")).chosen(*s == size))
            .collect();
        let targets = FONT_SIZES
            .iter()
            .map(|s| Target::Set("font.size", s.to_string()))
            .collect();
        self.dropdown_in(
            row,
            "font.size",
            "Interface font",
            "Interface font size".into(),
            format!("{size} px").into(),
            None,
            items,
            targets,
            None,
        );
        // Wallpaper: the default and the pictures found.
        let chosen = self.value("wallpaper").to_owned();
        let note: Text = match self.wallpapers.iter().find(|w| w.path == chosen) {
            Some(w) => w.name.clone().into(),
            None => "Default".into(),
        };
        // The section's title and the chosen picture's name, "Choose a picture" (the
        // gallery) at its end.
        let header = self.ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 10, 0))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui.add(
            header,
            Node::label("Wallpaper").text_style(TextStyle::HEADER),
        );
        self.outline(header, "Wallpaper");
        self.ui.add(
            header,
            Node::label(note)
                .level(TextLevel::Tertiary)
                .width(Size::Flex(1)),
        );
        let choose = controls::add_button(
            &mut self.ui,
            header,
            "Choose a picture",
            controls::Tone::Plain,
            None,
        );
        self.targets.push((choose, Target::Gallery(Some(0))));
        let row = self.ui.add(
            column,
            Node::row()
                .spacing(13 - 8)
                .width(Size::Flex(1))
                .group()
                .named("Wallpaper"),
        );
        let mut pictures: Vec<(String, Text, Rc<Thumb>)> =
            vec![(String::new(), "Default".into(), self.thumb(String::new()))];
        // The chosen picture first (it may come from the gallery), then the newest.
        let mut found: Vec<(String, ClientText)> = self
            .wallpapers
            .iter()
            .filter(|w| w.path == chosen)
            .chain(self.wallpapers.iter().filter(|w| w.path != chosen))
            .take(ROW_PICTURES)
            .map(|w| (w.path.clone(), w.name.clone()))
            .collect();
        if !chosen.is_empty() && !self.wallpapers.iter().any(|w| w.path == chosen) {
            // Chosen before but no longer found (moved, or past the scan's cap).
            let name = Path::new(&chosen)
                .file_name()
                .map(|n| ClientText::new(n.to_string_lossy().as_bytes()))
                .unwrap_or_else(|| ClientText::new(b""));
            found.insert(0, (chosen.clone(), name));
            found.truncate(ROW_PICTURES);
        }
        for (path, name) in found {
            let thumb = self.thumb(path.clone());
            pictures.push((path, name.into(), thumb));
        }
        let shown = pictures.len() - 1;
        for (path, name, thumb) in pictures {
            let selected = path == chosen;
            let mut outer = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable(name)
                .checked(selected);
            if selected {
                outer = outer.ring(Paint::Accent, 2.0);
            }
            let id = self.ui.add(row, outer);
            let mut picture = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .radius(CARD_RADIUS)
                .picture(thumb);
            if !selected {
                picture = picture.ring(Paint::Hairline, 1.0);
            }
            self.ui.add(id, picture);
            self.targets.push((id, Target::Set("wallpaper", path)));
        }
        // Empty cells keep the tiles' width.
        for _ in shown..ROW_PICTURES {
            self.ui
                .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
        }
    }

    /// The wallpaper gallery, in place of the Appearance page: every picture found
    /// (the user's own first, newest first), GALLERY_COLUMNS x GALLERY_ROWS a page.
    /// For a lock preset (`lock`: its slot) the pictures choose its picture instead.
    pub(super) fn build_gallery(&mut self, column: NodeId, page: usize, lock: Option<usize>) {
        let per_page = GALLERY_COLUMNS * GALLERY_ROWS;
        let pages = self.wallpapers.len().div_ceil(per_page).max(1);
        let page = page.min(pages - 1);
        let page_target = |p: Option<usize>| match lock {
            Some(_) => Target::LockGallery(p),
            None => Target::Gallery(p),
        };
        self.sub_header(column, page_target(None), "Choose a wallpaper");
        self.ui.add(column, space(2));
        self.ui.add(
            column,
            Node::label(
                "Pictures in your Pictures and Downloads folders, newest first, then the system's.",
            )
            .level(TextLevel::Secondary),
        );
        self.ui.add(column, space(21));
        if self.wallpapers.is_empty() {
            let group = self.group(column);
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(
                    "No pictures found. Put JPEG, PNG or SVG files in Pictures or Downloads.",
                )
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
            );
            return;
        }
        let chosen = match lock {
            Some(slot) => self.presets()[slot - 1]
                .as_ref()
                .map(|p| p.wallpaper.clone())
                .unwrap_or_default(),
            None => self.value("wallpaper").to_owned(),
        };
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(13)
                .width(Size::Flex(1))
                .group()
                .named("Pictures"),
        );
        let items: Vec<(String, ClientText)> = self
            .wallpapers
            .iter()
            .skip(page * per_page)
            .take(per_page)
            .map(|w| (w.path.clone(), w.name.clone()))
            .collect();
        for chunk in items.chunks(GALLERY_COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(13 - 8).width(Size::Flex(1)));
            for (path, name) in chunk {
                let selected = *path == chosen;
                let cell = self
                    .ui
                    .add(row, Node::column().spacing(4).width(Size::Flex(1)));
                let mut outer = Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(THUMB + 8))
                    .padding(Insets::all(4))
                    .radius(CARD_RADIUS + 4.0)
                    .pressable(name.clone())
                    .checked(selected);
                if selected {
                    outer = outer.ring(Paint::Accent, 2.0);
                }
                let id = self.ui.add(cell, outer);
                let thumb = self.thumb(path.clone());
                let mut picture = Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(THUMB))
                    .radius(CARD_RADIUS)
                    .picture(thumb);
                if !selected {
                    picture = picture.ring(Paint::Hairline, 1.0);
                }
                self.ui.add(id, picture);
                self.ui.add(
                    cell,
                    Node::label(name.clone())
                        .level(TextLevel::Secondary)
                        .text_style(TextStyle::SMALL)
                        .width(Size::Flex(1)),
                );
                self.targets.push((
                    id,
                    match lock {
                        Some(slot) => Target::LockWallpaper(slot, path.clone()),
                        None => Target::Set("wallpaper", path.clone()),
                    },
                ));
            }
            for _ in chunk.len()..GALLERY_COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        if pages > 1 {
            self.ui.add(column, space(21));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self
                .ui
                .add(nav, Node::button("Previous").disabled(page == 0));
            self.targets
                .push((previous, page_target(Some(page.saturating_sub(1)))));
            let next = self
                .ui
                .add(nav, Node::button("Next").disabled(page + 1 == pages));
            self.gallery_nav = Some((previous, next));
            self.targets
                .push((next, page_target(Some((page + 1).min(pages - 1)))));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }

    /// A theme card: a small drawing of a window in that appearance, a radio and the
    /// name; the whole card chooses it.
    pub(super) fn theme_card(
        &mut self,
        cards: NodeId,
        value: &'static str,
        label: &'static str,
        selected: bool,
    ) {
        let card = self.ui.add(
            cards,
            Node::column()
                .spacing(10)
                .width(Size::Flex(1))
                .radius(CARD_RADIUS)
                .pressable(label)
                .checked(selected),
        );
        self.targets
            .push((card, Target::Set("appearance", value.to_owned())));
        let (back, front) = match value {
            "light" => (sash_theme::Mode::Light, sash_theme::Mode::Light),
            "dark" => (sash_theme::Mode::Dark, sash_theme::Mode::Dark),
            _ => (sash_theme::Mode::Dark, sash_theme::Mode::Light),
        };
        let ring = if selected {
            (Paint::Accent, 2.0)
        } else {
            (Paint::Hairline, 1.0)
        };
        let backdrop = self.thumb(format!("\0stand-in:{}", mode_key(back)));
        let preview = self.ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(PREVIEW))
                .padding(insets(21, 21, 0, 21))
                .radius(CARD_RADIUS)
                .picture(backdrop)
                .ring(ring.0, ring.1)
                .shows_state(),
        );
        let window = self.ui.add(
            preview,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .radius(8.0)
                .fill(Paint::Token(sash_theme::Theme::of(front).page)),
        );
        self.mini_window(window, front, value == "automatic");
        self.radio_line(card, label, selected);
    }

    /// Under a card: a radio (the accent with a check when chosen, else a ring) and the
    /// name (13/600 primary when chosen, else 13/500 secondary). The theme and dock cards.
    pub(super) fn radio_line(&mut self, card: NodeId, label: &'static str, selected: bool) {
        let line = self
            .ui
            .add(card, Node::row().spacing(8).align(Align::Center));
        let radio = if selected {
            Node::stack()
                .width(Size::Fixed(RADIO))
                .height(Size::Fixed(RADIO))
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(RADIO as f32 / 2.0)
        } else {
            Node::stack()
                .width(Size::Fixed(RADIO))
                .height(Size::Fixed(RADIO))
                .radius(RADIO as f32 / 2.0)
                .ring(Paint::Text(TextLevel::Tertiary), 1.5)
        };
        let radio = self.ui.add(line, radio);
        if selected {
            self.ui.add(
                radio,
                Node::icon(self.symbol(Symbol::Check))
                    .icon_size(11)
                    .level(TextLevel::OnAccent),
            );
        }
        let (style, level) = if selected {
            (TextStyle::HEADER, TextLevel::Primary)
        } else {
            (TextStyle::LABEL, TextLevel::Secondary)
        };
        self.ui
            .add(line, Node::label(label).text_style(style).level(level));
    }

    /// The drawing inside a theme card: a sidebar and a page of lines with an accent
    /// button, in `mode`'s tokens (the automatic card: its sidebar in the other mode).
    pub(super) fn mini_window(&mut self, window: NodeId, mode: sash_theme::Mode, mixed: bool) {
        let tokens = sash_theme::Theme::of(mode);
        let side_tokens = if mixed {
            sash_theme::Theme::of(sash_theme::Mode::Dark)
        } else {
            tokens
        };
        let accent = sash_theme::Accent::from_key(self.value("accent"))
            .unwrap_or_default()
            .color(mode);
        let bar = |ui: &mut Ui, parent: NodeId, w: i32, h: i32, c: sash_theme::Color| {
            ui.add(
                parent,
                Node::row()
                    .width(Size::Fixed(w))
                    .height(Size::Fixed(h))
                    .fill(Paint::Token(c))
                    .radius(h as f32 / 2.0),
            );
        };
        let side = self.ui.add(
            window,
            Node::column()
                .width(Size::Flex(34))
                .height(Size::Flex(1))
                .padding(insets(13, 8, 0, 13))
                .spacing(8)
                .fill(Paint::Token(side_tokens.chrome))
                .radius(8.0),
        );
        bar(&mut self.ui, side, 30, 5, side_tokens.text.at(75));
        bar(&mut self.ui, side, 23, 5, side_tokens.text.at(18));
        bar(&mut self.ui, side, 26, 5, side_tokens.text.at(18));
        let main = self.ui.add(
            window,
            Node::column()
                .width(Size::Flex(66))
                .height(Size::Flex(1))
                .padding(insets(13, 13, 0, 13))
                .spacing(6),
        );
        bar(&mut self.ui, main, 50, 8, tokens.text.at(75));
        bar(&mut self.ui, main, 80, 5, tokens.text.at(18));
        bar(&mut self.ui, main, 64, 5, tokens.text.at(18));
        let button = self.ui.add(
            main,
            Node::row()
                .width(Size::Fixed(55))
                .height(Size::Fixed(17))
                .fill(Paint::Token(accent))
                .radius(5.0),
        );
        let _ = button;
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Appearance,
    "Appearance",
    Symbol::Palette,
    "Theme, colours and the glass effect for the whole desktop.",
    build,
)
.full(full)
.terms("theme dark light accent colour glass blur icon font wallpaper")
.rows(&[
    find("Theme", "dark light automatic appearance"),
    find("Accent colour", "color highlight"),
    find("Glass effect", "blur transparent frosted"),
    find("Blur strength", "glass frosted"),
    find("Transparency", "glass see-through"),
    find("Icon theme", "icons"),
    find("Interface font", "text size type"),
    find("Wallpaper", "background picture choose"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Appearance(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(_app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {}
}

/// The page's own state (`SettingsApp::own.appearance`).
#[derive(Default)]
pub(super) struct State {}

/// The page, or the wallpaper gallery in its place.
fn build(app: &mut SettingsApp, column: NodeId) {
    match app.gallery {
        Some(page) => app.build_gallery(column, page, None),
        None => app.appearance(column),
    }
}

/// The gallery has its own header.
fn full(app: &SettingsApp) -> bool {
    app.gallery.is_some()
}
