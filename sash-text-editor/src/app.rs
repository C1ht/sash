// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's windows (step X1: one file per window). Each window has its own
//! top row (the window buttons and the file's tab, docs/design.md "TEXT EDITOR"), the
//! text, the find bar, the status bar, and the questions it asks in the page ("Save
//! changes?", a name for Save as, a file to open). File names and text are the user's:
//! they are shown, never logged.

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc, time::Duration};

use sash_ui::{
    Input, Key, Modifiers, Pointer, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, EditorEvent, Event, Received, SurfaceId, Transfer, WindowLook, WindowSpec},
    icon::{IconLoader, loader::SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use crate::{
    buffer::{self, Buffer, Pos},
    doc::Doc,
    file::{self, Stamp},
    find,
    highlight::{Highlighter, Lang},
    view::{Editor, TextPainter},
};

/// docs/design.md, "TEXT EDITOR" (logical px).
pub const WINDOW: (u32, u32) = (1500, 960);
pub const MIN_WINDOW: (u32, u32) = (640, 400);
const WINDOW_RADIUS: u32 = 13;
const TOP_ROW: i32 = 55;
const BUTTON: i32 = 34;
const HOVER_SQUARE: i32 = 21;
const HOVER_RADIUS: f32 = 5.0;
const WINDOW_GLYPH: i32 = 15;
const TOOL_GLYPH: i32 = 17;
const RADIUS: f32 = 8.0;
const TAB_GLYPH: i32 = 15;
const DOT: i32 = 8;
const DOT_SLOT: i32 = 19;
const STATUS: i32 = 34;
const FIND_HEIGHT: i32 = 44;
const FIND_FIELD: i32 = 170;
const SMALL_BUTTON: i32 = 28;
const SMALL_RADIUS: f32 = 6.0;
const ASK_WIDTH: i32 = 440;
const MENU_WIDTH: i32 = 233;
/// Two presses this close (and on the same place) are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The text's MIME types, in order of preference (clipboard).
const TEXT_MIMES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];
/// Paste tags carry the window's surface.
const PASTE_TAG: u64 = 1 << 32;
/// The status bar's word count is kept current below this size (bytes); above it,
/// it is counted when the file is opened and saved.
const LIVE_WORDS: usize = 2 * 1024 * 1024;

/// What a pressable node does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Close,
    Maximize,
    Minimize,
    Find,
    Menu,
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
    CloseWindow,
}

impl Item {
    const ALL: [Item; 5] = [
        Item::NewWindow,
        Item::Open,
        Item::Save,
        Item::SaveAs,
        Item::CloseWindow,
    ];

    fn label(self) -> &'static str {
        match self {
            Item::NewWindow => "New window",
            Item::Open => "Open…",
            Item::Save => "Save",
            Item::SaveAs => "Save as…",
            Item::CloseWindow => "Close window",
        }
    }

    fn keys(self) -> &'static str {
        match self {
            Item::NewWindow => "Ctrl+N",
            Item::Open => "Ctrl+O",
            Item::Save => "Ctrl+S",
            Item::SaveAs => "Shift+Ctrl+S",
            Item::CloseWindow => "Ctrl+W",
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
    Close,
}

/// A question shown in the page.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// "Save changes to notes.md?" (closing with unsaved changes).
    Unsaved,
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

struct Win {
    surface: SurfaceId,
    ui: Ui,
    ed: Rc<RefCell<Editor>>,
    path: Option<PathBuf>,
    stamp: Option<Stamp>,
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
        self.path.as_ref().and_then(|p| p.file_name()).map_or_else(
            || "Untitled".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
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

/// The app: its windows and what they share.
pub struct EditorApp {
    windows: Vec<Win>,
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
        if initial.is_empty() {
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
        for w in &mut self.windows {
            w.ui.set_theme(self.theme);
            w.ui.set_glass(self.glass);
            w.ed.borrow_mut().theme = self.theme;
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

    // ---- Windows ---------------------------------------------------------------------

    /// A new window with `doc` (an empty document if None).
    fn open_window(&mut self, ctl: &mut Ctl, file: Option<(PathBuf, String, Stamp)>) -> usize {
        let surface = ctl.create_window(WindowSpec {
            title: "Text Editor".into(),
            app_id: "sash-text-editor".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            own_bar: true,
        });
        let i = self.add_window(surface, file);
        let title = self.windows[i].name();
        ctl.set_title(surface, &format!("{title} – Text Editor"));
        i
    }

    /// The window's state (no Wayland; tests call it).
    fn add_window(&mut self, surface: SurfaceId, file: Option<(PathBuf, String, Stamp)>) -> usize {
        let (path, stamp, doc, lang) = match file {
            Some((path, text, stamp)) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let doc = Doc::from_text(&text);
                let lang = Lang::detect(&name, doc.buf.line(0));
                (Some(path), Some(stamp), doc, lang)
            }
            None => (None, None, Doc::default(), Lang::Plain),
        };
        let words = doc.words();
        let ed = Editor::new(doc, Highlighter::new(lang), self.theme);
        let mut ui = Ui::new(
            Node::column().named("Text Editor"),
            self.theme,
            Surface::Chrome,
        );
        ui.set_glass(self.glass);
        let win = Win {
            surface,
            ui,
            ed: Rc::new(RefCell::new(ed)),
            path,
            stamp,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            scale: 1.0,
            look: WindowLook {
                maximized: false,
                focused: true,
                own_bar: true,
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
            words,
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

    /// Opens `path`: in the window that has it already, in an untouched empty window,
    /// or in a new window; a file that cannot be opened says why.
    fn open_path(&mut self, ctl: &mut Ctl, path: PathBuf) {
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map(|d| d.join(&path))
                .unwrap_or(path)
        };
        if self
            .windows
            .iter()
            .any(|w| w.path.as_deref() == Some(path.as_path()))
        {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "The file".to_owned());
        match file::load(&path) {
            Ok(loaded) => {
                let file = (path, loaded.text, loaded.stamp);
                match self.windows.iter().position(|w| {
                    w.path.is_none()
                        && !w.ed.borrow().doc.modified()
                        && w.ed.borrow().doc.buf.bytes() == 0
                }) {
                    Some(i) => self.load_into(ctl, i, file),
                    None => {
                        self.open_window(ctl, Some(file));
                    }
                }
            }
            Err(e) => {
                let message = format!("{name} {}.", e.reason());
                let i = match self.windows.len() {
                    0 => self.open_window(ctl, None),
                    n => n - 1,
                };
                self.ask(i, Ask::Message(message));
            }
        }
    }

    /// Puts a file in window `i` (it was empty).
    fn load_into(
        &mut self,
        ctl: &mut Ctl,
        i: usize,
        (path, text, stamp): (PathBuf, String, Stamp),
    ) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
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
        }
        w.path = Some(path);
        w.stamp = Some(stamp);
        ctl.set_title(w.surface, &format!("{name} – Text Editor"));
        self.rebuild(i);
    }

    fn close_window(&mut self, ctl: &mut Ctl, i: usize) {
        let w = self.windows.remove(i);
        ctl.destroy(w.surface);
        if self.windows.is_empty() {
            ctl.quit();
        }
    }

    /// Closing asked (the close button, Ctrl+W, the compositor): asks first when the
    /// text has unsaved changes.
    fn request_close(&mut self, ctl: &mut Ctl, i: usize) {
        if self.windows[i].ed.borrow().doc.modified() {
            self.ask(i, Ask::Unsaved);
        } else {
            self.close_window(ctl, i);
        }
    }

    fn apply_blur(&mut self, ctl: &mut Ctl, i: usize) {
        if !ctl.has_blur() {
            return;
        }
        let w = &self.windows[i];
        let (pw, ph) = (
            (w.size.0 as f32 * w.scale) as i32,
            (w.size.1 as f32 * w.scale) as i32,
        );
        let region = self.glass.then(|| (Rect::new(0, 0, pw, ph), WINDOW_RADIUS));
        ctl.set_blur(w.surface, region);
    }

    // ---- Building --------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn rebuild(&mut self, i: usize) {
        let w = &mut self.windows[i];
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
        self.build_top_row(i, root);
        let w = &mut self.windows[i];
        w.ui.add(root, hairline());
        let body = w.ui.add(
            root,
            Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let painter = Rc::new(TextPainter(w.ed.clone()));
        let text = w.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .editable("Text")
                .painter(painter),
        );
        w.text = Some(text);
        if w.find.is_some() {
            self.build_find(i, body);
        }
        if self.windows[i].menu {
            self.build_menu(i, body);
        }
        if self.windows[i].ask.is_some() {
            self.build_ask(i, body);
        }
        let w = &mut self.windows[i];
        w.ui.add(root, hairline());
        self.build_status(i, root);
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
                    t => w.node_of(t),
                })
                .or(w.text)
        };
        w.ui.refocus(want);
        w.title_shown = w.name();
        w.modified_shown = w.ed.borrow().doc.modified();
        w.ui.end_batch();
        self.update_status(i);
    }

    fn build_top_row(&mut self, i: usize, root: NodeId) {
        let maximize = if self.windows[i].look.maximized {
            Symbol::Restore
        } else {
            Symbol::Maximize
        };
        let icons = [
            self.symbol(Symbol::Close),
            self.symbol(maximize),
            self.symbol(Symbol::Minimize),
            self.symbol(Symbol::FileText),
            self.symbol(Symbol::Search),
            self.symbol(Symbol::Menu),
        ];
        let w = &mut self.windows[i];
        let own = w.look.own_bar;
        let row = w.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOP_ROW))
                .padding(insets(0, 13, 0, if own { 3 } else { 13 }))
                .spacing(5)
                .align(Align::Center),
        );
        if own {
            let buttons = w.ui.add(row, Node::row().spacing(2).align(Align::Center));
            let maximize_name = if w.look.maximized {
                "Restore"
            } else {
                "Maximize"
            };
            for (icon, name, target) in [
                (icons[0].clone(), "Close", Target::Close),
                (icons[1].clone(), maximize_name, Target::Maximize),
                (icons[2].clone(), "Minimize", Target::Minimize),
            ] {
                let b = w.ui.add(
                    buttons,
                    Node::stack()
                        .width(Size::Fixed(BUTTON))
                        .height(Size::Fixed(BUTTON))
                        .align(Align::Center)
                        .pressable(name),
                );
                let square = w.ui.add(
                    b,
                    Node::stack()
                        .width(Size::Fixed(HOVER_SQUARE))
                        .height(Size::Fixed(HOVER_SQUARE))
                        .radius(HOVER_RADIUS)
                        .align(Align::Center)
                        .shows_state(),
                );
                let level = if w.look.focused {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                };
                w.ui.add(
                    square,
                    Node::icon(icon).icon_size(WINDOW_GLYPH).level(level),
                );
                w.targets.push((b, target));
            }
            w.ui.add(
                row,
                Node::row().width(Size::Fixed(5)).height(Size::Fixed(1)),
            );
        }
        // The tab: the file's name, and a dot while it has unsaved changes.
        let modified = w.ed.borrow().doc.modified();
        let tab = w.ui.add(
            row,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Strong))
                .padding(insets(0, if modified { 8 } else { 13 }, 0, 13))
                .spacing(8)
                .align(Align::Center),
        );
        w.ui.add(tab, Node::icon(icons[3].clone()).icon_size(TAB_GLYPH));
        w.ui.add(
            tab,
            Node::label(w.name()).text_style(TextStyle::new(13.0, 500)),
        );
        if modified {
            let slot = w.ui.add(
                tab,
                Node::stack()
                    .width(Size::Fixed(DOT_SLOT))
                    .height(Size::Fixed(DOT_SLOT))
                    .align(Align::Center)
                    .named("Unsaved changes"),
            );
            w.ui.add(
                slot,
                Node::stack()
                    .width(Size::Fixed(DOT))
                    .height(Size::Fixed(DOT))
                    .radius(DOT as f32 / 2.0)
                    .fill(Paint::Accent),
            );
        }
        // The rest of the row moves the window (`Win::move_area`).
        w.ui.add(row, Node::spacer());
        let tools = w.ui.add(row, Node::row().spacing(8).align(Align::Center));
        let find_on = w.find.is_some();
        let menu_on = w.menu;
        for (icon, name, target, on) in [
            (icons[4].clone(), "Find", Target::Find, find_on),
            (icons[5].clone(), "Menu", Target::Menu, menu_on),
        ] {
            let mut node = Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name)
                .checked(on);
            node = if on {
                node.fill(Paint::Overlay(Overlay::Strong))
                    .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
            } else {
                node.fill(Paint::Overlay(Overlay::Pressed))
            };
            let b = w.ui.add(tools, node);
            let level = if on {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            w.ui.add(b, Node::icon(icon).icon_size(TOOL_GLYPH).level(level));
            w.targets.push((b, target));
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
                .width(Size::Fixed(FIND_FIELD))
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
                    .width(Size::Fixed(FIND_FIELD))
                    .named("Replace with"),
            );
            w.ui.set_field_text(field, replacement);
            w.replace_field = Some(field);
            w.targets.push((field, Target::ReplaceField));
            small_text_button(w, row, "Replace", Target::ReplaceOne, false);
            small_text_button(w, row, "All", Target::ReplaceAll, false);
        }
    }

    fn build_menu(&mut self, i: usize, body: NodeId) {
        let w = &mut self.windows[i];
        let place = w.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(5, 13, 5, 13))
                .align(Align::End),
        );
        let menu = w.ui.add(
            place,
            Node::column()
                .width(Size::Fixed(MENU_WIDTH))
                .fill(Paint::Surface(Surface::Raised))
                .radius(13.0)
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .padding(insets(5, 5, 5, 5))
                .named("Menu"),
        );
        for item in Item::ALL {
            let row = w.ui.add(
                menu,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(BUTTON))
                    .radius(RADIUS)
                    .padding(insets(0, 10, 0, 10))
                    .align(Align::Center)
                    .pressable(item.label()),
            );
            w.ui.add(row, Node::label(item.label()));
            w.ui.add(row, Node::spacer());
            w.ui.add(row, Node::label(item.keys()).level(TextLevel::Secondary));
            w.targets.push((row, Target::Item(item)));
        }
    }

    fn build_ask(&mut self, i: usize, body: NodeId) {
        let w = &mut self.windows[i];
        let Some(ask) = w.ask.clone() else {
            return;
        };
        let name = w.name();
        let (title, detail, field, answers): Question = match &ask {
            Ask::Unsaved => (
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
                .align(Align::Center),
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
        if modified != w.modified_shown || w.name() != w.title_shown {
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
            }
            ed.reveal_caret();
        }
        if edited && w.find.is_some() {
            self.refind(i, false);
        }
        self.repaint_text(i);
        self.update_status(i);
    }

    fn repaint_text(&mut self, i: usize) {
        let w = &mut self.windows[i];
        if let Some(r) = w.text_rect() {
            w.ui.repaint(r);
        }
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
                    ctl.set_title(w.surface, &format!("{name} – Text Editor"));
                }
                w.ed.borrow_mut().doc.mark_saved();
                w.words = w.ed.borrow().doc.words();
                w.ask = None;
                if after == After::Close {
                    self.close_window(ctl, i);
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
            (Ask::Unsaved, Answer::Save) => self.save(ctl, i, After::Close, false),
            (Ask::Unsaved, Answer::DontSave) => self.close_window(ctl, i),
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
        self.windows[i].menu = false;
        self.rebuild(i);
        match item {
            Item::NewWindow => {
                self.open_window(ctl, None);
            }
            Item::Open => self.ask(i, Ask::Open),
            Item::Save => self.save(ctl, i, After::Nothing, false),
            Item::SaveAs => self.ask(i, Ask::SaveAs(After::Nothing)),
            Item::CloseWindow => self.request_close(ctl, i),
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
            ('w', _) => self.request_close(ctl, i),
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
            ('v', _) => ctl.paste(PASTE_TAG | u64::from(self.windows[i].surface), &TEXT_MIMES),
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
            // Ctrl+Tab leaves the text (the window buttons, Find and the menu stay
            // reachable from the keyboard; PROPOSAL).
            Key::Tab if ctrl => return false,
            Key::BackTab if ctrl => return false,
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
            Key::F2 | Key::Menu => return false,
        };
        drop(ed);
        self.after_change(i, edited);
        true
    }

    fn scroll(&mut self, i: usize, dx: f32, dy: f32) {
        if self.windows[i].ed.borrow_mut().scroll_by(dx, dy) {
            self.repaint_text(i);
        }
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
                let pos = w.ed.borrow().pos_at(lx, ly);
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
        let w = &mut self.windows[i];
        if let Input::Key(Key::F3) = input
            && w.find.is_some()
        {
            self.step_match(i, !self.mods.shift);
            self.flush(ctl, i);
            return;
        }
        // Ctrl+Tab from the text: Tab for the Ui.
        let input = match input {
            Input::Key(Key::Tab) if self.mods.ctrl && self.mods.shift => Input::Key(Key::BackTab),
            other => other,
        };
        if let Input::Pointer(p) = input {
            match p {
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
            if self.text_pointer(i, p, now) {
                self.flush(ctl, i);
                return;
            }
            let w = &mut self.windows[i];
            if let Pointer::Press { x, y } = p {
                let hit = w.ui.hit(x, y);
                // A press on the top row's empty part moves the window.
                if hit.is_none() && y < f64::from(TOP_ROW) && w.look.own_bar {
                    ctl.move_window(w.surface);
                    return;
                }
                // A press outside the menu closes it.
                if w.menu
                    && !hit
                        .and_then(|h| w.target(h))
                        .is_some_and(|t| matches!(t, Target::Item(_) | Target::Menu))
                {
                    w.menu = false;
                    self.rebuild(i);
                }
            }
        }
        let w = &mut self.windows[i];
        let damage = View::input(&mut w.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(w.surface, *rect);
        }
        self.react(ctl, i);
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
                        w.menu = false;
                        self.rebuild(i);
                    } else if w.find.is_some() {
                        self.close_find(i);
                    }
                }
                UiEvent::Scroll(_) | UiEvent::Menu(_) | UiEvent::Changed(_) => {}
            }
        }
    }

    fn activate(&mut self, ctl: &mut Ctl, i: usize, target: Target) {
        let surface = self.windows[i].surface;
        match target {
            Target::Close => self.request_close(ctl, i),
            Target::Maximize => {
                let on = !self.windows[i].look.maximized;
                ctl.set_maximized(surface, on);
            }
            Target::Minimize => ctl.minimize_window(surface),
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
                    let first = w.node_of(&Target::Item(Item::NewWindow));
                    w.ui.set_focus(first);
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
        if let Some(w) = self.windows.get_mut(i) {
            for rect in w.ui.take_damage().rects() {
                ctl.damage(w.surface, *rect);
            }
        }
    }

    fn pasted(&mut self, ctl: &mut Ctl, surface: SurfaceId, data: Option<Received>) {
        let Some(i) = self.index(surface) else {
            return;
        };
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

impl App for EditorApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut sash_ui::Canvas) {
        if let Some(i) = self.index(surface) {
            self.windows[i].ui.draw(canvas);
        }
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
            }
            Event::Closed { surface } => {
                if let Some(i) = self.index(surface) {
                    self.request_close(ctl, i);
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
                self.pasted(ctl, (tag & 0xffff_ffff) as SurfaceId, data);
            }
            Event::Editor(EditorEvent::NewDocument) => {
                self.open_window(ctl, None);
            }
            Event::Editor(EditorEvent::Open(path)) => self.open_path(ctl, path),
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
        self.index(surface)
            .is_some_and(|i| self.windows[i].ui.animating())
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if let Some(i) = self.index(surface) {
            for rect in View::frame(&mut self.windows[i].ui, now).rects() {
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

        /// Every window's text, in the order they opened.
        pub fn texts_for_tests(&self) -> Vec<String> {
            self.windows
                .iter()
                .map(|w| w.ed.borrow().doc.buf.text())
                .collect()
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
                self.ask(i, Ask::Unsaved);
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
    }
}
