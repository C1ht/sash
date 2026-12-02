// SPDX-License-Identifier: Apache-2.0

//! sash-shell's app: the wallpaper, the dock and the launcher on the shell's one
//! privileged connection, fed by the window list and sash_shell_v1.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use sash_ui::{
    Canvas, Edges, Keyboard, Layer, PanelSpec, View,
    app::{App, Ctl, Event, ShellEvent, SurfaceId},
    icon::IconLoader,
    theme::Theme,
};

use crate::{
    apps::{self, Apps},
    clock,
    dock::{self, Dock, FOCUSED, Item, Win},
    launcher::{self, Launcher, Power, Request},
    recents::{self, Recent},
    wallpaper,
};

/// Whether the Settings app is installed where sash-wm starts it from (no dead
/// controls: its tile and pill are shown only then).
fn settings_installed() -> bool {
    std::path::Path::new("/usr/bin/sash-settings").exists()
}

/// Timer tags.
const CLOCK_TIMER: u64 = 1;

pub struct Shell {
    pub apps: Apps,
    theme: Theme,
    pub dock: Dock,
    dock_surface: Option<SurfaceId>,
    wallpaper_surface: Option<SurfaceId>,
    wallpaper_size: (u32, u32),
    /// Windows by the key sash-ui gave them.
    pub windows: HashMap<u64, Win>,
    /// States that arrived before their window (by identifier).
    early_states: HashMap<String, u32>,
    focus_counter: u64,
    /// Activation tokens asked for: what to start when each arrives.
    launches: HashMap<u64, usize>,
    next_tag: u64,
    pub launcher_open: bool,
    dock_size: (u32, u32),
    pub launcher: Launcher,
    launcher_surface: Option<SurfaceId>,
    pub recents: Vec<Recent>,
    loader: Rc<RefCell<IconLoader>>,
    /// The settings as the compositor sent them (sash_settings_v1).
    pub settings: HashMap<String, String>,
    /// The chosen wallpaper and its picture at the surface's size.
    wallpaper_path: String,
    wallpaper_pixels: Option<Vec<u8>>,
}

/// The dock's layer surface on `side`: anchored to that edge only (centred along it),
/// 13 from it, reserving 13 + 97.
fn dock_spec(side: dock::Side, size: (u32, u32)) -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: edge(side),
        size,
        exclusive_zone: dock::ZONE,
        margin: dock::MARGIN,
        namespace: "dock".into(),
        keyboard: Keyboard::None,
    }
}

fn edge(side: dock::Side) -> Edges {
    Edges {
        top: false,
        bottom: side == dock::Side::Bottom,
        left: side == dock::Side::Left,
        right: side == dock::Side::Right,
    }
}

impl Shell {
    pub fn new(apps: Apps) -> Self {
        let theme = Theme::dark();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let recents = recents::path()
            .map(|p| recents::load(&p))
            .unwrap_or_default();
        Self {
            apps,
            theme,
            dock: Dock::new(theme, loader.clone(), dock::Side::Bottom),
            launcher: Launcher::new(theme, loader.clone(), settings_installed()),
            loader,
            settings: HashMap::new(),
            wallpaper_path: String::new(),
            wallpaper_pixels: None,
            launcher_surface: None,
            recents,
            dock_surface: None,
            wallpaper_surface: None,
            wallpaper_size: (0, 0),
            windows: HashMap::new(),
            early_states: HashMap::new(),
            focus_counter: 0,
            launches: HashMap::new(),
            next_tag: 100,
            launcher_open: false,
            dock_size: (0, 0),
        }
    }

    /// Makes the wallpaper and the dock, and starts the clock.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.wallpaper_surface = Some(ctl.create_layer(PanelSpec {
            layer: Layer::Background,
            anchor: Edges {
                top: true,
                bottom: true,
                left: true,
                right: true,
            },
            size: (0, 0),
            // Not moved by other surfaces' zones: it covers the whole output.
            exclusive_zone: -1,
            margin: 0,
            namespace: "wallpaper".into(),
            keyboard: Keyboard::None,
        }));
        self.refresh_dock(ctl);
        self.dock_surface = Some(ctl.create_layer(dock_spec(self.dock.side, self.dock_size)));
        self.tick(ctl);
    }

    fn tick(&mut self, ctl: &mut Ctl) {
        let now = clock::now();
        self.refresh_dock(ctl);
        let wait = now.map_or(Duration::from_secs(60), |t| t.until_next_minute());
        ctl.timer(CLOCK_TIMER, wait);
    }

    /// Brings the dock up to date and asks for its new size when it changed.
    fn refresh_dock(&mut self, ctl: &mut Ctl) {
        let now = clock::now();
        self.dock
            .update(&self.apps, &self.windows, self.launcher_open, now);
        let size = self.dock.size();
        if size != self.dock_size {
            self.dock_size = size;
            if let Some(surface) = self.dock_surface {
                ctl.resize(surface, size, dock::ZONE);
            }
        }
        self.flush_dock(ctl);
    }

    /// The settings the compositor sent, applied: the theme (appearance and accent),
    /// the dock's edge, the wallpaper.
    fn apply_settings(&mut self, ctl: &mut Ctl) {
        let get = |k: &str| self.settings.get(k).map(String::as_str).unwrap_or("");
        // Automatic has no source yet: dark (a known limit, CLAUDE.md M18b).
        let mode = match get("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = match get("accent") {
            "blue" => sash_theme::Accent::Blue,
            _ => sash_theme::Accent::Teal,
        };
        let theme = Theme::with(mode, accent);
        let side = dock::Side::parse(get("dock_position")).unwrap_or_default();
        let wallpaper = get("wallpaper").to_owned();
        if theme != self.theme {
            self.theme = theme;
            self.dock.ui.set_theme(theme);
            self.launcher.ui.set_theme(theme);
            if let Some(surface) = self.launcher_surface {
                ctl.damage_all(surface);
            }
            if let Some(surface) = self.wallpaper_surface {
                ctl.damage_all(surface);
            }
        }
        if side != self.dock.side {
            // A new dock on the new edge (its layout turns with it).
            if let Some(surface) = self.dock_surface.take() {
                ctl.destroy(surface);
            }
            self.dock = Dock::new(self.theme, self.loader.clone(), side);
            self.dock_size = (0, 0);
            self.refresh_dock(ctl);
            self.dock_surface = Some(ctl.create_layer(dock_spec(side, self.dock_size)));
            if self.launcher_open {
                self.close_launcher(ctl);
            }
        }
        self.flush_dock(ctl);
        if let Some(surface) = self.launcher_surface {
            for rect in self.launcher.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
        if wallpaper != self.wallpaper_path {
            self.wallpaper_path = wallpaper;
            self.load_wallpaper();
            if let Some(surface) = self.wallpaper_surface {
                ctl.damage_all(surface);
            }
        }
    }

    /// The theme in use (tests).
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Whether a chosen wallpaper picture is shown (not the stand-in).
    pub fn wallpaper_loaded(&self) -> bool {
        self.wallpaper_pixels.is_some()
    }

    /// Decodes the chosen wallpaper at the surface's size; a file that does not load
    /// leaves the stand-in (one line on stderr, never the path).
    fn load_wallpaper(&mut self) {
        self.wallpaper_pixels = None;
        if self.wallpaper_path.is_empty() || self.wallpaper_size.0 == 0 {
            return;
        }
        match sash_ui::wallpaper::load(
            std::path::Path::new(&self.wallpaper_path),
            self.wallpaper_size,
        ) {
            Ok(pixels) => self.wallpaper_pixels = Some(pixels),
            Err(err) => {
                eprintln!("sash-shell: the wallpaper did not load ({err:?}); the default shows")
            }
        }
    }

    fn flush_dock(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.dock_surface {
            for rect in self.dock.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    /// Opens the launcher if it is closed, else closes it.
    pub fn toggle_launcher(&mut self, ctl: &mut Ctl) {
        if self.launcher_open {
            self.close_launcher(ctl);
        } else {
            self.open_launcher(ctl);
        }
    }

    fn open_launcher(&mut self, ctl: &mut Ctl) {
        if self.launcher_open {
            return;
        }
        self.launcher
            .reset(&self.apps, &self.recents, self.apps.files.is_some());
        // Beside the dock: above a bottom dock, next to a side one (vertically centred).
        let surface = ctl.create_layer(PanelSpec {
            layer: Layer::Overlay,
            anchor: edge(self.dock.side),
            size: (launcher::WIDTH as u32, launcher::HEIGHT as u32),
            exclusive_zone: 0,
            margin: launcher::MARGIN,
            namespace: "launcher".into(),
            keyboard: Keyboard::Exclusive,
        });
        ctl.dismiss_grab(surface);
        self.launcher_surface = Some(surface);
        self.launcher_open = true;
        self.refresh_dock(ctl);
    }

    fn close_launcher(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.launcher_surface.take() {
            ctl.destroy(surface);
        }
        self.launcher_open = false;
        self.refresh_dock(ctl);
    }

    /// Starts app `index` (with an activation token) and remembers it in Recent.
    fn start_app(&mut self, index: usize, ctl: &mut Ctl) {
        self.next_tag += 1;
        self.launches.insert(self.next_tag, index);
        ctl.token(self.next_tag, self.launcher_surface.or(self.dock_surface));
        let id = self.apps.entries[index].id.clone();
        recents::note(&mut self.recents, &id, recents::now());
        self.save_recents();
    }

    fn save_recents(&self) {
        if let Some(path) = recents::path()
            && let Err(err) = recents::save(&path, &self.recents)
        {
            eprintln!("sash-shell: recents not saved: {err}");
        }
    }

    /// What the launcher asked for.
    fn launcher_requests(&mut self, requests: Vec<Request>, ctl: &mut Ctl) {
        for request in requests {
            match request {
                Request::Launch(index) => {
                    self.start_app(index, ctl);
                    self.close_launcher(ctl);
                }
                Request::OpenFolder(dir) => {
                    if let Some(files) = self.apps.files {
                        apps::launch_with(&self.apps.entries[files], &[&dir], None);
                    }
                    self.close_launcher(ctl);
                }
                Request::Settings => {
                    ctl.start_settings();
                    self.close_launcher(ctl);
                }
                Request::Power(Power::LogOut) => ctl.exit_session(),
                Request::Power(Power::Suspend) => {
                    self.close_launcher(ctl);
                    apps::systemctl("suspend");
                }
                Request::Power(Power::Restart) => {
                    apps::systemctl("reboot");
                }
                Request::Power(Power::PowerOff) => {
                    apps::systemctl("poweroff");
                }
                Request::ClearRecents => {
                    self.recents.clear();
                    self.save_recents();
                    self.launcher
                        .rebuild(&self.apps, &self.recents, self.apps.files.is_some());
                }
                Request::Close => self.close_launcher(ctl),
            }
        }
        if let Some(surface) = self.launcher_surface {
            for rect in self.launcher.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    /// A dock tile was activated.
    fn activate(&mut self, item: Item, ctl: &mut Ctl) {
        match item {
            Item::Launcher => self.toggle_launcher(ctl),
            Item::Window(identifier) => ctl.activate(&identifier),
            Item::App(index) => {
                let mine: Vec<&Win> = self
                    .windows
                    .values()
                    .filter(|w| self.apps.for_app_id(&w.app_id) == Some(index))
                    .collect();
                let focused = mine.iter().find(|w| w.state & FOCUSED != 0);
                if let Some(w) = focused {
                    // Clicking the focused app minimizes its window.
                    ctl.minimize(&w.identifier.clone());
                } else if let Some(w) = mine.iter().max_by_key(|w| w.focused_at) {
                    ctl.activate(&w.identifier.clone());
                } else {
                    self.start_app(index, ctl);
                }
            }
        }
    }
}

impl App for Shell {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if Some(surface) == self.dock_surface {
            self.dock.ui.draw(canvas);
        } else if Some(surface) == self.launcher_surface {
            self.launcher.ui.draw(canvas);
        } else if Some(surface) == self.wallpaper_surface {
            match &self.wallpaper_pixels {
                Some(pixels) => {
                    let (w, h) = self.wallpaper_size;
                    canvas.pixels(pixels, w, h, 0, 0);
                }
                None => {
                    let (from, to) = wallpaper::stand_in(self.theme.tokens);
                    wallpaper::draw_gradient(canvas, self.wallpaper_size, from, to);
                }
            }
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                if Some(surface) == self.dock_surface {
                    View::configure(&mut self.dock.ui, size);
                } else if Some(surface) == self.launcher_surface {
                    View::configure(&mut self.launcher.ui, size);
                } else if Some(surface) == self.wallpaper_surface {
                    self.wallpaper_size = size;
                    self.load_wallpaper();
                }
            }
            Event::Closed { surface } => {
                if Some(surface) == self.dock_surface {
                    self.dock_surface = None;
                }
                if Some(surface) == self.launcher_surface {
                    self.launcher_surface = None;
                    self.launcher_open = false;
                }
            }
            Event::Input {
                surface,
                input,
                now,
            } => {
                if Some(surface) == self.dock_surface {
                    let damage = View::input(&mut self.dock.ui, input.clone(), now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                    for item in self.dock.take_activated() {
                        self.activate(item, ctl);
                    }
                } else if Some(surface) == self.launcher_surface {
                    let damage = View::input(&mut self.launcher.ui, input, now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                    let requests =
                        self.launcher
                            .handle(&self.apps, &self.recents, self.apps.files.is_some());
                    self.launcher_requests(requests, ctl);
                }
            }
            Event::KeyboardFocus { .. } => {}
            Event::Shell(shell) => {
                match shell {
                    ShellEvent::WindowNew { window, identifier } => {
                        let state = self.early_states.remove(&identifier).unwrap_or(0);
                        self.windows.insert(
                            window,
                            Win {
                                identifier,
                                title: Default::default(),
                                app_id: String::new(),
                                state,
                                focused_at: 0,
                            },
                        );
                    }
                    ShellEvent::WindowChanged {
                        window,
                        title,
                        app_id,
                    } => {
                        if let Some(w) = self.windows.get_mut(&window) {
                            w.title = title;
                            w.app_id = app_id;
                        }
                    }
                    ShellEvent::WindowClosed { window } => {
                        self.windows.remove(&window);
                    }
                    ShellEvent::WindowState { identifier, state } => {
                        self.focus_counter += 1;
                        let counter = self.focus_counter;
                        match self
                            .windows
                            .values_mut()
                            .find(|w| w.identifier == identifier)
                        {
                            Some(w) => {
                                w.state = state;
                                if state & FOCUSED != 0 {
                                    w.focused_at = counter;
                                }
                            }
                            None => {
                                self.early_states.insert(identifier, state);
                            }
                        }
                    }
                    ShellEvent::ToggleLauncher { .. } => self.toggle_launcher(ctl),
                    ShellEvent::Dismissed { surface } => {
                        if Some(surface) == self.launcher_surface {
                            self.close_launcher(ctl);
                        }
                    }
                }
                self.refresh_dock(ctl);
            }
            Event::Token { tag, token } => {
                if let Some(index) = self.launches.remove(&tag) {
                    apps::launch(&self.apps.entries[index], Some(&token));
                }
            }
            Event::Timer { tag, .. } => {
                if tag == CLOCK_TIMER {
                    self.tick(ctl);
                }
            }
            Event::Setting { key, value } => {
                self.settings.insert(key, value);
            }
            Event::SettingsDone => self.apply_settings(ctl),
            Event::SettingRefused { .. } => {}
        }
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        (Some(surface) == self.dock_surface && self.dock.ui.animating())
            || (Some(surface) == self.launcher_surface && self.launcher.ui.animating())
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        let ui = if Some(surface) == self.dock_surface {
            &mut self.dock.ui
        } else if Some(surface) == self.launcher_surface {
            &mut self.launcher.ui
        } else {
            return;
        };
        let damage = View::frame(ui, now);
        for rect in damage.rects() {
            ctl.damage(surface, *rect);
        }
    }
}
