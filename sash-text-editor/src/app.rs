// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's windows. Each window has its tabs and tools in the window's bar
//! (sash_ui::window_bar; docs/design.md "TEXT EDITOR"), the sidebar (the folder and the
//! outline), the text with its minimap, the find bar, the status bar, and the questions
//! it asks in the page ("Save changes?", a name for Save as, a file to open). File
//! names and text are the user's: they are shown, never logged.
//!
//! A window's shown tab lives in the window's own fields (`ed`, `path`, `stamp`,
//! `words`, `outline`); the other tabs wait in `tabs`, whose slot at `cur` is empty.
//! Switching swaps them.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Input, Key, Modifiers, Pointer, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, EditorEvent, Event, Received, SurfaceId, Transfer, WindowLook, WindowSpec},
    icon::{IconLoader, loader::SymbolIcon},
    scroll::Go,
    sidebar::{Sidebar, SidebarMode},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
    window_bar::{self, Bar, Built, Button, Entry, HEIGHT as BAR, Place, Row, Tab, Thing},
};

use crate::{
    buffer::{self, Buffer, Pos},
    doc::Doc,
    file::{self, Stamp},
    find,
    folder::{self, Entry as FolderEntry},
    highlight::{Highlighter, Lang},
    outline::{self, Heading},
    view::{Editor, Glyphs, MinimapPainter, SharedGlyphs, TextPainter},
};

/// docs/design.md, "TEXT EDITOR" (logical px).
pub const WINDOW: (u32, u32) = (1500, 938);
/// The find bar with its buttons and a 120 px field (the widest row; the bar and
/// the status bar fit from 360); 300 high leaves a few lines of text with find and
/// replace open (owner, 2026-12-19: apps shrink further with the sidebar collapsed).
pub const MIN_WINDOW: (u32, u32) = (420, 300);
const WINDOW_RADIUS: u32 = 13;
const RADIUS: f32 = 8.0;
const STATUS: i32 = 34;
const FIND_HEIGHT: i32 = 44;
const FIND_FIELD: i32 = 170;
/// A narrow window narrows the find and replace fields (to at least FIND_FIELD_MIN,
/// PROPOSAL: 89) so the bar's buttons stay in view: FIND_REST is the rest of the find
/// row with its padding and a count up to "99 of 99" (PROPOSAL).
const FIND_FIELD_MIN: i32 = 89;
const FIND_REST: i32 = 300;
const SMALL_BUTTON: i32 = 28;
const SMALL_RADIUS: f32 = 6.0;
const ASK_WIDTH: i32 = 440;
/// The sidebar: 233 wide, padding 5 10 13 13; rows 29 high, radius 8.
const SIDEBAR: i32 = 233;
const SIDE_PAD: (i32, i32, i32, i32) = (5, 10, 13, 13);
/// The narrowest text area beside the docked sidebar (PROPOSAL: 377, as System
/// monitor's page); narrower, the sidebar collapses by itself (under 233 + 1 + 377).
const TEXT_MIN: i32 = 377;
const ROW: i32 = 29;
/// The sidebar's two lists' scroll containers.
const TREE: &str = "editor.tree";
const OUTLINE: &str = "editor.outline";
const ROW_GLYPH: i32 = 15;
const CHEVRON: i32 = 13;
/// Each level of the folder tree is 16 further in; of the outline, 13.
const TREE_STEP: i32 = 16;
const OUTLINE_STEP: i32 = 13;
/// The section headers' heights: "Folder" (padding 8 above, 6 below) and "Outline"
/// (16 above, 6 below), around a 13 px label 18 high.
const FOLDER_HEADER: i32 = 8 + 18 + 6;
const OUTLINE_HEADER: i32 = 16 + 18 + 6;
/// The outline's bar: 3 x 15, radius 2.
const OUTLINE_BAR: (i32, i32) = (3, 15);
/// At most this many rows of the folder tree are built (the rest scroll).
const MAX_TREE_ROWS: usize = 4000;
/// The minimap shows while the text keeps at least this width beside it (PROPOSAL).
const MINIMAP_MIN_TEXT: i32 = 480;
/// Two presses this close (and on the same place) are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The text's MIME types, in order of preference (clipboard).
const TEXT_MIMES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];
/// Paste tags carry the window's surface (the low 32 bits) and the tab's id (from bit
/// 33).
const PASTE_TAG: u64 = 1 << 32;

fn paste_tag(surface: SurfaceId, tab: u32) -> u64 {
    PASTE_TAG | u64::from(surface) | (u64::from(tab) << 33)
}
/// The status bar's word count is kept current below this size (bytes); above it,
/// it is counted when the file is opened and saved.
const LIVE_WORDS: usize = 2 * 1024 * 1024;
/// The outline is kept current below this size (bytes); above it, it is found when
/// the file is opened and saved (PROPOSAL).
const LIVE_OUTLINE: usize = 512 * 1024;

/// What a pressable node does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// A tab, by its id.
    Tab(u32),
    CloseTab(u32),
    NewTab,
    Find,
    Sidebar,
    Menu,
    /// A row of the folder tree.
    Entry(PathBuf),
    /// A heading of the outline (its line).
    Heading(usize),
    Item(Item),
    FindPrev,
    FindNext,
    ReplaceRow,
    ReplaceOne,
    ReplaceAll,
    FindField,
    ReplaceField,
    /// The question's buttons.
    Answer(Answer),
    AskField,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    NewWindow,
    Open,
    Save,
    SaveAs,
    CloseTab,
    CloseWindow,
}

impl Item {
    fn label(self) -> &'static str {
        match self {
            Item::NewWindow => "New window",
            Item::Open => "Open…",
            Item::Save => "Save",
            Item::SaveAs => "Save as…",
            Item::CloseTab => "Close tab",
            Item::CloseWindow => "Close window",
        }
    }

    /// The menus' set has no glyph for saving.
    fn symbol(self) -> Option<Symbol> {
        match self {
            Item::NewWindow => Some(Symbol::App),
            Item::Open => Some(Symbol::Folder),
            Item::Save | Item::SaveAs => None,
            Item::CloseTab | Item::CloseWindow => Some(Symbol::Close),
        }
    }

    fn keys(self) -> &'static str {
        match self {
            Item::NewWindow => "Ctrl+N",
            Item::Open => "Ctrl+O",
            Item::Save => "Ctrl+S",
            Item::SaveAs => "Shift+Ctrl+S",
            Item::CloseTab => "Ctrl+W",
            Item::CloseWindow => "Shift+Ctrl+W",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Save,
    DontSave,
    Cancel,
    SaveOver,
    Replace,
    Confirm,
    Ok,
}

/// What happens after a save that was asked for on the way to something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Nothing,
    /// Close the tab.
    CloseTab,
    /// Close the tab, then go on closing the window (the next tab with changes asks).
    CloseWindow,
}

/// A question shown in the page.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// "Save changes to notes.md?" (closing with unsaved changes).
    Unsaved(After),
    /// The file changed on disk since it was opened.
    ChangedOnDisk(After),
    /// A name to save under.
    SaveAs(After),
    /// The name chosen exists: replace it?
    Replace(PathBuf, After),
    /// A file to open.
    Open,
    /// A message with OK.
    Message(String),
}

/// A question's title, its detail, its name field's text, and its answers.
type Question = (
    String,
    Option<String>,
    Option<String>,
    Vec<(Answer, &'static str)>,
);

/// What the find bar holds.
#[derive(Clone, Debug, Default)]
struct Find {
    query: String,
    replace: Option<String>,
}

/// How a mouse selection grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Cluster,
    Word,
    Line,
}

struct Drag {
    anchor: (Pos, Pos),
    unit: Unit,
}

/// A tab while another one is shown.
struct Waiting {
    id: u32,
    ed: Rc<RefCell<Editor>>,
    path: Option<PathBuf>,
    stamp: Option<Stamp>,
    words: usize,
    outline: Vec<Heading>,
}

impl Waiting {
    fn name(&self) -> String {
        name_of(self.path.as_deref())
    }
}

struct Win {
    surface: SurfaceId,
    ui: Ui,
    // The shown tab.
    tab_id: u32,
    ed: Rc<RefCell<Editor>>,
    path: Option<PathBuf>,
    stamp: Option<Stamp>,
    outline: Vec<Heading>,
    /// Every tab in order; the shown one's slot (`cur`) is empty.
    tabs: Vec<Option<Waiting>>,
    cur: usize,
    /// The sidebar: docked, hidden or over the text (docs/plan.md, "Collapsible
    /// sidebars"); the user's choice lasts for the window's session.
    sidebar: Sidebar,
    /// The folders opened in the tree (the root when it is first shown).
    expanded: HashSet<PathBuf>,
    /// The folders read for the tree (read again when opened, after a save, or when
    /// the sidebar is shown again).
    listings: HashMap<PathBuf, Vec<FolderEntry>>,
    /// The tree's root as last shown.
    root: Option<PathBuf>,
    /// The first row shown of the tree and of the outline (the rest scroll).
    tree_first: usize,
    outline_first: usize,
    /// How the two get there when they are built next (a key glides).
    side_go: [Go; 2],
    tree_area: Option<NodeId>,
    outline_area: Option<NodeId>,
    minimap: Option<NodeId>,
    /// The first focusable row of the sidebar (F6).
    side_first: Option<NodeId>,
    /// The heading shown as the caret's, and the outline as shown.
    shown_heading: Option<usize>,
    shown_outline: Vec<Heading>,
    /// The pointer's last place (the wheel goes where it is).
    pointer: (f64, f64),
    minimap_drag: bool,
    /// Rows the sidebar's sections show and have: [folder, outline] as (shown, all).
    side_rows: [(usize, usize); 2],
    /// The first tab in the bar once the wheel moved them, and the one there now; Some
    /// only while they do not all fit.
    tab_first: Option<usize>,
    tab_at: Option<usize>,
    /// The tab under the pointer (its close button shows).
    hover_tab: Option<u32>,
    /// What in the bar is the editor's, what did not fit in it, and the menu.
    bar_items: Vec<Rect>,
    moved: Vec<Row<Target>>,
    menu_node: Option<NodeId>,
    menu_first: Option<NodeId>,
    /// The title last sent to the compositor.
    title_sent: String,
    size: (i32, i32),
    scale: f32,
    look: WindowLook,
    text: Option<NodeId>,
    find_field: Option<NodeId>,
    replace_field: Option<NodeId>,
    ask_field: Option<NodeId>,
    status_left: Option<NodeId>,
    status_count: Option<NodeId>,
    find_count: Option<NodeId>,
    targets: Vec<(NodeId, Target)>,
    find: Option<Find>,
    ask: Option<Ask>,
    menu: bool,
    drag: Option<Drag>,
    clicks: Option<(Duration, Pos, u8)>,
    words: usize,
    /// Shown in the tab and the title (the file's name, or "Untitled").
    title_shown: String,
    modified_shown: bool,
    configured: bool,
    /// The status bar's texts and the find count as last shown (tests).
    status_shown: Vec<String>,
}

impl Win {
    fn name(&self) -> String {
        name_of(self.path.as_deref())
    }

    /// The tabs in order: (id, name, unsaved, shown).
    fn tab_list(&self) -> Vec<(u32, String, bool, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(k, t)| match t {
                Some(t) => (t.id, t.name(), t.ed.borrow().doc.modified(), false),
                None if k == self.cur => (
                    self.tab_id,
                    self.name(),
                    self.ed.borrow().doc.modified(),
                    true,
                ),
                None => (u32::MAX, String::new(), false, false),
            })
            .collect()
    }

    /// Whether any tab has unsaved changes, and the first that does (its slot).
    fn first_unsaved(&self) -> Option<usize> {
        (0..self.tabs.len()).find(|&k| match &self.tabs[k] {
            Some(t) => t.ed.borrow().doc.modified(),
            None => self.ed.borrow().doc.modified(),
        })
    }

    fn minimap_rect(&self) -> Option<Rect> {
        self.minimap.and_then(|m| self.ui.drawn_rect(m))
    }

    /// The tree's root: the shown file's folder, else the folder Save as uses.
    fn tree_root(&self, home: Option<&Path>) -> Option<PathBuf> {
        match self.path.as_deref().and_then(Path::parent) {
            Some(p) => Some(p.to_owned()),
            None => file::save_folder(None, home),
        }
    }

    fn text_rect(&self) -> Option<Rect> {
        self.text.and_then(|t| self.ui.drawn_rect(t))
    }

    fn text_focused(&self) -> bool {
        self.text.is_some() && self.ui.focused() == self.text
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
}

/// A file's name as a tab shows it ("Untitled" for a new text).
fn name_of(path: Option<&Path>) -> String {
    path.and_then(|p| p.file_name()).map_or_else(
        || "Untitled".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The app: its windows and what they share.
pub struct EditorApp {
    windows: Vec<Win>,
    glyphs: SharedGlyphs,
    /// The window that last had the keyboard (files from the shell and Files open
    /// there, as a new tab).
    active: Option<SurfaceId>,
    next_tab: u32,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    loader: Rc<RefCell<IconLoader>>,
    mods: Modifiers,
    home: Option<PathBuf>,
    /// Files to open when started (the command line).
    initial: Vec<PathBuf>,
}

impl EditorApp {
    pub fn new(initial: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            windows: Vec::new(),
            glyphs: Glyphs::shared(),
            active: None,
            next_tab: 1,
            theme: Theme::dark(),
            values: HashMap::new(),
            glass: false,
            blur: false,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            mods: Modifiers::default(),
            home,
            initial,
        }
    }

    pub fn start(&mut self, ctl: &mut Ctl) {
        self.blur = ctl.has_blur();
        self.apply_theme();
        let initial = std::mem::take(&mut self.initial);
        // A file sash-wm kept for the editor can arrive while it connects, before this
        // runs: then it already has its window.
        if initial.is_empty() && self.windows.is_empty() {
            self.open_window(ctl, None);
        }
        for path in initial {
            self.open_path(ctl, path);
        }
    }

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        self.theme = Theme::with(mode, accent);
        self.glass = self.blur && self.value("effects.glass") != "off";
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        let font_changed = font != sash_ui::tree::font_size();
        if font_changed {
            sash_ui::tree::set_font_size(font);
        }
        let tint_changed = sash_ui::theme::apply_transparency(self.value("transparency"));
        for w in &mut self.windows {
            w.ui.set_theme(self.theme);
            w.ui.set_glass(self.glass);
            if tint_changed {
                w.ui.redraw_all();
            }
            w.ed.borrow_mut().theme = self.theme;
            for t in w.tabs.iter().flatten() {
                t.ed.borrow_mut().theme = self.theme;
            }
            if font_changed {
                w.ui.text_changed();
            }
        }
    }

    /// Sets a setting as sash-wm would send it, then its "done" (tests).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
        for i in 0..self.windows.len() {
            self.rebuild(i);
        }
    }

    // ---- Windows and tabs ------------------------------------------------------------

    /// A new window with one tab (an empty text if `file` is None).
    fn open_window(&mut self, ctl: &mut Ctl, file: Option<(PathBuf, String, Stamp)>) -> usize {
        let surface = ctl.create_window(WindowSpec {
            title: "Text Editor".into(),
            app_id: "sash-text-editor".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        });
        let i = self.add_window(surface, file);
        self.active = Some(surface);
        self.sync_title(ctl, i);
        i
    }

    /// A tab's state for `file` (an empty text if None).
    fn new_tab(&mut self, file: Option<(PathBuf, String, Stamp)>) -> Waiting {
        let (path, stamp, doc, lang) = match file {
            Some((path, text, stamp)) => {
                let name = name_of(Some(&path));
                let doc = Doc::from_text(&text);
                let lang = Lang::detect(&name, doc.buf.line(0));
                (Some(path), Some(stamp), doc, lang)
            }
            None => (None, None, Doc::default(), Lang::Plain),
        };
        let words = doc.words();
        let mut ed = Editor::new(doc, Highlighter::new(lang), self.theme, self.glyphs.clone());
        let outline = outline::headings(&mut ed.hl, &ed.doc.buf);
        let id = self.next_tab;
        self.next_tab += 1;
        Waiting {
            id,
            ed: Rc::new(RefCell::new(ed)),
            path,
            stamp,
            words,
            outline,
        }
    }

    /// The window's state (no Wayland; tests call it).
    fn add_window(&mut self, surface: SurfaceId, file: Option<(PathBuf, String, Stamp)>) -> usize {
        let tab = self.new_tab(file);
        let mut ui = Ui::new(
            Node::stack().align(Align::Start).named("Text Editor"),
            self.theme,
            Surface::Chrome,
        );
        ui.set_glass(self.glass);
        let win = Win {
            surface,
            ui,
            tab_id: tab.id,
            ed: tab.ed,
            path: tab.path,
            stamp: tab.stamp,
            outline: tab.outline,
            tabs: vec![None],
            cur: 0,
            // The design shows the sidebar (PROPOSAL: shown in a new window).
            sidebar: Sidebar::new(),
            expanded: HashSet::new(),
            listings: HashMap::new(),
            root: None,
            tree_first: 0,
            outline_first: 0,
            side_go: [Go::Keep; 2],
            tree_area: None,
            outline_area: None,
            minimap: None,
            side_first: None,
            shown_heading: None,
            shown_outline: Vec::new(),
            pointer: (-1.0, -1.0),
            minimap_drag: false,
            side_rows: [(0, 0); 2],
            tab_first: None,
            tab_at: None,
            hover_tab: None,
            bar_items: Vec::new(),
            moved: Vec::new(),
            menu_node: None,
            menu_first: None,
            title_sent: String::new(),
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            scale: 1.0,
            look: WindowLook {
                maximized: false,
                fullscreen: false,
                focused: true,
                bar_buttons: None,
            },
            text: None,
            find_field: None,
            replace_field: None,
            ask_field: None,
            status_left: None,
            status_count: None,
            find_count: None,
            targets: Vec::new(),
            find: None,
            ask: None,
            menu: false,
            drag: None,
            clicks: None,
            words: tab.words,
            title_shown: String::new(),
            modified_shown: false,
            configured: false,
            status_shown: Vec::new(),
        };
        self.windows.push(win);
        let i = self.windows.len() - 1;
        self.rebuild(i);
        if let Some(t) = self.windows[i].text {
            self.windows[i].ui.focus_quietly(Some(t));
        }
        i
    }

    fn index(&self, surface: SurfaceId) -> Option<usize> {
        self.windows.iter().position(|w| w.surface == surface)
    }

    /// Shows tab `k` of window `i`.
    fn switch_tab(&mut self, i: usize, k: usize) {
        let w = &mut self.windows[i];
        // A question is about the shown tab: no other tab shows until it is answered.
        if k == w.cur || k >= w.tabs.len() || w.ask.is_some() {
            return;
        }
        let Some(next) = w.tabs[k].take() else {
            return;
        };
        {
            let mut ed = w.ed.borrow_mut();
            ed.matches.clear();
            ed.current = None;
        }
        let shown = Waiting {
            id: w.tab_id,
            ed: std::mem::replace(&mut w.ed, next.ed),
            path: std::mem::replace(&mut w.path, next.path),
            stamp: std::mem::replace(&mut w.stamp, next.stamp),
            words: std::mem::replace(&mut w.words, next.words),
            outline: std::mem::replace(&mut w.outline, next.outline),
        };
        w.tab_id = next.id;
        w.tabs[w.cur] = Some(shown);
        w.tab_first = None;
        w.cur = k;
        w.drag = None;
        w.clicks = None;
        w.ed.borrow_mut().focused = w.look.focused;
        if w.find.is_some() {
            self.refind(i, false);
        }
        self.rebuild(i);
        self.sync_text_size(i);
        let w = &mut self.windows[i];
        w.ui.set_focus(w.text);
        self.repaint_all(i);
    }

    /// A new tab after the shown one in window `i`, shown.
    fn add_tab(&mut self, i: usize, file: Option<(PathBuf, String, Stamp)>) {
        if self.windows[i].ask.is_some() {
            return;
        }
        let tab = self.new_tab(file);
        let w = &mut self.windows[i];
        let k = w.cur + 1;
        w.tabs.insert(k, Some(tab));
        self.switch_tab(i, k);
    }

    /// The next (or previous) tab, around the ends.
    fn step_tab(&mut self, i: usize, forward: bool) {
        let n = self.windows[i].tabs.len();
        if n > 1 && self.windows[i].ask.is_none() {
            let cur = self.windows[i].cur;
            let k = if forward {
                (cur + 1) % n
            } else {
                (cur + n - 1) % n
            };
            self.switch_tab(i, k);
        }
    }

    /// A tab's close button: closes that tab (asking first when it has changes, shown
    /// for the question); closing another tab keeps the shown one shown.
    fn close_tab_by_id(&mut self, ctl: &mut Ctl, i: usize, id: u32) {
        let w = &self.windows[i];
        if w.ask.is_some() {
            return;
        }
        let Some(k) = (0..w.tabs.len()).find(|&k| match &w.tabs[k] {
            Some(t) => t.id == id,
            None => w.tab_id == id,
        }) else {
            return;
        };
        let shown = w.tab_id;
        let modified = match &w.tabs[k] {
            Some(t) => t.ed.borrow().doc.modified(),
            None => w.ed.borrow().doc.modified(),
        };
        self.windows[i].hover_tab = None;
        self.switch_tab(i, k);
        if modified || shown == id {
            self.request_close_tab(ctl, i);
            return;
        }
        let surface = self.windows[i].surface;
        if !self.discard_tab(ctl, i)
            && let Some(i) = self.index(surface)
        {
            let w = &self.windows[i];
            if let Some(k) =
                (0..w.tabs.len()).find(|&k| matches!(&w.tabs[k], Some(t) if t.id == shown))
            {
                self.switch_tab(i, k);
            }
        }
    }

    /// Follows the pointer over the tabs: the tab under it shows its close button.
    fn hover_tabs(&mut self, i: usize, at: Option<(f64, f64)>) {
        let w = &mut self.windows[i];
        let hit = at
            .and_then(|(x, y)| w.ui.hit(x, y))
            .and_then(|h| w.target(h));
        let hover = match hit {
            Some(Target::Tab(id) | Target::CloseTab(id)) => Some(id),
            _ => None,
        };
        if hover != w.hover_tab {
            w.hover_tab = hover;
            self.rebuild(i);
        }
    }

    /// Where the tab with `path` is: (window, slot).
    fn find_tab(&self, path: &Path) -> Option<(usize, usize)> {
        self.windows.iter().enumerate().find_map(|(i, w)| {
            (0..w.tabs.len())
                .find(|&k| match &w.tabs[k] {
                    Some(t) => t.path.as_deref() == Some(path),
                    None => w.path.as_deref() == Some(path),
                })
                .map(|k| (i, k))
        })
    }

    /// The window files open in: the one that last had the keyboard.
    fn target_window(&self) -> Option<usize> {
        self.active
            .and_then(|s| self.index(s))
            .or_else(|| self.windows.len().checked_sub(1))
    }

    /// Opens `path`: shows the tab that has it already, or puts it in the shown tab
    /// when that is an untouched empty text, or in a new tab of the window that last
    /// had the keyboard (PROPOSAL); a file that cannot be opened says why.
    fn open_path(&mut self, ctl: &mut Ctl, path: PathBuf) {
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map(|d| d.join(&path))
                .unwrap_or(path)
        };
        // A file asked for from outside wins over a question in the window it goes to
        // (as Cancel: a close waiting for the answer is called off).
        let cancel = |app: &mut Self, i: usize| {
            if app.windows[i].ask.take().is_some() {
                app.rebuild(i);
            }
        };
        if let Some((i, k)) = self.find_tab(&path) {
            cancel(self, i);
            self.switch_tab(i, k);
            self.flush(ctl, i);
            return;
        }
        if let Some(i) = self.target_window() {
            cancel(self, i);
        }
        let name = name_of(Some(&path));
        match file::load(&path) {
            Ok(loaded) => {
                let file = (path, loaded.text, loaded.stamp);
                match self.target_window() {
                    Some(i) => {
                        let empty = {
                            let w = &self.windows[i];
                            let ed = w.ed.borrow();
                            w.path.is_none() && !ed.doc.modified() && ed.doc.buf.bytes() == 0
                        };
                        if empty {
                            self.load_into(i, file);
                        } else {
                            self.add_tab(i, Some(file));
                        }
                        self.flush(ctl, i);
                    }
                    None => {
                        self.open_window(ctl, Some(file));
                    }
                }
            }
            Err(e) => {
                let message = format!("{name} {}.", e.reason());
                let i = match self.target_window() {
                    Some(i) => i,
                    None => self.open_window(ctl, None),
                };
                self.ask(i, Ask::Message(message));
                self.flush(ctl, i);
            }
        }
    }

    /// Opens `path` with the caret at a line and a column (characters), both from 1; 0:
    /// not said. Past the end is the end.
    fn open_at(&mut self, ctl: &mut Ctl, path: PathBuf, (line, column): (u32, u32)) {
        self.open_path(ctl, path.clone());
        let Some((i, _)) = self.find_tab(&path).filter(|_| line > 0) else {
            return;
        };
        {
            let doc = &mut self.windows[i].ed.borrow_mut().doc;
            let end = doc.buf.clamp(Pos::new(line as usize - 1, usize::MAX));
            let before = column.saturating_sub(1) as usize;
            let text = doc.buf.line(end.line);
            let col = text.char_indices().nth(before).map_or(text.len(), |c| c.0);
            doc.set_caret(Pos::new(end.line, col), false);
        }
        self.after_change(i, false);
        self.flush(ctl, i);
    }

    /// Puts a file in the shown tab of window `i` (it was an empty text).
    fn load_into(&mut self, i: usize, (path, text, stamp): (PathBuf, String, Stamp)) {
        let name = name_of(Some(&path));
        let doc = Doc::from_text(&text);
        let lang = Lang::detect(&name, doc.buf.line(0));
        let w = &mut self.windows[i];
        w.words = doc.words();
        {
            let mut ed = w.ed.borrow_mut();
            ed.doc = doc;
            ed.hl = Highlighter::new(lang);
            ed.scroll_x = 0.0;
            ed.scroll_y = 0.0;
            ed.matches.clear();
            ed.current = None;
            let ed = &mut *ed;
            w.outline = outline::headings(&mut ed.hl, &ed.doc.buf);
        }
        w.path = Some(path);
        w.stamp = Some(stamp);
        self.rebuild(i);
        self.repaint_all(i);
    }

    fn close_window(&mut self, ctl: &mut Ctl, i: usize) {
        let w = self.windows.remove(i);
        ctl.destroy(w.surface);
        if self.active == Some(w.surface) {
            self.active = None;
        }
        if self.windows.is_empty() {
            ctl.quit();
        }
    }

    /// Closes the shown tab without asking; the last tab closes the window. True when
    /// the window closed.
    fn discard_tab(&mut self, ctl: &mut Ctl, i: usize) -> bool {
        if self.windows[i].tabs.len() == 1 {
            self.close_window(ctl, i);
            return true;
        }
        let w = &mut self.windows[i];
        let gone = w.cur;
        let next = if gone + 1 < w.tabs.len() {
            gone + 1
        } else {
            gone - 1
        };
        self.switch_tab(i, next);
        let w = &mut self.windows[i];
        w.tabs.remove(gone);
        if w.cur > gone {
            w.cur -= 1;
        }
        self.rebuild(i);
        false
    }

    /// Closing the shown tab (Ctrl+W, the menu): asks first when it has unsaved
    /// changes.
    fn request_close_tab(&mut self, ctl: &mut Ctl, i: usize) {
        if self.windows[i].ed.borrow().doc.modified() {
            self.ask(i, Ask::Unsaved(After::CloseTab));
        } else {
            self.discard_tab(ctl, i);
        }
    }

    /// Closing the window (its button, Shift+Ctrl+W, the compositor): each tab with
    /// unsaved changes asks in turn; Cancel stops the whole close.
    fn request_close_window(&mut self, ctl: &mut Ctl, i: usize) {
        match self.windows[i].first_unsaved() {
            Some(k) => {
                self.switch_tab(i, k);
                self.ask(i, Ask::Unsaved(After::CloseWindow));
            }
            None => self.close_window(ctl, i),
        }
    }

    /// After a tab was saved or let go on the way to `after`.
    fn finish(&mut self, ctl: &mut Ctl, i: usize, after: After) {
        let surface = self.windows[i].surface;
        match after {
            After::Nothing => {}
            After::CloseTab => {
                self.discard_tab(ctl, i);
            }
            After::CloseWindow => {
                if !self.discard_tab(ctl, i)
                    && let Some(i) = self.index(surface)
                {
                    self.request_close_window(ctl, i);
                }
            }
        }
    }

    /// The window's title follows the shown tab.
    fn sync_title(&mut self, ctl: &mut Ctl, i: usize) {
        let w = &mut self.windows[i];
        let title = format!("{} – Text Editor", w.name());
        if title != w.title_sent {
            ctl.set_title(w.surface, &title);
            w.title_sent = title;
        }
    }

    fn apply_blur(&mut self, ctl: &mut Ctl, i: usize) {
        if !ctl.has_blur() {
            return;
        }
        let w = &self.windows[i];
        // sash_blur_v1 is in logical pixels.
        let region = self
            .glass
            .then(|| (Rect::new(0, 0, w.size.0, w.size.1), WINDOW_RADIUS));
        ctl.set_blur(w.surface, region);
    }

    // ---- Building --------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn rebuild(&mut self, i: usize) {
        let w = &mut self.windows[i];
        w.sidebar
            .set_fits(Sidebar::fits(w.size.0, SIDEBAR + 1, TEXT_MIN));
        w.ui.begin_batch();
        let focused_target = w.ui.focused().and_then(|f| w.target(f));
        let text_focused = w.text_focused();
        let root = w.ui.root();
        let children =
            w.ui.tree()
                .get(root)
                .map(|n| n.children().to_vec())
                .unwrap_or_default();
        for c in children {
            w.ui.remove(c);
        }
        w.targets.clear();
        w.find_field = None;
        w.replace_field = None;
        w.ask_field = None;
        w.find_count = None;
        w.tree_area = None;
        w.outline_area = None;
        w.minimap = None;
        w.side_first = None;
        w.menu_node = None;
        w.menu_first = None;
        let page = w.ui.add(
            root,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let bar = self.build_bar(i, page);
        let w = &mut self.windows[i];
        // The text, and the sidebar over it when a narrow window shows it there.
        let area = w.ui.add(
            page,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        let middle =
            w.ui.add(area, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        let docked = w.sidebar.docked();
        if docked {
            self.build_sidebar(i, middle);
        }
        let w = &mut self.windows[i];
        if docked {
            w.ui.add(middle, vertical_hairline());
        }
        let body = w.ui.add(
            middle,
            Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let base = w.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        let painter = Rc::new(TextPainter(w.ed.clone()));
        let text = w.ui.add(
            base,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .radius(0.0)
                .editable("Text")
                .painter(painter),
        );
        w.text = Some(text);
        let body_width = w.size.0 - if w.sidebar.docked() { SIDEBAR + 1 } else { 0 };
        if body_width - crate::view::MINIMAP >= MINIMAP_MIN_TEXT {
            w.ui.add(base, vertical_hairline());
            let minimap = w.ui.add(
                base,
                Node::column()
                    .width(Size::Fixed(crate::view::MINIMAP - 1))
                    .height(Size::Flex(1))
                    .named("Minimap")
                    .painter(Rc::new(MinimapPainter(w.ed.clone()))),
            );
            w.minimap = Some(minimap);
        }
        if w.find.is_some() {
            self.build_find(i, body);
        }
        if self.windows[i].ask.is_some() {
            self.build_ask(i, body);
        }
        if self.windows[i].sidebar.mode() == SidebarMode::Over {
            let w = &mut self.windows[i];
            // The text waits under it: a press there closes it.
            w.ui.set_inert(middle, true);
            let over = w.ui.add(
                area,
                Node::row()
                    .width(Size::Fixed(SIDEBAR + 1))
                    .height(Size::Flex(1))
                    .fill(Paint::Popover)
                    .radius(0.0),
            );
            self.build_sidebar(i, over);
            let w = &mut self.windows[i];
            w.ui.add(over, vertical_hairline());
        }
        let w = &mut self.windows[i];
        w.ui.add(page, hairline());
        self.build_status(i, page);
        // Laid out now: the bar's places, and the menu's under its button.
        let w = &mut self.windows[i];
        w.ui.end_batch();
        w.bar_items = bar.items(&w.ui, Place::of(&w.look), w.menu);
        w.ui.begin_batch();
        if w.menu {
            w.ui.set_inert(page, true);
            let layer = w.ui.add(
                root,
                Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .align(Align::Start),
            );
            self.build_menu(i, layer);
        }
        let w = &mut self.windows[i];
        // Focus back where it was: the text, or the same control.
        let want = if w.ask.is_some() {
            w.ask_field
                .or_else(|| w.node_of(&Target::Answer(Answer::Cancel)))
                .or_else(|| w.node_of(&Target::Answer(Answer::Ok)))
        } else if text_focused || focused_target.is_none() {
            w.text
        } else {
            focused_target
                .as_ref()
                .and_then(|t| match t {
                    Target::FindField => w.find_field,
                    Target::ReplaceField => w.replace_field,
                    // A tab that is now shown: its node is new.
                    Target::Tab(_) => w.node_of(&Target::Tab(w.tab_id)),
                    t => w.node_of(t),
                })
                .or(if w.menu { w.menu_first } else { w.text })
        };
        w.ui.refocus(want);
        w.title_shown = w.name();
        w.modified_shown = w.ed.borrow().doc.modified();
        w.shown_outline = w.outline.clone();
        w.shown_heading = outline::current(&w.outline, w.ed.borrow().doc.sel.caret.line);
        w.ui.end_batch();
        self.update_status(i);
    }

    /// The window's bar (docs/design.md, "WINDOW BAR"; design 15): the tabs and New tab;
    /// Find, the sidebar's toggle and the menu.
    fn build_bar(&mut self, i: usize, page: NodeId) -> Built<Target> {
        let w = &mut self.windows[i];
        let tabs = w.tab_list();
        let shown = tabs.iter().position(|t| t.3).unwrap_or(0);
        let tab = |(id, name, unsaved, _): (u32, String, bool, bool)| Tab {
            name: ClientText::from(name.as_str()).into(),
            action: Target::Tab(id),
            close: Target::CloseTab(id),
            unsaved,
            pointed: w.hover_tab == Some(id),
            mark: None,
        };
        let tabs = tabs.into_iter().map(tab).collect();
        let find = Button::glyph(Symbol::Search, "Find", Target::Find);
        let side = window_bar::sidebar_button(&w.sidebar, Target::Sidebar);
        let bar = Bar {
            from: 0,
            left: vec![
                Thing::Tabs(tabs, shown, w.tab_first),
                Thing::Button(
                    Button::glyph(Symbol::Plus, "New tab", Target::NewTab).keys("Ctrl+T"),
                ),
            ],
            middle: None,
            right: vec![
                Thing::Button(find.on(w.find.is_some()).keys("Ctrl+F")),
                Thing::Button(side),
            ],
            menu: Target::Menu,
            has_menu: true,
            menu_open: w.menu,
        };
        let place = Place::of(&w.look);
        w.ui.set_clear_top(place.clear_top());
        let mut built = window_bar::add(&mut w.ui, page, &self.loader, &bar, place);
        w.targets.extend(built.controls.iter().cloned());
        w.moved = std::mem::take(&mut built.moved);
        let all: Vec<u32> = w.tab_list().iter().map(|t| t.0).collect();
        let hidden = w.moved.iter().any(|r| matches!(r.action, Target::Tab(_)));
        let first = built.controls.iter().find_map(|(_, t)| match t {
            Target::Tab(id) => all.iter().position(|x| x == id),
            _ => None,
        });
        w.tab_at = first.filter(|_| hidden);
        built
    }

    /// The sidebar (X2): "Folder" and the tree of the shown file's folder, "Outline"
    /// and its headings. Each section shows the rows that fit and scrolls with the
    /// wheel; when both do not fit, the outline gets at least half (PROPOSAL).
    fn build_sidebar(&mut self, i: usize, parent: NodeId) {
        let icons = [
            self.symbol(Symbol::ChevronRight),
            self.symbol(Symbol::ChevronDown),
            self.symbol(Symbol::Folder),
            self.symbol(Symbol::FileText),
        ];
        let home = self.home.clone();
        let w = &mut self.windows[i];
        // The tree's rows.
        let root = w.tree_root(home.as_deref());
        if root != w.root {
            if let Some(r) = &root {
                w.expanded.insert(r.clone());
            }
            w.root = root.clone();
            w.tree_first = 0;
            w.side_go[0] = Go::Jump;
        }
        let mut rows: Vec<(usize, FolderEntry)> = Vec::new();
        if let Some(root) = &root {
            let entry = FolderEntry {
                path: root.clone(),
                name: name_of(Some(root)),
                dir: true,
            };
            tree_rows(&mut w.listings, &w.expanded, entry, 0, &mut rows);
        }
        let outline = w.outline.clone();
        let heading = outline::current(&outline, w.ed.borrow().doc.sel.caret.line);
        // How many rows each section shows.
        let height = w.size.1 - BAR - STATUS - 1 - SIDE_PAD.0 - SIDE_PAD.2;
        let headers = FOLDER_HEADER
            + if outline.is_empty() {
                0
            } else {
                OUTLINE_HEADER
            };
        let fit = ((height - headers) / ROW).max(0) as usize;
        let (tree_rows_shown, outline_rows) = if rows.len() + outline.len() <= fit {
            (rows.len(), outline.len())
        } else {
            let o = outline
                .len()
                .min((fit / 2).max(fit.saturating_sub(rows.len())));
            (fit - o, o)
        };
        w.tree_first = w.tree_first.min(rows.len().saturating_sub(tree_rows_shown));
        w.outline_first = w
            .outline_first
            .min(outline.len().saturating_sub(outline_rows));
        w.side_rows = [(tree_rows_shown, rows.len()), (outline_rows, outline.len())];
        let side = w.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(SIDE_PAD.0, SIDE_PAD.1, SIDE_PAD.2, SIDE_PAD.3))
                .named("Sidebar"),
        );
        let inner = SIDEBAR - SIDE_PAD.1 - SIDE_PAD.3;
        let header = |w: &mut Win, text: &'static str, top: i32| {
            let row = w.ui.add(
                side,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(insets(top, 10, 6, 10)),
            );
            w.ui.add(
                row,
                Node::label(text)
                    .text_style(TextStyle::new(13.0, 600))
                    .level(TextLevel::Tertiary),
            );
        };
        header(w, "Folder", 8);
        let area = w.ui.add(
            side,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(tree_rows_shown as i32 * ROW))
                .scrolls(TREE)
                .named("Folder")
                .group(),
        );
        w.tree_area = Some(area);
        let open = w.path.clone();
        let (built, before) = w.ui.place_rows(
            TREE,
            rows.iter().map(|_| ROW),
            rows.len().saturating_sub(tree_rows_shown),
            tree_rows_shown as i32 * ROW,
            w.tree_first,
            std::mem::take(&mut w.side_go[0]),
        );
        if before > 0 {
            w.ui.add(area, Node::row().height(Size::Fixed(before)));
        }
        for (depth, entry) in rows.into_iter().skip(built.start).take(built.len()) {
            let current = !entry.dir && open.as_deref() == Some(entry.path.as_path());
            let left = 5 + depth as i32 * TREE_STEP;
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .radius(RADIUS)
                .padding(insets(0, 10, 0, left))
                .spacing(8)
                .align(Align::Center)
                .pressable(ClientText::from(entry.name.as_str()));
            if current {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            if entry.dir {
                node = node.checked(w.expanded.contains(&entry.path));
            }
            let row = w.ui.add(area, node);
            let level = if current {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            let slot = w.ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(CHEVRON))
                    .height(Size::Fixed(CHEVRON))
                    .align(Align::Center),
            );
            if entry.dir {
                let chevron = if w.expanded.contains(&entry.path) {
                    icons[1].clone()
                } else {
                    icons[0].clone()
                };
                w.ui.add(slot, Node::icon(chevron).icon_size(CHEVRON).level(level));
            }
            let glyph = if entry.dir {
                icons[2].clone()
            } else {
                icons[3].clone()
            };
            w.ui.add(row, Node::icon(glyph).icon_size(ROW_GLYPH).level(level));
            let label_width = (inner - left - 10 - CHEVRON - 8 - ROW_GLYPH - 8).max(13);
            w.ui.add(
                row,
                Node::label(ClientText::from(entry.name.as_str()))
                    .text_style(TextStyle::new(13.0, 500))
                    .level(level)
                    .width(Size::Fixed(label_width)),
            );
            if w.side_first.is_none() {
                w.side_first = Some(row);
            }
            w.targets.push((row, Target::Entry(entry.path)));
        }
        if !outline.is_empty() {
            header(w, "Outline", 16);
            let area = w.ui.add(
                side,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(outline_rows as i32 * ROW))
                    .scrolls(OUTLINE)
                    .named("Outline")
                    .group(),
            );
            w.outline_area = Some(area);
            let (built, before) = w.ui.place_rows(
                OUTLINE,
                outline.iter().map(|_| ROW),
                outline.len().saturating_sub(outline_rows),
                outline_rows as i32 * ROW,
                w.outline_first,
                std::mem::take(&mut w.side_go[1]),
            );
            if before > 0 {
                w.ui.add(area, Node::row().height(Size::Fixed(before)));
            }
            for (k, h) in outline
                .iter()
                .enumerate()
                .skip(built.start)
                .take(built.len())
            {
                let current = heading == Some(k);
                let left = 10 + (i32::from(h.level) - 1) * OUTLINE_STEP;
                let row = w.ui.add(
                    area,
                    Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(ROW))
                        .padding(insets(0, 0, 0, left))
                        .spacing(10)
                        .align(Align::Center)
                        .pressable(ClientText::from(h.text.as_str()))
                        .checked(current),
                );
                let mut bar = Node::stack()
                    .width(Size::Fixed(OUTLINE_BAR.0))
                    .height(Size::Fixed(OUTLINE_BAR.1))
                    .radius(2.0);
                if current {
                    bar = bar.fill(Paint::Accent);
                }
                w.ui.add(row, bar);
                let (weight, level) = if current {
                    (600, TextLevel::Primary)
                } else {
                    (400, TextLevel::Secondary)
                };
                w.ui.add(
                    row,
                    Node::label(ClientText::from(h.text.as_str()))
                        .text_style(TextStyle::new(13.0, weight))
                        .level(level)
                        .width(Size::Fixed((inner - left - OUTLINE_BAR.0 - 10).max(13))),
                );
                if w.side_first.is_none() {
                    w.side_first = Some(row);
                }
                w.targets.push((row, Target::Heading(h.line)));
            }
        }
    }

    fn build_find(&mut self, i: usize, body: NodeId) {
        let icons = [
            self.symbol(Symbol::Search),
            self.symbol(Symbol::ChevronUp),
            self.symbol(Symbol::ChevronDown),
        ];
        let w = &mut self.windows[i];
        let find = w.find.clone().unwrap_or_default();
        let field_width = (w.size.0 - FIND_REST).clamp(FIND_FIELD_MIN, FIND_FIELD);
        let place = w.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(13, 21, 13, 21))
                .align(Align::End),
        );
        let bar = w.ui.add(
            place,
            Node::column()
                .fill(Paint::Surface(Surface::Raised))
                .radius(13.0)
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .padding(insets(0, 8, 0, 13)),
        );
        let row = w.ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(FIND_HEIGHT))
                .spacing(5)
                .align(Align::Center),
        );
        w.ui.add(
            row,
            Node::icon(icons[0].clone())
                .icon_size(15)
                .level(TextLevel::Secondary),
        );
        let field = w.ui.add(
            row,
            Node::text_field("Find", None)
                .small()
                .width(Size::Fixed(field_width))
                .named("Find"),
        );
        w.ui.set_field_text(field, &find.query);
        w.find_field = Some(field);
        w.targets.push((field, Target::FindField));
        let count =
            w.ui.add(row, Node::label(String::new()).level(TextLevel::Secondary));
        w.find_count = Some(count);
        w.ui.add(
            row,
            Node::row()
                .width(Size::Fixed(1))
                .height(Size::Fixed(21))
                .fill(Paint::Hairline),
        );
        for (icon, name, target) in [
            (icons[1].clone(), "Previous match", Target::FindPrev),
            (icons[2].clone(), "Next match", Target::FindNext),
        ] {
            let b = w.ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(SMALL_BUTTON))
                    .height(Size::Fixed(SMALL_BUTTON))
                    .radius(SMALL_RADIUS)
                    .align(Align::Center)
                    .pressable(name),
            );
            w.ui.add(
                b,
                Node::icon(icon).icon_size(15).level(TextLevel::Secondary),
            );
            w.targets.push((b, target));
        }
        small_text_button(
            w,
            row,
            "Replace",
            Target::ReplaceRow,
            find.replace.is_some(),
        );
        if let Some(replacement) = &find.replace {
            let row = w.ui.add(
                bar,
                Node::row()
                    .height(Size::Fixed(FIND_HEIGHT))
                    .spacing(5)
                    .align(Align::Center)
                    .padding(insets(0, 0, 0, 20)),
            );
            let field = w.ui.add(
                row,
                Node::text_field("Replace with", None)
                    .small()
                    .width(Size::Fixed(field_width))
                    .named("Replace with"),
            );
            w.ui.set_field_text(field, replacement);
            w.replace_field = Some(field);
            w.targets.push((field, Target::ReplaceField));
            small_text_button(w, row, "Replace", Target::ReplaceOne, false);
            small_text_button(w, row, "All", Target::ReplaceAll, false);
        }
    }

    /// The menu behind the three dots.
    fn build_menu(&mut self, i: usize, layer: NodeId) {
        let w = &mut self.windows[i];
        let row = |item: Item| {
            let row = Row::new(item.label(), Target::Item(item)).keys(item.keys());
            Entry::Row(match item.symbol() {
                Some(symbol) => row.glyph(symbol),
                None => row,
            })
        };
        let new_tab = Row::new("New tab", Target::NewTab).keys("Ctrl+T");
        // The sidebar's toggle is always in the bar (design 15), or among what did not fit.
        let own = vec![
            Entry::Row(new_tab.glyph(Symbol::Plus)),
            row(Item::NewWindow),
            row(Item::Open),
            Entry::Divider,
            row(Item::Save),
            row(Item::SaveAs),
            Entry::Divider,
            row(Item::CloseTab),
            row(Item::CloseWindow),
        ];
        let entries = window_bar::entries(&w.moved, own);
        let anchor = w
            .node_of(&Target::Menu)
            .and_then(|n| w.ui.tree().get(n))
            .map(|n| n.rect())
            .unwrap_or_default();
        let (menu, rows) = window_bar::add_menu(
            &mut w.ui,
            layer,
            anchor,
            false,
            "Menu",
            &entries,
            &self.loader,
        );
        w.menu_node = Some(menu);
        w.menu_first = rows.first().map(|r| r.0);
        // Before the bar's: a row does what a control in the bar does too.
        w.targets.splice(0..0, rows);
    }

    fn build_ask(&mut self, i: usize, body: NodeId) {
        let w = &mut self.windows[i];
        let Some(ask) = w.ask.clone() else {
            return;
        };
        let name = w.name();
        let (title, detail, field, answers): Question = match &ask {
            Ask::Unsaved(_) => (
                format!("Save changes to {name}?"),
                Some("Your changes are lost if you don't save them.".to_owned()),
                None,
                vec![
                    (Answer::DontSave, "Don't save"),
                    (Answer::Cancel, "Cancel"),
                    (Answer::Save, "Save"),
                ],
            ),
            Ask::ChangedOnDisk(_) => (
                format!("{name} changed on disk since it was opened."),
                Some("Saving replaces what is on disk with this text.".to_owned()),
                None,
                vec![
                    (Answer::Cancel, "Cancel"),
                    (Answer::SaveOver, "Save over it"),
                ],
            ),
            Ask::SaveAs(_) => (
                "Save as".to_owned(),
                Some("A name in the folder shown, or a whole path.".to_owned()),
                Some(match &w.path {
                    Some(_) => name.clone(),
                    None => "Untitled.txt".to_owned(),
                }),
                vec![(Answer::Cancel, "Cancel"), (Answer::Confirm, "Save")],
            ),
            Ask::Replace(path, _) => (
                format!(
                    "{} already exists. Replace it?",
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
                None,
                None,
                vec![(Answer::Cancel, "Cancel"), (Answer::Replace, "Replace")],
            ),
            Ask::Open => (
                "Open a file".to_owned(),
                Some("A name in the folder shown, or a whole path.".to_owned()),
                Some(String::new()),
                vec![(Answer::Cancel, "Cancel"), (Answer::Confirm, "Open")],
            ),
            Ask::Message(text) => (text.clone(), None, None, vec![(Answer::Ok, "OK")]),
        };
        let folder = file::save_folder(w.path.as_deref(), self.home.as_deref())
            .map(|p| p.to_string_lossy().into_owned());
        let place = w.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(55, 21, 21, 21))
                .align(Align::Center)
                // A short window scrolls the question (the focus brings its field and
                // buttons into view).
                .scrolls("editor.question"),
        );
        let card = w.ui.add(
            place,
            Node::column()
                .width(Size::Fixed(ASK_WIDTH))
                .fill(Paint::Surface(Surface::Raised))
                .radius(13.0)
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .padding(insets(21, 21, 21, 21))
                .spacing(13)
                .named("Question"),
        );
        w.ui.add(
            card,
            Node::label(title).text_style(TextStyle::new(15.0, 600)),
        );
        if let Some(detail) = detail {
            w.ui.add(card, Node::label(detail).level(TextLevel::Secondary));
        }
        if let Some(text) = field {
            if let Some(folder) = folder {
                w.ui.add(card, Node::label(folder).level(TextLevel::Secondary));
            }
            let f = w.ui.add(
                card,
                Node::text_field("Name", None)
                    .width(Size::Flex(1))
                    .named("Name"),
            );
            w.ui.set_field_text(f, &text);
            w.ask_field = Some(f);
            w.targets.push((f, Target::AskField));
        }
        let row = w.ui.add(card, Node::row().width(Size::Flex(1)).spacing(8));
        w.ui.add(row, Node::spacer());
        let last = answers.len() - 1;
        for (k, (answer, label)) in answers.into_iter().enumerate() {
            let mut node = Node::button(label);
            if k == last {
                node = node.accent();
            }
            let b = w.ui.add(row, node);
            w.targets.push((b, Target::Answer(answer)));
        }
    }

    fn build_status(&mut self, i: usize, root: NodeId) {
        let w = &mut self.windows[i];
        let ed = w.ed.borrow();
        let lang = ed.hl.lang.name();
        let ending = ed.doc.buf.ending.name();
        let indent = ed.doc.indent.name();
        drop(ed);
        let row = w.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(STATUS))
                .padding(insets(0, 21, 0, 21))
                .spacing(21)
                .align(Align::Center),
        );
        let left =
            w.ui.add(row, Node::label(String::new()).level(TextLevel::Secondary));
        let count =
            w.ui.add(row, Node::label(String::new()).level(TextLevel::Secondary));
        w.status_left = Some(left);
        w.status_count = Some(count);
        w.ui.add(row, Node::spacer());
        for text in [
            lang.to_owned(),
            "UTF-8".to_owned(),
            ending.to_owned(),
            indent,
        ] {
            w.ui.add(row, Node::label(text).level(TextLevel::Secondary));
        }
    }

    /// The status bar's place and count, the find count, and the tab when the name or
    /// the unsaved state changed.
    fn update_status(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let ed = w.ed.borrow();
        let caret = ed.doc.sel.caret;
        let col = buffer::cells_before(ed.doc.buf.line(caret.line), caret.col, ed.doc.tab()) + 1;
        let place = format!("Ln {}, Col {col}", caret.line + 1);
        let count = if ed.doc.sel.is_empty() {
            let n = w.words;
            if n == 1 {
                "1 word".to_owned()
            } else {
                format!("{n} words")
            }
        } else {
            let n = ed.doc.selected().chars().count();
            format!("{n} selected")
        };
        let found = w.find.as_ref().map(|f| {
            if f.query.is_empty() {
                String::new()
            } else if ed.matches.is_empty() {
                "No results".to_owned()
            } else {
                let total = if ed.matches.len() >= find::MAX_MATCHES {
                    format!("{}+", find::MAX_MATCHES)
                } else {
                    ed.matches.len().to_string()
                };
                match ed.current {
                    Some(k) => format!("{} of {total}", k + 1),
                    None => total,
                }
            }
        });
        let modified = ed.doc.modified();
        drop(ed);
        w.status_shown = [Some(place.clone()), Some(count.clone()), found.clone()]
            .into_iter()
            .flatten()
            .collect();
        if let Some(n) = w.status_left {
            w.ui.set_text(n, place);
        }
        if let Some(n) = w.status_count {
            w.ui.set_text(n, count);
        }
        if let (Some(n), Some(found)) = (w.find_count, found) {
            w.ui.set_text(n, found);
        }
        let outline_moved = w.sidebar.shown()
            && (w.outline != w.shown_outline
                || outline::current(&w.outline, caret.line) != w.shown_heading);
        if modified != w.modified_shown || w.name() != w.title_shown || outline_moved {
            self.rebuild(i);
        }
    }

    // ---- Changes ---------------------------------------------------------------------

    /// After the text or the selection changed: highlighting from `line`, the find
    /// matches, the view kept on the caret, the status bar, and a repaint.
    fn after_change(&mut self, i: usize, edited: bool) {
        let w = &mut self.windows[i];
        {
            let mut ed = w.ed.borrow_mut();
            if edited {
                let line = ed.doc.first_changed_line();
                ed.changed(line);
                if ed.doc.buf.bytes() <= LIVE_WORDS {
                    w.words = ed.doc.words();
                }
                if ed.doc.buf.bytes() <= LIVE_OUTLINE {
                    let ed = &mut *ed;
                    w.outline = outline::headings(&mut ed.hl, &ed.doc.buf);
                }
            }
            ed.reveal_caret();
        }
        if edited && w.find.is_some() {
            self.refind(i, false);
        }
        self.repaint_all(i);
        self.update_status(i);
    }

    fn repaint_text(&mut self, i: usize) {
        self.repaint_all(i);
    }

    /// The text and the minimap are drawn again.
    fn repaint_all(&mut self, i: usize) {
        let w = &mut self.windows[i];
        if let Some(r) = w.text_rect() {
            w.ui.repaint(r);
        }
        if let Some(r) = w.minimap_rect() {
            w.ui.repaint(r);
        }
    }

    /// The sidebar's toggle, its menu row and Ctrl+B: hides or shows it (the user's
    /// choice), or in a narrow window shows it over the text (the focus on its first
    /// row) or closes it (the focus back in the text).
    fn toggle_sidebar(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let was_over = w.sidebar.mode() == SidebarMode::Over;
        w.sidebar.toggle();
        w.menu = false;
        if w.sidebar.shown() && !was_over {
            // Shown again: the folders are read again.
            w.listings.clear();
        }
        self.rebuild(i);
        let w = &mut self.windows[i];
        if w.sidebar.mode() == SidebarMode::Over {
            w.ui.set_focus(w.side_first);
        } else if was_over {
            w.ui.set_focus(w.text);
        }
        self.sync_text_size(i);
        self.repaint_all(i);
    }

    /// Finds the query again; with `jump`, selects the first match from the caret.
    fn refind(&mut self, i: usize, jump: bool) {
        let w = &mut self.windows[i];
        let query = w.find.as_ref().map(|f| f.query.clone()).unwrap_or_default();
        let mut ed = w.ed.borrow_mut();
        let from = ed.doc.sel.range().0;
        ed.matches = find::matches(&ed.doc.buf, &query);
        ed.current = find::next_from(&ed.matches, from);
        if jump && let Some(k) = ed.current {
            let (a, b) = ed.matches[k];
            ed.doc.sel.anchor = a;
            ed.doc.sel.caret = b;
            ed.reveal_caret();
        }
    }

    /// The next (or previous) match becomes the selection.
    fn step_match(&mut self, i: usize, forward: bool) {
        let w = &mut self.windows[i];
        {
            let mut ed = w.ed.borrow_mut();
            let n = ed.matches.len();
            if n == 0 {
                return;
            }
            let caret = ed.doc.sel.caret;
            let start = ed.doc.sel.range().0;
            let k = if forward {
                ed.matches
                    .iter()
                    .position(|(a, _)| *a >= caret)
                    .unwrap_or(0)
            } else {
                ed.matches
                    .iter()
                    .rposition(|(a, _)| *a < start)
                    .unwrap_or(n - 1)
            };
            ed.current = Some(k);
            let (a, b) = ed.matches[k];
            ed.doc.sel.anchor = a;
            ed.doc.sel.caret = b;
            ed.doc.break_group();
        }
        self.after_change(i, false);
    }

    fn replace_one(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let Some(with) = w.find.as_ref().and_then(|f| f.replace.clone()) else {
            return;
        };
        {
            let mut ed = w.ed.borrow_mut();
            let Some(k) = ed.current else {
                return;
            };
            let (a, b) = ed.matches[k];
            if ed.doc.sel.range() != (a, b) {
                // First show the match, then replace it on the next press.
                ed.doc.sel.anchor = a;
                ed.doc.sel.caret = b;
                drop(ed);
                self.after_change(i, false);
                return;
            }
            ed.doc.replace_range(a, b, &with);
            let end = ed.doc.sel.caret;
            ed.doc.set_caret(end, false);
        }
        self.after_change(i, true);
        self.step_match(i, true);
    }

    fn replace_all(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let Some(with) = w.find.as_ref().and_then(|f| f.replace.clone()) else {
            return;
        };
        {
            let mut ed = w.ed.borrow_mut();
            let ranges = ed.matches.clone();
            if ranges.is_empty() {
                return;
            }
            ed.doc.replace_all(&ranges, &with);
        }
        self.after_change(i, true);
    }

    fn open_find(&mut self, i: usize, replace: bool) {
        let w = &mut self.windows[i];
        let selected = {
            let ed = w.ed.borrow();
            let s = ed.doc.selected();
            (!s.is_empty() && !s.contains('\n') && s.len() <= 256).then_some(s)
        };
        let find = w.find.get_or_insert_with(Find::default);
        if let Some(s) = selected {
            find.query = s;
        }
        if replace && find.replace.is_none() {
            find.replace = Some(String::new());
        }
        w.menu = false;
        self.refind(i, false);
        self.rebuild(i);
        let w = &mut self.windows[i];
        let field = if replace && w.find.as_ref().is_some_and(|f| !f.query.is_empty()) {
            w.replace_field
        } else {
            w.find_field
        };
        w.ui.set_focus(field);
        self.repaint_text(i);
        self.update_status(i);
    }

    fn close_find(&mut self, i: usize) {
        let w = &mut self.windows[i];
        w.find = None;
        {
            let mut ed = w.ed.borrow_mut();
            ed.matches.clear();
            ed.current = None;
        }
        self.rebuild(i);
        let w = &mut self.windows[i];
        w.ui.set_focus(w.text);
        self.repaint_text(i);
    }

    fn ask(&mut self, i: usize, ask: Ask) {
        let w = &mut self.windows[i];
        w.ask = Some(ask);
        w.menu = false;
        self.rebuild(i);
    }

    // ---- Files -----------------------------------------------------------------------

    /// Save: to the file (asking first if it changed on disk), or Save as.
    fn save(&mut self, ctl: &mut Ctl, i: usize, after: After, over: bool) {
        let w = &self.windows[i];
        let Some(path) = w.path.clone() else {
            self.ask(i, Ask::SaveAs(after));
            return;
        };
        if !over && w.stamp.is_some() && file::stamp(&path) != w.stamp {
            self.ask(i, Ask::ChangedOnDisk(after));
            return;
        }
        self.write(ctl, i, path, after);
    }

    fn write(&mut self, ctl: &mut Ctl, i: usize, path: PathBuf, after: After) {
        let text = self.windows[i].ed.borrow().doc.buf.text();
        match file::save(&path, &text) {
            Ok(stamp) => {
                let w = &mut self.windows[i];
                let renamed = w.path.as_deref() != Some(path.as_path());
                w.stamp = Some(stamp);
                if renamed {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    w.path = Some(path);
                    let mut ed = w.ed.borrow_mut();
                    let lang = Lang::detect(&name, ed.doc.buf.line(0));
                    if lang != ed.hl.lang {
                        ed.hl = Highlighter::new(lang);
                    }
                    drop(ed);
                }
                w.ed.borrow_mut().doc.mark_saved();
                w.words = w.ed.borrow().doc.words();
                {
                    let mut ed = w.ed.borrow_mut();
                    let ed = &mut *ed;
                    w.outline = outline::headings(&mut ed.hl, &ed.doc.buf);
                }
                // A new file may have appeared in the folder.
                w.listings.clear();
                w.ask = None;
                if after != After::Nothing {
                    self.finish(ctl, i, after);
                    return;
                }
                self.rebuild(i);
                self.repaint_text(i);
            }
            Err(e) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.ask(
                    i,
                    Ask::Message(format!("{name} could not be saved: {}.", e.reason())),
                );
            }
        }
    }

    /// The path a name typed in the question means.
    fn typed_path(&self, i: usize, typed: &str) -> Option<PathBuf> {
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        if let Some(rest) = typed.strip_prefix("~/") {
            return self.home.as_ref().map(|h| h.join(rest));
        }
        let p = PathBuf::from(typed);
        if p.is_absolute() {
            return Some(p);
        }
        let folder = file::save_folder(self.windows[i].path.as_deref(), self.home.as_deref())?;
        Some(folder.join(p))
    }

    fn answer(&mut self, ctl: &mut Ctl, i: usize, answer: Answer) {
        let Some(ask) = self.windows[i].ask.clone() else {
            return;
        };
        let typed = self.windows[i]
            .ask_field
            .and_then(|f| self.windows[i].ui.field_text(f).map(str::to_owned))
            .unwrap_or_default();
        self.windows[i].ask = None;
        match (ask, answer) {
            (_, Answer::Cancel | Answer::Ok) => self.rebuild(i),
            (Ask::Unsaved(after), Answer::Save) => self.save(ctl, i, after, false),
            (Ask::Unsaved(after), Answer::DontSave) => self.finish(ctl, i, after),
            (Ask::ChangedOnDisk(after), Answer::SaveOver) => self.save(ctl, i, after, true),
            (Ask::SaveAs(after), Answer::Confirm) => match self.typed_path(i, &typed) {
                Some(path) if path.exists() && self.windows[i].path.as_deref() != Some(&path) => {
                    self.ask(i, Ask::Replace(path, after));
                }
                Some(path) => self.write(ctl, i, path, after),
                None => self.ask(i, Ask::SaveAs(after)),
            },
            (Ask::Replace(path, after), Answer::Replace) => self.write(ctl, i, path, after),
            (Ask::Open, Answer::Confirm) => {
                self.rebuild(i);
                if let Some(path) = self.typed_path(i, &typed) {
                    self.open_path(ctl, path);
                }
            }
            _ => self.rebuild(i),
        }
    }

    fn item(&mut self, ctl: &mut Ctl, i: usize, item: Item) {
        match item {
            Item::NewWindow => {
                self.open_window(ctl, None);
            }
            Item::Open => self.ask(i, Ask::Open),
            Item::Save => self.save(ctl, i, After::Nothing, false),
            Item::SaveAs => self.ask(i, Ask::SaveAs(After::Nothing)),
            Item::CloseTab => self.request_close_tab(ctl, i),
            Item::CloseWindow => self.request_close_window(ctl, i),
        }
    }

    // ---- Input -----------------------------------------------------------------------

    /// Ctrl shortcuts, whatever has focus (none while a question is open but Escape).
    fn shortcut(&mut self, ctl: &mut Ctl, i: usize, c: char) -> bool {
        if self.windows[i].ask.is_some() {
            return false;
        }
        let shift = self.mods.shift;
        let text_focused = self.windows[i].text_focused();
        match (c, shift) {
            ('s', false) => self.save(ctl, i, After::Nothing, false),
            ('s', true) => self.ask(i, Ask::SaveAs(After::Nothing)),
            ('o', _) => self.ask(i, Ask::Open),
            ('n', _) => {
                self.open_window(ctl, None);
            }
            ('t', _) => self.add_tab(i, None),
            ('w', false) => self.request_close_tab(ctl, i),
            ('w', true) => self.request_close_window(ctl, i),
            ('b', _) => self.toggle_sidebar(i),
            ('f', _) => self.open_find(i, false),
            ('h', _) => self.open_find(i, true),
            ('z', false) => {
                if self.windows[i].ed.borrow_mut().doc.undo() {
                    self.after_change(i, true);
                }
            }
            ('z', true) | ('y', _) => {
                if self.windows[i].ed.borrow_mut().doc.redo() {
                    self.after_change(i, true);
                }
            }
            ('a', _) if text_focused => {
                self.windows[i].ed.borrow_mut().doc.select_all();
                self.after_change(i, false);
            }
            ('c' | 'x', _) if text_focused => {
                let text = self.windows[i].ed.borrow().doc.selected();
                if !text.is_empty() {
                    ctl.set_clipboard(Transfer {
                        data: TEXT_MIMES
                            .iter()
                            .map(|m| ((*m).to_owned(), text.as_bytes().to_vec()))
                            .collect(),
                    });
                    if c == 'x' {
                        self.windows[i].ed.borrow_mut().doc.backspace(false);
                        self.after_change(i, true);
                    }
                }
            }
            ('v', _) => {
                let w = &self.windows[i];
                ctl.paste(paste_tag(w.surface, w.tab_id), &TEXT_MIMES);
            }
            _ => return false,
        }
        true
    }

    /// A key while the text has focus; false: not the text's (the Ui takes it).
    fn text_key(&mut self, i: usize, key: Key) -> bool {
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let w = &mut self.windows[i];
        let page = w.ed.borrow().page_lines();
        let mut ed = w.ed.borrow_mut();
        let edited = match key {
            Key::Left => {
                ed.doc.move_h(false, ctrl, shift);
                false
            }
            Key::Right => {
                ed.doc.move_h(true, ctrl, shift);
                false
            }
            Key::Up if ctrl => {
                drop(ed);
                self.scroll(i, 0.0, -(crate::view::LINE as f32));
                return true;
            }
            Key::Down if ctrl => {
                drop(ed);
                self.scroll(i, 0.0, crate::view::LINE as f32);
                return true;
            }
            Key::Up => {
                ed.doc.move_v(false, 1, shift);
                false
            }
            Key::Down => {
                ed.doc.move_v(true, 1, shift);
                false
            }
            Key::PageUp => {
                ed.doc.move_v(false, page, shift);
                false
            }
            Key::PageDown => {
                ed.doc.move_v(true, page, shift);
                false
            }
            Key::Home if ctrl => {
                ed.doc.doc_start(shift);
                false
            }
            Key::End if ctrl => {
                ed.doc.doc_end(shift);
                false
            }
            Key::Home => {
                ed.doc.home(shift);
                false
            }
            Key::End => {
                ed.doc.end(shift);
                false
            }
            Key::Enter => {
                ed.doc.newline();
                true
            }
            Key::Space => {
                ed.doc.type_text(" ");
                true
            }
            Key::Backspace => {
                ed.doc.backspace(ctrl);
                true
            }
            Key::Delete => {
                ed.doc.delete(ctrl);
                true
            }
            // Ctrl+Tab and Ctrl+Page Up and Down change tabs, F6 leaves the text
            // (`input`).
            Key::Tab | Key::BackTab if ctrl => return false,
            Key::Tab => {
                ed.doc.indent();
                true
            }
            Key::BackTab => {
                ed.doc.outdent();
                true
            }
            Key::F3 => {
                drop(ed);
                self.step_match(i, !shift);
                return true;
            }
            Key::Escape => {
                drop(ed);
                if self.windows[i].find.is_some() {
                    self.close_find(i);
                } else if !self.windows[i].ed.borrow().doc.sel.is_empty() {
                    let mut ed = self.windows[i].ed.borrow_mut();
                    let caret = ed.doc.sel.caret;
                    ed.doc.set_caret(caret, false);
                    drop(ed);
                    self.after_change(i, false);
                }
                return true;
            }
            Key::F2 | Key::F6 | Key::Menu => return false,
        };
        drop(ed);
        self.after_change(i, edited);
        true
    }

    fn scroll(&mut self, i: usize, dx: f32, dy: f32) {
        if self.windows[i].ed.borrow_mut().scroll_by(dx, dy) {
            self.repaint_all(i);
        }
    }

    /// The wheel over the sidebar scrolls the section under the pointer (true), else
    /// nothing (false).
    fn scroll_sidebar(&mut self, i: usize, dy: f64) -> bool {
        let w = &mut self.windows[i];
        let (x, y) = w.pointer;
        let inside = |n: Option<NodeId>| {
            n.and_then(|n| w.ui.drawn_rect(n))
                .is_some_and(|r| r.contains(x as i32, y as i32))
        };
        let (tree, outline) = (inside(w.tree_area), inside(w.outline_area));
        if tree || outline {
            let list = if tree { TREE } else { OUTLINE };
            let notch = sash_ui::input::WHEEL_NOTCH as i32;
            if !w.ui.follow_rows(list, dy, notch) {
                let rows = w.ui.wheel_rows(dy) as isize;
                w.ui.roll_rows(list, rows);
            }
        } else {
            let side =
                w.sidebar.shown() && x >= 0.0 && x < f64::from(SIDEBAR) && y > f64::from(BAR);
            return side;
        }
        self.settle_sidebar(i);
        true
    }

    /// The first rows shown follow what scrolled; the rows that came to show are built.
    fn settle_sidebar(&mut self, i: usize) {
        let w = &mut self.windows[i];
        if let Some(top) = w.ui.row_at_top(TREE) {
            w.tree_first = top;
        }
        if let Some(top) = w.ui.row_at_top(OUTLINE) {
            w.outline_first = top;
        }
        if w.ui.rows_stale(TREE) || w.ui.rows_stale(OUTLINE) {
            self.rebuild(i);
            self.windows[i].ui.point_again();
        }
    }

    /// An arrow that moves the focus past the first or last row a sidebar section shows
    /// scrolls that section a row first, so the keyboard reaches every row (sash-ui
    /// then moves the focus to the row that came in).
    fn sidebar_follow(&mut self, i: usize, key: Key) {
        let w = &mut self.windows[i];
        // Each section is one tab stop (a group): the arrows move inside it.
        let down = match key {
            Key::Down => true,
            Key::Up => false,
            _ => return,
        };
        let Some(focused) = w.ui.focused() else {
            return;
        };
        let Some(target) = w.target(focused) else {
            return;
        };
        let section = match target {
            Target::Entry(_) => 0,
            Target::Heading(_) => 1,
            _ => return,
        };
        let same = |t: &Target| match section {
            0 => matches!(t, Target::Entry(_)),
            _ => matches!(t, Target::Heading(_)),
        };
        let rows: Vec<&Target> = w
            .targets
            .iter()
            .map(|(_, t)| t)
            .filter(|t| same(t))
            .collect();
        let (shown, all) = w.side_rows[section];
        let first = if section == 0 {
            &mut w.tree_first
        } else {
            &mut w.outline_first
        };
        let edge = if down {
            rows.last().is_some_and(|t| **t == target) && *first + shown < all
        } else {
            rows.first().is_some_and(|t| **t == target) && *first > 0
        };
        if !edge {
            return;
        }
        if down {
            *first += 1;
        } else {
            *first -= 1;
        }
        w.side_go[section] = Go::Glide;
        self.rebuild(i);
        let w = &mut self.windows[i];
        let node = w.node_of(&target);
        w.ui.focus_quietly(node);
    }

    /// A press or a drag on the minimap: the view is centred on the line there.
    fn minimap_pointer(&mut self, i: usize, pointer: Pointer) -> bool {
        let w = &mut self.windows[i];
        let Some(area) = w.minimap_rect() else {
            return false;
        };
        let at = |y: f64, ed: &Editor| ed.minimap_line_at(y - f64::from(area.y), area.h);
        match pointer {
            Pointer::Press { x, y }
                if area.contains(x as i32, y as i32) && w.ask.is_none() && !w.menu =>
            {
                w.minimap_drag = true;
                let line = at(y, &w.ed.borrow());
                w.ed.borrow_mut().show_centred(line);
                self.repaint_all(i);
                true
            }
            Pointer::Motion { y, .. } if w.minimap_drag => {
                let line = at(y, &w.ed.borrow());
                if w.ed.borrow_mut().show_centred(line) {
                    self.repaint_all(i);
                }
                true
            }
            Pointer::Release { .. } if w.minimap_drag => {
                w.minimap_drag = false;
                true
            }
            _ => false,
        }
    }

    /// F6: the keyboard focus to the next area: the text, the top row (the shown
    /// tab), the sidebar (PROPOSAL).
    fn next_area(&mut self, i: usize) {
        let w = &mut self.windows[i];
        let top = w.node_of(&Target::Tab(w.tab_id));
        let focused = w.ui.focused();
        let in_top = focused.and_then(|f| w.target(f)).is_some_and(|t| {
            matches!(
                t,
                Target::Tab(_) | Target::NewTab | Target::Find | Target::Sidebar | Target::Menu
            )
        });
        let next = if w.text_focused() {
            top
        } else if in_top && w.side_first.is_some() {
            w.side_first
        } else {
            w.text
        };
        w.ui.set_focus(next);
    }

    /// A press, a drag or a release on the text (window coordinates).
    fn text_pointer(&mut self, i: usize, pointer: Pointer, now: Duration) -> bool {
        let w = &mut self.windows[i];
        let Some(area) = w.text_rect() else {
            return false;
        };
        let local = |x: f64, y: f64| (x - f64::from(area.x), y - f64::from(area.y));
        match pointer {
            Pointer::Press { x, y }
                if area.contains(x as i32, y as i32) && w.ask.is_none() && !w.menu =>
            {
                let (lx, ly) = local(x, y);
                let pos = w.ed.borrow_mut().pos_at(lx, ly);
                let count = match w.clicks {
                    Some((t, p, n)) if now.saturating_sub(t) <= DOUBLE_CLICK && p == pos => {
                        n % 3 + 1
                    }
                    _ => 1,
                };
                w.clicks = Some((now, pos, count));
                w.ui.set_focus(w.text);
                let shift = self.mods.shift;
                let mut ed = w.ed.borrow_mut();
                let unit = match count {
                    1 => Unit::Cluster,
                    2 => Unit::Word,
                    _ => Unit::Line,
                };
                let span = match unit {
                    Unit::Cluster => (pos, pos),
                    Unit::Word => ed.doc.word_at(pos),
                    Unit::Line => ed.doc.line_at(pos),
                };
                if shift && unit == Unit::Cluster {
                    ed.doc.set_caret(pos, true);
                } else {
                    ed.doc.set_caret(span.0, false);
                    ed.doc.set_caret(span.1, true);
                }
                let anchor = if shift && unit == Unit::Cluster {
                    (ed.doc.sel.anchor, ed.doc.sel.anchor)
                } else {
                    span
                };
                drop(ed);
                w.drag = Some(Drag { anchor, unit });
                self.after_change(i, false);
                true
            }
            Pointer::Motion { x, y } if w.drag.is_some() => {
                let (lx, ly) = local(x, y);
                let mut ed = w.ed.borrow_mut();
                let pos = ed.pos_at(lx, ly);
                let Some(drag) = &w.drag else {
                    return false;
                };
                let span = match drag.unit {
                    Unit::Cluster => (pos, pos),
                    Unit::Word => ed.doc.word_at(pos),
                    Unit::Line => ed.doc.line_at(pos),
                };
                let (a, b) = drag.anchor;
                if span.0 < a {
                    ed.doc.sel.anchor = b;
                    ed.doc.sel.caret = span.0;
                } else {
                    ed.doc.sel.anchor = a;
                    ed.doc.sel.caret = span.1.max(b);
                }
                drop(ed);
                self.after_change(i, false);
                true
            }
            Pointer::Release { .. } if w.drag.is_some() => {
                w.drag = None;
                true
            }
            _ => false,
        }
    }

    fn input(&mut self, ctl: &mut Ctl, i: usize, input: Input, now: Duration) {
        self.windows[i].ed.borrow_mut().now = now;
        // A press on text on its way somewhere stops it: it hits what is seen.
        if let Input::Pointer(
            Pointer::Press { x, y } | Pointer::Menu { x, y } | Pointer::Middle { x, y },
        ) = input
            && let w = &self.windows[i]
            && w.text_rect()
                .is_some_and(|r| r.contains(x as i32, y as i32))
            && w.ed.borrow_mut().stop_glide()
        {
            self.repaint_all(i);
        }
        match &input {
            Input::Modifiers(m) => {
                self.mods = *m;
                return;
            }
            Input::Shortcut(c) => {
                self.shortcut(ctl, i, *c);
                self.flush(ctl, i);
                return;
            }
            _ => {}
        }
        // Tabs and areas, from anywhere (as Files).
        if self.windows[i].ask.is_none() {
            match input {
                Input::Key(Key::Tab | Key::BackTab) if self.mods.ctrl => {
                    let back = self.mods.shift || matches!(input, Input::Key(Key::BackTab));
                    self.step_tab(i, !back);
                    self.flush(ctl, i);
                    return;
                }
                Input::Key(k @ (Key::PageUp | Key::PageDown)) if self.mods.ctrl => {
                    self.step_tab(i, k == Key::PageDown);
                    self.flush(ctl, i);
                    return;
                }
                Input::Key(Key::F6) => {
                    self.next_area(i);
                    self.flush(ctl, i);
                    return;
                }
                _ => {}
            }
        }
        if let Input::Pointer(
            Pointer::Motion { x, y } | Pointer::Press { x, y } | Pointer::Release { x, y },
        ) = input
        {
            self.windows[i].pointer = (x, y);
            if !self.windows[i].minimap_drag && self.windows[i].drag.is_none() {
                self.hover_tabs(i, Some((x, y)));
            }
        }
        if let Input::Pointer(Pointer::Leave) = input {
            self.hover_tabs(i, None);
        }
        let w = &mut self.windows[i];
        if w.ask.is_none() && w.text_focused() {
            match &input {
                Input::Key(key) => {
                    if self.text_key(i, *key) {
                        self.flush(ctl, i);
                        return;
                    }
                }
                Input::Text(text) => {
                    self.windows[i].ed.borrow_mut().doc.type_text(text);
                    self.after_change(i, true);
                    self.flush(ctl, i);
                    return;
                }
                _ => {}
            }
        }
        if let Input::Key(key) = input {
            self.sidebar_follow(i, key);
        }
        let w = &mut self.windows[i];
        if let Input::Key(Key::F3) = input
            && w.find.is_some()
        {
            self.step_match(i, !self.mods.shift);
            self.flush(ctl, i);
            return;
        }
        if self.windows[i].menu
            && let Input::Pointer(p) = &input
        {
            // The menu has the pointer; a press beside it only closes it.
            let w = &mut self.windows[i];
            let (x, y) = w.pointer;
            let inside = w
                .menu_node
                .and_then(|m| w.ui.tree().get(m))
                .is_some_and(|m| m.rect().contains(x as i32, y as i32));
            if matches!(p, Pointer::Press { .. }) && !inside {
                self.close_menu(i);
                self.flush(ctl, i);
                return;
            }
        } else if let Input::Pointer(p) = input {
            match p {
                Pointer::Scroll { dy } | Pointer::ScrollSideways { dx: dy }
                    if (0.0..f64::from(BAR)).contains(&self.windows[i].pointer.1) =>
                {
                    // The wheel over the bar moves the tabs (a notch a tab).
                    let w = &mut self.windows[i];
                    let by = w.ui.wheel_rows(dy) as isize;
                    if let Some(at) = w.tab_at {
                        let last = w.tabs.len() - 1;
                        w.tab_first = Some(at.saturating_add_signed(by).min(last));
                        self.rebuild(i);
                        self.flush(ctl, i);
                    }
                    return;
                }
                Pointer::Scroll { dy } if !self.mods.shift && self.scroll_sidebar(i, dy) => {
                    self.flush(ctl, i);
                    return;
                }
                Pointer::Scroll { dy } => {
                    let (dx, dy) = if self.mods.shift {
                        (dy, 0.0)
                    } else {
                        (0.0, dy)
                    };
                    self.scroll(i, dx as f32, dy as f32);
                    self.flush(ctl, i);
                    return;
                }
                Pointer::ScrollSideways { dx } => {
                    self.scroll(i, dx as f32, 0.0);
                    self.flush(ctl, i);
                    return;
                }
                _ => {}
            }
            // The sidebar shown over the text: a press beside it closes it (and reaches
            // nothing); the pointer over it goes to its rows, never to the text.
            let w = &mut self.windows[i];
            if w.sidebar.mode() == SidebarMode::Over {
                let (x, y) = w.pointer;
                let below_top = y > f64::from(BAR);
                if below_top && x >= f64::from(SIDEBAR + 1) {
                    if matches!(p, Pointer::Press { .. }) && w.sidebar.close_over() {
                        self.rebuild(i);
                        let w = &mut self.windows[i];
                        w.ui.set_focus(w.text);
                        self.repaint_all(i);
                        self.flush(ctl, i);
                    }
                    return;
                }
            }
            let over_side = {
                let w = &self.windows[i];
                w.sidebar.mode() == SidebarMode::Over
                    && w.pointer.1 > f64::from(BAR)
                    && w.pointer.0 < f64::from(SIDEBAR + 1)
            };
            if !over_side && (self.minimap_pointer(i, p) || self.text_pointer(i, p, now)) {
                self.flush(ctl, i);
                return;
            }
            let w = &mut self.windows[i];
            if let Pointer::Press { x, y } = p {
                let hit = w.ui.hit(x, y);
                if w.ask.is_some()
                    && hit.and_then(|h| w.target(h)).is_some_and(|t| {
                        matches!(
                            t,
                            Target::Tab(_) | Target::NewTab | Target::Entry(_) | Target::Heading(_)
                        )
                    })
                {
                    // The question is about the shown tab: tabs and the sidebar wait
                    // for the answer.
                    return;
                }
            }
        }
        let w = &mut self.windows[i];
        let damage = View::input(&mut w.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(w.surface, *rect);
        }
        self.react(ctl, i);
        if i < self.windows.len() {
            self.settle_sidebar(i);
        }
        self.flush(ctl, i);
    }

    fn react(&mut self, ctl: &mut Ctl, i: usize) {
        let events = self.windows[i].ui.take_events();
        for event in events {
            if i >= self.windows.len() {
                return;
            }
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self.windows[i].target(node) else {
                        continue;
                    };
                    self.activate(ctl, i, target);
                }
                UiEvent::TextChanged(node) => {
                    let w = &mut self.windows[i];
                    let text = w.ui.field_text(node).unwrap_or("").to_owned();
                    if Some(node) == w.find_field {
                        if let Some(f) = &mut w.find {
                            f.query = text;
                        }
                        self.refind(i, true);
                        self.repaint_text(i);
                        self.update_status(i);
                    } else if Some(node) == w.replace_field
                        && let Some(f) = &mut w.find
                    {
                        f.replace = Some(text);
                    }
                }
                UiEvent::Escape => {
                    let w = &mut self.windows[i];
                    if w.ask.is_some() {
                        self.answer(ctl, i, Answer::Cancel);
                    } else if w.menu {
                        self.close_menu(i);
                    } else if w.sidebar.close_over() {
                        self.rebuild(i);
                        let w = &mut self.windows[i];
                        w.ui.set_focus(w.text);
                    } else if w.find.is_some() {
                        self.close_find(i);
                    }
                }
                UiEvent::Scroll(_) | UiEvent::Menu(_) | UiEvent::Changed(_) => {}
            }
        }
    }

    /// Takes the menu away; the keyboard goes back to the text.
    fn close_menu(&mut self, i: usize) {
        self.windows[i].menu = false;
        self.rebuild(i);
        let w = &mut self.windows[i];
        w.ui.focus_quietly(w.text);
    }

    fn activate(&mut self, ctl: &mut Ctl, i: usize, target: Target) {
        if self.windows[i].menu && target != Target::Menu {
            // A row of the menu was chosen.
            self.close_menu(i);
        }
        match target {
            Target::Tab(id) => {
                let w = &self.windows[i];
                if w.ask.is_none()
                    && let Some(k) = (0..w.tabs.len()).find(|&k| match &w.tabs[k] {
                        Some(t) => t.id == id,
                        None => w.tab_id == id,
                    })
                {
                    self.switch_tab(i, k);
                }
            }
            Target::NewTab => {
                if self.windows[i].ask.is_none() {
                    self.add_tab(i, None);
                }
            }
            Target::CloseTab(id) => self.close_tab_by_id(ctl, i, id),
            Target::Sidebar => self.toggle_sidebar(i),
            Target::Entry(_) | Target::Heading(_) if self.windows[i].ask.is_some() => {}
            Target::Entry(path) => {
                let w = &mut self.windows[i];
                let dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
                if dir {
                    if !w.expanded.remove(&path) {
                        // Opened: read again.
                        w.listings.remove(&path);
                        w.expanded.insert(path);
                    }
                    self.rebuild(i);
                } else {
                    if self.windows[i].sidebar.close_over() {
                        self.rebuild(i);
                    }
                    self.open_path(ctl, path);
                }
            }
            Target::Heading(line) => {
                if self.windows[i].sidebar.close_over() {
                    self.rebuild(i);
                }
                let w = &mut self.windows[i];
                {
                    let mut ed = w.ed.borrow_mut();
                    let line = line.min(ed.doc.buf.line_count().saturating_sub(1));
                    ed.doc.set_caret(Pos::new(line, 0), false);
                    ed.doc.break_group();
                    ed.show_at_top(line);
                }
                w.ui.set_focus(w.text);
                self.after_change(i, false);
            }
            Target::Find => {
                if self.windows[i].find.is_some() {
                    self.close_find(i);
                } else {
                    self.open_find(i, false);
                }
            }
            Target::Menu => {
                let w = &mut self.windows[i];
                w.menu = !w.menu;
                self.rebuild(i);
                let w = &mut self.windows[i];
                if w.menu {
                    w.ui.set_focus(w.menu_first);
                }
            }
            Target::Item(item) => self.item(ctl, i, item),
            Target::FindPrev => self.step_match(i, false),
            Target::FindNext => self.step_match(i, true),
            Target::FindField => self.step_match(i, !self.mods.shift),
            Target::ReplaceRow => {
                let w = &mut self.windows[i];
                if let Some(f) = &mut w.find {
                    f.replace = match f.replace {
                        Some(_) => None,
                        None => Some(String::new()),
                    };
                }
                self.rebuild(i);
                let w = &mut self.windows[i];
                if w.replace_field.is_some() {
                    w.ui.set_focus(w.replace_field);
                }
            }
            Target::ReplaceOne | Target::ReplaceField => self.replace_one(i),
            Target::ReplaceAll => self.replace_all(i),
            Target::Answer(answer) => self.answer(ctl, i, answer),
            Target::AskField => {
                let main = match self.windows[i].ask {
                    Some(Ask::SaveAs(_) | Ask::Open) => Answer::Confirm,
                    _ => return,
                };
                self.answer(ctl, i, main);
            }
        }
    }

    fn flush(&mut self, ctl: &mut Ctl, i: usize) {
        if i < self.windows.len() {
            self.sync_title(ctl, i);
        }
        if let Some(w) = self.windows.get_mut(i) {
            for rect in w.ui.take_damage().rects() {
                ctl.damage(w.surface, *rect);
            }
            ctl.set_bar_items(w.surface, w.bar_items.clone());
        }
    }

    fn pasted(&mut self, ctl: &mut Ctl, tag: u64, data: Option<Received>) {
        let (surface, tab) = ((tag & 0xffff_ffff) as SurfaceId, (tag >> 33) as u32);
        let Some(i) = self.index(surface) else {
            return;
        };
        // Pasted text goes only where it was asked for: not into a tab shown since.
        if self.windows[i].tab_id != tab {
            return;
        }
        let Some(text) = data.and_then(|d| String::from_utf8(d.bytes).ok()) else {
            return;
        };
        let text = text.replace('\0', "");
        let w = &mut self.windows[i];
        let field =
            w.ui.focused()
                .filter(|f| [w.find_field, w.replace_field, w.ask_field].contains(&Some(*f)));
        if let Some(field) = field {
            // A text field takes the first line.
            let line = text.lines().next().unwrap_or("");
            let now = w.ui.field_text(field).unwrap_or("").to_owned() + line;
            w.ui.set_field_text(field, &now);
            self.react(ctl, i);
        } else if w.ask.is_none() {
            w.ed.borrow_mut().doc.paste(&text);
            self.after_change(i, true);
        }
        self.flush(ctl, i);
    }
}

fn small_text_button(w: &mut Win, row: NodeId, label: &'static str, target: Target, on: bool) {
    let b = w.ui.add(
        row,
        Node::row()
            .height(Size::Fixed(SMALL_BUTTON))
            .radius(SMALL_RADIUS)
            .fill(Paint::Overlay(if on {
                Overlay::Strong
            } else {
                Overlay::Pressed
            }))
            .padding(insets(0, 10, 0, 10))
            .align(Align::Center)
            .pressable(label)
            .checked(on),
    );
    w.ui.add(b, Node::label(label).level(TextLevel::Secondary));
    w.targets.push((b, target));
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

fn vertical_hairline() -> Node {
    Node::column()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

/// The tree's rows under `entry` (itself first), folders opened as `expanded` says,
/// read into `listings` when not read yet.
fn tree_rows(
    listings: &mut HashMap<PathBuf, Vec<FolderEntry>>,
    expanded: &HashSet<PathBuf>,
    entry: FolderEntry,
    depth: usize,
    out: &mut Vec<(usize, FolderEntry)>,
) {
    if out.len() >= MAX_TREE_ROWS {
        return;
    }
    let open = entry.dir && depth <= folder::MAX_DEPTH && expanded.contains(&entry.path);
    let path = entry.path.clone();
    out.push((depth, entry));
    if !open {
        return;
    }
    let children = listings
        .entry(path.clone())
        .or_insert_with(|| folder::list(&path))
        .clone();
    for child in children {
        tree_rows(listings, expanded, child, depth + 1, out);
    }
}

impl App for EditorApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut sash_ui::Canvas) {
        if let Some(i) = self.index(surface) {
            self.windows[i].ui.draw(canvas);
        }
    }

    fn text_cursor(&self, surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        let w = &self.windows[self.index(surface)?];
        if w.ask.is_some() || !w.text_focused() {
            return w.ui.text_cursor();
        }
        let area = w.text_rect()?;
        let caret = w.ed.try_borrow_mut().ok()?.caret_rect();
        // Scrolled out of sight: the edge nearest to it.
        let x = (area.x + caret.x).clamp(area.x, area.right());
        let y = (area.y + caret.y).clamp(area.y, (area.bottom() - caret.h).max(area.y));
        Some(sash_ui::app::TextCursor {
            rect: Rect::new(x, y, caret.w, caret.h),
            secret: false,
        })
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                let Some(i) = self.index(surface) else {
                    return;
                };
                let w = &mut self.windows[i];
                w.scale = w.ui.scale();
                w.size = (
                    (size.0 as f32 / w.scale) as i32,
                    (size.1 as f32 / w.scale) as i32,
                );
                View::configure(&mut w.ui, size);
                w.configured = true;
                self.rebuild(i);
                self.sync_text_size(i);
                self.apply_blur(ctl, i);
                self.windows[i].ui.take_damage();
                self.flush(ctl, i);
            }
            Event::Closed { surface } => {
                if let Some(i) = self.index(surface) {
                    self.request_close_window(ctl, i);
                    self.flush(ctl, i);
                }
            }
            Event::WindowLook { surface, look } => {
                if let Some(i) = self.index(surface) {
                    self.windows[i].look = look;
                    self.windows[i].ed.borrow_mut().focused = look.focused;
                    self.rebuild(i);
                    self.repaint_text(i);
                    self.flush(ctl, i);
                }
            }
            Event::KeyboardFocus { surface, focused } => {
                if focused {
                    self.active = Some(surface);
                }
                if let Some(i) = self.index(surface) {
                    self.windows[i].ed.borrow_mut().focused = focused;
                    self.repaint_text(i);
                    self.flush(ctl, i);
                }
            }
            Event::Input {
                surface,
                input,
                now,
            } => {
                if let Some(i) = self.index(surface) {
                    self.input(ctl, i, input, now);
                    if let Some(i) = self.index(surface) {
                        self.sync_text_size(i);
                    }
                }
            }
            Event::Pasted { tag, data } if tag & PASTE_TAG != 0 => {
                self.pasted(ctl, tag, data);
            }
            Event::Editor(EditorEvent::NewDocument) => {
                self.open_window(ctl, None);
            }
            Event::Editor(EditorEvent::Open(path)) => self.open_path(ctl, path),
            Event::Editor(EditorEvent::OpenAt(path, line, column)) => {
                self.open_at(ctl, path, (line, column));
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                for i in 0..self.windows.len() {
                    self.rebuild(i);
                    if glass != self.glass {
                        self.apply_blur(ctl, i);
                    }
                    ctl.damage_all(self.windows[i].surface);
                    self.flush(ctl, i);
                }
            }
            _ => {}
        }
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        self.index(surface).is_some_and(|i| {
            let w = &self.windows[i];
            w.ui.animating() || w.ed.borrow().gliding()
        })
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if let Some(i) = self.index(surface) {
            if self.windows[i].ed.borrow_mut().frame(now) {
                self.repaint_all(i);
            }
            self.windows[i].ui.advance(now);
            self.settle_sidebar(i);
            for rect in self.windows[i].ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }
}

impl EditorApp {
    /// The text area's size follows the layout.
    fn sync_text_size(&mut self, i: usize) {
        let w = &mut self.windows[i];
        if let Some(r) = w.text_rect() {
            let mut ed = w.ed.borrow_mut();
            if ed.size != (r.w, r.h) {
                ed.size = (r.w, r.h);
                ed.reveal_caret();
                ed.land();
            }
        }
    }
}

/// The app as main.rs starts it: the files on the command line, the home folder.
pub fn system(paths: Vec<PathBuf>) -> EditorApp {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    EditorApp::new(paths, home)
}

// ---- Tests' access -------------------------------------------------------------------

/// What tests drive without a compositor.
pub mod testing {
    use super::*;

    /// A sidebar row's name, from what it stands for.
    fn row_name(w: &Win, t: &Target) -> Option<String> {
        match t {
            Target::Entry(p) => Some(name_of(Some(p))),
            Target::Heading(line) => w
                .outline
                .iter()
                .find(|h| h.line == *line)
                .map(|h| h.text.clone()),
            _ => None,
        }
    }

    impl EditorApp {
        /// A window as if the compositor had made it (surface `surface`), at `size`
        /// logical px and `scale`, holding `text` (from `path` if given).
        pub fn window_for_tests(
            &mut self,
            surface: SurfaceId,
            path: Option<PathBuf>,
            text: &str,
            size: (i32, i32),
            scale: f32,
        ) {
            let file = path.map(|p| {
                let stamp = file::stamp(&p);
                (p, text.to_owned(), stamp)
            });
            let file = file.and_then(|(p, t, s)| s.map(|s| (p, t, s)));
            let i = self.add_window(surface, file);
            if self.windows[i].path.is_none() && !text.is_empty() {
                let doc = Doc::new(Buffer::from_text(text));
                self.windows[i].ed.borrow_mut().doc = doc;
            }
            let w = &mut self.windows[i];
            w.ui.set_scale(scale);
            w.scale = scale;
            w.size = size;
            w.ui.resize(size.0, size.1);
            self.rebuild(i);
            self.sync_text_size(i);
        }

        /// Draws window `surface` whole into RGBA pixels (device px).
        pub fn render_for_tests(&mut self, surface: SurfaceId) -> (u32, u32, Vec<u8>) {
            let i = self.index(surface).expect("window");
            let w = &mut self.windows[i];
            let (pw, ph) = (
                (w.size.0 as f32 * w.scale).round() as u32,
                (w.size.1 as f32 * w.scale).round() as u32,
            );
            let mut pixels = vec![0u8; (pw * ph * 4) as usize];
            {
                let mut canvas = sash_ui::Canvas::new(
                    &mut pixels,
                    pw,
                    ph,
                    Rect::new(0, 0, pw as i32, ph as i32),
                )
                .expect("canvas")
                .with_scale(w.scale);
                w.ui.draw(&mut canvas);
            }
            (pw, ph, pixels)
        }

        /// Every tab's text, window by window, tab by tab.
        pub fn texts_for_tests(&self) -> Vec<String> {
            self.windows
                .iter()
                .flat_map(|w| {
                    (0..w.tabs.len())
                        .map(|k| match &w.tabs[k] {
                            Some(t) => t.ed.borrow().doc.buf.text(),
                            None => w.ed.borrow().doc.buf.text(),
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        }

        /// A new tab in window `surface` holding `text` (from `path` if given), shown.
        pub fn tab_for_tests(&mut self, surface: SurfaceId, path: Option<PathBuf>, text: &str) {
            let i = self.index(surface).expect("window");
            let file = path.and_then(|p| file::stamp(&p).map(|s| (p, text.to_owned(), s)));
            let plain = file.is_none();
            self.add_tab(i, file);
            if plain && !text.is_empty() {
                let doc = Doc::new(Buffer::from_text(text));
                self.windows[i].ed.borrow_mut().doc = doc;
                self.rebuild(i);
            }
            self.sync_text_size(i);
        }

        /// The tabs of window `surface`: (name, unsaved, shown).
        pub fn tabs_for_tests(&self, surface: SurfaceId) -> Vec<(String, bool, bool)> {
            let i = self.index(surface).expect("window");
            self.windows[i]
                .tab_list()
                .into_iter()
                .map(|(_, n, u, s)| (n, u, s))
                .collect()
        }

        /// Shows tab `k` of window `surface`.
        pub fn show_tab_for_tests(&mut self, surface: SurfaceId, k: usize) {
            let i = self.index(surface).expect("window");
            self.switch_tab(i, k);
        }

        /// Shows or hides the sidebar of window `surface`.
        pub fn sidebar_for_tests(&mut self, surface: SurfaceId, on: bool) {
            let i = self.index(surface).expect("window");
            if self.windows[i].sidebar.shown() != on {
                self.toggle_sidebar(i);
            }
        }

        /// The outline of window `surface`'s shown tab: (level, text), and the caret's
        /// heading.
        pub fn outline_for_tests(&self, surface: SurfaceId) -> (Vec<(u8, String)>, Option<usize>) {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            let line = w.ed.borrow().doc.sel.caret.line;
            (
                w.outline
                    .iter()
                    .map(|h| (h.level, h.text.clone()))
                    .collect(),
                outline::current(&w.outline, line),
            )
        }

        /// The names of the rows the sidebar shows (the folder, then the outline).
        pub fn sidebar_rows_for_tests(&self, surface: SurfaceId) -> Vec<String> {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            w.targets
                .iter()
                .filter_map(|(_, t)| row_name(w, t))
                .collect()
        }

        /// Activates the sidebar row named `name` (a folder opens or closes, a file
        /// opens, a heading moves the caret); false when there is none.
        pub fn press_row_for_tests(&mut self, surface: SurfaceId, name: &str) -> bool {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            let target = w
                .targets
                .iter()
                .find(|(_, t)| row_name(w, t).as_deref() == Some(name))
                .map(|(_, t)| t.clone());
            let Some(target) = target else {
                return false;
            };
            let mut ctl = Ctl::detached();
            self.activate(&mut ctl, i, target);
            true
        }

        /// The wheel at (x, y) of window `surface` (logical), `dy` px.
        pub fn wheel_for_tests(&mut self, surface: SurfaceId, x: f64, y: f64, dy: f64) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.input(
                &mut ctl,
                i,
                Input::Pointer(Pointer::Motion { x, y }),
                Duration::ZERO,
            );
            self.input(
                &mut ctl,
                i,
                Input::Pointer(Pointer::Scroll { dy }),
                Duration::ZERO,
            );
        }

        /// The text's scroll (x, y), logical px.
        pub fn scroll_for_tests(&self, surface: SurfaceId) -> (f32, f32) {
            let i = self.index(surface).expect("window");
            let ed = self.windows[i].ed.borrow();
            (ed.scroll_x, ed.scroll_y)
        }

        /// Asks to close window `surface` as its close button does: each tab with
        /// changes asks in turn.
        pub fn close_window_for_tests(&mut self, surface: SurfaceId) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.request_close_window(&mut ctl, i);
        }

        /// Answers the question shown with the button labelled `label` ("Save",
        /// "Don't save", "Cancel").
        pub fn answer_for_tests(&mut self, surface: SurfaceId, label: &str) {
            let i = self.index(surface).expect("window");
            let answer = match label {
                "Save" => Answer::Save,
                "Don't save" => Answer::DontSave,
                _ => Answer::Cancel,
            };
            let mut ctl = Ctl::detached();
            self.answer(&mut ctl, i, answer);
        }

        /// Closes the shown tab as Ctrl+W does (asking first when it has changes).
        pub fn close_tab_for_tests(&mut self, surface: SurfaceId) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.request_close_tab(&mut ctl, i);
        }

        /// The tag a paste asked for now in window `surface` carries.
        pub fn paste_tag_for_tests(&self, surface: SurfaceId) -> u64 {
            let i = self.index(surface).expect("window");
            paste_tag(surface, self.windows[i].tab_id)
        }

        /// The clipboard's answer to the paste tagged `tag`.
        pub fn pasted_for_tests(&mut self, tag: u64, text: &str) {
            let mut ctl = Ctl::detached();
            let data = sash_ui::app::Received {
                mime: "text/plain;charset=utf-8".into(),
                bytes: text.as_bytes().to_vec(),
            };
            self.pasted(&mut ctl, tag, Some(data));
        }

        /// Opens `path` as one sent by the shell or Files.
        pub fn open_for_tests(&mut self, path: PathBuf) {
            let mut ctl = Ctl::detached();
            self.open_path(&mut ctl, path);
        }

        /// The same at a line and a column (from the Terminal).
        pub fn open_at_for_tests(&mut self, path: PathBuf, at: (u32, u32)) {
            let mut ctl = Ctl::detached();
            self.open_at(&mut ctl, path, at);
        }

        /// Any input to window `surface` (Ctrl+B is `Input::Shortcut('b')`).
        pub fn input_for_tests(&mut self, surface: SurfaceId, input: Input) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.input(&mut ctl, i, input, Duration::ZERO);
        }

        /// Window `surface` resized to `size` (logical px), as a configure does.
        pub fn resize_for_tests(&mut self, surface: SurfaceId, size: (i32, i32)) {
            let i = self.index(surface).expect("window");
            let w = &mut self.windows[i];
            w.size = size;
            w.ui.resize(size.0, size.1);
            self.rebuild(i);
            self.sync_text_size(i);
        }

        /// Window `surface`'s sidebar.
        pub fn sidebar_state_for_tests(&self, surface: SurfaceId) -> Sidebar {
            let i = self.index(surface).expect("window");
            self.windows[i].sidebar
        }

        /// Whether the text area of window `surface` has the keyboard focus.
        pub fn text_focused_for_tests(&self, surface: SurfaceId) -> bool {
            let i = self.index(surface).expect("window");
            self.windows[i].text_focused()
        }

        /// A key to window `surface`.
        pub fn key_for_tests(&mut self, surface: SurfaceId, key: Key) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.input(&mut ctl, i, Input::Key(key), Duration::ZERO);
        }

        /// The name of the focused sidebar row, if one is focused.
        pub fn focused_row_for_tests(&self, surface: SurfaceId) -> Option<String> {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            w.ui.focused()
                .and_then(|f| w.target(f))
                .and_then(|t| row_name(w, &t))
        }

        /// Focuses the sidebar row named `name`.
        pub fn focus_row_for_tests(&mut self, surface: SurfaceId, name: &str) {
            let i = self.index(surface).expect("window");
            let w = &mut self.windows[i];
            let node = w
                .targets
                .iter()
                .find(|(_, t)| row_name(w, t).as_deref() == Some(name))
                .map(|(n, _)| *n);
            assert!(node.is_some(), "no row {name}");
            w.ui.set_focus(node);
        }

        /// Pointer input to window `surface` (logical px).
        pub fn pointer_for_tests(&mut self, surface: SurfaceId, p: Pointer) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            self.input(&mut ctl, i, Input::Pointer(p), Duration::ZERO);
        }

        /// A key with Ctrl (and Shift) held, to window `surface`.
        pub fn ctrl_key_for_tests(&mut self, surface: SurfaceId, key: Key, shift: bool) {
            let i = self.index(surface).expect("window");
            let mut ctl = Ctl::detached();
            let held = Modifiers {
                ctrl: true,
                shift,
                alt: false,
            };
            self.input(&mut ctl, i, Input::Modifiers(held), Duration::ZERO);
            self.input(&mut ctl, i, Input::Key(key), Duration::ZERO);
            self.input(
                &mut ctl,
                i,
                Input::Modifiers(Modifiers::default()),
                Duration::ZERO,
            );
        }

        /// Where tab `k` of window `surface` is drawn (x, y, w, h), or None when the
        /// row does not show it. Draw first.
        pub fn tab_rect_for_tests(
            &self,
            surface: SurfaceId,
            k: usize,
        ) -> Option<(i32, i32, i32, i32)> {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            let id = match &w.tabs[k] {
                Some(t) => t.id,
                None => w.tab_id,
            };
            let r = w
                .node_of(&Target::Tab(id))
                .and_then(|n| w.ui.drawn_rect(n))?;
            Some((r.x, r.y, r.w, r.h))
        }

        /// Where tab `k`'s close button is (x, y, w, h), if it shows.
        pub fn tab_close_rect_for_tests(
            &self,
            surface: SurfaceId,
            k: usize,
        ) -> Option<(i32, i32, i32, i32)> {
            let i = self.index(surface).expect("window");
            let w = &self.windows[i];
            let id = w.tabs[k].as_ref().map_or(w.tab_id, |t| t.id);
            let r = w
                .node_of(&Target::CloseTab(id))
                .and_then(|n| w.ui.drawn_rect(n))?;
            Some((r.x, r.y, r.w, r.h))
        }

        /// What in the bar is the editor's.
        pub fn bar_items_for_tests(&self, surface: SurfaceId) -> &[Rect] {
            &self.windows[self.index(surface).expect("window")].bar_items
        }

        /// The windows open.
        pub fn windows_for_tests(&self) -> usize {
            self.windows.len()
        }

        /// The document of window `surface`.
        pub fn text_for_tests(&self, surface: SurfaceId) -> String {
            let i = self.index(surface).expect("window");
            self.windows[i].ed.borrow().doc.buf.text()
        }

        pub fn with_doc_for_tests<R>(
            &mut self,
            surface: SurfaceId,
            f: impl FnOnce(&mut Doc) -> R,
        ) -> R {
            let i = self.index(surface).expect("window");
            let r = f(&mut self.windows[i].ed.borrow_mut().doc);
            self.after_change(i, true);
            r
        }

        /// Opens the find bar with `query` (and the replace row with `replace`).
        pub fn find_for_tests(&mut self, surface: SurfaceId, query: &str, replace: Option<&str>) {
            let i = self.index(surface).expect("window");
            self.windows[i].find = Some(Find {
                query: query.to_owned(),
                replace: replace.map(str::to_owned),
            });
            self.refind(i, true);
            self.rebuild(i);
            self.after_change(i, false);
        }

        /// Asks the unsaved-changes question, as closing would.
        pub fn ask_unsaved_for_tests(&mut self, surface: SurfaceId) {
            let i = self.index(surface).expect("window");
            if self.windows[i].ed.borrow().doc.modified() {
                self.ask(i, Ask::Unsaved(After::CloseTab));
            }
        }

        /// The question shown, if any (its title text).
        pub fn asking_for_tests(&self, surface: SurfaceId) -> bool {
            let i = self.index(surface).expect("window");
            self.windows[i].ask.is_some()
        }

        /// The labels of the status bar and the find count, in order.
        pub fn status_for_tests(&self, surface: SurfaceId) -> Vec<String> {
            let i = self.index(surface).expect("window");
            self.windows[i].status_shown.clone()
        }

        /// Sets how the window looks, as the compositor says (focused, own top row).
        pub fn look_for_tests(&mut self, surface: SurfaceId, look: WindowLook) {
            let i = self.index(surface).expect("window");
            self.windows[i].look = look;
            self.windows[i].ed.borrow_mut().focused = look.focused;
            self.rebuild(i);
        }

        /// Saves window `surface` to its file (no compositor: a question stays shown).
        pub fn save_for_tests(&mut self, surface: SurfaceId) -> bool {
            let i = self.index(surface).expect("window");
            let Some(path) = self.windows[i].path.clone() else {
                return false;
            };
            if file::stamp(&path) != self.windows[i].stamp {
                self.windows[i].ask = Some(Ask::ChangedOnDisk(After::Nothing));
                return false;
            }
            let text = self.windows[i].ed.borrow().doc.buf.text();
            match file::save(&path, &text) {
                Ok(stamp) => {
                    self.windows[i].stamp = Some(stamp);
                    self.windows[i].ed.borrow_mut().doc.mark_saved();
                    self.rebuild(i);
                    true
                }
                Err(_) => false,
            }
        }

        pub fn modified_for_tests(&self, surface: SurfaceId) -> bool {
            let i = self.index(surface).expect("window");
            self.windows[i].ed.borrow().doc.modified()
        }

        /// Every interactive widget of window `surface` has a name (the Ui's check).
        pub fn issues_for_tests(&self, surface: SurfaceId) -> usize {
            let i = self.index(surface).expect("window");
            self.windows[i].ui.issues().len()
        }

        /// Window `surface`'s widgets (the layout checks of windows of any size).
        pub fn ui_for_tests(&mut self, surface: SurfaceId) -> &mut sash_ui::Ui {
            let i = self.index(surface).expect("window");
            &mut self.windows[i].ui
        }
    }
}
