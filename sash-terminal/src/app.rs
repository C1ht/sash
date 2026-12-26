// SPDX-License-Identifier: Apache-2.0

//! The Terminal's window (docs/design.md, "TERMINAL"): the cells on one sheet of glass,
//! Sash's bar over it, and what floats above: the menus, two questions and the pill.
//!
//! Keys go to the shell as they are (`App::raw_keys`) unless a menu or a question is open.

mod build;

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration, time::Instant};

use alacritty_terminal::{
    index::{Point, Side},
    term::TermMode,
};
use sash_text::TextStack;
use sash_ui::{
    Canvas, IconLoader, Rect, Ui, UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, TextCursor, Transfer, WindowLook, WindowSpec},
    controls::Icons,
    input::{Input, Key, Modifiers, Pointer, RawKey, Stroke},
    scroll::Glide,
    theme::{Surface, Theme},
    tree::{Node, NodeId},
    window_bar,
};

use crate::{
    engine::{Ask, Engine, GridSize, Known},
    front::{self, Front},
    grid::{Colors, Picture},
    keys,
    mouse::{self, Act, Button},
    paste,
    shell::{Ended, Shell, Size, Spec},
};

/// The window as it opens (100 columns and 30 lines) and at its smallest.
pub const WINDOW: (u32, u32) = (826, 570);
pub const MIN_WINDOW: (u32, u32) = (280, 120);
const WINDOW_RADIUS: u32 = 13;
/// Around the text.
pub const PADDING: i32 = 13;

/// The text's size: as it opens, and the range (PROPOSAL).
pub const TEXT: i32 = 13;
pub const TEXT_RANGE: std::ops::RangeInclusive<i32> = 8..=34;

/// How long what was printed is read before the window looks at its other events
/// (PROPOSAL): Ctrl+C stays quick in a flood.
const READING: Duration = Duration::from_millis(2);
/// What is read at a time.
const CHUNK: usize = 16 * 1024;
/// From this many changed pixels on, a picture is followed by at least this long a pause:
/// about 120 a second (the owner's answer, 2026-12-26).
const HEAVY: i64 = 4_000_000;
const HEAVY_PAUSE: Duration = Duration::from_micros(8300);
/// How long after the last output or key the kernel is asked what runs (PROPOSAL).
const LOOK_AFTER: Duration = Duration::from_millis(89);
/// How long a passing message and the text size show (PROPOSAL).
const PASSING: Duration = Duration::from_millis(1597);
/// Two presses this close are a double click (as in Files).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// While text is selected past the window's edge: a line this often (PROPOSAL).
const PULL: Duration = Duration::from_millis(34);

mod tag {
    // Wakes.
    pub const SHELL: u64 = 1;
    // Timers.
    pub const READ: u64 = 1;
    pub const HELD: u64 = 2;
    pub const LOOK: u64 = 3;
    pub const PASSING: u64 = 4;
    pub const REFRESH: u64 = 5;
    pub const PULL: u64 = 6;
    // The clipboard.
    pub const PASTE: u64 = 1;
}

const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// What a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Menu,
    NewWindow,
    Clear,
    Larger,
    Smaller,
    Copy,
    Paste,
    ToBottom,
    StartAgain,
    CloseWindow,
    /// A question's answers.
    Cancel,
    Yes,
}

/// A question over the window. No Debug: it holds what is pasted.
#[derive(Clone, PartialEq)]
enum Question {
    Paste(String),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    /// Behind the bar's dots.
    Bar,
    /// At the pointer (logical).
    Text(i32, i32),
}

/// What the pill at the bottom says when it says something for a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Passing {
    Size(i32),
    Says(&'static str),
}

/// The pointer's work on the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hold {
    #[default]
    None,
    Selecting,
    /// The program has the button.
    Reported(Button),
}

pub struct TerminalApp {
    pub ui: Ui,
    icons: Icons,
    theme: Theme,
    values: HashMap<String, String>,
    blur: bool,
    glass: bool,
    surface: Option<SurfaceId>,
    size: (i32, i32),
    scale: f32,
    look: WindowLook,
    /// The keyboard is on the window.
    focused: bool,
    mods: Modifiers,

    spec: Spec,
    home: Option<std::path::PathBuf>,
    shell: Option<Shell>,
    ended: bool,
    /// It could not even start.
    failed: bool,
    engine: Engine,
    stack: TextStack,
    picture: Rc<RefCell<Picture>>,
    text: i32,
    /// Printed and not read yet, from `read_from` on.
    inbox: Vec<u8>,
    read_from: usize,
    /// The shell's end, seen while there was still something to read.
    end: Option<Ended>,
    front: Front,
    looking: bool,
    refreshing: bool,
    /// A READ timer is on its way.
    to_read: bool,
    /// No picture before this (after a very large one).
    rest_until: Option<Instant>,

    question: Option<Question>,
    menu: Option<Menu>,
    passing: Option<Passing>,
    passing_until: Duration,
    /// Shown now: the view is above the bottom.
    is_back: bool,
    grid: Option<NodeId>,
    pill: Option<NodeId>,
    menu_node: Option<NodeId>,
    targets: Vec<(NodeId, Do)>,
    moved: Vec<window_bar::Row<Do>>,
    bar_items: Vec<Rect>,
    /// The bar just made, until it is laid out.
    bar: Option<(window_bar::Built<Do>, window_bar::Place)>,

    hold: Hold,
    pointer: Option<(f64, f64)>,
    told_cell: Option<(usize, usize)>,
    last_press: Option<(Duration, Point, u8)>,
    wheel: f64,
    /// The history on its way to where the engine already is (device pixels).
    glide: Glide,
    pulling: bool,
    /// Keys the window took itself: their release is not the program's.
    taken: Vec<u32>,
    now: Duration,
    title: Option<String>,
}

impl TerminalApp {
    pub fn new(spec: Spec) -> Self {
        let theme = Theme::dark();
        let mut ui = Ui::new(Node::stack().named("Terminal"), theme, Surface::Chrome);
        ui.set_transparent();
        ui.set_glass_kind(sash_theme::Glass::App);
        let mut stack = TextStack::new();
        let colors = Colors {
            terminal: theme.tokens.terminal(),
        };
        let picture = Picture::new(&mut stack, TEXT as f32, 1.0, colors);
        let home = spec.env.iter().find(|(k, _)| k == "HOME");
        let home = home.map(|(_, v)| std::path::PathBuf::from(v));
        let mut app = Self {
            ui,
            icons: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            values: HashMap::new(),
            blur: false,
            glass: false,
            surface: None,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            scale: 1.0,
            look: WindowLook::default(),
            focused: false,
            mods: Modifiers::default(),
            spec,
            home,
            shell: None,
            ended: false,
            failed: false,
            engine: Engine::new(GridSize {
                columns: 100,
                lines: 30,
            }),
            stack,
            picture: Rc::new(RefCell::new(picture)),
            text: TEXT,
            inbox: Vec::new(),
            read_from: 0,
            end: None,
            front: Front::default(),
            looking: false,
            refreshing: false,
            to_read: false,
            rest_until: None,
            question: None,
            menu: None,
            passing: None,
            passing_until: Duration::ZERO,
            is_back: false,
            grid: None,
            pill: None,
            menu_node: None,
            targets: Vec::new(),
            moved: Vec::new(),
            bar_items: Vec::new(),
            bar: None,
            hold: Hold::None,
            pointer: None,
            told_cell: None,
            last_press: None,
            wheel: 0.0,
            glide: Glide::default(),
            pulling: false,
            taken: Vec::new(),
            now: Duration::ZERO,
            title: None,
        };
        app.rebuild();
        app
    }

    /// Opens the window; the shell starts once its size is known (`Event::Configured`), so
    /// that it never sees another.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Terminal".into(),
            app_id: "sash-terminal".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.blur = ctl.has_blur();
        self.apply_theme();
        self.rebuild();
    }

    // ---- The shell -----------------------------------------------------------------

    fn start_shell(&mut self, ctl: &mut Ctl) {
        let waker = ctl.waker();
        let size = self.pty_size();
        self.shell = Shell::start(&self.spec, size, move || waker.wake(tag::SHELL)).ok();
        self.failed = self.shell.is_none();
        self.ended = self.failed;
        self.end = None;
        self.inbox.clear();
        self.read_from = 0;
        self.front = Front::default();
    }

    /// Runs a new shell in the window; what is on the screen stays above it.
    fn start_again(&mut self, ctl: &mut Ctl) {
        self.start_shell(ctl);
        // What the last program left on is not for the next one: its modes, not its text.
        self.engine
            .read(b"\x1b[?1049l\x1b[!p\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l");
        self.engine
            .read(b"\x1b[?1l\x1b[?1004l\x1b[?2004l\x1b[?25h\x1b[<16u\x1b[0m\r\n");
    }

    fn pty_size(&self) -> Size {
        let cell = self.picture.borrow().cell();
        let grid = self.engine.size();
        let of = |v: i32| u16::try_from(v).unwrap_or(u16::MAX);
        Size {
            columns: grid.columns as u16,
            lines: grid.lines as u16,
            width: of(grid.columns as i32 * cell.width),
            height: of(grid.lines as i32 * cell.height),
        }
    }

    /// Reads when the window's other events had their turn. Not at the wake itself: wakes
    /// that come while one is handled are handled before anything else, so a program that
    /// prints without a pause would keep keys and pictures waiting.
    fn read_soon(&mut self, ctl: &mut Ctl) {
        if !std::mem::replace(&mut self.to_read, true) {
            ctl.timer(tag::READ, Duration::ZERO);
        }
    }

    /// Reads what was printed, for `READING` at most; the rest after the other events.
    fn read(&mut self, ctl: &mut Ctl) {
        let start = Instant::now();
        let mut any = false;
        loop {
            if self.read_from >= self.inbox.len() {
                self.read_from = 0;
                if let Some(end) = self.end.take() {
                    self.inbox = Vec::new();
                    self.shell_ended(end);
                    break;
                }
                let Some(shell) = &self.shell else {
                    break;
                };
                self.end = shell.take(&mut self.inbox);
                if self.inbox.is_empty() {
                    if self.end.is_some() {
                        continue;
                    }
                    break;
                }
            }
            any = true;
            let to = (self.read_from + CHUNK).min(self.inbox.len());
            self.engine.read(&self.inbox[self.read_from..to]);
            self.read_from = to;
            self.answer(ctl);
            if start.elapsed() >= READING {
                self.read_soon(ctl);
                break;
            }
        }
        if any {
            self.look_soon(ctl);
            if let Some(until) = self.engine.held_until() {
                ctl.timer(tag::HELD, until.saturating_duration_since(Instant::now()));
            }
        }
        self.refresh(ctl);
    }

    fn shell_ended(&mut self, _how: Ended) {
        self.shell = None;
        self.ended = true;
        self.front = Front {
            folder: self.front.folder.take(),
            ..Front::default()
        };
        // Nothing is running any more: the question is answered.
        if self.question == Some(Question::Close) {
            self.question = None;
        }
        self.engine.let_go();
        self.rebuild();
    }

    /// Answers what programs asked, from the engine's fixed list of questions.
    fn answer(&mut self, ctl: &mut Ctl) {
        let picture = self.picture.borrow();
        let (colors, cell) = (*picture.colors(), picture.cell());
        drop(picture);
        let known = Known {
            color: &|n| colors.number(n).map(|c| c.rgb),
            cell: (cell.width as u16, cell.height as u16),
        };
        for ask in self.engine.asks(&known) {
            match ask {
                Ask::Answer(text) => {
                    if let Some(shell) = &self.shell {
                        shell.answer(text.as_bytes());
                    }
                }
                // Only in the window in use, and it is said.
                Ask::Copy(text) if self.focused && !text.is_empty() => {
                    copy(ctl, text);
                    self.say(Passing::Says("A program copied text"), ctl);
                }
                Ask::Copy(_) => {}
            }
        }
    }

    fn type_bytes(&mut self, bytes: &[u8], ctl: &mut Ctl) {
        let Some(shell) = &self.shell else {
            return;
        };
        if !shell.send(bytes) {
            self.say(Passing::Says("The program is not reading"), ctl);
        }
        self.look_soon(ctl);
    }

    // ---- What runs in front ---------------------------------------------------------

    fn look_soon(&mut self, ctl: &mut Ctl) {
        if !std::mem::replace(&mut self.looking, true) {
            ctl.timer(tag::LOOK, LOOK_AFTER);
        }
    }

    fn look_at_front(&mut self) {
        let Some(shell) = &self.shell else {
            return;
        };
        let front = front::look(shell.terminal(), shell.pid(), self.home.as_deref());
        self.set_front(front);
    }

    /// (Tests set it too: no test has an administrator.)
    pub fn set_front(&mut self, front: Front) {
        if self.front != front {
            self.front = front;
            self.relayout();
        }
    }

    // ---- Size and theme -------------------------------------------------------------

    /// Whether the bar's row is drawn: with the buttons, and in a tile only while there is
    /// something the user must see (decision 6).
    pub fn has_row(&self) -> bool {
        self.look.bar_buttons.is_some_and(|w| w > 0) || self.front.hidden || self.front.admin
    }

    /// Where the text starts, logical.
    fn text_top(&self) -> i32 {
        PADDING
            + if self.has_row() {
                window_bar::HEIGHT
            } else {
                0
            }
    }

    /// The columns and lines there is room for.
    fn wanted_grid(&self) -> GridSize {
        let cell = self.picture.borrow().cell();
        let room = |v: i32, one: i32| (v.max(0) as f32 * self.scale) as i32 / one;
        GridSize {
            columns: room(self.size.0 - 2 * PADDING, cell.width).max(2) as usize,
            lines: room(self.size.1 - self.text_top() - PADDING, cell.height).max(1) as usize,
        }
    }

    /// Fits the text to the window, then builds the widgets again.
    fn relayout(&mut self) {
        let grid = self.wanted_grid();
        if grid != self.engine.size() {
            self.engine.resize(grid);
            self.glide.jump(0.0);
            if let Some(shell) = &self.shell {
                shell.resize(self.pty_size());
            }
        }
        self.rebuild();
        // The letters may be others now: never a picture of the old ones.
        self.refresh_now();
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.relayout();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.set_text();
        self.relayout();
    }

    pub fn set_look(&mut self, look: WindowLook) {
        if self.look != look {
            self.look = look;
            self.relayout();
        }
    }

    fn set_text(&mut self) {
        let mut picture = self.picture.borrow_mut();
        picture.set_text(&mut self.stack, self.text as f32, self.scale);
    }

    fn resize_text(&mut self, to: i32, ctl: &mut Ctl) {
        let to = to.clamp(*TEXT_RANGE.start(), *TEXT_RANGE.end());
        if to != self.text {
            self.text = to;
            self.set_text();
            self.relayout();
        }
        if self.menu.is_none() {
            self.say(Passing::Size(to), ctl);
        }
    }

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
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        }
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
        self.picture.borrow_mut().set_colors(Colors {
            terminal: self.theme.tokens.terminal(),
        });
        self.rebuild();
    }

    /// Sets a setting as sash-wm would send it, then the end of the batch (tests).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
    }

    /// As if sash-wm offered the glass (tests).
    pub fn set_glass_for_tests(&mut self) {
        self.blur = true;
        self.apply_theme();
    }

    /// What is behind the text and the bar: the sheet, solid without the glass.
    pub fn sheet(&self) -> sash_theme::Color {
        let sheet = self.theme.tokens.terminal().sheet;
        if self.glass {
            sash_ui::theme::transparency().tint(sheet)
        } else {
            sheet.at(100)
        }
    }

    /// The bar's: the sheet's, or the administrator's red.
    pub fn bar_tone(&self) -> sash_theme::Color {
        if self.front.admin {
            self.theme.tokens.terminal().admin
        } else {
            self.sheet()
        }
    }

    // ---- The picture ----------------------------------------------------------------

    /// Asks for what looks different to be drawn.
    fn refresh(&mut self, ctl: &mut Ctl) {
        if let Some(until) = self.rest_until {
            let now = Instant::now();
            if now < until {
                if !std::mem::replace(&mut self.refreshing, true) {
                    ctl.timer(tag::REFRESH, until - now);
                }
                return;
            }
            self.rest_until = None;
        }
        self.refresh_now();
    }

    /// The same at once (tests).
    pub fn refresh_now(&mut self) {
        let is_back = self.engine.back() > 0;
        if is_back != self.is_back {
            self.is_back = is_back;
            self.rebuild();
        }
        if self.engine.mode().contains(TermMode::ALT_SCREEN) {
            self.glide.jump(0.0);
        }
        let away = self.away();
        let mut picture = self.picture.borrow_mut();
        picture.set_away(away);
        let changed = picture.update(&mut self.engine, &mut self.stack, self.focused);
        let Some(area) = self.grid.and_then(|g| self.ui.tree().get(g)) else {
            return;
        };
        let area = area.rect();
        let mut pixels = 0;
        // Lines next to each other are one rectangle.
        for run in changed.chunk_by(|a, b| a + 1 == *b) {
            let first = picture.line_rect(run[0]);
            let last = picture.line_rect(run[run.len() - 1]);
            pixels += i64::from(first.w) * i64::from(last.bottom() - first.y);
            // In logical pixels, a little more where they do not fall on whole ones.
            let down = |v: i32| (v as f32 / self.scale).floor() as i32;
            let up = |v: i32| (v as f32 / self.scale).ceil() as i32;
            let (top, bottom) = (area.y + down(first.y) - 1, area.y + up(last.bottom()) + 1);
            let r = Rect::new(area.x, top, area.w, bottom - top);
            self.ui.repaint(r.intersect(&area));
        }
        if pixels >= HEAVY {
            self.rest_until = Some(Instant::now() + HEAVY_PAUSE);
        }
    }

    /// Shows `what` in the pill for a moment.
    fn say(&mut self, what: Passing, ctl: &mut Ctl) {
        self.passing = Some(what);
        self.passing_until = self.now + PASSING;
        ctl.timer(tag::PASSING, PASSING);
        self.rebuild();
    }

    // ---- Doing ----------------------------------------------------------------------

    fn act(&mut self, what: Do, ctl: &mut Ctl) {
        let menu = self.menu.is_some();
        let stays = matches!(what, Do::Larger | Do::Smaller | Do::Menu);
        if menu && !stays {
            self.menu = None;
            self.rebuild();
        }
        match what {
            Do::Menu => {
                self.menu = match self.menu {
                    Some(Menu::Bar) => None,
                    _ => Some(Menu::Bar),
                };
                self.rebuild();
            }
            Do::NewWindow => {
                if let Some(surface) = self.surface {
                    ctl.new_window(surface);
                }
            }
            Do::Clear => {
                self.engine.clear();
                self.glide.jump(0.0);
                self.refresh(ctl);
            }
            Do::Larger => self.resize_text(self.text + 1, ctl),
            Do::Smaller => self.resize_text(self.text - 1, ctl),
            Do::Copy => {
                if let Some(text) = self.engine.selected() {
                    copy(ctl, text);
                }
            }
            Do::Paste if self.shell.is_some() => ctl.paste(tag::PASTE, &TEXT_MIMES),
            Do::Paste => {}
            Do::ToBottom => {
                self.engine.to_bottom();
                self.glide.jump(0.0);
                self.refresh(ctl);
            }
            Do::StartAgain => {
                self.start_again(ctl);
                self.rebuild();
                self.refresh(ctl);
            }
            Do::CloseWindow => ctl.quit(),
            Do::Cancel => {
                self.question = None;
                self.rebuild();
            }
            Do::Yes => match self.question.take() {
                Some(Question::Paste(text)) => {
                    self.rebuild();
                    self.paste_now(&text, ctl);
                }
                Some(Question::Close) => ctl.quit(),
                None => {}
            },
        }
    }

    /// The compositor or the user wants the window closed: asks first while something runs.
    fn close(&mut self, ctl: &mut Ctl) {
        self.look_at_front();
        if self.shell.is_some() && self.front.program.is_some() {
            self.ask_to_close();
        } else {
            ctl.quit();
        }
    }

    /// (Tests ask without a program that runs.)
    pub fn ask_to_close(&mut self) {
        self.menu = None;
        self.question = Some(Question::Close);
        self.rebuild();
    }

    fn pasted(&mut self, text: &str, ctl: &mut Ctl) {
        let text = paste::clean(text);
        let mode = self.engine.mode();
        if text.is_empty() || self.shell.is_none() {
            return;
        }
        let bracketed = mode.contains(TermMode::BRACKETED_PASTE);
        if paste::asks(&text, bracketed, mode.contains(TermMode::ALT_SCREEN)) {
            self.menu = None;
            self.question = Some(Question::Paste(text));
            self.rebuild();
        } else {
            self.paste_now(&text, ctl);
        }
    }

    fn paste_now(&mut self, text: &str, ctl: &mut Ctl) {
        // As it is now: the program may have changed since it was asked.
        let bracketed = self.engine.mode().contains(TermMode::BRACKETED_PASTE);
        self.engine.to_bottom();
        self.glide.jump(0.0);
        self.type_bytes(&paste::bytes(text, bracketed), ctl);
        self.refresh(ctl);
    }

    fn react(&mut self, ctl: &mut Ctl) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    if let Some(what) = self.target(node) {
                        self.act(what, ctl);
                    }
                }
                UiEvent::Escape => self.dismiss(),
                _ => {}
            }
        }
    }

    fn dismiss(&mut self) {
        if self.menu.take().is_some() || self.question.take().is_some() {
            self.rebuild();
        }
    }

    fn target(&self, node: NodeId) -> Option<Do> {
        self.targets.iter().find(|t| t.0 == node).map(|t| t.1)
    }

    /// Whether the keys are the window's own just now.
    fn widgets_have_keys(&self) -> bool {
        self.menu.is_some() || self.question.is_some() || self.ended
    }

    // ---- Keys -----------------------------------------------------------------------

    fn key(&mut self, key: &RawKey, ctl: &mut Ctl) {
        self.mods = key.modifiers;
        if key.stroke == Stroke::Release {
            if let Some(at) = self.taken.iter().position(|s| *s == key.sym) {
                self.taken.swap_remove(at);
                return;
            }
        } else if self.own_key(key, ctl) {
            if !self.taken.contains(&key.sym) {
                self.taken.push(key.sym);
            }
            return;
        }
        if self.widgets_have_keys() {
            return;
        }
        let Some(bytes) = keys::encode(key, self.engine.mode()) else {
            return;
        };
        if key.stroke != Stroke::Release && !keys::is_modifier(key.sym) {
            self.engine.select_nothing();
            self.engine.to_bottom();
            self.glide.jump(0.0);
            self.refresh(ctl);
        }
        self.type_bytes(&bytes, ctl);
    }

    /// The window's own keys; false when the key is the program's.
    fn own_key(&mut self, key: &RawKey, ctl: &mut Ctl) -> bool {
        const PAGE_UP: u32 = 0xFF55;
        const PAGE_DOWN: u32 = 0xFF56;
        const MENU: u32 = 0xFF67;
        let m = key.modifiers;
        let first = key.stroke == Stroke::Press;
        let letter = key.character.map(|c| c.to_ascii_lowercase());
        if self.widgets_have_keys() {
            let closes = self.menu.is_some() || self.question.is_some();
            let shortcut = m.ctrl && m.shift && matches!(letter, Some('c' | 'n'));
            if closes || !(shortcut || m.shift && matches!(key.sym, PAGE_UP | PAGE_DOWN)) {
                if let Some(input) = &key.input
                    && (first || !matches!(input, Input::Key(Key::Enter | Key::Escape)))
                {
                    View::input(&mut self.ui, input.clone(), self.now);
                    self.react(ctl);
                }
                return true;
            }
        }
        let what = match letter {
            Some('c') if m.ctrl && m.shift && !m.alt => Some(Do::Copy),
            Some('v') if m.ctrl && m.shift && !m.alt => Some(Do::Paste),
            Some('n') if m.ctrl && m.shift && !m.alt => Some(Do::NewWindow),
            Some('k') if m.ctrl && m.shift && !m.alt => Some(Do::Clear),
            _ => None,
        };
        if let Some(what) = what {
            if first {
                self.act(what, ctl);
            }
            return true;
        }
        if m.ctrl && !m.alt {
            let to = match key.character {
                Some('+' | '=') => self.text + 1,
                Some('-') => self.text - 1,
                Some('0') => TEXT,
                _ => return false,
            };
            self.resize_text(to, ctl);
            self.refresh(ctl);
            return true;
        }
        let screen = self.engine.mode().contains(TermMode::ALT_SCREEN);
        if m.shift && !m.alt && !screen && matches!(key.sym, PAGE_UP | PAGE_DOWN) {
            let page = self.engine.size().lines as i32;
            self.go_back(if key.sym == PAGE_UP { page } else { -page }, ctl);
            return true;
        }
        if key.sym == MENU && first {
            // At the cursor, as it was asked from the keyboard.
            let at = self
                .caret()
                .map_or((PADDING, PADDING), |r| (r.x, r.bottom()));
            self.menu = Some(Menu::Text(at.0, at.1));
            self.rebuild();
            return true;
        }
        false
    }

    /// The cursor's cell, logical; None while it is out of view.
    fn caret(&self) -> Option<Rect> {
        let area = self.ui.tree().get(self.grid?)?.rect();
        let cell = self.picture.borrow().cell();
        let point = self.engine.term().grid().cursor.point;
        let line = point.line.0 + self.engine.back() as i32;
        if line >= self.engine.size().lines as i32 {
            return None;
        }
        let at = |v: i32| (v as f32 / self.scale) as i32;
        Some(Rect::new(
            area.x + at(point.column.0 as i32 * cell.width),
            area.y + at(line * cell.height),
            2,
            at(cell.height),
        ))
    }

    // ---- Gliding back and forth ---------------------------------------------------------

    /// How much further down the text the view is drawn than it is, in device pixels.
    fn away(&self) -> i32 {
        -self.glide.left(self.now).round() as i32
    }

    /// Whether what is drawn is still on its way (tests).
    pub fn gliding(&self) -> bool {
        self.glide.running()
    }

    /// Goes `up` lines back in the history (down when negative): the engine at once, what
    /// is drawn glides there. Turning, it goes on from the line drawn.
    fn go_back(&mut self, up: i32, ctl: &mut Ctl) {
        let h = self.picture.borrow().cell().height as f32;
        let left = self.glide.left(self.now);
        let turned = if left * -(up as f32) < 0.0 {
            (left / h).round() as i32
        } else {
            0
        };
        let was = self.engine.back() as i32;
        self.engine.scroll(up + turned);
        let went = was - self.engine.back() as i32;
        // While the pointer selects, the text under it is the one it is at.
        if sash_ui::scroll::fine() || matches!(self.hold, Hold::Selecting) {
            self.glide.jump(0.0);
        } else {
            let view = self.engine.size().lines as f32 * h;
            let to = self.glide.target() + went as f32 * h;
            self.glide.to(to, view, self.now);
        }
        self.refresh(ctl);
    }

    /// A press while it glides: it stops, on the whole line that leaves the line seen at
    /// `y` under the pointer.
    fn land(&mut self, y: f64, ctl: &mut Ctl) {
        if !self.glide.running() {
            return;
        }
        let area = self.grid.and_then(|g| self.ui.tree().get(g));
        let top = area.map(|n| n.rect().y).unwrap_or_default();
        let h = self.picture.borrow().cell().height;
        let away = self.away();
        let part = away.rem_euclid(h);
        let at = ((y - f64::from(top)) * f64::from(self.scale)) as i32;
        let next = (at + part).rem_euclid(h) < part;
        self.engine.scroll(-(away.div_euclid(h) + i32::from(next)));
        self.glide.jump(0.0);
        self.refresh(ctl);
    }

    // ---- The pointer ----------------------------------------------------------------

    /// The cell at a place in the window (the nearest one), and which half of it.
    fn cell_at(&self, x: f64, y: f64) -> (usize, usize, Side) {
        let area = self.grid.and_then(|g| self.ui.tree().get(g));
        let area = area.map(|n| n.rect()).unwrap_or_default();
        let cell = self.picture.borrow().cell();
        let size = self.engine.size();
        let px = ((x - f64::from(area.x)) * f64::from(self.scale)).max(0.0);
        let py = ((y - f64::from(area.y)) * f64::from(self.scale)).max(0.0);
        let (w, h) = (f64::from(cell.width), f64::from(cell.height));
        let column = (px / w) as usize;
        let side = if column >= size.columns || px % w >= w / 2.0 {
            Side::Right
        } else {
            Side::Left
        };
        let line = (py / h) as usize;
        (column.min(size.columns - 1), line.min(size.lines - 1), side)
    }

    /// Whether a place is the text's: not the bar's, a menu's, a question's or the pill's.
    fn over_text(&self, x: f64, y: f64) -> bool {
        self.question.is_none()
            && self.menu.is_none()
            && y >= f64::from(self.text_top() - PADDING)
            && !inside(self.pill_rect(), x, y)
    }

    /// Tells the program, if it wants to know; Shift keeps the mouse for the window.
    fn report(&mut self, act: Act, x: f64, y: f64, ctl: &mut Ctl) -> bool {
        let (column, line, _) = self.cell_at(x, y);
        let mode = self.engine.mode();
        let Some(bytes) = mouse::report(act, self.mods, column, line, mode) else {
            return false;
        };
        self.told_cell = Some((column, line));
        if let Some(shell) = &self.shell {
            shell.send(&bytes);
        }
        self.look_soon(ctl);
        true
    }

    fn wants_mouse(&self) -> bool {
        self.engine.mode().intersects(TermMode::MOUSE_MODE)
            && !self.mods.shift
            && self.shell.is_some()
    }

    fn pointer(&mut self, p: Pointer, ctl: &mut Ctl) {
        if let Pointer::Press { y, .. } | Pointer::Menu { y, .. } | Pointer::Middle { y, .. } = p {
            self.land(y, ctl);
        }
        match p {
            Pointer::Motion { x, y } => {
                self.pointer = Some((x, y));
                match self.hold {
                    Hold::Selecting => return self.select_to(ctl),
                    Hold::Reported(b) => {
                        let (column, line, _) = self.cell_at(x, y);
                        if self.told_cell != Some((column, line)) {
                            self.report(Act::Move(Some(b)), x, y, ctl);
                        }
                        return;
                    }
                    Hold::None => {}
                }
                if self.over_text(x, y) && self.wants_mouse() {
                    let (column, line, _) = self.cell_at(x, y);
                    if self.told_cell != Some((column, line)) {
                        self.report(Act::Move(None), x, y, ctl);
                    }
                }
            }
            Pointer::Leave => self.pointer = None,
            Pointer::Press { x, y } if self.menu.is_some() => {
                // Beside the menu: it closes, and the press does nothing else.
                if !inside(self.menu_rect(), x, y)
                    && self.ui.hit(x, y).and_then(|n| self.target(n)) != Some(Do::Menu)
                {
                    return self.dismiss();
                }
            }
            Pointer::Press { x, y } if self.over_text(x, y) => {
                if self.wants_mouse() && self.report(Act::Press(Button::Left), x, y, ctl) {
                    self.hold = Hold::Reported(Button::Left);
                } else {
                    self.press(x, y, ctl);
                }
                return;
            }
            Pointer::Release { x, y } => match std::mem::take(&mut self.hold) {
                Hold::Reported(b) => {
                    self.report(Act::Release(b), x, y, ctl);
                    return;
                }
                Hold::Selecting => return,
                Hold::None => {}
            },
            Pointer::Menu { x, y } if self.over_text(x, y) => {
                if self.wants_mouse() && self.report(Act::Press(Button::Right), x, y, ctl) {
                    self.hold = Hold::Reported(Button::Right);
                } else {
                    self.menu = Some(Menu::Text(x as i32, y as i32));
                    self.rebuild();
                }
                return;
            }
            Pointer::Menu { .. } if self.menu.is_some() => return self.dismiss(),
            Pointer::Middle { x, y } if self.over_text(x, y) => {
                if self.wants_mouse() && self.report(Act::Press(Button::Middle), x, y, ctl) {
                    self.hold = Hold::Reported(Button::Middle);
                }
                return;
            }
            Pointer::Scroll { dy } => {
                let (x, y) = self.pointer.unwrap_or_default();
                if self.over_text(x, y) {
                    return self.turn(dy, x, y, ctl);
                }
            }
            _ => {}
        }
        View::input(&mut self.ui, Input::Pointer(p), self.now);
        self.react(ctl);
    }

    /// A press on the text: once starts selecting, twice takes the word, three times the
    /// line; with Shift it goes on from what is selected.
    fn press(&mut self, x: f64, y: f64, ctl: &mut Ctl) {
        let (column, line, side) = self.cell_at(x, y);
        let at = self.engine.place(column, line);
        self.hold = Hold::Selecting;
        if self.mods.shift && self.engine.has_selection() {
            self.engine.select_to((at, side));
            return self.refresh(ctl);
        }
        let count = match self.last_press {
            Some((t, p, n)) if p == at && self.now.saturating_sub(t) <= DOUBLE_CLICK => n % 3 + 1,
            _ => 1,
        };
        self.last_press = Some((self.now, at, count));
        match count {
            2 => {
                let (from, to) = self.engine.word(at);
                let ends = ((from, Side::Left), (to, Side::Right));
                self.engine.select(ends.0, ends.1, false);
            }
            3 => self.engine.select((at, side), (at, side), true),
            _ => self.engine.select((at, side), (at, side), false),
        }
        self.refresh(ctl);
    }

    fn select_to(&mut self, ctl: &mut Ctl) {
        let Some((x, y)) = self.pointer else {
            return;
        };
        let (column, line, side) = self.cell_at(x, y);
        let at = self.engine.place(column, line);
        // The hand trembles in a double click: still the word.
        if self.last_press.is_some_and(|(_, p, n)| n > 1 && p == at) {
            return;
        }
        self.engine.select_to((at, side));
        let (top, bottom) = (self.text_top(), self.size.1 - PADDING);
        let past = y < f64::from(top) || y > f64::from(bottom);
        if past && !std::mem::replace(&mut self.pulling, true) {
            ctl.timer(tag::PULL, PULL);
        }
        self.refresh(ctl);
    }

    /// The pointer is held past the top or the bottom: the text comes to it.
    fn pull(&mut self, ctl: &mut Ctl) {
        self.pulling = false;
        let (Hold::Selecting, Some((_, y))) = (self.hold, self.pointer) else {
            return;
        };
        if y < f64::from(self.text_top()) {
            self.engine.scroll(1);
        } else if y > f64::from(self.size.1 - PADDING) {
            self.engine.scroll(-1);
        } else {
            return;
        }
        self.select_to(ctl);
    }

    /// The wheel: the program's if it wants the mouse, arrow keys in a full-screen one, else
    /// the history.
    fn turn(&mut self, dy: f64, x: f64, y: f64, ctl: &mut Ctl) {
        /// At most this many for one event.
        const MOST: i32 = 55;
        let line = f64::from(self.picture.borrow().cell().height) / f64::from(self.scale);
        self.wheel += dy / line;
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        let lines = (lines as i32).clamp(-MOST, MOST);
        if lines == 0 {
            return;
        }
        let mode = self.engine.mode();
        let screen = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        if self.wants_mouse() {
            let act = if lines < 0 {
                Act::WheelUp
            } else {
                Act::WheelDown
            };
            // Programs take several lines for each: one for every three of ours.
            for _ in 0..(lines.abs() + 2) / 3 {
                self.report(act, x, y, ctl);
            }
        } else if mode.contains(screen) && !self.mods.shift {
            let letter = if lines < 0 { 'A' } else { 'B' };
            let start = if mode.contains(TermMode::APP_CURSOR) {
                'O'
            } else {
                '['
            };
            let keys = format!("\x1b{start}{letter}").repeat(lines.unsigned_abs() as usize);
            self.type_bytes(keys.as_bytes(), ctl);
        } else {
            self.go_back(-lines, ctl);
        }
    }

    fn set_focused(&mut self, on: bool, ctl: &mut Ctl) {
        if std::mem::replace(&mut self.focused, on) == on {
            return;
        }
        self.taken.clear();
        if self.engine.mode().contains(TermMode::FOCUS_IN_OUT)
            && let Some(shell) = &self.shell
        {
            shell.send(if on { b"\x1b[I" } else { b"\x1b[O" });
        }
        self.refresh(ctl);
    }

    // ---- To the compositor ----------------------------------------------------------

    fn flush(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.surface else {
            return;
        };
        for rect in self.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
        ctl.set_bar_items(surface, self.bar_items.clone());
        ctl.set_bar_tone(surface, Some(self.bar_tone()));
        ctl.set_bar_content(surface, !self.has_row());
        // What is typed into the shell now is not for the screen reader.
        ctl.set_secure_input(self.front.hidden && self.focused);
        let title = self.front.program.as_ref().or(self.front.folder.as_ref());
        if self.title.as_ref() != title {
            self.title = title.cloned();
            let words = self.title.as_ref().map_or("Terminal", String::as_str);
            ctl.set_title(surface, words);
        }
    }

    fn apply_blur(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface
            && self.blur
        {
            let (w, h) = self.size;
            let region = self.glass.then(|| (Rect::new(0, 0, w, h), WINDOW_RADIUS));
            ctl.set_blur(surface, region);
        }
    }

    // ---- For tests ------------------------------------------------------------------

    pub fn look(&self) -> WindowLook {
        self.look
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    pub fn surface(&self) -> Option<SurfaceId> {
        self.surface
    }

    pub fn engine(&mut self) -> &mut Engine {
        &mut self.engine
    }

    pub fn shell(&self) -> Option<&Shell> {
        self.shell.as_ref()
    }

    /// The node that does `what`.
    pub fn control(&self, what: Do) -> Option<NodeId> {
        self.targets.iter().find(|t| t.1 == what).map(|t| t.0)
    }

    pub fn picture_bytes(&self) -> usize {
        self.picture.borrow().bytes()
    }

    /// As a paste would arrive.
    pub fn paste_for_tests(&mut self, text: &str, ctl: &mut Ctl) {
        self.pasted(text, ctl);
    }
}

fn inside(r: Option<Rect>, x: f64, y: f64) -> bool {
    r.is_some_and(|r| r.contains(x.floor() as i32, y.floor() as i32))
}

fn copy(ctl: &mut Ctl, text: String) {
    let bytes = text.into_bytes();
    ctl.set_clipboard(Transfer {
        data: TEXT_MIMES
            .iter()
            .map(|m| ((*m).to_owned(), bytes.clone()))
            .collect(),
    });
}

impl App for TerminalApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn raw_keys(&self, _surface: SurfaceId) -> bool {
        true
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                let scale = ctl.scale(surface) as f32;
                if (scale - self.scale).abs() > f32::EPSILON {
                    self.scale = scale;
                    self.ui.set_scale(scale);
                    self.set_text();
                }
                self.set_size((size.0 as i32, size.1 as i32));
                if self.shell.is_none() && !self.ended {
                    self.start_shell(ctl);
                    if self.failed {
                        self.rebuild();
                    }
                }
                self.apply_blur(ctl);
                self.refresh_now();
                // It is drawn whole.
                self.ui.take_damage();
            }
            Event::WindowLook { look, .. } => self.set_look(look),
            Event::KeyboardFocus { focused, .. } => self.set_focused(focused, ctl),
            Event::Closed { .. } => self.close(ctl),
            Event::Key { key, now, .. } => {
                self.now = now;
                self.key(&key, ctl);
            }
            Event::Input { input, now, .. } => {
                self.now = now;
                match input {
                    Input::Pointer(p) => self.pointer(p, ctl),
                    Input::Modifiers(m) => self.mods = m,
                    // The emoji picker's.
                    Input::Text(text) if !self.widgets_have_keys() => {
                        let text = paste::clean(&text).replace('\n', "");
                        self.engine.to_bottom();
                        self.glide.jump(0.0);
                        self.type_bytes(text.as_bytes(), ctl);
                    }
                    input => {
                        View::input(&mut self.ui, input, now);
                        self.react(ctl);
                    }
                }
            }
            Event::ButtonReleased { middle, x, y, .. } => {
                let button = if middle {
                    Button::Middle
                } else {
                    Button::Right
                };
                if self.hold == Hold::Reported(button) {
                    self.hold = Hold::None;
                    self.report(Act::Release(button), x, y, ctl);
                }
            }
            Event::Woken { tag: tag::SHELL } => self.read_soon(ctl),
            Event::Timer { tag, now } => {
                self.now = now;
                match tag {
                    tag::READ => {
                        self.to_read = false;
                        self.read(ctl);
                    }
                    tag::HELD => {
                        let over = |t: Instant| t <= Instant::now();
                        if self.engine.held_until().is_some_and(over) {
                            self.engine.let_go();
                            self.answer(ctl);
                            self.refresh(ctl);
                        }
                    }
                    tag::LOOK => {
                        self.looking = false;
                        self.look_at_front();
                        self.refresh(ctl);
                    }
                    tag::PASSING if self.passing.is_some() && now >= self.passing_until => {
                        self.passing = None;
                        self.rebuild();
                    }
                    tag::REFRESH => {
                        self.refreshing = false;
                        self.rest_until = None;
                        self.refresh(ctl);
                    }
                    tag::PULL => self.pull(ctl),
                    _ => {}
                }
            }
            Event::Pasted {
                tag: tag::PASTE,
                data: Some(data),
            } => match std::str::from_utf8(&data.bytes) {
                Ok(text) if text.len() <= paste::MOST => self.pasted(text, ctl),
                _ => self.say(Passing::Says("This cannot be pasted"), ctl),
            },
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                if glass != self.glass {
                    self.apply_blur(ctl);
                }
                self.ui.redraw_all();
                self.refresh(ctl);
            }
            _ => {}
        }
        self.flush(ctl);
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating() || self.glide.running()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if self.glide.running() {
            self.now = self.now.max(now);
            self.glide.advance(self.now);
            self.refresh_now();
        }
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
    }

    fn text_cursor(&self, _surface: SurfaceId) -> Option<TextCursor> {
        if self.widgets_have_keys() || self.shell.is_none() {
            return None;
        }
        Some(TextCursor {
            rect: self.caret()?,
            secret: self.front.hidden,
        })
    }
}
