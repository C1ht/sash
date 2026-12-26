// SPDX-License-Identifier: Apache-2.0

//! The sidebar (docs/design.md, "SETTINGS, mockups 40 to 47"): the search field, the
//! account card and the pages in their groups, each with its status value; while
//! the search field holds text, the results in place of the pages.
//!
//! It collapses (docs/plan.md, "Collapsible sidebars (owner, 2026-12-19)"): its toggle
//! sits at the top left under the window's bar, left of the search field, and at the same
//! place above the page while the sidebar is hidden; Ctrl+B does the same. The toggle
//! is the last tab stop (it is laid over the window, after the page in the tree), so
//! Tab from the window's start still reaches the search, the pages and the page's
//! controls in the order it did. Under `PAGE_MIN` beside it the sidebar hides
//! by itself, and the toggle shows it over the page (closed by choosing a page, Escape
//! or a press beside it).

use super::pages::GROUPS;
#[allow(unused_imports)]
use super::*;
use sash_ui::sidebar::{Sidebar, SidebarMode};

/// The smallest window (PROPOSAL): 480 wide, where every page's rows keep a readable
/// label beside their control and the accent colours all show; 300 high under the bar, the
/// page and the page list scrolling below the toggle.
pub const MIN_WINDOW: (u32, u32) = (480, 300 + BAR as u32);
/// The narrowest page column beside the docked sidebar (PROPOSAL): the column the
/// smallest window gives with the sidebar hidden (480 less its 8 px margin), so a page
/// never gets narrower docked than hidden; narrower, the sidebar hides by itself (under
/// 233 + 472 = 705).
pub(super) const PAGE_MIN: i32 = MIN_WINDOW.0 as i32 - PAGE_MARGIN;
/// Under this width the sidebar hides by itself.
pub const COLLAPSES_UNDER: u32 = (SIDEBAR + PAGE_MIN) as u32;
/// Space left of the page column while the sidebar does not dock: the column's own
/// margin on that side.
const PAGE_MARGIN: i32 = 8;

/// Whether the docked sidebar and a page column of `PAGE_MIN` fit in `width`.
pub(super) fn fits(width: i32) -> bool {
    Sidebar::fits(width, SIDEBAR, PAGE_MIN)
}

/// The sidebar's nodes as built.
pub(super) struct Built {
    /// What to remove to take it away (the sidebar, or the panel holding it over the
    /// page).
    pub root: NodeId,
    pub search: NodeId,
    pub nav: NodeId,
}

/// The sidebar's state and the places it goes.
pub(super) struct Places {
    pub state: Sidebar,
    /// The window's width (logical).
    pub width: i32,
    /// Left of the page column: the docked sidebar, else the column's margin.
    slot: NodeId,
    /// The page column (inert while the sidebar shows over it).
    page: NodeId,
    /// Above the card: the toggle while the sidebar is hidden.
    head: NodeId,
    /// Over the content: the sidebar shown over the page.
    over: NodeId,
    /// The mode the nodes below were built for.
    built: SidebarMode,
    /// The sidebar (docked or over), else None.
    root: Option<NodeId>,
    /// The margin in `slot` or the head row (hidden or over).
    extras: Vec<NodeId>,
    /// The toggle shown now.
    toggle: Option<NodeId>,
    /// The search field's text kept while the sidebar is hidden.
    query: String,
}

impl Places {
    /// The sidebar shown over the page goes with the next build.
    pub(super) fn close_over(&mut self) {
        self.state.close_over();
    }

    /// The layer the toggle and the sidebar over the page lie on.
    pub(super) fn over_host(&self) -> NodeId {
        self.over
    }

    pub(super) fn new(slot: NodeId, page: NodeId, head: NodeId, over: NodeId, b: Built) -> Self {
        Self {
            state: Sidebar::new(),
            width: WINDOW.0 as i32,
            slot,
            page,
            head,
            over,
            // Not yet placed: the first build adds the toggle.
            built: SidebarMode::Hidden,
            root: Some(b.root),
            extras: Vec::new(),
            toggle: None,
            query: String::new(),
        }
    }
}

/// The toggle (34 x 34, the System monitor's details-pane button): the sidebar glyph,
/// the 12% overlay while the sidebar shows, else 8%; named for what it does, pressed
/// while shown.
fn add_toggle(
    ui: &mut Ui,
    parent: NodeId,
    loader: &Rc<RefCell<IconLoader>>,
    name: &'static str,
    shown: bool,
) -> NodeId {
    let toggle = ui.add(
        parent,
        Node::stack()
            .at(TOGGLE_AT.0, TOGGLE_AT.1)
            .width(Size::Fixed(ROW))
            .height(Size::Fixed(ROW))
            .align(Align::Center)
            .radius(ROW_RADIUS)
            .fill(Paint::Overlay(if shown {
                Overlay::Strong
            } else {
                Overlay::Pressed
            }))
            .pressable(name)
            .checked(shown),
    );
    ui.add(
        toggle,
        Node::icon(SymbolIcon::new(loader.clone(), Symbol::Sidebar))
            .icon_size(GLYPH)
            .level(TextLevel::Primary),
    );
    toggle
}

/// Where the toggle sits: 13 from the corner under the window's bar, as the sidebar's
/// padding puts its first row.
const TOGGLE_AT: (i32, i32) = (13, 13);

/// The sidebar in `parent`: the toggle's room and the search field in a row, then the
/// page list (filled by `build_sidebar`).
pub(super) fn add_sidebar(ui: &mut Ui, parent: NodeId, loader: &Rc<RefCell<IconLoader>>) -> Built {
    let sidebar = ui.add(
        parent,
        Node::column()
            .padding(insets(13, 10, 13, 13))
            .spacing(0)
            .width(Size::Fixed(SIDEBAR))
            .height(Size::Flex(1)),
    );
    let top = ui.add(
        sidebar,
        Node::row()
            .width(Size::Flex(1))
            .spacing(8)
            .align(Align::Center),
    );
    // The toggle lies over this room (`place_sidebar`).
    ui.add(
        top,
        Node::row().width(Size::Fixed(ROW)).height(Size::Fixed(ROW)),
    );
    let search = ui.add(
        top,
        Node::text_field(
            "Search settings",
            Some(SymbolIcon::new(loader.clone(), Symbol::Search)),
        )
        .small()
        .width(Size::Flex(1))
        .access_role(AccessRole::SearchField),
    );
    let nav = ui.add(
        sidebar,
        // The page list scrolls when the window is too short for it.
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .scrolls("settings.nav")
            .group()
            .named("Pages")
            .access_role(AccessRole::List),
    );
    Built {
        root: sidebar,
        search,
        nav,
    }
}

impl SettingsApp {
    /// How the sidebar shows (tests).
    pub fn sidebar_mode(&self) -> SidebarMode {
        self.side.state.mode()
    }

    /// Whether the user hid the sidebar by hand (tests).
    pub fn sidebar_hidden_by_hand(&self) -> bool {
        self.side.state.hidden_by_hand()
    }

    /// The toggle, as its button does (tests).
    pub fn toggle_sidebar_for_tests(&mut self) {
        self.toggle_sidebar();
    }

    /// The page's content width at the window's width, beside the docked sidebar or
    /// with the page taking the width.
    pub(super) fn content_for_width(&self) -> i32 {
        self.widest_content(if self.edits_widgets() {
            super::lock::EDITOR
        } else {
            rows::PAGE
        })
    }

    /// The same, at most `most` wide (a map takes more than the other pages).
    pub(super) fn widest_content(&self, most: i32) -> i32 {
        let left = if self.side.state.docked() {
            SIDEBAR
        } else {
            PAGE_MARGIN
        };
        (self.side.width - left - 8 - 2 * PAGE_PADDING.1).clamp(1, most)
    }

    /// The toggle and Ctrl+B: hides or shows the sidebar (the user's choice), or in a
    /// narrow window shows it over the page with the keyboard on the page shown (its
    /// row scrolled into view), or closes it with the keyboard on the toggle. Builds
    /// again.
    pub(super) fn toggle_sidebar(&mut self) {
        let was = self.side.state.mode();
        self.side.state.toggle();
        let now = self.side.state.mode();
        self.focus_after = match now {
            SidebarMode::Over => Some(FocusAfter::Target(Target::Page(self.page))),
            _ if was != SidebarMode::Docked || now == SidebarMode::Hidden => {
                Some(FocusAfter::Target(Target::SidebarToggle))
            }
            _ => None,
        };
        self.content_width = self.content_for_width();
        self.rebuild();
        if now == SidebarMode::Over {
            self.reveal_page_row();
        }
    }

    /// Scrolls the page list so the page shown is in view.
    pub(super) fn reveal_page_row(&mut self) {
        let tree = self.ui.tree();
        let row = self
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Page(self.page))
            .and_then(|(n, _)| tree.get(*n))
            .map(|n| n.frame());
        let (Some(row), Some(view), Some((offset, _))) = (
            row,
            tree.get(self.nav).map(|n| n.rect()),
            self.ui.scroll_offset("settings.nav"),
        ) else {
            return;
        };
        if row.bottom() > view.bottom() {
            self.ui
                .set_scroll_offset("settings.nav", offset + row.bottom() - view.bottom());
        } else if row.y < view.y {
            self.ui
                .set_scroll_offset("settings.nav", offset - (view.y - row.y));
        }
    }

    /// Closes the sidebar shown over the page (Escape), the keyboard on the toggle.
    pub(super) fn close_sidebar_over(&mut self) -> bool {
        if !self.side.state.close_over() {
            return false;
        }
        self.focus_after = Some(FocusAfter::Target(Target::SidebarToggle));
        true
    }

    /// Ctrl+B (wherever the keyboard is, a field too: it types nothing), and a press on
    /// the page beside the sidebar shown over it (it closes; the press reaches nothing).
    /// Whether it was taken.
    pub(super) fn sidebar_input(&mut self, input: &sash_ui::Input) -> bool {
        match input {
            // Ctrl+F: the search, all of it selected, with the sidebar it is in.
            sash_ui::Input::Shortcut('f')
                if self.open.is_none() && !self.ui.tree().is_inert(self.main) =>
            {
                if !self.side.state.shown() {
                    self.toggle_sidebar();
                }
                self.ui.set_focus(Some(self.search));
                self.ui.select_all_field(self.search);
                return true;
            }
            sash_ui::Input::Shortcut('b')
                if self.open.is_none() && !self.ui.tree().is_inert(self.main) =>
            {
                self.toggle_sidebar();
                // From the keyboard: its ring on the page shown.
                if self.side.state.mode() == SidebarMode::Over {
                    let focused = self.ui.focused();
                    self.ui.set_focus(focused);
                }
                return true;
            }
            sash_ui::Input::Pointer(sash_ui::Pointer::Press { x, y })
                if self.side.state.mode() == SidebarMode::Over
                    && (*x >= f64::from(SIDEBAR + 1) || *y < f64::from(BAR)) =>
            {
                self.close_sidebar_over();
            }
            _ => return false,
        }
        self.rebuild();
        true
    }

    /// Puts the sidebar where its mode says (docked, hidden with the toggle above the
    /// page, or over the page), building it again only when the mode changed; the
    /// search keeps its text. Called on every build (the toggle's target is pushed).
    pub(super) fn place_sidebar(&mut self) {
        let mode = self.side.state.mode();
        self.ui.set_inert(self.side.page, mode == SidebarMode::Over);
        if mode != self.side.built {
            let typed = self.ui.field_text(self.search).map(str::to_owned);
            let edit = self.ui.field_edit(self.search);
            if let Some(text) = typed {
                self.side.query = text;
            }
            for old in self
                .side
                .root
                .take()
                .into_iter()
                .chain(self.side.toggle.take())
            {
                self.ui.remove(old);
            }
            for extra in std::mem::take(&mut self.side.extras) {
                self.ui.remove(extra);
            }
            if mode != SidebarMode::Docked {
                let margin = self.ui.add(
                    self.side.slot,
                    Node::row()
                        .width(Size::Fixed(PAGE_MARGIN))
                        .height(Size::Fixed(1)),
                );
                // Room above the card for the toggle (at TOGGLE_AT, as beside the
                // search field).
                let head = self.ui.add(
                    self.side.head,
                    Node::row()
                        .width(Size::Fixed(ROW))
                        .height(Size::Fixed(TOGGLE_AT.1 - 8 + ROW + 8)),
                );
                self.side.extras = vec![margin, head];
            }
            let parent = match mode {
                SidebarMode::Docked => Some(self.side.slot),
                SidebarMode::Over => {
                    let panel = self.ui.add(
                        self.side.over,
                        Node::row()
                            .width(Size::Fixed(SIDEBAR + 1))
                            .height(Size::Flex(1))
                            .fill(Paint::Popover)
                            .radius(0.0),
                    );
                    Some(panel)
                }
                SidebarMode::Hidden => None,
            };
            if let Some(parent) = parent {
                let b = add_sidebar(&mut self.ui, parent, &self.loader);
                if mode == SidebarMode::Over {
                    self.ui.add(
                        parent,
                        Node::row()
                            .width(Size::Fixed(1))
                            .height(Size::Flex(1))
                            .fill(Paint::Hairline),
                    );
                    self.side.root = Some(parent);
                } else {
                    self.side.root = Some(b.root);
                }
                self.search = b.search;
                self.nav = b.nav;
                if !self.side.query.is_empty() {
                    let query = self.side.query.clone();
                    self.ui.set_field_text(self.search, &query);
                    if let Some(edit) = edit {
                        self.ui.set_field_edit(self.search, edit);
                    }
                }
            }
            // Over everything of the window (and the sidebar over the page).
            let name = self.side.state.button_name();
            let shown = self.side.state.shown();
            self.side.toggle = Some(add_toggle(
                &mut self.ui,
                self.side.over,
                &self.loader,
                name,
                shown,
            ));
            self.side.built = mode;
        }
        if let Some(toggle) = self.side.toggle {
            self.targets.push((toggle, Target::SidebarToggle));
        }
    }

    /// The search field's text, trimmed.
    pub(super) fn search_text(&self) -> String {
        self.ui
            .field_text(self.search)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    pub(super) fn build_sidebar(&mut self) {
        if !self.side.state.shown() {
            return;
        }
        let query = self.search_text();
        if !query.is_empty() {
            self.build_results(&query);
            return;
        }
        self.ui.add(self.nav, space(8));
        // The account card: the Users page.
        let account = self.ui.add(
            self.nav,
            Node::row()
                .width(Size::Flex(1))
                .padding(Insets::all(10))
                .spacing(10)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(CARD_RADIUS)
                .pressable("Your account"),
        );
        self.targets.push((account, Target::Page(Page::Users)));
        // Your picture (AccountsService's), else your initials.
        let you = self.jobs.facts.people.as_ref().and_then(|p| p.you.clone());
        self.avatar(account, you.as_ref(), ROW);
        let text = self
            .ui
            .add(account, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui.add(
            text,
            Node::label(ClientText::from(self.account.as_str())).text_style(TextStyle::HEADER),
        );
        self.ui
            .add(text, Node::label("Your account").level(TextLevel::Tertiary));
        self.ui.add(
            account,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(GLYPH)
                .level(TextLevel::Tertiary),
        );
        self.ui.add(self.nav, space(8));
        for (header, pages) in GROUPS {
            if let Some(header) = header {
                let h = self
                    .ui
                    .add(self.nav, Node::row().padding(insets(16, 10, 6, 10)));
                self.ui.add(
                    h,
                    Node::label(header)
                        .text_style(TextStyle::HEADER)
                        .level(TextLevel::Tertiary),
                );
            }
            for p in pages {
                let selected = p.page == self.page;
                let mut row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(p.title)
                    .checked(selected)
                    .access_role(AccessRole::ListItem)
                    .selected(selected);
                if selected {
                    row = row.fill(Paint::Overlay(Overlay::Strong));
                }
                let id = self.ui.add(self.nav, row);
                let level = if selected {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                };
                self.ui.add(
                    id,
                    Node::icon(self.symbol(p.symbol))
                        .icon_size(GLYPH)
                        .level(level),
                );
                self.ui.add(
                    id,
                    Node::label(p.title)
                        .text_style(TextStyle::LABEL)
                        .level(level)
                        .width(Size::Flex(1)),
                );
                // The page's state at a glance (its own status function).
                if let Some(status) = (p.status)(self) {
                    self.ui.add(id, Node::label(status).level(TextLevel::Muted));
                }
                self.targets.push((id, Target::Page(p.page)));
            }
        }
    }

    /// The search results in place of the pages (mockup 46): how many, then each
    /// setting with its page; a page whose name matches is a result of its own.
    fn build_results(&mut self, query: &str) {
        let found = search(query);
        let count = self
            .ui
            .add(self.nav, Node::row().padding(insets(8, 10, 6, 10)));
        let said = match found.len() {
            0 => "No settings match".to_owned(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        };
        self.ui.add(
            count,
            Node::label(said)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Muted),
        );
        // The results take the pages' place in the same group (one tab stop, the
        // arrows walk them).
        let results = self.nav;
        for (info, row) in found {
            let title = row.map_or(info.title, |r| r.title);
            let id = self.ui.add(
                results,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(RESULT_ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(format!("{title}, {}", info.title)),
            );
            self.ui.add(
                id,
                Node::icon(self.symbol(info.symbol))
                    .icon_size(RESULT_GLYPH)
                    .level(TextLevel::Secondary),
            );
            let text = self
                .ui
                .add(id, Node::column().spacing(2).width(Size::Flex(1)));
            self.ui
                .add(text, Node::label(title).text_style(TextStyle::LABEL));
            self.ui.add(
                text,
                Node::label(if row.is_some() { info.title } else { "Page" })
                    .level(TextLevel::Muted),
            );
            let target = match row {
                Some(r) => Target::Found(info.page, r.title),
                None => Target::Page(info.page),
            };
            self.targets.push((id, target));
        }
    }
}

/// A search result's height and glyph (mockup 46).
const RESULT_ROW: i32 = 48;
const RESULT_GLYPH: i32 = 17;

/// Whether `text` holds every word of `query` (case ignored).
fn matches(query: &str, text: &[&str]) -> bool {
    let all = text.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| all.contains(w))
}

/// What a search finds, in sidebar order: per page, the page itself when its name or
/// words match, then its rows that match.
pub(super) fn search(query: &str) -> Vec<(&'static PageInfo, Option<&'static Find>)> {
    let mut out = Vec::new();
    for (_, pages) in GROUPS {
        for &p in pages {
            if matches(query, &[p.title, p.terms]) {
                out.push((p, None));
            }
            for r in p.rows {
                if matches(query, &[r.title, r.terms]) {
                    out.push((p, Some(r)));
                }
            }
        }
    }
    out
}
