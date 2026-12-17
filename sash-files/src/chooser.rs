// SPDX-License-Identifier: Apache-2.0

//! The file dialog (owner, 2026-12-17; docs/file-chooser-investigation.md, step C1): Files
//! started by sash-wm with `--file-chooser` in the file dialog role, serving one portal
//! request the shell passes over an inherited socket (wire.rs).
//!
//! C1 is the plumbing and a minimal Open: the folder as a list (folders first, hidden
//! files left out), the parent folder button, one file chosen by a click or the keys,
//! Open and Cancel. It returns file:// URIs only (uri.rs). Nothing else of Files is in
//! it: no rename, Trash, clipboard, drag and drop, tabs, drives or state file; it
//! launches nothing. In folder mode (`directory`) only folders show and Open takes the
//! chosen folder, else the shown one. Filters, choices, several files, the sidebar,
//! the grid, typing a path and search come in C2; Save and SaveFiles in C3 (a request
//! for them ends at once: the shell answers "other").
//!
//! The window is a dialog of the asking app's window (an imported xdg-foreign handle),
//! modal when the app asked, and asks for focus with the shell's token when it has one.
//! Everything from the request (title, labels, paths) and every name shown is client
//! text or the user's data: never logged or recorded.

pub mod wire;

use std::{
    cell::RefCell,
    io,
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Key, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, DialogSpec, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, loader::SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use crate::listing::{self, Entry, Kind};
use wire::{Answer, Ask, Call};

/// docs/design.md, "FILE DIALOG" (PROPOSAL; logical px).
pub const WINDOW: (u32, u32) = (987, 610);
pub const MIN_WINDOW: (u32, u32) = (610, 377);
pub const FOOTER: i32 = 55;
/// As Files (docs/design.md, "FILES").
const TOOLBAR: i32 = 55;
const ROW: i32 = 34;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const LIST_ICON: i32 = 21;
const GAP: i32 = 8;
const WINDOW_RADIUS: u32 = 13;

/// The argument sash-wm starts Files with for the dialog.
pub const ARGUMENT: &str = "--file-chooser";
/// The variable naming the inherited socket's descriptor number.
pub const SOCKET_VARIABLE: &str = "SASH_FILE_CHOOSER_FD";
/// How long the dialog waits for the shell's request after it starts.
const REQUEST_WAIT: Duration = Duration::from_secs(13);
/// The shell closed its end (Close, or the shell went away): the dialog ends.
const SOCKET_CLOSED: u64 = 1;

/// The socket sash-wm passed, taken once: only a descriptor above stderr that is an
/// open socket and not the Wayland connection's. It is made close-on-exec.
pub fn take_socket() -> io::Result<UnixStream> {
    let refuse = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    let number: i32 = std::env::var(SOCKET_VARIABLE)
        .map_err(|_| refuse("no socket"))?
        .parse()
        .map_err(|_| refuse("not a descriptor number"))?;
    let wayland: Option<i32> = std::env::var("WAYLAND_SOCKET")
        .ok()
        .and_then(|v| v.parse().ok());
    if number <= 2 || Some(number) == wayland {
        return Err(refuse("not a usable descriptor"));
    }
    // It must be open before it is owned.
    // SAFETY: only borrowed for one fcntl call; F_GETFD on a closed number fails with
    // EBADF and touches nothing.
    let flags = nix::fcntl::fcntl(
        unsafe { std::os::fd::BorrowedFd::borrow_raw(number) },
        nix::fcntl::FcntlArg::F_GETFD,
    );
    if flags.is_err() {
        return Err(refuse("not open"));
    }
    // SAFETY: the descriptor is open (checked above), was inherited for this purpose
    // and nothing else in the process owns it (taken once, before anything connects).
    let fd = unsafe { OwnedFd::from_raw_fd(number) };
    let st = nix::sys::stat::fstat(&fd).map_err(io::Error::from)?;
    let kind = nix::sys::stat::SFlag::from_bits_truncate(st.st_mode);
    if kind & nix::sys::stat::SFlag::S_IFMT != nix::sys::stat::SFlag::S_IFSOCK {
        return Err(refuse("not a socket"));
    }
    nix::fcntl::fcntl(
        &fd,
        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC),
    )
    .map_err(io::Error::from)?;
    Ok(UnixStream::from(fd))
}

/// Reads the shell's request from `socket` (waiting at most REQUEST_WAIT).
pub fn read_request(socket: &mut UnixStream) -> io::Result<Ask> {
    socket.set_read_timeout(Some(REQUEST_WAIT))?;
    let body = wire::read_message(socket)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no request"))?;
    socket.set_read_timeout(None)?;
    Ok(wire::decode_ask(&body)?)
}

/// One entry of the shown folder.
#[derive(Clone)]
struct Row {
    entry: Entry,
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Up,
    Row(usize),
    Cancel,
    Accept,
}

/// The dialog.
pub struct ChooserApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    ask: Ask,
    theme: Theme,
    loader: Rc<RefCell<IconLoader>>,
    values: std::collections::HashMap<String, String>,
    blur: bool,
    glass: bool,
    pub scale: f32,
    size: (i32, i32),
    /// The folder shown and its entries (folders first, by name).
    pub folder: PathBuf,
    /// The home folder: shown as `~` in the path.
    home: Option<PathBuf>,
    rows: Vec<Row>,
    failed: bool,
    pub selected: Option<usize>,
    pub top: usize,
    scrolled: i32,
    targets: Vec<(NodeId, Target)>,
    last_activation: Option<(usize, Duration)>,
    now: Duration,
    focus_after: Option<Target>,
    /// Where the answer goes (None in tests: kept in `answered`).
    socket: Option<UnixStream>,
    /// The answer given (tests read it; the dialog ends after it).
    pub answered: Option<Answer>,
}

impl ChooserApp {
    /// The dialog for `ask`, starting in its current folder when that is an absolute
    /// folder, else in `home`, else at "/".
    pub fn new(ask: Ask, home: Option<PathBuf>, socket: Option<UnixStream>) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(
            Node::column().named(dialog_name(&ask)),
            theme,
            Surface::Chrome,
        );
        let start = ask
            .current_folder
            .as_ref()
            .map(|b| PathBuf::from(std::ffi::OsStr::from_bytes(b)))
            .filter(|p| p.is_absolute() && p.is_dir())
            .or_else(|| home.clone())
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut app = Self {
            ui,
            surface: None,
            ask,
            theme,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            values: std::collections::HashMap::new(),
            blur: false,
            glass: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            folder: start.clone(),
            home,
            rows: Vec::new(),
            failed: false,
            selected: None,
            top: 0,
            scrolled: 0,
            targets: Vec::new(),
            last_activation: None,
            now: Duration::ZERO,
            focus_after: None,
            socket,
            answered: None,
        };
        app.go(start);
        app
    }

    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    /// Opens the dialog window and starts watching the socket.
    pub fn start(&mut self, ctl: &mut Ctl) {
        let title = if self.ask.title.is_empty() {
            dialog_name(&self.ask).to_owned()
        } else {
            self.ask.title.clone()
        };
        self.surface = Some(ctl.create_dialog(
            WindowSpec {
                title,
                app_id: "sash-files".into(),
                size: WINDOW,
                min_size: MIN_WINDOW,
                own_bar: false,
            },
            DialogSpec {
                parent: self.ask.parent.clone(),
                modal: self.ask.modal,
                token: self.ask.token.clone(),
            },
        ));
        self.blur = ctl.has_blur();
        self.apply_theme();
        // The shell's end closing (Close, the shell gone) ends the dialog.
        if let Some(watch) = self.socket.as_ref().and_then(|s| s.try_clone().ok()) {
            let waker = ctl.waker();
            let spawned = std::thread::Builder::new()
                .name("sash-chooser-watch".into())
                .spawn(move || {
                    let mut watch = watch;
                    let mut byte = [0u8; 1];
                    // Nothing more is ever sent: any return is the end.
                    let _ = io::Read::read(&mut watch, &mut byte);
                    waker.wake(SOCKET_CLOSED);
                });
            if spawned.is_err() {
                ctl.quit();
            }
        }
    }

    // ---- State -------------------------------------------------------------------

    /// Shows `folder` (read at once; C2 moves it to the disk thread).
    pub fn go(&mut self, folder: PathBuf) {
        let read = listing::read(&folder, listing::MAX_ENTRIES);
        let mut entries = read.entries;
        entries.retain(|e| !self.ask.directory || e.kind == Kind::Folder);
        entries.sort_by(|a, b| {
            (b.kind == Kind::Folder)
                .cmp(&(a.kind == Kind::Folder))
                .then_with(|| listing::natural(a.name.as_bytes(), b.name.as_bytes()))
        });
        self.rows = entries
            .into_iter()
            .map(|entry| Row {
                path: listing::child(&folder, &entry.name),
                entry,
            })
            .collect();
        self.failed = read.failed;
        self.folder = folder;
        self.selected = None;
        self.top = 0;
        self.scrolled = 0;
        self.last_activation = None;
        self.rebuild();
    }

    /// The names shown (tests).
    pub fn names(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|r| r.entry.name.to_string_lossy().into_owned())
            .collect()
    }

    fn up(&mut self) {
        if let Some(parent) = self.folder.parent().map(Path::to_path_buf) {
            self.go(parent);
        }
    }

    /// Opens row `index`: a folder is entered; a file is chosen (Open mode).
    fn open(&mut self, index: usize, ctl: Option<&mut Ctl>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        if row.entry.kind == Kind::Folder {
            self.go(row.path);
            return;
        }
        if !self.ask.directory && row.entry.kind == Kind::File {
            self.selected = Some(index);
            self.accept(ctl);
        }
    }

    /// What Open would give: the chosen file, or in folder mode the chosen folder or
    /// the shown one.
    pub fn chosen(&self) -> Option<PathBuf> {
        let row = self.selected.and_then(|i| self.rows.get(i));
        if self.ask.directory {
            return Some(
                row.map(|r| r.path.clone())
                    .unwrap_or_else(|| self.folder.clone()),
            );
        }
        row.filter(|r| r.entry.kind == Kind::File)
            .map(|r| r.path.clone())
    }

    fn accept(&mut self, ctl: Option<&mut Ctl>) {
        let Some(path) = self.chosen() else {
            return;
        };
        let uri = crate::uri::to_uri(&path);
        let answer = Answer::Chosen {
            uris: vec![uri],
            // C1 offers no filters or choices: none is echoed back.
            current_filter: None,
            choices: Vec::new(),
        };
        self.finish(answer, ctl);
    }

    pub fn cancel(&mut self, ctl: Option<&mut Ctl>) {
        self.finish(Answer::Cancelled, ctl);
    }

    /// Sends the answer (once) and ends the dialog.
    fn finish(&mut self, answer: Answer, ctl: Option<&mut Ctl>) {
        if self.answered.is_some() {
            return;
        }
        if let Some(socket) = &mut self.socket {
            // A URI the wire refuses (a path too long): nothing is sent; the shell
            // sees the end and answers "other".
            if let Ok(framed) = wire::encode_answer(&answer) {
                let _ = wire::write_message(socket, &framed);
            }
        }
        self.answered = Some(answer);
        if let Some(ctl) = ctl {
            ctl.quit();
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = Some(index);
        self.reveal();
        self.focus_after = Some(Target::Row(index));
        self.rebuild();
    }

    // ---- Layout ------------------------------------------------------------------

    fn visible_rows(&self) -> usize {
        let list = self.size.1 - TOOLBAR - FOOTER - 2;
        (list / ROW).max(1) as usize
    }

    fn reveal(&mut self) {
        let Some(i) = self.selected else {
            return;
        };
        let fit = self.visible_rows();
        if i < self.top {
            self.top = i;
        } else if i >= self.top + fit {
            self.top = i + 1 - fit;
        }
    }

    fn clamp_top(&mut self) {
        let fit = self.visible_rows();
        self.top = self.top.min(self.rows.len().saturating_sub(fit));
    }

    pub fn scroll(&mut self, dy: i32) {
        self.scrolled += dy;
        let steps = self.scrolled / ROW;
        if steps == 0 {
            return;
        }
        self.scrolled -= steps * ROW;
        self.top = if steps < 0 {
            self.top.saturating_sub(steps.unsigned_abs() as usize)
        } else {
            self.top + steps as usize
        };
        self.clamp_top();
        self.rebuild();
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.clamp_top();
        self.rebuild();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.rebuild();
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    pub fn rebuild(&mut self) {
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self) {
        let focused = self
            .ui
            .focused()
            .and_then(|f| self.targets.iter().find(|(n, _)| *n == f))
            .map(|(_, t)| t.clone());
        self.targets.clear();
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
        self.build_list(root);
        self.ui.add(root, hairline());
        self.build_footer(root);
        if let Some(t) = self.focus_after.take().or(focused) {
            let node = self.targets.iter().find(|(_, x)| *x == t).map(|(n, _)| *n);
            self.ui.set_focus(node);
        }
    }

    fn build_toolbar(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .padding(insets(0, 13, 0, 13))
                .spacing(GAP)
                .align(Align::Center),
        );
        let can_go_up = self.folder.parent().is_some();
        let up = self.ui.add(
            bar,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Parent folder")
                .disabled(!can_go_up),
        );
        let level = if can_go_up {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            up,
            Node::icon(self.symbol(Symbol::ArrowUp))
                .icon_size(GLYPH)
                .level(level),
        );
        self.targets.push((up, Target::Up));
        // Under the home folder the path starts with `~`, as in Files' path bar.
        let shown = match self.home.as_deref().map(|h| self.folder.strip_prefix(h)) {
            Some(Ok(rest)) if rest.as_os_str().is_empty() => b"~".to_vec(),
            Some(Ok(rest)) => [b"~/", rest.as_os_str().as_bytes()].concat(),
            _ => self.folder.as_os_str().as_bytes().to_vec(),
        };
        let path = ClientText::new(&shown);
        self.ui.add(
            bar,
            Node::label(path)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
    }

    fn build_list(&mut self, root: NodeId) {
        let list = self.ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(GAP, 13, GAP, 13))
                .named("Folder contents"),
        );
        if self.rows.is_empty() {
            let text = if self.failed {
                "This folder cannot be read"
            } else {
                "This folder is empty"
            };
            self.ui
                .add(list, Node::label(text).level(TextLevel::Secondary));
            return;
        }
        let end = (self.top + self.visible_rows()).min(self.rows.len());
        for index in self.top..end {
            self.row(list, index);
        }
    }

    fn row(&mut self, parent: NodeId, index: usize) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        let name = ClientText::new(row.entry.name.as_bytes());
        let selected = self.selected == Some(index);
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 13, 0, 13))
            .spacing(13)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name.clone())
            .checked(selected);
        if selected {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, node);
        self.targets.push((id, Target::Row(index)));
        let symbol = if row.entry.kind == Kind::Folder {
            Symbol::Folder
        } else {
            Symbol::File
        };
        self.ui
            .add(id, Node::icon(self.symbol(symbol)).icon_size(LIST_ICON));
        self.ui.add(
            id,
            Node::label(name)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
    }

    fn build_footer(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(FOOTER))
                .padding(insets(0, 21, 0, 21))
                .spacing(GAP)
                .align(Align::Center),
        );
        self.ui.add(bar, Node::spacer());
        let cancel = self.ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Cancel"),
        );
        self.ui
            .add(cancel, Node::label("Cancel").text_style(TextStyle::LABEL));
        self.targets.push((cancel, Target::Cancel));
        let label: sash_ui::Text = match &self.ask.accept_label {
            Some(l) if !l.is_empty() => ClientText::from(l.as_str()).into(),
            _ if self.ask.directory => "Select".into(),
            _ => "Open".into(),
        };
        let accept = self.ui.add(
            bar,
            Node::button(label)
                .accent()
                .height(Size::Fixed(BUTTON))
                .disabled(self.chosen().is_none()),
        );
        self.targets.push((accept, Target::Accept));
    }

    // ---- Settings ----------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    /// The appearance, accent and glass from the settings (dark, no blur while none
    /// came), as Files.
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
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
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

    // ---- Input -------------------------------------------------------------------

    /// Keys the dialog handles itself; true when the widgets should see the input.
    pub fn input(&mut self, input: &Input, now: Duration, ctl: Option<&mut Ctl>) -> bool {
        self.now = now;
        let focused = self
            .ui
            .focused()
            .and_then(|f| self.targets.iter().find(|(n, _)| *n == f))
            .map(|(_, t)| t.clone());
        let on_list = matches!(focused, None | Some(Target::Row(_)));
        match input {
            Input::Key(Key::Down) if on_list && !self.rows.is_empty() => {
                let to = self
                    .selected
                    .map_or(0, |i| (i + 1).min(self.rows.len() - 1));
                self.select(to);
                false
            }
            Input::Key(Key::Up) if on_list && !self.rows.is_empty() => {
                let to = self.selected.map_or(0, |i| i.saturating_sub(1));
                self.select(to);
                false
            }
            Input::Key(Key::Home) if on_list && !self.rows.is_empty() => {
                self.select(0);
                false
            }
            Input::Key(Key::End) if on_list && !self.rows.is_empty() => {
                self.select(self.rows.len() - 1);
                false
            }
            Input::Key(Key::Enter) if on_list => {
                match self.selected {
                    Some(i) => self.open(i, ctl),
                    None => self.accept(ctl),
                }
                false
            }
            Input::Key(Key::Backspace) if on_list => {
                self.up();
                false
            }
            _ => true,
        }
    }

    /// What the widgets reported.
    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self
                        .targets
                        .iter()
                        .find(|(n, _)| *n == node)
                        .map(|(_, t)| t.clone())
                    else {
                        continue;
                    };
                    match target {
                        Target::Up => self.up(),
                        Target::Cancel => self.cancel(ctl.as_deref_mut()),
                        Target::Accept => self.accept(ctl.as_deref_mut()),
                        Target::Row(index) => {
                            // A second activation of the same row soon after: open it.
                            let double = self.last_activation.is_some_and(|(i, at)| {
                                i == index
                                    && self.now.saturating_sub(at) <= crate::app::DOUBLE_CLICK
                            });
                            if double {
                                self.last_activation = None;
                                self.open(index, ctl.as_deref_mut());
                            } else {
                                self.last_activation = Some((index, self.now));
                                self.select(index);
                            }
                        }
                    }
                }
                UiEvent::Escape => self.cancel(ctl.as_deref_mut()),
                UiEvent::Scroll(dy) => self.scroll(dy),
                _ => {}
            }
        }
    }
}

fn dialog_name(ask: &Ask) -> &'static str {
    match (ask.call, ask.directory) {
        (Call::Open, true) => "Select a folder",
        (Call::Open, false) => "Open a file",
        (Call::Save, _) => "Save a file",
        (Call::SaveFiles, _) => "Save files",
    }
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

impl App for ChooserApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } if Some(surface) == self.surface => {
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                View::configure(&mut self.ui, size);
                self.clamp_top();
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
            }
            // The window closed by its bar: cancelled.
            Event::Closed { surface } if Some(surface) == self.surface => {
                self.cancel(Some(ctl));
                ctl.quit();
            }
            Event::Input {
                surface,
                input,
                now,
            } if Some(surface) == self.surface => {
                if self.input(&input, now, Some(ctl)) {
                    let damage = View::input(&mut self.ui, input, now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.react(Some(ctl));
                ctl.damage_all(surface);
            }
            Event::Woken { tag: SOCKET_CLOSED } => {
                // Closed by the portal (or the shell went away): nothing more is said.
                self.socket = None;
                ctl.quit();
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

/// The dialog as main.rs starts it (`sash-files --file-chooser`): the socket, the
/// request, then the window until the user answers or the shell closes the call.
/// Errors carry no content.
pub fn run() -> Result<(), String> {
    let mut socket = take_socket().map_err(|e| e.to_string())?;
    let ask = read_request(&mut socket).map_err(|e| e.to_string())?;
    if ask.call != Call::Open {
        // Save and SaveFiles are C3: the shell sees the end and answers "other".
        return Err("this kind of dialog is not offered yet".into());
    }
    let app = ChooserApp::new(ask, crate::places::home(), Some(socket));
    sash_ui::app::Runtime::connect_env(app, |a, ctl| a.start(ctl))
        .and_then(sash_ui::app::Runtime::run)
        .map_err(|e| e.to_string())
}
