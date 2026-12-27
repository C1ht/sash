// SPDX-License-Identifier: Apache-2.0

//! The dock's menus (owner, 2026-12-23; design 76; docs/design.md, "DOCK"): an app's (open,
//! closed, playing, Files with its places), the apps button's, the dock's own, a
//! workspace's, network and sound's, the clock's and the sharing button's, with the
//! submenus of "Move to" and "Power". The order is always what the app can do, its
//! windows, what the dock can do, then closing.

use sash_ui::theme::Overlay;

use super::*;
use crate::{dock::Side, launcher::Power, popover::QuickMedia, system::media::MediaCall};

/// The dock's own menu: its rows, what is at their ends (the row's end is 13 from the
/// menu's), and its slider.
const CONTROL_ROW: i32 = 44;
const CONTROL_END: i32 = 8;
const SLIDER: i32 = 148;
/// The player's part of an app's menu.
const PLAYER_ICON: i32 = 34;
const PLAYER_LINE: i32 = 18;
const PLAYER_GAP: i32 = 10;
const PLAYER_ABOVE: i32 = 8;
const PLAY: i32 = 44;
const PLAY_GLYPH: i32 = 21;
const SKIP: i32 = 34;
const SKIP_GLYPH: i32 = 17;
const PLAYER_SPACING: i32 = 13;
/// The windows of an app over its icon: the panel's corners; a card, its padding (5, and
/// 8 below), its corners, its picture and theirs, and the title under it.
pub const CARDS_RADIUS: f32 = 15.0;
const CARD: i32 = 177;
const CARD_BELOW: i32 = 8;
const CARD_RADIUS: f32 = 10.0;
const PICTURE: (i32, i32) = (167, 104);
const PICTURE_RADIUS: f32 = 8.0;
const CARD_TITLE_INSET: i32 = 3;

/// What the menus are made with.
pub struct Look<'a> {
    pub theme: Theme,
    pub loader: &'a Rc<RefCell<IconLoader>>,
    pub apps: &'a Apps,
}

/// A submenu's rows, with a line between each two groups.
pub type Submenu = Vec<Vec<(Option<Symbol>, String, Action)>>;

/// The folders in Files' menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Folder {
    Home,
    Documents,
    Downloads,
    Pictures,
    Trash,
}

impl Folder {
    pub const ALL: [Folder; 5] = [
        Folder::Home,
        Folder::Documents,
        Folder::Downloads,
        Folder::Pictures,
        Folder::Trash,
    ];

    fn row(self) -> (Symbol, &'static str) {
        match self {
            Folder::Home => (Symbol::Home, "Home"),
            Folder::Documents => (Symbol::FileText, "Documents"),
            Folder::Downloads => (Symbol::Download, "Downloads"),
            Folder::Pictures => (Symbol::Photo, "Pictures"),
            Folder::Trash => (Symbol::Trash, "Trash"),
        }
    }
}

/// An app's menu on the dock.
#[derive(Default)]
pub struct AppMenu<'a> {
    /// None: a window of no app Sash knows.
    pub app: Option<usize>,
    pub windows: Vec<&'a Win>,
    /// The desktop shows items (Add to desktop).
    pub desktop: bool,
    /// Where "Move to" can send its windows and its tile (empty: no such row).
    pub move_to: Submenu,
    /// Files: its folders that exist, and how many things are in the Trash (when known).
    pub folders: Vec<Folder>,
    pub trashed: Option<usize>,
    /// What it plays.
    pub playing: Option<QuickMedia>,
}

/// The dock's own menu.
pub struct DockControls {
    pub side: Side,
    /// Sides another display touches cannot be used.
    pub blocked: Vec<Side>,
    pub icon: i32,
    pub autohide: bool,
    pub workspaces: bool,
}

/// The nodes of the menus whose rows are controls.
pub(super) enum Control {
    Side(Side),
    Autohide(bool),
    Workspaces(bool),
}

/// The player's nodes that change while the menu is open.
pub(super) struct Player {
    title: NodeId,
    artist: NodeId,
    play: NodeId,
    glyph: NodeId,
}

/// An output in network and sound's menu.
pub struct Output {
    pub id: u32,
    pub name: sash_text::ClientText,
    pub chosen: bool,
}

/// A screen cast in the sharing button's menu.
pub struct Cast {
    pub id: u64,
    pub name: sash_text::ClientText,
    pub icon: Option<Rc<dyn IconSource>>,
}

/// The icon sizes the slider stops at (`dock.icon_size`).
pub use crate::dock::ICON_SIZES;

impl Menu {
    fn dock_panel(look: &Look, owner: Owner, name: &'static str, width: i32) -> Self {
        Self::panel(look.theme, look.loader, owner, name, width)
    }

    /// An app's menu.
    pub fn for_app(look: &Look, of: AppMenu) -> Self {
        let apps = look.apps;
        // The focused window, then the most recently focused (newest first).
        let mut windows = of.windows;
        windows.sort_by_key(|w| std::cmp::Reverse((w.state & FOCUSED != 0, w.focused_at)));
        let owner = match (of.app, windows.first()) {
            (Some(index), _) => Owner::DockApp(index),
            (None, Some(win)) => Owner::DockWindow(win.identifier.clone()),
            (None, None) => Owner::Dock,
        };
        let mut menu = Self::dock_panel(look, owner, "App menu", DOCK_WIDTH);
        let files = !of.folders.is_empty();
        let own_actions = of
            .app
            .and_then(|i| apps.entries.get(i))
            .is_some_and(|e| !e.actions.is_empty());
        let playing = of.playing.is_some();
        if let Some(media) = of.playing {
            menu.player(media);
            menu.line();
        }
        if let Some(index) = of.app
            && (!playing || own_actions || windows.is_empty())
        {
            menu.launch_rows(apps, index, files || !windows.is_empty(), true);
            if playing {
                menu.line();
            }
        }
        if files {
            menu.line();
            menu.section("Places");
            for folder in of.folders {
                let (symbol, name) = folder.row();
                let row = menu.item(Some(symbol), name, Action::Folder(folder));
                if folder == Folder::Trash
                    && let Some(n) = of.trashed.filter(|n| *n > 0)
                {
                    menu.side_note(row, n.to_string());
                }
            }
        }
        if windows.len() >= LIST_FROM {
            if !playing {
                menu.line();
            }
            menu.section("Windows");
            for w in windows.iter().take(MAX_WINDOW_ROWS) {
                menu.window_row(w, Some(Self::status(w).into()));
            }
            if windows.len() > MAX_WINDOW_ROWS {
                menu.item(
                    Some(Symbol::Restore),
                    format!("Show all {} windows", windows.len()),
                    Action::ShowAll(windows[0].identifier.clone()),
                );
            }
            menu.line();
        } else if let ([win], true) = (&windows[..], playing || of.app.is_none()) {
            menu.item(
                Some(Symbol::App),
                "Show window",
                Action::Activate(win.identifier.clone()),
            );
        } else {
            menu.line();
        }
        if let Some(index) = of.app {
            let kept = apps.pinned.contains(&index);
            let action = if kept {
                Action::Unpin(index)
            } else {
                Action::Pin(index)
            };
            menu.check_item(kept, "Keep in dock", action);
            if of.desktop && windows.is_empty() && !files {
                menu.item(
                    Some(Symbol::Desktop),
                    "Add to desktop",
                    Action::AddToDesktop(index),
                );
            }
        }
        menu.submenu_row(Symbol::Forward, "Move to", of.move_to);
        if !windows.is_empty() {
            menu.line();
            menu.close_row(&windows);
            menu.force_quit_row(&windows);
        }
        menu.start();
        menu
    }

    /// New window (or Open while the app has none), then the app's own actions from its
    /// desktop file; one named "new-window" takes New window's place.
    /// `another`: whether New window is offered.
    pub(super) fn launch_rows(&mut self, apps: &Apps, index: usize, running: bool, another: bool) {
        let Some(entry) = apps.entries.get(index) else {
            return;
        };
        let own_new = entry.actions.iter().position(|a| a.id == "new-window");
        if !running {
            self.item(Some(Symbol::App), "Open", Action::Launch(index));
        } else if another && apps.settings != Some(index) && own_new.is_none() {
            // Settings has one window (owner, 2026-12-16).
            let row = self.item(Some(Symbol::Plus), "New window", Action::NewWindow(index));
            // Only where that key is known to do it.
            if apps.text_editor == Some(index) {
                self.side_note(row, "Ctrl+N");
            }
        }
        for (i, action) in entry.actions.iter().enumerate().take(MAX_APP_ACTIONS) {
            if action.name.is_empty() {
                continue;
            }
            let glyph = if Some(i) == own_new {
                Glyph::Symbol(Symbol::Plus)
            } else {
                match &action.icon {
                    Some(icon) => Glyph::Icon(sash_ui::icon::named_icon(&self.loader, icon)),
                    None => Glyph::Space,
                }
            };
            self.glyph_row(
                glyph,
                sash_ui::Text::Client(action.name.clone()),
                Action::AppAction(index, i),
            );
        }
    }

    /// A window's second line: in front, minimized, else its workspace.
    fn status(win: &Win) -> String {
        if win.state & MINIMIZED != 0 {
            "Minimized".to_owned()
        } else if win.state & FOCUSED != 0 {
            "In front".to_owned()
        } else {
            format!("Workspace {}", win.workspace + 1)
        }
    }

    /// What the app plays, with its controls.
    fn player(&mut self, media: QuickMedia) {
        let root = self.ui.root();
        let head = self.ui.add(
            root,
            Node::row()
                .padding(Insets {
                    top: PLAYER_ABOVE,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: look::MENU_ROW_GAP,
                })
                .spacing(PLAYER_GAP)
                .align(Align::Center),
        );
        let icon = media
            .icon
            .clone()
            .unwrap_or_else(|| SymbolIcon::new(self.loader.clone(), Symbol::Music));
        self.ui.add(head, Node::icon(icon).icon_size(PLAYER_ICON));
        let texts = self.ui.add(head, Node::column().width(Size::Flex(1)));
        let mut label = |text: &sash_text::ClientText, style, level| {
            self.ui.add(
                texts,
                Node::label(sash_ui::Text::Client(text.clone()))
                    .text_style(style)
                    .level(level)
                    .width(Size::Flex(1))
                    .height(Size::Fixed(PLAYER_LINE)),
            )
        };
        let title = label(&media.title, TextStyle::HEADER, TextLevel::Primary);
        let artist = label(&media.artist, TextStyle::SMALL, TextLevel::Secondary);
        let bar = self.ui.add(
            root,
            Node::row()
                .padding(Insets {
                    top: PLAYER_ABOVE,
                    right: 0,
                    bottom: PLAYER_ABOVE,
                    left: 0,
                })
                .spacing(PLAYER_SPACING)
                .align(Align::Center),
        );
        self.ui.add(bar, Node::row().width(Size::Flex(1)));
        let (play_symbol, play_name) = play_look(media.playing);
        let mut buttons = Vec::new();
        for (symbol, name, side, glyph, call, can) in [
            (
                Symbol::SkipBack,
                "Previous",
                SKIP,
                SKIP_GLYPH,
                MediaCall::Previous,
                media.can_previous,
            ),
            (
                play_symbol,
                play_name,
                PLAY,
                PLAY_GLYPH,
                MediaCall::PlayPause,
                media.can_play_pause,
            ),
            (
                Symbol::SkipForward,
                "Next",
                SKIP,
                SKIP_GLYPH,
                MediaCall::Next,
                media.can_next,
            ),
        ] {
            let play = call == MediaCall::PlayPause;
            let mut node = Node::stack()
                .width(Size::Fixed(side))
                .height(Size::Fixed(side))
                .align(Align::Center)
                .radius(side as f32 / 2.0)
                .pressable(name)
                .disabled(!can);
            if play {
                node = node.fill(Paint::Accent);
            }
            let button = self.ui.add(bar, node);
            let icon = SymbolIcon::new(self.loader.clone(), symbol);
            let glyph = self.ui.add(
                button,
                Node::icon(icon).icon_size(glyph).level(if play {
                    TextLevel::OnAccent
                } else {
                    TextLevel::Primary
                }),
            );
            self.rows.push((button, Action::Media(call)));
            buttons.push((button, glyph));
        }
        self.ui.add(bar, Node::row().width(Size::Flex(1)));
        let (play, glyph) = buttons[1];
        self.player = Some(Player {
            title,
            artist,
            play,
            glyph,
        });
    }

    /// The player changed while its menu is open.
    pub fn set_playing(&mut self, media: Option<&QuickMedia>) {
        let Some(p) = &self.player else {
            return;
        };
        let (title, artist, play, glyph) = (p.title, p.artist, p.play, p.glyph);
        let Some(media) = media else {
            self.ui.set_disabled(play, true);
            return;
        };
        self.ui
            .set_text(title, sash_ui::Text::Client(media.title.clone()));
        self.ui
            .set_text(artist, sash_ui::Text::Client(media.artist.clone()));
        let (symbol, name) = play_look(media.playing);
        self.ui
            .set_icon(glyph, SymbolIcon::new(self.loader.clone(), symbol));
        self.ui.set_name(play, name);
        self.ui.set_disabled(play, !media.can_play_pause);
    }

    /// The apps button's menu: `tools` (their glyph, name and app), the desktop, then the
    /// session.
    pub fn for_apps_button(look: &Look, tools: &[(Symbol, &'static str, usize)]) -> Self {
        let mut menu = Self::dock_panel(look, Owner::AppsButton, "Apps menu", DOCK_WIDTH);
        for (symbol, name, app) in tools {
            menu.item(Some(*symbol), *name, Action::Launch(*app));
        }
        menu.line();
        let row = menu.item(Some(Symbol::Desktop), "Show desktop", Action::ShowDesktop);
        menu.side_note(row, "Super+D");
        menu.line();
        let row = menu.item(Some(Symbol::Lock), "Lock", Action::PowerNow(Power::Lock));
        menu.side_note(row, "Super+L");
        let power =
            |symbol, name: &str, power| (Some(symbol), name.to_owned(), Action::PowerNow(power));
        menu.submenu_row(
            Symbol::Power,
            "Power",
            vec![
                vec![power(Symbol::LogOut, "Log out", Power::LogOut)],
                vec![
                    power(Symbol::Suspend, "Sleep", Power::Suspend),
                    power(Symbol::Restart, "Restart", Power::Restart),
                    power(Symbol::Power, "Shut down", Power::PowerOff),
                ],
            ],
        );
        menu.start();
        menu
    }

    /// The dock's own menu.
    pub fn for_dock(look: &Look, of: &DockControls) -> Self {
        let mut menu = Self::dock_panel(look, Owner::Dock, "Dock menu", look::WIDE_MENU_WIDTH);
        let row = menu.control_row("Position");
        let sides = [Side::Left, Side::Bottom, Side::Right];
        let names = ["Left".into(), "Bottom".into(), "Right".into()];
        let chosen = sides.iter().position(|s| *s == of.side);
        let segments = controls::add_segmented(&mut menu.ui, row, "Position", &names, chosen);
        for (node, side) in segments.into_iter().zip(sides) {
            menu.ui.set_disabled(node, of.blocked.contains(&side));
            menu.controls.push((node, Control::Side(side)));
        }
        let row = menu.control_row("Icon size");
        let at = ICON_SIZES.iter().position(|s| *s >= of.icon).unwrap_or(4);
        let slider = menu.ui.add(
            row,
            Node::slider(at as u16, ICON_SIZES.len() as u16)
                .named("Icon size")
                .width(Size::Fixed(SLIDER)),
        );
        menu.slider = Some(slider);
        for (name, on, control) in [
            (
                "Hide by itself",
                of.autohide,
                Control::Autohide(of.autohide),
            ),
            (
                "Show workspaces",
                of.workspaces,
                Control::Workspaces(of.workspaces),
            ),
        ] {
            let row = menu.control_row(name);
            let node = menu.ui.add(row, Node::toggle(on).named(name));
            menu.controls.push((node, control));
        }
        menu.line();
        menu.item(
            Some(Symbol::Settings),
            "Dock settings",
            Action::SettingsPage("desktop"),
        );
        let first = menu
            .controls
            .iter()
            .find(|(n, _)| !menu.ui.tree().is_disabled(*n));
        let first = first.map(|(n, _)| *n);
        menu.ui.refocus(first);
        menu
    }

    /// A row with its name, and room for a control at its end.
    fn control_row(&mut self, name: &'static str) -> NodeId {
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(CONTROL_ROW))
                .padding(Insets {
                    top: 0,
                    right: look::MENU_ROW_GAP,
                    bottom: 0,
                    left: look::MENU_ROW_GAP,
                })
                .spacing(CONTROL_END)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(name)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
        row
    }

    /// What a control asked for: a value, or None for anything else.
    pub(super) fn control_action(&mut self, node: NodeId) -> Option<Action> {
        if self.slider == Some(node) {
            let at = usize::from(self.ui.slider_value(node)?);
            return ICON_SIZES.get(at).map(|s| Action::DockIconSize(*s));
        }
        let (_, control) = self.controls.iter_mut().find(|(n, _)| *n == node)?;
        let action = match control {
            Control::Side(side) => Action::DockSide(*side),
            Control::Autohide(on) => {
                *on = !*on;
                Action::DockAutohide(*on)
            }
            Control::Workspaces(on) => {
                *on = !*on;
                Action::DockWorkspaces(*on)
            }
        };
        if let Action::DockAutohide(on) | Action::DockWorkspaces(on) = action {
            self.ui.set_checked(node, on);
        }
        Some(action)
    }

    /// The dock's own menu follows the settings (changed in Settings meanwhile).
    pub fn follow_settings(&mut self, autohide: bool, workspaces: bool) {
        for (node, control) in &mut self.controls {
            let (on, now) = match control {
                Control::Side(_) => continue,
                Control::Autohide(on) => (on, autohide),
                Control::Workspaces(on) => (on, workspaces),
            };
            *on = now;
            self.ui.set_checked(*node, now);
        }
    }

    /// What is on workspace `number`, without going there: `windows` (newest first) with
    /// their app's name; `bring` sends them to the workspace shown (None: this is it).
    pub fn for_workspace(
        look: &Look,
        number: usize,
        windows: &[&Win],
        bring: Option<Action>,
    ) -> Self {
        let mut menu =
            Self::dock_panel(look, Owner::Workspace(number), "Workspace menu", DOCK_WIDTH);
        menu.section(format!("Workspace {number}"));
        for w in windows.iter().take(MAX_WINDOW_ROWS) {
            let app = look.apps.for_app_id(&w.app_id);
            let app = app.map(|i| sash_ui::Text::Client(look.apps.name(i)));
            menu.window_row(w, app);
        }
        // Pictures are capped; the rest go by name.
        for w in windows.iter().skip(MAX_WINDOW_ROWS).take(MAX_NAMED_ROWS) {
            menu.item(None, Self::title(w), Action::Activate(w.identifier.clone()));
        }
        if !windows.is_empty() {
            menu.line();
        }
        let none = windows.is_empty();
        let row = menu.item(
            Some(Symbol::Back),
            "Bring all windows here",
            bring.clone().unwrap_or(Action::Close(Vec::new())),
        );
        menu.ui.set_disabled(row, bring.is_none() || none);
        let row = menu.item(
            Some(Symbol::Close),
            "Close all windows",
            Action::Close(windows.iter().map(|w| w.identifier.clone()).collect()),
        );
        menu.ui.set_disabled(row, none);
        menu.start();
        menu
    }

    /// Network and sound's menu; `microphone`: whether it is muted (None: there is none).
    pub fn for_status(look: &Look, outputs: &[Output], microphone: Option<bool>) -> Self {
        let mut menu = Self::dock_panel(look, Owner::Status, "Network and sound menu", DOCK_WIDTH);
        if !outputs.is_empty() {
            menu.section("Play sound on");
        }
        for o in outputs.iter().take(MAX_OUTPUTS) {
            menu.check_item(
                o.chosen,
                sash_ui::Text::Client(o.name.clone()),
                Action::Output(o.id),
            );
        }
        if let Some(muted) = microphone {
            if !outputs.is_empty() {
                menu.line();
            }
            let name = if muted {
                "Unmute microphone"
            } else {
                "Mute microphone"
            };
            menu.item(
                Some(Symbol::Microphone),
                name,
                Action::MuteMicrophone(!muted),
            );
        }
        if !outputs.is_empty() || microphone.is_some() {
            menu.line();
        }
        for (symbol, name, page) in [
            (Symbol::Wifi, "Network settings", "network"),
            (Symbol::Volume, "Sound settings", "sound"),
            (Symbol::Power, "Power settings", "power"),
        ] {
            menu.item(Some(symbol), name, Action::SettingsPage(page));
        }
        menu.start();
        menu
    }

    /// The clock's menu; `calendar`: there is an app for Open Calendar.
    pub fn for_clock(look: &Look, do_not_disturb: bool, calendar: bool) -> Self {
        let mut menu = Self::dock_panel(look, Owner::Clock, "Clock menu", DOCK_WIDTH);
        menu.check_item(
            do_not_disturb,
            "Do not disturb",
            Action::DoNotDisturb(!do_not_disturb),
        );
        menu.line();
        menu.item(
            Some(Symbol::Restore),
            "Copy date and time",
            Action::CopyClock,
        );
        if calendar {
            menu.item(
                Some(Symbol::Calendar),
                "Open Calendar",
                Action::OpenCalendar,
            );
        }
        menu.line();
        menu.item(
            Some(Symbol::Settings),
            "Date and time settings",
            Action::SettingsPage("date-time"),
        );
        menu.start();
        menu
    }

    /// What sees the screen (owner, 2026-12-17): each app with Stop, then all of it. The
    /// names are client text. With no cast the shell knows of (sash-wm still counts
    /// sessions) only the last row.
    pub fn for_sharing(look: &Look, casts: Vec<Cast>) -> Self {
        let mut menu = Self::dock_panel(look, Owner::Sharing, "Screen sharing", DOCK_WIDTH);
        menu.section("Sharing your screen");
        let some = !casts.is_empty();
        for cast in casts {
            let (name, says) = if cast.name.is_empty() {
                ("An app".into(), "Stop sharing with an app".into())
            } else {
                let says = cast.name.prefixed("Stop sharing with");
                (
                    sash_ui::Text::Client(cast.name),
                    sash_ui::Text::Client(says),
                )
            };
            let glyph = cast.icon.map_or(Glyph::Symbol(Symbol::App), Glyph::Icon);
            let row = menu.glyph_row(glyph, name, Action::StopSharing(cast.id));
            menu.ui.set_name(row, says);
            menu.side_note(row, "Stop");
        }
        if some {
            menu.line();
        }
        menu.item(Some(Symbol::Hand), "Stop sharing", Action::StopAllSharing);
        menu.start();
        menu
    }

    /// An app's windows side by side (`upright`: one over the other, on a side dock),
    /// the most recent first: what pointing at its icon shows, and a click when it has
    /// several. Past four, the rest are a row that shows them all.
    pub fn for_windows(look: &Look, app: usize, windows: &[&Win], upright: bool) -> Self {
        let mut windows = windows.to_vec();
        windows.sort_by_key(|w| std::cmp::Reverse((w.state & FOCUSED != 0, w.focused_at)));
        let mut menu = Self::dock_panel(look, Owner::DockApp(app), "Windows", 0);
        let root = Node::column()
            .padding(Insets::all(look::MENU_PADDING))
            .align(Align::Stretch)
            .group()
            .named("Windows");
        menu.ui = Ui::new(root, look.theme, Surface::Raised);
        look::panel(&mut menu.ui, Glass::Menu, false);
        menu.ui.set_panel(CARDS_RADIUS);
        let root = menu.ui.root();
        let cards = menu
            .ui
            .add(root, if upright { Node::column() } else { Node::row() });
        for w in windows.iter().take(MAX_WINDOW_ROWS) {
            menu.card(cards, w);
        }
        if windows.len() > MAX_WINDOW_ROWS {
            menu.line();
            menu.item(
                Some(Symbol::Restore),
                format!("Show all {} windows", windows.len()),
                Action::ShowAll(windows[0].identifier.clone()),
            );
        }
        menu.start();
        menu
    }

    /// A window's picture over its title.
    fn card(&mut self, parent: NodeId, win: &Win) {
        let colors = self.ui.theme().tokens.dock_menu();
        let title = Self::title(win);
        let minimized = win.state & MINIMIZED != 0;
        let padding = look::MENU_PADDING;
        let outer = self.ui.add(parent, Node::stack().width(Size::Fixed(CARD)));
        // The line around the picture is 1 outside it.
        let main = self.ui.add(
            outer,
            Node::column()
                .width(Size::Fixed(CARD))
                .padding(Insets {
                    top: padding - 1,
                    right: padding - 1,
                    bottom: CARD_BELOW,
                    left: padding - 1,
                })
                .spacing(CARD_BELOW - 1)
                .align(Align::Stretch)
                .radius(CARD_RADIUS)
                .pressable(title.clone()),
        );
        let hole = Rc::new(Hole {
            placed: Cell::new(None),
            minimized,
            radius: PICTURE_RADIUS,
        });
        let slot = self.ui.add(
            main,
            Node::stack()
                .width(Size::Fixed(PICTURE.0 + 2))
                .height(Size::Fixed(PICTURE.1 + 2))
                .fill(Paint::Token(colors.backdrop))
                .radius(PICTURE_RADIUS + 1.0)
                .ring(Paint::Token(colors.edge), 1.0)
                .painter(hole.clone()),
        );
        let under = self.ui.add(
            main,
            Node::row().padding(Insets {
                top: 0,
                right: CARD_TITLE_INSET + 1,
                bottom: 0,
                left: CARD_TITLE_INSET + 1,
            }),
        );
        self.ui.add(
            under,
            Node::label(title.clone())
                .text_style(TextStyle::LABEL)
                .level(if minimized {
                    TextLevel::Secondary
                } else {
                    TextLevel::Primary
                })
                .width(Size::Flex(1))
                .height(Size::Fixed(TITLE_LINE)),
        );
        self.rows
            .push((main, Action::Activate(win.identifier.clone())));
        let at = (padding + PICTURE.0 - look::MENU_PADDING - CHIP, padding * 2);
        let chip = self.close_chip(outer, &title, at, win);
        self.window_rows.push(WindowRow {
            identifier: win.identifier.clone(),
            outer,
            main,
            slot,
            chip,
            hole,
            chip_shown: false,
        });
    }

    /// The windows shown with a picture, in order.
    pub fn window_ids(&self) -> Vec<String> {
        self.window_rows
            .iter()
            .map(|r| r.identifier.clone())
            .collect()
    }

    /// A row with a check in the accent where the glyph goes when it is `on`.
    pub(super) fn check_item(
        &mut self,
        on: bool,
        label: impl Into<sash_ui::Text>,
        action: Action,
    ) -> NodeId {
        let row = self.glyph_row(Glyph::Check(on), label, action);
        self.ui.set_checked(row, on);
        row
    }

    /// A row that opens `rows` beside the menu; none when there are none.
    pub(super) fn submenu_row(&mut self, glyph: Symbol, name: &'static str, rows: Submenu) {
        let rows: Submenu = rows.into_iter().filter(|g| !g.is_empty()).collect();
        if rows.is_empty() {
            return;
        }
        let row = self.item(Some(glyph), name, Action::Submenu);
        self.chevron(row);
        self.submenus.push((row, name, rows));
    }

    /// The arrow at the end of a row that opens a submenu.
    pub(super) fn chevron(&mut self, row: NodeId) {
        self.ui.add(
            row,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::ChevronRight))
                .icon_size(look::MENU_ARROW)
                .level(TextLevel::Secondary),
        );
    }

    /// The submenu of `row`, for the same owner, and where it opens from (the menu's
    /// coordinates): beside the row, no lower than the menu.
    pub fn submenu(&mut self, row: NodeId) -> Option<(Self, Rect)> {
        let (_, name, rows) = self.submenus.iter().find(|(n, ..)| *n == row)?;
        let mut menu = Self::panel(
            *self.ui.theme(),
            &self.loader,
            self.owner.clone(),
            name,
            look::SUBMENU_WIDTH,
        );
        for (i, group) in rows.clone().into_iter().enumerate() {
            if i > 0 {
                menu.line();
            }
            for (glyph, label, action) in group {
                let glyph = glyph.map_or(Glyph::None, Glyph::Symbol);
                menu.glyph_row(glyph, label, action);
            }
        }
        menu.start();
        let at = self.ui.drawn_rect(row)?;
        let (width, bottom) = self.size();
        let half = menu.size().1 as i32 / 2;
        let middle = (at.y + at.h / 2)
            .min(bottom as i32 - half)
            .max(half.min(bottom as i32 / 2));
        Some((menu, Rect::new(0, middle - 1, width as i32, 2)))
    }

    /// The row whose submenu is open stays lit (None: it closed).
    pub fn set_open_row(&mut self, row: Option<NodeId>) {
        if let Some(old) = self.open_row.take() {
            self.ui
                .set_paint(old, None, None, Some(controls::CONTROL_RADIUS));
        }
        if let Some(row) = row {
            let lit = Some(Paint::Overlay(Overlay::Hover));
            self.ui
                .set_paint(row, lit, None, Some(controls::CONTROL_RADIUS));
        }
        self.open_row = row;
    }

    /// The row with the keyboard, if it opens a submenu.
    pub fn focused_submenu(&self) -> Option<NodeId> {
        let focus = self.ui.focused()?;
        self.submenus
            .iter()
            .any(|(n, ..)| *n == focus)
            .then_some(focus)
    }
}

fn play_look(playing: bool) -> (Symbol, &'static str) {
    if playing {
        (Symbol::Pause, "Pause")
    } else {
        (Symbol::Play, "Play")
    }
}

#[cfg(test)]
mod tests {
    use sash_text::ClientText;
    use sash_ui::{Key, Pointer, View, app::OutputId};

    use super::*;
    use crate::desktop;

    struct Kit {
        loader: Rc<RefCell<IconLoader>>,
        apps: Apps,
    }

    impl Kit {
        fn new() -> Self {
            let entry = |id: &str, name: &str, more: &str| {
                let text = format!(
                    "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n{more}"
                );
                desktop::parse(text.as_bytes(), id, "", None).expect("entry")
            };
            let mut apps = Apps::from_entries(vec![
                entry("foot.desktop", "Terminal", ""),
                entry("firefox.desktop", "Browser", ""),
                entry(
                    "org.example.Actions.desktop",
                    "Actions",
                    "Actions=new-window;private;\n\n\
                     [Desktop Action new-window]\nName=Open a new window\nExec=/bin/true --new\n\n\
                     [Desktop Action private]\nName=New private window\nExec=/bin/true -p\n",
                ),
            ]);
            apps.add_settings();
            apps.add_files();
            apps.add_text_editor();
            Self {
                loader: Rc::new(RefCell::new(IconLoader::system())),
                apps,
            }
        }

        fn look(&self) -> Look<'_> {
            Look {
                theme: Theme::dark(),
                loader: &self.loader,
                apps: &self.apps,
            }
        }

        fn app(&self, app: usize, windows: &[&Win]) -> Menu {
            self.app_with(app, windows, Submenu::new(), false)
        }

        fn app_with(&self, app: usize, windows: &[&Win], to: Submenu, desktop: bool) -> Menu {
            let of = AppMenu {
                app: Some(app),
                windows: windows.to_vec(),
                move_to: to,
                desktop,
                ..Default::default()
            };
            Menu::for_app(&self.look(), of)
        }
    }

    fn win(identifier: &str, state: u32, focused_at: u64) -> Win {
        Win {
            identifier: identifier.into(),
            title: ClientText::from(identifier),
            app_id: "foot".into(),
            state,
            focused_at,
            workspace: 0,
        }
    }

    fn names(menu: &Menu) -> Vec<String> {
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        let own = |s: &sash_ui::tree::Semantics| match &s.name {
            Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
            _ => None,
        };
        menu.ui.semantics().iter().filter_map(own).collect()
    }

    fn has(menu: &Menu, name: &str) -> bool {
        names(menu).iter().any(|n| n == name)
    }

    fn lay_out(menu: &mut Menu) {
        let size = menu.size();
        View::configure(&mut menu.ui, size);
    }

    /// What the app can do, its windows, what the dock can do, then closing.
    #[test]
    fn an_apps_menu_is_the_designs_order() {
        let kit = Kit::new();
        let (a, b, c) = (win("a", 0, 1), win("b", FOCUSED, 3), win("c", MINIMIZED, 2));
        let to = vec![vec![(None, "Workspace 2".into(), Action::Move(0, 1))]];
        let menu = kit.app_with(0, &[&a, &b, &c], to, true);
        let close = |id: &str| Action::Close(vec![id.into()]);
        let all = vec!["b".to_owned(), "c".into(), "a".into()];
        assert_eq!(
            menu.actions(),
            vec![
                Action::NewWindow(0),
                Action::Activate("b".into()),
                close("b"),
                Action::Activate("c".into()),
                close("c"),
                Action::Activate("a".into()),
                close("a"),
                Action::Unpin(0),
                Action::Submenu,
                Action::Close(all.clone()),
                Action::ForceQuit(all),
            ]
        );
        for name in [
            "Windows",
            "In front",
            "Minimized",
            "Workspace 1",
            "Keep in dock",
        ] {
            assert!(has(&menu, name), "{name} in {:?}", names(&menu));
        }
        // One window: no list of them. Closed: Open, and the desktop.
        let one = kit.app(0, &[&a]);
        assert!(!has(&one, "Windows") && has(&one, "Close window"));
        let none = kit.app_with(1, &[], Submenu::new(), true);
        assert_eq!(
            none.actions(),
            vec![Action::Launch(1), Action::Unpin(1), Action::AddToDesktop(1)]
        );
        assert!(has(&none, "Open"));
    }

    #[test]
    fn past_four_windows_a_row_shows_them_all() {
        let kit = Kit::new();
        let wins: Vec<Win> = (0..6).map(|i| win(&format!("w{i}"), 0, i)).collect();
        let refs: Vec<&Win> = wins.iter().collect();
        for menu in [
            kit.app(0, &refs),
            Menu::for_windows(&kit.look(), 0, &refs, false),
        ] {
            assert_eq!(menu.window_ids(), ["w5", "w4", "w3", "w2"]);
            assert!(menu.actions().contains(&Action::ShowAll("w5".into())));
            assert!(has(&menu, "Show all 6 windows"));
        }
        let menu = kit.app(0, &refs[..4]);
        assert!(
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::ShowAll(_)))
        );
    }

    /// "new-window" takes New window's place; Settings has one window; the key is named
    /// only where it is known.
    #[test]
    fn new_window_and_the_apps_own_actions() {
        let kit = Kit::new();
        let w = win("w", 0, 1);
        let own = kit.app(2, &[&w]).actions();
        assert_eq!(own[..2], [Action::AppAction(2, 0), Action::AppAction(2, 1)]);
        assert!(!own.contains(&Action::NewWindow(2)));
        assert_eq!(kit.app(2, &[]).actions()[0], Action::Launch(2));
        let settings = kit.apps.settings.unwrap();
        let menu = kit.app(settings, &[&w]);
        assert!(!menu.actions().contains(&Action::NewWindow(settings)));
        assert!(has(
            &kit.app(kit.apps.text_editor.unwrap(), &[&w]),
            "Ctrl+N"
        ));
        assert!(!has(&kit.app(0, &[&w]), "Ctrl+N"));
    }

    #[test]
    fn force_quit_asks_once_in_its_row() {
        let kit = Kit::new();
        let a = win("a", 0, 1);
        assert!(!has(&kit.app(0, &[]), "Force quit"));
        let mut menu = kit.app(0, &[&a]);
        let action = Action::ForceQuit(vec!["a".into()]);
        assert_eq!(menu.actions().last(), Some(&action), "last");
        let row = menu.node_of(&action).unwrap();
        let t0 = Instant::now();
        assert!(!menu.answered(row, t0));
        assert!(has(&menu, FORCE_QUIT_QUESTION));
        assert!(!menu.answered(row, t0 + Duration::from_millis(200)));
        assert!(menu.answered(row, t0 + FORCE_QUIT_WAIT));
        // By keyboard: asked, nothing done, still open.
        let mut menu = kit.app(0, &[&a]);
        let row = menu.node_of(&action).unwrap();
        menu.ui.set_focus(Some(row));
        menu.ui.key(Key::Enter, Duration::ZERO);
        assert_eq!(menu.take(), Outcome::default());
        assert!(has(&menu, FORCE_QUIT_QUESTION));
    }

    /// Move to opens beside its row, no lower than the menu; its rows act.
    #[test]
    fn move_to_is_a_submenu() {
        let kit = Kit::new();
        let w = win("w", 0, 1);
        let row = |name: &str, action| (None, name.to_owned(), action);
        let away = Action::MoveToDisplay(vec!["w".into()], OutputId(4));
        let to = vec![
            vec![row(
                "New workspace",
                Action::MoveToWorkspace(vec!["w".into()], 1),
            )],
            vec![],
            vec![row("Display 2", away.clone())],
        ];
        let mut menu = kit.app_with(0, &[&w], to, false);
        lay_out(&mut menu);
        let node = menu.node_of(&Action::Submenu).unwrap();
        menu.ui.set_focus(Some(node));
        assert_eq!(menu.focused_submenu(), Some(node));
        menu.ui.key(Key::Enter, Duration::ZERO);
        let outcome = menu.take();
        assert_eq!((outcome.open, outcome.close), (Some(node), false));
        let (mut sub, at) = menu.submenu(node).unwrap();
        assert_eq!(sub.size().0, look::SUBMENU_WIDTH as u32);
        assert_eq!(sub.actions().len(), 2);
        assert!(has(&sub, "New workspace") && has(&sub, "Display 2"));
        assert_eq!((at.x, at.w), (0, look::MENU_WIDTH));
        assert!(at.y + 1 + sub.size().1 as i32 / 2 <= menu.size().1 as i32);
        lay_out(&mut sub);
        sub.ui.key(Key::Down, Duration::ZERO);
        sub.ui.key(Key::Enter, Duration::ZERO);
        assert_eq!(sub.take().actions, [away]);
        // Nowhere to go: no row.
        assert!(!has(&kit.app(0, &[&w]), "Move to"));
    }

    #[test]
    fn files_has_its_places() {
        let kit = Kit::new();
        let files = kit.apps.files_app.unwrap();
        let menu = Menu::for_app(
            &kit.look(),
            AppMenu {
                app: Some(files),
                folders: vec![Folder::Home, Folder::Trash],
                trashed: Some(12),
                desktop: true,
                ..Default::default()
            },
        );
        assert!(menu.actions().contains(&Action::Folder(Folder::Trash)));
        assert!(has(&menu, "Places") && has(&menu, "12"));
        assert!(!has(&menu, "Downloads"), "only the folders there are");
        assert!(!menu.actions().contains(&Action::AddToDesktop(files)));
    }

    /// Restart and Shut down ask in their row; Log out and Sleep act.
    #[test]
    fn the_apps_buttons_menu() {
        let kit = Kit::new();
        let tools = [(Symbol::Folder, "Files", kit.apps.files_app.unwrap())];
        let mut menu = Menu::for_apps_button(&kit.look(), &tools);
        assert!(has(&menu, "Super+D") && has(&menu, "Super+L"));
        let (mut power, _) = {
            lay_out(&mut menu);
            let node = menu.node_of(&Action::Submenu).unwrap();
            menu.submenu(node).unwrap()
        };
        let press = |menu: &mut Menu, p| {
            let node = menu.node_of(&Action::PowerNow(p)).unwrap();
            menu.ui.set_focus(Some(node));
            menu.ui.key(Key::Enter, Duration::ZERO);
            menu.take()
        };
        assert_eq!(press(&mut power, Power::PowerOff), Outcome::default());
        assert!(has(&power, POWER_OFF_QUESTION));
        assert_eq!(press(&mut power, Power::Restart), Outcome::default());
        let sleep = press(&mut power, Power::Suspend);
        assert_eq!(sleep.actions, [Action::PowerNow(Power::Suspend)]);
    }

    /// The dock's own menu stays open while its controls are used; a side another
    /// display touches cannot be chosen.
    #[test]
    fn the_docks_own_menu() {
        let kit = Kit::new();
        let mut menu = Menu::for_dock(
            &kit.look(),
            &DockControls {
                side: Side::Bottom,
                blocked: vec![Side::Right],
                icon: 55,
                autohide: false,
                workspaces: true,
            },
        );
        lay_out(&mut menu);
        assert_eq!(menu.size().0, look::WIDE_MENU_WIDTH as u32);
        let find = |menu: &Menu, name: &str| {
            let is = |s: &&sash_ui::tree::Semantics| {
                matches!(&s.name, Some(sash_ui::Text::Own(n)) if **n == *name)
                    && s.focusable
                    && !s.disabled
            };
            menu.ui.semantics().iter().find(is).map(|s| s.id)
        };
        assert_eq!(find(&menu, "Right"), None, "disabled");
        let press = |menu: &mut Menu, name: &str, key| {
            let node = find(menu, name).unwrap_or_else(|| panic!("{name}"));
            menu.ui.set_focus(Some(node));
            menu.ui.key(key, Duration::ZERO);
            let out = menu.take();
            assert!(!out.close, "{name}");
            out.actions
        };
        assert_eq!(
            press(&mut menu, "Hide by itself", Key::Enter),
            [Action::DockAutohide(true)]
        );
        assert_eq!(
            press(&mut menu, "Show workspaces", Key::Enter),
            [Action::DockWorkspaces(false)]
        );
        // The switches show it, and what Settings chose since.
        let on = |menu: &Menu, name| menu.ui.is_on(find(menu, name).unwrap());
        assert_eq!(on(&menu, "Hide by itself"), Some(true));
        assert_eq!(on(&menu, "Show workspaces"), Some(false));
        crate::sliding::frame(&mut menu.ui, 1000);
        menu.follow_settings(false, true);
        assert!(crate::sliding::slides(&mut menu.ui, "Hide by itself", 9000));
        assert_eq!(on(&menu, "Hide by itself"), Some(false));
        assert_eq!(on(&menu, "Show workspaces"), Some(true));
        assert_eq!(
            press(&mut menu, "Icon size", Key::Right),
            [Action::DockIconSize(72)]
        );
        assert_eq!(
            press(&mut menu, "Left", Key::Enter),
            [Action::DockSide(Side::Left)]
        );
    }

    #[test]
    fn a_workspaces_menu_brings_or_closes_its_windows() {
        let kit = Kit::new();
        let wins: Vec<Win> = (0..6).map(|i| win(&format!("w{i}"), 0, i)).collect();
        let refs: Vec<&Win> = wins.iter().rev().collect();
        let bring = Action::MoveToWorkspace(vec!["w0".into()], 0);
        let menu = Menu::for_workspace(&kit.look(), 2, &refs, Some(bring.clone()));
        assert!(has(&menu, "Workspace 2"));
        assert_eq!(menu.window_ids().len(), 4, "pictures are capped");
        assert!(
            menu.actions().contains(&Action::Activate("w0".into())),
            "by name"
        );
        let node = menu.node_of(&bring).unwrap();
        assert!(!menu.ui.tree().is_disabled(node));
        // The one shown, and an empty one: grey.
        let here = Menu::for_workspace(&kit.look(), 1, &refs, None);
        let node = here.node_of(&Action::Close(Vec::new())).unwrap();
        assert!(here.ui.tree().is_disabled(node));
        let empty = Menu::for_workspace(&kit.look(), 3, &[], Some(bring.clone()));
        assert!(empty.ui.tree().is_disabled(empty.node_of(&bring).unwrap()));
    }

    #[test]
    fn network_and_sound_and_the_clock() {
        let kit = Kit::new();
        let out = |id, chosen| Output {
            id,
            name: ClientText::from("Speakers"),
            chosen,
        };
        let menu = Menu::for_status(&kit.look(), &[out(3, true), out(4, false)], Some(true));
        assert_eq!(menu.actions()[..2], [Action::Output(3), Action::Output(4)]);
        assert!(menu.actions().contains(&Action::MuteMicrophone(false)));
        assert!(has(&menu, "Unmute microphone"));
        let bare = Menu::for_status(&kit.look(), &[], None);
        assert_eq!(bare.actions().len(), 3, "only the settings");
        let clock = Menu::for_clock(&kit.look(), true, false);
        assert!(clock.actions().contains(&Action::DoNotDisturb(false)));
        assert!(!clock.actions().contains(&Action::OpenCalendar));
    }

    /// The player's buttons keep the menu open, and follow the player.
    #[test]
    fn a_playing_app_has_its_controls() {
        let kit = Kit::new();
        let media = |playing| QuickMedia {
            key: 1,
            title: ClientText::from("Song"),
            artist: ClientText::from("Band"),
            player: ClientText::from("Player"),
            icon: None,
            art: None,
            playing,
            can_previous: true,
            can_next: false,
            can_play_pause: true,
        };
        let w = win("w", 0, 1);
        let mut menu = Menu::for_app(
            &kit.look(),
            AppMenu {
                app: Some(0),
                windows: vec![&w],
                playing: Some(media(true)),
                ..Default::default()
            },
        );
        lay_out(&mut menu);
        assert!(has(&menu, "Pause") && has(&menu, "Show window"));
        assert!(!has(&menu, "New window"));
        let node = menu.node_of(&Action::Media(MediaCall::PlayPause)).unwrap();
        let r = menu.ui.drawn_rect(node).unwrap();
        let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 20));
        for p in [Pointer::Press { x, y }, Pointer::Release { x, y }] {
            View::input(&mut menu.ui, sash_ui::Input::Pointer(p), Duration::ZERO);
        }
        let out = menu.take();
        assert_eq!(out.actions, [Action::Media(MediaCall::PlayPause)]);
        assert!(!out.close);
        menu.set_playing(Some(&media(false)));
        assert!(has(&menu, "Play") && !has(&menu, "Pause"));
    }

    #[test]
    fn stop_sharing_is_one_row_for_each_and_one_for_all() {
        let kit = Kit::new();
        let cast = Cast {
            id: 7,
            name: ClientText::from("Browser"),
            icon: None,
        };
        let menu = Menu::for_sharing(&kit.look(), vec![cast]);
        assert_eq!(
            menu.actions(),
            [Action::StopSharing(7), Action::StopAllSharing]
        );
        assert!(has(&menu, "Sharing your screen") && has(&menu, "Stop"));
    }
}
