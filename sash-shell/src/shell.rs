// SPDX-License-Identifier: Apache-2.0

//! sash-shell's app: the wallpaper, the dock and (D4) the launcher on the shell's one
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
    wallpaper,
};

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
    dock_width: u32,
}

impl Shell {
    pub fn new(apps: Apps) -> Self {
        let theme = Theme::dark();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        Self {
            apps,
            theme,
            dock: Dock::new(theme, loader),
            dock_surface: None,
            wallpaper_surface: None,
            wallpaper_size: (0, 0),
            windows: HashMap::new(),
            early_states: HashMap::new(),
            focus_counter: 0,
            launches: HashMap::new(),
            next_tag: 100,
            launcher_open: false,
            dock_width: 0,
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
        self.dock_surface = Some(ctl.create_layer(PanelSpec {
            layer: Layer::Top,
            anchor: Edges {
                top: false,
                bottom: true,
                left: false,
                right: false,
            },
            size: (self.dock_width, dock::HEIGHT as u32),
            exclusive_zone: dock::ZONE,
            margin: dock::MARGIN,
            namespace: "dock".into(),
            keyboard: Keyboard::None,
        }));
        self.tick(ctl);
    }

    fn tick(&mut self, ctl: &mut Ctl) {
        let now = clock::now();
        self.refresh_dock(ctl);
        let wait = now.map_or(Duration::from_secs(60), |t| t.until_next_minute());
        ctl.timer(CLOCK_TIMER, wait);
    }

    /// Brings the dock up to date and asks for its new width when it changed.
    fn refresh_dock(&mut self, ctl: &mut Ctl) {
        let now = clock::now();
        self.dock
            .update(&self.apps, &self.windows, self.launcher_open, now);
        let width = self.dock.width();
        if width != self.dock_width {
            self.dock_width = width;
            if let Some(surface) = self.dock_surface {
                ctl.resize(surface, (width, dock::HEIGHT as u32), dock::ZONE);
            }
        }
        self.flush_dock(ctl);
    }

    fn flush_dock(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.dock_surface {
            for rect in self.dock.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    /// A dock tile was activated.
    fn activate(&mut self, item: Item, ctl: &mut Ctl) {
        match item {
            // The launcher comes with D4.
            Item::Launcher => {}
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
                    self.next_tag += 1;
                    self.launches.insert(self.next_tag, index);
                    ctl.token(self.next_tag, self.dock_surface);
                }
            }
        }
    }
}

impl App for Shell {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if Some(surface) == self.dock_surface {
            self.dock.ui.draw(canvas);
        } else if Some(surface) == self.wallpaper_surface {
            let (from, to) = wallpaper::stand_in(self.theme.tokens);
            wallpaper::draw_gradient(canvas, self.wallpaper_size, from, to);
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                if Some(surface) == self.dock_surface {
                    View::configure(&mut self.dock.ui, size);
                } else if Some(surface) == self.wallpaper_surface {
                    self.wallpaper_size = size;
                }
            }
            Event::Closed { surface } => {
                if Some(surface) == self.dock_surface {
                    self.dock_surface = None;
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
                    ShellEvent::ToggleLauncher { .. } => {}
                    ShellEvent::Dismissed { .. } => {}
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
        }
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        Some(surface) == self.dock_surface && self.dock.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if Some(surface) == self.dock_surface {
            let damage = View::frame(&mut self.dock.ui, now);
            for rect in damage.rects() {
                ctl.damage(surface, *rect);
            }
        }
    }
}
