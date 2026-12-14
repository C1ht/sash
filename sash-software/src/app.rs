// SPDX-License-Identifier: Apache-2.0

//! Software's window (owner, 2026-12-14; docs/app-store-investigation.md, mockup 16,
//! docs/design.md "SOFTWARE"): a toolbar (back, forward, search, Updates), the sidebar
//! (Discover, Updates, Installed, the categories, the source) and the page: Discover,
//! a category, search results, Installed, Updates, or one app. Under Sash's own bar
//! (option A). Started by sash-wm it reads the settings (the theme, the glass) and asks
//! for blur.
//!
//! Everything shown about an app comes from the AppStream catalogue or flatpak and is
//! client text, never logged. There is no network use besides flatpak's own: no
//! ratings, reviews, screenshots or picks (CLAUDE.md, "Software"); Discover is filled
//! from the catalogue (the newest releases). Installs go to the user's installation;
//! a job keeps running when the window closes (the process exits after it).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, IconRaster, IconSource, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, IconPath, loader::SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use crate::{
    catalog::{Catalog, Category, Listing},
    flatpak::{self, Flatpak, Outcome, Permissions, Reply, Request},
};

/// docs/design.md, "SOFTWARE" (logical px).
pub const WINDOW: (u32, u32) = (1500, 1000);
pub const MIN_WINDOW: (u32, u32) = (720, 480);
const WINDOW_RADIUS: u32 = 13;
const TOOLBAR: i32 = 55;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const SIDEBAR: i32 = 233;
const ROW: i32 = 34;
const SEARCH_WIDTH: i32 = 420;
const PAGE_PADDING: (i32, i32) = (29, 34);
const PAGE_MAX: i32 = 1226;
const SECTION_GAP: i32 = 29;
const BANNER: i32 = 280;
const BANNER_RADIUS: f32 = 21.0;
const BANNER_ICON: i32 = 144;
const CARD_RADIUS: f32 = 13.0;
const CARD_PADDING: i32 = 16;
const CARD_GAP: i32 = 13;
const CARD_ICON: i32 = 55;
const CARDS: usize = 4;
const LIST_ROW: i32 = 55;
const LIST_ICON: i32 = 44;
const LIST_GAP: i32 = 5;
const PILL: i32 = 29;
const BIG: i32 = 44;
const CHIP: i32 = 25;
const APP_ICON: i32 = 89;
/// A section heading's height (29 above, the 17 px line, 13 below) and a card's
/// (padding, icon, two summary lines, the pill), for fitting Discover's list.
const HEADING_HEIGHT: i32 = SECTION_GAP + 23 + 13;
const CARD_HEIGHT: i32 = 2 * CARD_PADDING + CARD_ICON + CARD_GAP + 39 + CARD_GAP + PILL;
/// The worker's wake tag.
pub const FLATPAK_WAKE: u64 = 1;
/// The catalogue thread's wake tag.
const CATALOG_WAKE: u64 = 2;
/// Asks for an open's activation token.
const OPEN_TAG: u64 = 1;

/// A page of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Discover,
    Updates,
    Installed,
    Category(Category),
    Search,
    App(String),
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Back,
    Forward,
    Go(Page),
    Search,
    Install(String),
    Remove(String),
    Update(String),
    UpdateAll,
    Open(String),
    Cancel,
}

/// Where the app stands with flatpak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Making sure Flathub is there and its catalogue is read.
    Preparing,
    Ready,
    /// /usr/bin/flatpak is not installed.
    NoFlatpak,
    /// Flathub could not be reached (judged from flatpak's error).
    Offline,
    /// Flatpak failed, or the catalogue could not be read.
    Failed,
}

/// An icon from the catalogue's icon folder (checked as inside it).
struct FileIcon {
    loader: Rc<RefCell<IconLoader>>,
    path: Option<IconPath>,
}

impl IconSource for FileIcon {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let px = (px as f32 * scale).round() as u32;
        let mut loader = self.loader.borrow_mut();
        Some(match &self.path {
            Some(path) => loader.app_file(path, px),
            None => loader.fallback(px),
        })
    }
}

pub struct SoftwareApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    pub scale: f32,
    size: (i32, i32),
    pub status: Status,
    pub catalog: Option<Catalog>,
    /// Installed apps by id (from flatpak), and their version.
    pub installed: HashMap<String, ClientText>,
    pub updates: Vec<String>,
    /// An app's sandbox, or None when flatpak could not read it.
    permissions: HashMap<String, Option<Permissions>>,
    asked_permissions: HashSet<String>,
    pub page: Page,
    back: Vec<Page>,
    forward: Vec<Page>,
    search: String,
    search_field: Option<NodeId>,
    /// The first row shown on a list page.
    top: usize,
    /// The job running (its app, or None for "update all") and its progress; the
    /// queued ones.
    pub job: Option<(Option<String>, Option<u8>)>,
    pub queued: Vec<Option<String>>,
    /// The last job's outcome, shown on its app's page.
    pub note: Option<(String, &'static str)>,
    targets: Vec<(NodeId, Target)>,
    focus_after: Option<Target>,
    worker: Option<Flatpak>,
    waker: Option<sash_ui::app::Waker>,
    loading: Option<std::sync::mpsc::Receiver<Option<Catalog>>>,
    /// The window closed while a job ran: quit when it is done.
    closing: bool,
    opening: Option<String>,
    /// Opened apps (tests: no launching).
    pub opened: Vec<String>,
    launch: bool,
    /// The data home (`$XDG_DATA_HOME`, else ~/.local/share): where the user's
    /// Flatpak installation exports desktop files.
    data_home: Option<PathBuf>,
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
}

fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

impl SoftwareApp {
    pub fn new(data_home: Option<PathBuf>) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(Node::column().named("Software"), theme, Surface::Chrome);
        let mut app = Self {
            ui,
            surface: None,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            status: Status::Preparing,
            catalog: None,
            installed: HashMap::new(),
            updates: Vec::new(),
            permissions: HashMap::new(),
            asked_permissions: HashSet::new(),
            page: Page::Discover,
            back: Vec::new(),
            forward: Vec::new(),
            search: String::new(),
            search_field: None,
            top: 0,
            job: None,
            queued: Vec::new(),
            note: None,
            targets: Vec::new(),
            focus_after: None,
            worker: None,
            waker: None,
            loading: None,
            closing: false,
            opening: None,
            opened: Vec::new(),
            launch: true,
            data_home,
        };
        app.rebuild();
        app
    }

    /// Opens the window and starts the flatpak worker.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Software".into(),
            app_id: "sash-software".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
        }));
        self.blur = ctl.has_blur();
        self.apply_theme();
        let waker = ctl.waker();
        self.waker = Some(waker.clone());
        let worker = Flatpak::system(move || waker.wake(FLATPAK_WAKE));
        worker.send(Request::Prepare);
        self.worker = Some(worker);
        self.rebuild();
    }

    /// Another icon loader (tests: no machine icons in goldens).
    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    /// Opening an app records it instead of starting it (tests).
    pub fn without_launching(mut self) -> Self {
        self.launch = false;
        self
    }

    // ---- State ---------------------------------------------------------------------

    /// The catalogue was read (from the worker; tests call it directly).
    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = Some(catalog);
        self.status = Status::Ready;
        self.rebuild();
    }

    /// What flatpak says is installed and can be updated (tests call it directly).
    pub fn set_installed(&mut self, installed: HashMap<String, ClientText>, updates: Vec<String>) {
        self.installed = installed;
        self.updates = updates;
        self.rebuild();
    }

    pub fn set_status(&mut self, status: Status) {
        self.status = status;
        self.rebuild();
    }

    /// An app's sandbox, None when unknown (tests call it directly).
    pub fn set_permissions(&mut self, id: &str, permissions: Option<Permissions>) {
        self.permissions.insert(id.to_owned(), permissions);
        self.rebuild();
    }

    /// The worker's replies.
    pub fn reply(&mut self, reply: Reply) {
        match reply {
            Reply::Ready(path) => self.load_catalog(path),
            Reply::NoFlatpak => self.set_status(Status::NoFlatpak),
            Reply::Offline => self.set_status(Status::Offline),
            Reply::Failed => self.set_status(Status::Failed),
            Reply::Installed(list) => {
                self.installed = list.into_iter().collect();
                self.rebuild();
            }
            Reply::Updates(list) => {
                self.updates = list;
                self.rebuild();
            }
            Reply::Permissions(id, p) => self.set_permissions(&id, Some(p)),
            Reply::PermissionsUnknown(id) => self.set_permissions(&id, None),
            Reply::Progress { id, percent } => {
                self.job = Some((id, percent));
                self.rebuild();
            }
            Reply::Done { id, outcome } => self.job_done(id, outcome),
        }
    }

    /// Reads the catalogue on a thread of its own (a quarter of a second and some
    /// 200 MiB at its peak for Flathub's, measured), then wakes the window; without a
    /// window (tests) at once.
    fn load_catalog(&mut self, path: PathBuf) {
        let Some(waker) = self.waker.clone() else {
            match Catalog::load(&path) {
                Ok(catalog) => self.set_catalog(catalog),
                Err(_) => self.set_status(Status::Failed),
            }
            return;
        };
        let (send, receive) = std::sync::mpsc::channel();
        self.loading = Some(receive);
        let spawned = std::thread::Builder::new()
            .name("catalogue".into())
            .spawn(move || {
                let _ = send.send(Catalog::load(&path).ok());
                waker.wake(CATALOG_WAKE);
            });
        if spawned.is_err() {
            self.loading = None;
            self.set_status(Status::Failed);
        }
    }

    fn catalog_loaded(&mut self) {
        let Some(receive) = &self.loading else {
            return;
        };
        match receive.try_recv() {
            Ok(Some(catalog)) => {
                self.loading = None;
                self.set_catalog(catalog);
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.loading = None;
                self.set_status(Status::Failed);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn job_done(&mut self, id: Option<String>, outcome: Outcome) {
        if let Some(first) = self.queued.first()
            && *first == id
        {
            self.queued.remove(0);
        }
        self.job = None;
        let text = match outcome {
            Outcome::Ok => None,
            Outcome::Failed => Some("That did not work. Try again later."),
            Outcome::Cancelled => Some("Stopped."),
        };
        self.note = match (id, text) {
            (Some(id), Some(text)) => Some((id, text)),
            _ => None,
        };
        // What is installed and can be updated changed.
        if let Some(w) = &self.worker {
            w.send(Request::Installed);
            w.send(Request::Updates);
        }
        self.rebuild();
    }

    /// No job queued or running.
    pub fn idle(&self) -> bool {
        self.job.is_none() && self.queued.is_empty()
    }

    fn queue(&mut self, request: Request, id: Option<String>) {
        self.note = None;
        if self.job.is_none() {
            self.job = Some((id.clone(), None));
        }
        self.queued.push(id);
        if let Some(w) = &self.worker {
            w.send(request);
        }
    }

    pub fn go(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.back.push(std::mem::replace(&mut self.page, page));
        self.forward.clear();
        self.entered();
    }

    fn entered(&mut self) {
        self.top = 0;
        if let Page::App(id) = &self.page
            && !self.permissions.contains_key(id)
            && self.asked_permissions.insert(id.clone())
            && let Some(w) = &self.worker
        {
            w.send(Request::Permissions(id.clone()));
        }
        self.rebuild();
    }

    pub fn go_back(&mut self) {
        if let Some(page) = self.back.pop() {
            self.forward.push(std::mem::replace(&mut self.page, page));
            self.entered();
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(page) = self.forward.pop() {
            self.back.push(std::mem::replace(&mut self.page, page));
            self.entered();
        }
    }

    /// The apps a list page shows, as catalogue indexes or installed ids.
    fn listed(&self) -> Vec<String> {
        let Some(catalog) = &self.catalog else {
            return match self.page {
                Page::Installed => self.installed_ids(),
                Page::Updates => self.updates.clone(),
                _ => Vec::new(),
            };
        };
        let ids = |indexes: Vec<usize>| -> Vec<String> {
            indexes
                .into_iter()
                .filter_map(|i| catalog.apps().get(i).map(|a| a.id.clone()))
                .collect()
        };
        match &self.page {
            Page::Category(c) => ids(catalog.in_category(*c)),
            Page::Search => ids(catalog.search(&self.search)),
            Page::Installed => self.installed_ids(),
            Page::Updates => self.updates.clone(),
            _ => Vec::new(),
        }
    }

    fn installed_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.installed.keys().cloned().collect();
        ids.sort_by(|a, b| {
            let name = |id: &str| {
                self.catalog
                    .as_ref()
                    .and_then(|c| c.get(id))
                    .map(|l| l.name.clone())
            };
            match (name(a), name(b)) {
                (Some(x), Some(y)) => x.cmp_caseless(&y),
                _ => a.cmp(b),
            }
        });
        ids
    }

    fn listing(&self, id: &str) -> Option<&Listing> {
        self.catalog.as_ref().and_then(|c| c.get(id))
    }

    /// Rows that fit a list page.
    fn rows_fitting(&self) -> usize {
        let h = self.size.1 - TOOLBAR - 1 - 2 * PAGE_PADDING.0 - 21 - 13 - 13 - BUTTON;
        ((h + LIST_GAP) / (LIST_ROW + LIST_GAP)).max(1) as usize
    }

    pub fn scroll(&mut self, dy: i32) {
        let rows = self.listed().len();
        let fit = self.rows_fitting();
        let step = if dy > 0 { 1isize } else { -1 };
        let top = (self.top as isize + step * 3).max(0) as usize;
        let top = top.min(rows.saturating_sub(fit));
        if top != self.top {
            self.top = top;
            self.rebuild();
        }
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
        }
        self.glass = self.blur && self.value("effects.glass") != "off";
        self.ui.set_glass(self.glass);
        let icon_theme = self.value("icon_theme").to_owned();
        let icons_new = {
            let mut loader = self.loader.borrow_mut();
            let before = loader.theme().to_owned();
            loader.set_theme(&icon_theme) && loader.theme() != before
        };
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        } else if icons_new {
            self.ui.icons_changed();
        }
    }

    /// Sets a setting as sash-wm would send it (tests: the light theme).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
        self.rebuild();
    }

    fn apply_blur(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.surface else {
            return;
        };
        if !ctl.has_blur() {
            return;
        }
        let (w, h) = (
            (self.size.0 as f32 * self.scale) as i32,
            (self.size.1 as f32 * self.scale) as i32,
        );
        let region = self.glass.then(|| (Rect::new(0, 0, w, h), WINDOW_RADIUS));
        ctl.set_blur(surface, region);
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.rebuild();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    // ---- Building ------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn app_icon(&self, listing: Option<&Listing>) -> Rc<dyn IconSource> {
        // The catalogue's icon folder (`icons/128x128/<name>`): the file must lie
        // inside it once links are resolved.
        let path = listing.and_then(|l| l.icon.as_ref()).and_then(|p| {
            let root = p.parent()?.parent()?.to_path_buf();
            IconPath::check(p.as_os_str().as_encoded_bytes(), &[root], false).ok()
        });
        Rc::new(FileIcon {
            loader: self.loader.clone(),
            path,
        })
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    fn node_of(&self, target: &Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| t == target)
            .map(|(n, _)| *n)
    }

    pub fn rebuild(&mut self) {
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self) {
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        let search_focused = focused.is_some() && focused == self.search_field;
        self.targets.clear();
        self.search_field = None;
        let root = self.ui.root();
        let children = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        self.build_toolbar(root);
        self.ui.add(root, hairline());
        let body = self
            .ui
            .add(root, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        self.build_sidebar(body);
        self.ui.add(body, vline());
        let content = self.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .padding(insets(
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                ))
                .align(Align::Center),
        );
        let width = (self.size.0 - SIDEBAR - 1 - 2 * PAGE_PADDING.1).min(PAGE_MAX);
        let page = self.ui.add(
            content,
            Node::column()
                .width(Size::Fixed(width.max(1)))
                .height(Size::Flex(1)),
        );
        match self.status {
            Status::Ready => match self.page.clone() {
                Page::Discover => self.build_discover(page, width),
                Page::App(id) => self.build_app(page, &id),
                Page::Category(c) => self.build_list(page, c.title()),
                Page::Search => self.build_list(page, "Search results"),
                Page::Installed => self.build_list(page, "Installed"),
                Page::Updates => self.build_list(page, "Updates"),
            },
            status => self.build_status(page, status),
        }
        let want = self.focus_after.take().or(if search_focused {
            Some(Target::Search)
        } else {
            focused_target
        });
        if let Some(t) = want {
            let node = match t {
                Target::Search => self.search_field,
                t => self.node_of(&t),
            };
            self.ui.refocus(node);
        }
    }

    fn tool_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &'static str,
        target: Target,
        enabled: bool,
    ) {
        let id = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable(name)
                .disabled(!enabled),
        );
        let level = if enabled {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.targets.push((id, target));
    }

    fn build_toolbar(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .padding(insets(0, 13, 0, 13))
                .spacing(8)
                .align(Align::Center),
        );
        let back = !self.back.is_empty();
        let forward = !self.forward.is_empty();
        self.tool_button(bar, Symbol::Back, "Back", Target::Back, back);
        self.tool_button(bar, Symbol::Forward, "Forward", Target::Forward, forward);
        let middle = self
            .ui
            .add(bar, Node::row().width(Size::Flex(1)).align(Align::Center));
        let field = self.ui.add(
            middle,
            Node::text_field("Search apps and games", Some(self.symbol(Symbol::Search)))
                .small()
                .width(Size::Fixed(SEARCH_WIDTH)),
        );
        self.search_field = Some(field);
        if !self.search.is_empty() {
            let text = self.search.clone();
            self.ui.set_field_text(field, &text);
        }
        // Updates, with its count on an accent badge.
        let updates = self.updates.len();
        let button = self.ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 10, 0, 10))
                .spacing(8)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable(if updates == 0 {
                    "Updates".to_owned()
                } else {
                    format!("Updates, {updates}")
                }),
        );
        self.ui.add(
            button,
            Node::icon(self.symbol(Symbol::Updates))
                .icon_size(GLYPH)
                .level(TextLevel::Primary),
        );
        self.ui
            .add(button, Node::label("Updates").text_style(TextStyle::LABEL));
        if updates > 0 {
            let badge = self.ui.add(
                button,
                Node::row()
                    .height(Size::Fixed(19))
                    .padding(insets(0, 5, 0, 5))
                    .align(Align::Center)
                    .radius(10.0)
                    .fill(Paint::Accent),
            );
            self.ui.add(
                badge,
                Node::label(updates.to_string())
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::OnAccent),
            );
        }
        self.targets.push((button, Target::Go(Page::Updates)));
    }

    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: &'static str,
        value: Option<usize>,
        page: Page,
    ) {
        let selected = self.page == page;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(label)
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        let level = if selected {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        if let Some(v) = value.filter(|v| *v > 0) {
            self.ui
                .add(id, Node::label(v.to_string()).level(TextLevel::Tertiary));
        }
        self.targets.push((id, Target::Go(page)));
    }

    fn side_header(&mut self, parent: NodeId, text: &'static str) {
        let h = self
            .ui
            .add(parent, Node::row().padding(insets(16, 10, 6, 10)));
        self.ui.add(
            h,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary),
        );
    }

    fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(13, 10, 13, 13))
                .named("Sections")
                .group(),
        );
        self.side_row(side, Symbol::Apps, "Discover", None, Page::Discover);
        let updates = self.updates.len();
        self.side_row(
            side,
            Symbol::Updates,
            "Updates",
            Some(updates),
            Page::Updates,
        );
        let installed = self.installed.len();
        self.side_row(
            side,
            Symbol::Download,
            "Installed",
            Some(installed),
            Page::Installed,
        );
        self.side_header(side, "Categories");
        for c in Category::ALL {
            self.side_row(side, category_symbol(c), c.title(), None, Page::Category(c));
        }
        self.ui.add(side, Node::spacer());
        self.side_header(side, "Sources");
        let source = self.ui.add(side, Node::row().padding(insets(0, 10, 5, 10)));
        self.ui
            .add(source, Node::label("Flathub").level(TextLevel::Secondary));
    }

    fn build_status(&mut self, page: NodeId, status: Status) {
        let (title, detail) = match status {
            Status::Preparing => (
                "Getting the list of apps\u{2026}",
                "Software asks Flathub for its catalogue the first time.",
            ),
            Status::NoFlatpak => (
                "Flatpak is not installed",
                "Software installs apps with Flatpak. Install the flatpak package first.",
            ),
            Status::Offline => (
                "The list of apps could not be fetched",
                "Check the network connection, then open Software again.",
            ),
            Status::Failed => (
                "Flatpak did not work",
                "Software could not read the list of apps. Open it again later.",
            ),
            Status::Ready => return,
        };
        self.ui.add(page, Node::spacer());
        let column = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui
            .add(column, Node::label(title).text_style(TextStyle::TITLE));
        self.ui
            .add(column, Node::label(detail).level(TextLevel::Secondary));
        self.ui.add(page, Node::spacer());
    }

    /// The pill button of a card or a row: Install, Open, Update, or the progress.
    fn pill(&mut self, parent: NodeId, id: &str, big: bool) {
        let (label, target, fill, level, name): (String, Option<Target>, Paint, TextLevel, String) =
            if let Some((job, percent)) = &self.job
                && job.as_deref() == Some(id)
            {
                let text = match percent {
                    Some(p) => format!("{p}%"),
                    None => "Working\u{2026}".to_owned(),
                };
                (
                    text,
                    None,
                    Paint::Overlay(Overlay::Pressed),
                    TextLevel::Secondary,
                    "Working".to_owned(),
                )
            } else if self.queued.iter().any(|q| q.as_deref() == Some(id)) {
                (
                    "Waiting".to_owned(),
                    None,
                    Paint::Overlay(Overlay::Pressed),
                    TextLevel::Secondary,
                    "Waiting".to_owned(),
                )
            } else if self.updates.iter().any(|u| u == id) {
                (
                    "Update".to_owned(),
                    Some(Target::Update(id.to_owned())),
                    Paint::AccentAt(20),
                    TextLevel::Accent,
                    "Update".to_owned(),
                )
            } else if self.installed.contains_key(id) {
                (
                    "Open".to_owned(),
                    Some(Target::Open(id.to_owned())),
                    Paint::Overlay(Overlay::Pressed),
                    TextLevel::Primary,
                    "Open".to_owned(),
                )
            } else {
                (
                    "Install".to_owned(),
                    Some(Target::Install(id.to_owned())),
                    Paint::Accent,
                    TextLevel::OnAccent,
                    "Install".to_owned(),
                )
            };
        let (h, pad, style) = if big {
            (BIG, 29, TextStyle::SUBTITLE)
        } else {
            (PILL, 16, TextStyle::HEADER)
        };
        let mut node = Node::row()
            .height(Size::Fixed(h))
            .padding(insets(0, pad, 0, pad))
            .align(Align::Center)
            .radius(h as f32 / 2.0)
            .fill(fill);
        // Named with the app ("Install <name>") so the rows are told apart.
        let app_name = self.listing(id).map(|l| l.name.clone());
        node = match (&target, app_name) {
            (Some(_), Some(n)) => node.pressable(Text::Client(n.prefixed(&name))),
            (Some(_), None) => node.pressable(name),
            (None, _) => node,
        };
        let pill = self.ui.add(parent, node);
        self.ui
            .add(pill, Node::label(label).text_style(style).level(level));
        if let Some(t) = target {
            self.targets.push((pill, t));
        }
    }

    fn heading(&mut self, parent: NodeId, title: &'static str) {
        let row = self
            .ui
            .add(parent, Node::row().padding(insets(SECTION_GAP, 0, 13, 0)));
        self.ui
            .add(row, Node::label(title).text_style(TextStyle::SUBTITLE));
    }

    fn build_discover(&mut self, page: NodeId, width: i32) {
        let Some(catalog) = &self.catalog else {
            return;
        };
        // As many rows of the list as fit under the cards, in two columns (Discover
        // does not scroll).
        let used = TOOLBAR + 1 + 2 * PAGE_PADDING.0 + BANNER + 2 * HEADING_HEIGHT + CARD_HEIGHT;
        let rows = ((self.size.1 - used + LIST_GAP) / (LIST_ROW + LIST_GAP)).max(0) as usize;
        let newest: Vec<String> = catalog
            .recently_updated(1 + CARDS + 2 * rows)
            .into_iter()
            .filter_map(|i| catalog.apps().get(i).map(|a| a.id.clone()))
            .collect();
        let mut ids = newest.into_iter();
        if let Some(id) = ids.next() {
            self.banner(page, &id);
        }
        let cards: Vec<String> = ids.by_ref().take(CARDS).collect();
        if !cards.is_empty() {
            self.heading(page, "New and updated");
            let row = self.ui.add(
                page,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(CARD_GAP)
                    .named("New and updated")
                    .group(),
            );
            let card_w = (width - (CARDS as i32 - 1) * CARD_GAP) / CARDS as i32;
            for id in &cards {
                self.card(row, id, card_w.max(1));
            }
        }
        let rows: Vec<String> = ids.collect();
        if !rows.is_empty() {
            self.heading(page, "More new releases");
            let grid = self.ui.add(
                page,
                Node::row()
                    .width(Size::Flex(1))
                    .spacing(34)
                    .named("More new releases")
                    .group(),
            );
            let half = rows.len().div_ceil(2);
            for column in rows.chunks(half.max(1)) {
                let col = self
                    .ui
                    .add(grid, Node::column().width(Size::Flex(1)).spacing(LIST_GAP));
                for id in column {
                    self.list_row(col, id);
                }
            }
        }
    }

    fn banner(&mut self, page: NodeId, id: &str) {
        let listing = self.listing(id).cloned();
        let banner = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BANNER))
                .radius(BANNER_RADIUS)
                .fill(Paint::AccentAt(16))
                .ring(Paint::Hairline, 1.0)
                .padding(insets(0, 118, 0, 34))
                .spacing(34)
                .align(Align::Center),
        );
        let text = self
            .ui
            .add(banner, Node::column().width(Size::Flex(1)).spacing(8));
        self.ui.add(
            text,
            Node::label("Recently updated")
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary),
        );
        if let Some(l) = &listing {
            self.ui.add(
                text,
                Node::label(Text::Client(l.name.clone())).text_style(TextStyle::DISPLAY),
            );
            self.ui.add(
                text,
                Node::label(Text::Client(l.summary.clone()))
                    .text_style(TextStyle::BODY)
                    .level(TextLevel::Secondary),
            );
        }
        let buttons = self
            .ui
            .add(text, Node::row().spacing(8).padding(insets(13, 0, 0, 0)));
        self.pill(buttons, id, true);
        let details = self.ui.add(
            buttons,
            Node::row()
                .height(Size::Fixed(BIG))
                .padding(insets(0, 21, 0, 21))
                .align(Align::Center)
                .radius(BIG as f32 / 2.0)
                .fill(Paint::Overlay(Overlay::Strong))
                .pressable(match &listing {
                    Some(l) => Text::Client(l.name.prefixed("See details of")),
                    None => Text::from("See details"),
                }),
        );
        self.ui.add(
            details,
            Node::label("See details").text_style(TextStyle::CLOCK),
        );
        self.targets
            .push((details, Target::Go(Page::App(id.to_owned()))));
        let icon = self.app_icon(listing.as_ref());
        self.ui.add(banner, Node::icon(icon).icon_size(BANNER_ICON));
    }

    fn card(&mut self, parent: NodeId, id: &str, width: i32) {
        let listing = self.listing(id).cloned();
        let name = listing
            .as_ref()
            .map(|l| Text::Client(l.name.clone()))
            .unwrap_or_else(|| Text::from(id.to_owned()));
        let card = self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(width))
                .padding(Insets::all(CARD_PADDING))
                .spacing(CARD_GAP)
                .radius(CARD_RADIUS)
                .fill(Paint::Surface(Surface::Raised))
                .ring(Paint::Hairline, 1.0),
        );
        let head = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .spacing(13)
                .align(Align::Center)
                .pressable(name.clone()),
        );
        self.targets
            .push((head, Target::Go(Page::App(id.to_owned()))));
        let icon = self.app_icon(listing.as_ref());
        self.ui.add(head, Node::icon(icon).icon_size(CARD_ICON));
        let names = self
            .ui
            .add(head, Node::column().width(Size::Flex(1)).spacing(2));
        self.ui
            .add(names, Node::label(name).text_style(TextStyle::SUBTITLE));
        if let Some(c) = listing.as_ref().and_then(|l| l.categories.first()) {
            self.ui
                .add(names, Node::label(c.title()).level(TextLevel::Secondary));
        }
        if let Some(l) = &listing {
            let lines = self
                .ui
                .wrap(&l.summary, TextStyle::SMALL, width - 2 * CARD_PADDING, 2);
            let block = self.ui.add(
                card,
                Node::column().width(Size::Flex(1)).height(Size::Fixed(39)),
            );
            for line in lines {
                self.ui
                    .add(block, Node::label(line).level(TextLevel::Secondary));
            }
        }
        let foot = self
            .ui
            .add(card, Node::row().width(Size::Flex(1)).align(Align::Center));
        let verified = listing.as_ref().is_some_and(|l| l.verified);
        self.ui.add(
            foot,
            Node::label(if verified { "Verified" } else { "" })
                .level(TextLevel::Tertiary)
                .width(Size::Flex(1)),
        );
        self.pill(foot, id, false);
    }

    fn list_row(&mut self, parent: NodeId, id: &str) {
        let listing = self.listing(id).cloned();
        let name = listing
            .as_ref()
            .map(|l| Text::Client(l.name.clone()))
            .unwrap_or_else(|| Text::from(id.to_owned()));
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_ROW))
                .padding(insets(0, 8, 0, 8))
                .spacing(13)
                .align(Align::Center)
                .radius(CARD_RADIUS),
        );
        let open = self.ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .spacing(13)
                .align(Align::Center)
                .pressable(name.clone()),
        );
        self.targets
            .push((open, Target::Go(Page::App(id.to_owned()))));
        let icon = self.app_icon(listing.as_ref());
        self.ui.add(open, Node::icon(icon).icon_size(LIST_ICON));
        let text = self
            .ui
            .add(open, Node::column().width(Size::Flex(1)).spacing(2));
        self.ui
            .add(text, Node::label(name).text_style(TextStyle::HEADER));
        let detail = match &listing {
            Some(l) => Text::Client(l.summary.clone()),
            None => match self.installed.get(id) {
                Some(v) if !v.is_empty() => Text::Client(v.prefixed("Version")),
                _ => Text::from(""),
            },
        };
        self.ui
            .add(text, Node::label(detail).level(TextLevel::Secondary));
        self.pill(row, id, false);
    }

    fn build_list(&mut self, page: NodeId, title: &'static str) {
        let ids = self.listed();
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui.add(
            head,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .width(Size::Flex(1)),
        );
        if self.page == Page::Updates && !self.updates.is_empty() && self.idle() {
            let all = self.ui.add(head, Node::button("Update all").accent());
            self.targets.push((all, Target::UpdateAll));
        }
        if self.page == Page::Updates
            && let Some((None, percent)) = &self.job
        {
            let text = match percent {
                Some(p) => format!("Updating\u{2026} {p}%"),
                None => "Updating\u{2026}".to_owned(),
            };
            self.ui
                .add(head, Node::label(text).level(TextLevel::Secondary));
            let cancel = self.ui.add(head, Node::button("Cancel"));
            self.targets.push((cancel, Target::Cancel));
        }
        self.ui.add(page, space(13));
        if ids.is_empty() {
            let text = match self.page {
                Page::Updates => "Everything is up to date.",
                Page::Installed => "No apps installed from Flathub yet.",
                Page::Search if self.search.trim().is_empty() => "Type to search.",
                _ => "Nothing found.",
            };
            self.ui
                .add(page, Node::label(text).level(TextLevel::Secondary));
            return;
        }
        let fit = self.rows_fitting();
        let top = self.top.min(ids.len().saturating_sub(fit));
        let list = self.ui.add(
            page,
            Node::column()
                .width(Size::Flex(1))
                .spacing(LIST_GAP)
                .named(title)
                .group(),
        );
        for id in ids.iter().skip(top).take(fit) {
            self.list_row(list, id);
        }
        if ids.len() > fit {
            self.ui.add(page, space(8));
            self.ui.add(
                page,
                Node::label(format!(
                    "{} to {} of {}",
                    top + 1,
                    (top + fit).min(ids.len()),
                    ids.len()
                ))
                .level(TextLevel::Tertiary),
            );
        }
    }

    fn chip(&mut self, parent: NodeId, text: impl Into<sash_ui::Text>, accent: bool) {
        let chip = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(CHIP))
                .padding(insets(0, 10, 0, 10))
                .align(Align::Center)
                .radius(13.0)
                .fill(if accent {
                    Paint::AccentAt(20)
                } else {
                    Paint::Overlay(Overlay::Pressed)
                }),
        );
        self.ui.add(
            chip,
            Node::label(text).level(if accent {
                TextLevel::Accent
            } else {
                TextLevel::Secondary
            }),
        );
    }

    fn fact(&mut self, parent: NodeId, label: &'static str, value: sash_ui::Text, note: &str) {
        let cell = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 21, 0, 21))
                .spacing(2),
        );
        self.ui
            .add(cell, Node::label(label).level(TextLevel::Secondary));
        self.ui
            .add(cell, Node::label(value).text_style(TextStyle::TITLE));
        self.ui.add(
            cell,
            Node::label(note.to_owned()).level(TextLevel::Tertiary),
        );
    }

    fn build_app(&mut self, page: NodeId, id: &str) {
        let listing = self.listing(id).cloned();
        let head = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .spacing(21)
                .align(Align::Center),
        );
        let icon = self.app_icon(listing.as_ref());
        self.ui.add(head, Node::icon(icon).icon_size(APP_ICON));
        let names = self
            .ui
            .add(head, Node::column().width(Size::Flex(1)).spacing(2));
        let name = listing
            .as_ref()
            .map(|l| Text::Client(l.name.clone()))
            .unwrap_or_else(|| Text::from(id.to_owned()));
        self.ui
            .add(names, Node::label(name).text_style(TextStyle::DISPLAY));
        if let Some(d) = listing.as_ref().and_then(|l| l.developer.clone()) {
            self.ui.add(
                names,
                Node::label(Text::Client(d))
                    .text_style(TextStyle::BODY)
                    .level(TextLevel::Secondary),
            );
        }
        let chips = self
            .ui
            .add(names, Node::row().spacing(8).padding(insets(8, 0, 0, 0)));
        if let Some(l) = &listing {
            if l.verified {
                self.chip(chips, "Verified", true);
            }
            if let Some(c) = l.categories.first() {
                self.chip(chips, c.title(), false);
            }
            if l.free {
                self.chip(chips, "Free and open source", false);
            }
        }
        let action = self
            .ui
            .add(head, Node::column().spacing(8).align(Align::End));
        let buttons = self.ui.add(action, Node::row().spacing(8));
        let installed = self.installed.contains_key(id);
        let busy = self
            .job
            .as_ref()
            .is_some_and(|(j, _)| j.as_deref() == Some(id));
        if busy {
            let cancel = self.ui.add(buttons, Node::button("Cancel"));
            self.targets.push((cancel, Target::Cancel));
        } else if installed && !self.queued.iter().any(|q| q.as_deref() == Some(id)) {
            let remove = self.ui.add(buttons, Node::button("Remove"));
            self.targets.push((remove, Target::Remove(id.to_owned())));
        }
        self.pill(buttons, id, true);
        let under: Text = match &self.note {
            Some((n, text)) if n == id => Text::from(*text),
            _ if installed => match self.installed.get(id) {
                Some(v) if !v.is_empty() => Text::Client(v.prefixed("Installed, version")),
                _ => Text::from("Installed"),
            },
            _ => Text::from("For you only, from Flathub"),
        };
        self.ui
            .add(action, Node::label(under).level(TextLevel::Tertiary));

        // Facts.
        let facts = self.ui.add(
            page,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(SECTION_GAP, 0, 0, 0)),
        );
        let licence = listing
            .as_ref()
            .and_then(|l| l.license.clone())
            .map(Text::Client)
            .unwrap_or_else(|| Text::from("Unknown"));
        let free = listing.as_ref().is_some_and(|l| l.free);
        self.fact(
            facts,
            "Licence",
            licence,
            if free { "open source" } else { "" },
        );
        self.ui.add(facts, vline());
        self.fact(facts, "Source", Text::from("Flathub"), "sandboxed");
        self.ui.add(facts, vline());
        // None: not read yet; Some(None): flatpak could not read it.
        let permissions = self.permissions.get(id).cloned();
        let offline = match &permissions {
            Some(Some(p)) if p.works_offline() => "Yes",
            Some(Some(_)) => "No",
            Some(None) => "Not known",
            None => "\u{2026}",
        };
        self.fact(
            facts,
            "Works offline",
            Text::from(offline),
            "from its permissions",
        );

        // About and permissions.
        if let Some(l) = &listing {
            self.heading(page, "About");
            let about = self
                .ui
                .add(page, Node::column().width(Size::Flex(1)).spacing(8));
            let width = (self.size.0 - SIDEBAR - 1 - 2 * PAGE_PADDING.1).min(PAGE_MAX);
            let mut lines = 0;
            for paragraph in &l.description {
                let wrapped = self.ui.wrap(paragraph, TextStyle::BODY, width, 4);
                for line in wrapped {
                    lines += 1;
                    if lines > 9 {
                        break;
                    }
                    self.ui.add(
                        about,
                        Node::label(line)
                            .text_style(TextStyle::BODY)
                            .level(TextLevel::Secondary),
                    );
                }
            }
        }
        self.heading(page, "Permissions");
        let chips = self.ui.add(page, Node::row().spacing(8));
        match &permissions {
            Some(Some(p)) => {
                for text in p.describe() {
                    self.chip(chips, text, false);
                }
            }
            Some(None) => self.chip(chips, "Not known", false),
            None => self.chip(chips, "Reading\u{2026}", false),
        }
    }

    // ---- Acting --------------------------------------------------------------------

    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self.target(node) else {
                        continue;
                    };
                    self.focus_after = Some(target.clone());
                    match target {
                        Target::Back => self.go_back(),
                        Target::Forward => self.go_forward(),
                        Target::Go(page) => self.go(page),
                        Target::Search => {}
                        Target::Install(id) => {
                            self.queue(Request::Install(id.clone()), Some(id));
                            self.rebuild();
                        }
                        Target::Remove(id) => {
                            self.queue(Request::Remove(id.clone()), Some(id));
                            self.rebuild();
                        }
                        Target::Update(id) => {
                            self.queue(Request::Update(Some(id.clone())), Some(id));
                            self.rebuild();
                        }
                        Target::UpdateAll => {
                            self.queue(Request::Update(None), None);
                            self.rebuild();
                        }
                        Target::Cancel => {
                            if let Some(w) = &self.worker {
                                w.send(Request::Cancel);
                            }
                        }
                        Target::Open(id) => match ctl.as_deref_mut() {
                            Some(ctl) => {
                                self.opening = Some(id);
                                ctl.token(OPEN_TAG, self.surface);
                            }
                            None => self.opened.push(id),
                        },
                    }
                }
                UiEvent::TextChanged(node) if Some(node) == self.search_field => {
                    let text: String = self
                        .ui
                        .field_text(node)
                        .unwrap_or_default()
                        .chars()
                        .take(128)
                        .collect();
                    // Rebuilding puts the text back in the field: not a change.
                    if text == self.search {
                        continue;
                    }
                    self.search = text;
                    if self.page != Page::Search {
                        self.back
                            .push(std::mem::replace(&mut self.page, Page::Search));
                        self.forward.clear();
                    }
                    self.top = 0;
                    self.focus_after = Some(Target::Search);
                    self.rebuild();
                }
                UiEvent::Scroll(dy) => self.scroll(dy),
                _ => {}
            }
        }
    }

    /// The token for an open arrived: starts the app from its exported desktop file.
    fn token(&mut self, token: String) {
        let Some(id) = self.opening.take() else {
            return;
        };
        if !self.launch {
            self.opened.push(id);
            return;
        }
        if let Some(entry) = self
            .data_home
            .as_deref()
            .and_then(|h| flatpak::desktop_entry(h, &id))
        {
            sash_ui::apps::launch(&entry, Some(&token));
        }
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    fn drain(&mut self, ctl: &mut Ctl) {
        let replies = self
            .worker
            .as_ref()
            .map(Flatpak::replies)
            .unwrap_or_default();
        for reply in replies {
            self.reply(reply);
        }
        if self.closing && self.idle() {
            ctl.quit();
        }
    }

    /// A control by its accessible name (tests).
    pub fn control(&self, name: &str) -> Option<NodeId> {
        self.ui
            .semantics()
            .into_iter()
            .find(|s| {
                s.name.is_some_and(|n| match n {
                    sash_ui::Text::Own(o) => o == name,
                    sash_ui::Text::Client(c) => *c == ClientText::new(name.as_bytes()),
                })
            })
            .map(|s| s.id)
    }
}

use sash_ui::Text;

fn category_symbol(c: Category) -> Symbol {
    match c {
        Category::Create => Symbol::Palette,
        Category::Work => Symbol::FileText,
        Category::Games => Symbol::App,
        Category::Develop => Symbol::Keyboard,
        Category::Internet => Symbol::Network,
        Category::AudioVideo => Symbol::Volume,
        Category::Utilities => Symbol::Sliders,
    }
}

impl App for SoftwareApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                View::configure(&mut self.ui, size);
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
            }
            Event::Closed { surface } if Some(surface) == self.surface => {
                // A job keeps running; the process ends after it (CLAUDE.md,
                // "Software").
                if self.idle() {
                    ctl.quit();
                } else {
                    self.closing = true;
                    ctl.destroy(surface);
                    self.surface = None;
                }
            }
            Event::Input { input, now, .. } => {
                if self.surface.is_none() {
                    return;
                }
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.react(Some(ctl));
                self.flush(ctl);
            }
            Event::Token {
                tag: OPEN_TAG,
                token,
            } => self.token(token),
            Event::Woken { tag } => {
                if tag == CATALOG_WAKE {
                    self.catalog_loaded();
                }
                self.drain(ctl);
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                self.rebuild();
                if glass != self.glass {
                    self.apply_blur(ctl);
                }
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// The app as main.rs starts it.
pub fn system() -> SoftwareApp {
    let var = |k: &str| std::env::var(k).ok();
    SoftwareApp::new(sash_ui::desktop::data_home(
        var("XDG_DATA_HOME").as_deref(),
        var("HOME").as_deref(),
    ))
}
