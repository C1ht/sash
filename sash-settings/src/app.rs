// SPDX-License-Identifier: Apache-2.0

//! Settings (docs/plan.md, "Usable desktop", D7): one window, a sidebar of pages, and
//! on each page the settings sash-wm honours, each a picker (enumerable values are
//! pickers, never free text; the chosen value is the accent button). Changes go to
//! sash-wm through sash_settings_v1 and take effect at once; there is nothing to save
//! and nothing to confirm. Only settings something honours are shown (no dead
//! controls). Every control has a name and the keyboard reaches everything.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_ui::{
    Align, Canvas, Insets, Node, NodeId, Size, TextStyle, Ui, UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme},
};

use crate::sources::{self, Layout, Wallpaper};

/// The pages, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Appearance,
    Desktop,
    Windows,
    Keyboard,
    Pointer,
    About,
}

pub const PAGES: [(Page, &str); 6] = [
    (Page::Appearance, "Appearance"),
    (Page::Desktop, "Desktop"),
    (Page::Windows, "Windows"),
    (Page::Keyboard, "Keyboard"),
    (Page::Pointer, "Mouse and touchpad"),
    (Page::About, "About"),
];

/// A setting shown as a picker: its key, title, description and choices.
struct Choice {
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    options: &'static [(&'static str, &'static str)],
}

const ON_OFF: &[(&str, &str)] = &[("off", "Off"), ("on", "On")];

fn choices(page: Page) -> &'static [Choice] {
    match page {
        Page::Appearance => &[
            Choice {
                key: "appearance",
                title: "Appearance",
                detail: "Automatic follows dark until a light source exists",
                options: &[
                    ("automatic", "Automatic"),
                    ("light", "Light"),
                    ("dark", "Dark"),
                ],
            },
            Choice {
                key: "accent",
                title: "Accent colour",
                detail: "Focus rings, selections and the dock's focused pill",
                options: &[("teal", "Teal"), ("blue", "Blue")],
            },
            Choice {
                key: "effects.dim",
                title: "Dim inactive windows",
                detail: "A light shade over windows without focus",
                options: ON_OFF,
            },
        ],
        Page::Desktop => &[Choice {
            key: "dock_position",
            title: "Dock position",
            detail: "The edge the dock sits on",
            options: &[("bottom", "Bottom"), ("left", "Left"), ("right", "Right")],
        }],
        Page::Windows => &[
            Choice {
                key: "default_mode",
                title: "New windows",
                detail: "Tiled side by side, or floating on their own",
                options: &[("tiled", "Tiled"), ("floating", "Floating")],
            },
            Choice {
                key: "focus_follows_cursor",
                title: "Focus follows the pointer",
                detail: "The window under the pointer gets the keyboard",
                options: ON_OFF,
            },
        ],
        Page::Keyboard => &[
            Choice {
                key: "keyboard.repeat_delay",
                title: "Repeat delay",
                detail: "Milliseconds before a held key repeats",
                options: &[
                    ("250", "250"),
                    ("400", "400"),
                    ("600", "600"),
                    ("800", "800"),
                    ("1000", "1000"),
                ],
            },
            Choice {
                key: "keyboard.repeat_rate",
                title: "Repeat rate",
                detail: "Repeats per second",
                options: &[("15", "15"), ("25", "25"), ("40", "40"), ("60", "60")],
            },
        ],
        Page::Pointer => &[
            Choice {
                key: "pointer.speed",
                title: "Pointer speed",
                detail: "Mice and touchpads",
                options: &[
                    ("-4", "Slowest"),
                    ("-2", "Slower"),
                    ("0", "Normal"),
                    ("2", "Faster"),
                    ("4", "Fastest"),
                ],
            },
            Choice {
                key: "pointer.natural_scrolling",
                title: "Natural scrolling",
                detail: "Content follows the fingers",
                options: ON_OFF,
            },
            Choice {
                key: "pointer.tap_to_click",
                title: "Tap to click",
                detail: "A tap on the touchpad clicks",
                options: ON_OFF,
            },
            Choice {
                key: "cursor.size",
                title: "Cursor size",
                detail: "Medium, large or extra large",
                options: &[("24", "Medium"), ("36", "Large"), ("48", "Extra large")],
            },
        ],
        Page::About => &[],
    }
}

/// What a button sets.
#[derive(Clone, Debug)]
enum Target {
    Page(Page),
    Set(&'static str, String),
}

pub struct SettingsApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    pub page: Page,
    /// The settings as sash-wm sent them.
    pub values: HashMap<String, String>,
    content: NodeId,
    sidebar: NodeId,
    targets: Vec<(NodeId, Target)>,
    layouts: Vec<Layout>,
    wallpapers: Vec<Wallpaper>,
    layout_field: Option<NodeId>,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
}

impl Default for SettingsApp {
    fn default() -> Self {
        Self::new(Vec::new(), Vec::new())
    }
}

impl SettingsApp {
    pub fn new(layouts: Vec<Layout>, wallpapers: Vec<Wallpaper>) -> Self {
        let theme = Theme::dark();
        let root = Node::row().named("Settings");
        let mut ui = Ui::new(root, theme, Surface::Page);
        let root = ui.root();
        let sidebar = ui.add(
            root,
            Node::column()
                .plate()
                .padding(Insets::all(21))
                .spacing(8)
                .width(Size::Fixed(233))
                .height(Size::Flex(1))
                .group()
                .named("Pages"),
        );
        let content = ui.add(
            root,
            Node::column()
                .padding(Insets::all(34))
                .spacing(21)
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
        );
        let mut app = Self {
            ui,
            surface: None,
            page: Page::Appearance,
            values: HashMap::new(),
            content,
            sidebar,
            targets: Vec::new(),
            layouts,
            wallpapers,
            layout_field: None,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            theme,
        };
        app.rebuild();
        app
    }

    /// Opens the window.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Settings".into(),
            app_id: "sash-settings".into(),
            size: (960, 640),
            min_size: (720, 480),
        }));
    }

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn clear(&mut self, parent: NodeId) {
        let children = self
            .ui
            .tree()
            .get(parent)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
    }

    /// The sidebar and the current page, from the values.
    pub fn rebuild(&mut self) {
        let focused = self.ui.focused();
        let query = self
            .layout_field
            .and_then(|f| self.ui.field_text(f))
            .unwrap_or_default()
            .to_owned();
        self.targets.clear();
        self.layout_field = None;
        self.clear(self.sidebar);
        self.clear(self.content);
        self.ui.add(
            self.sidebar,
            Node::label("Settings").text_style(TextStyle::LARGE),
        );
        for (page, title) in PAGES {
            let mut button = Node::button(title).width(Size::Flex(1));
            if page == self.page {
                button = button.accent();
            }
            let id = self.ui.add(self.sidebar, button);
            self.targets.push((id, Target::Page(page)));
        }
        let title = PAGES
            .iter()
            .find(|(p, _)| *p == self.page)
            .map_or("", |(_, t)| *t);
        self.ui.add(
            self.content,
            Node::label(title).text_style(TextStyle::LARGE),
        );
        for choice in choices(self.page) {
            self.add_choice(choice);
        }
        match self.page {
            Page::Desktop => self.add_wallpapers(),
            Page::Keyboard => self.add_layouts(&query),
            Page::About => {
                self.ui.add(
                    self.content,
                    Node::label(concat!("Sash ", env!("CARGO_PKG_VERSION")))
                        .text_style(TextStyle::BODY),
                );
                self.ui.add(
                    self.content,
                    Node::label("A Wayland desktop. Licensed under Apache-2.0.")
                        .level(TextLevel::Secondary),
                );
            }
            _ => {}
        }
        // Keep the keyboard where it was when that widget still exists.
        if let Some(f) = focused
            && self.ui.tree().get(f).is_some()
        {
            self.ui.set_focus(Some(f));
        }
    }

    /// A row: the title and description on the left, the picker on the right.
    fn add_choice(&mut self, choice: &Choice) {
        let row = self.ui.add(
            self.content,
            Node::row()
                .align(Align::Center)
                .spacing(13)
                .width(Size::Flex(1))
                .named(choice.title),
        );
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label(choice.title).text_style(TextStyle::BODY));
        self.ui
            .add(text, Node::label(choice.detail).level(TextLevel::Secondary));
        let picker = self
            .ui
            .add(row, Node::row().spacing(8).group().named(choice.title));
        let current = self.value(choice.key).to_owned();
        for (value, label) in choice.options {
            let mut button = Node::button(*label);
            if *value == current {
                button = button.accent();
            }
            let id = self.ui.add(picker, button);
            self.targets
                .push((id, Target::Set(choice.key, (*value).to_owned())));
        }
    }

    fn add_wallpapers(&mut self) {
        self.ui.add(
            self.content,
            Node::label("Wallpaper").text_style(TextStyle::BODY),
        );
        let list = self.ui.add(
            self.content,
            Node::column().spacing(4).group().named("Wallpaper"),
        );
        let current = self.value("wallpaper").to_owned();
        let add = |ui: &mut Ui,
                   targets: &mut Vec<(NodeId, Target)>,
                   name: sash_ui::Text,
                   value: String| {
            let mut button = Node::button(name);
            if value == current {
                button = button.accent();
            }
            let id = ui.add(list, button);
            targets.push((id, Target::Set("wallpaper", value)));
        };
        add(
            &mut self.ui,
            &mut self.targets,
            "Default".into(),
            String::new(),
        );
        for w in self.wallpapers.iter().take(12) {
            add(
                &mut self.ui,
                &mut self.targets,
                w.name.clone().into(),
                w.path.clone(),
            );
        }
    }

    fn add_layouts(&mut self, query: &str) {
        self.ui.add(
            self.content,
            Node::label("Keyboard layout").text_style(TextStyle::BODY),
        );
        let search = SymbolIcon::new(self.loader.clone(), Symbol::Search);
        let field = self.ui.add(
            self.content,
            Node::text_field("Search layouts", Some(search)),
        );
        self.layout_field = Some(field);
        if !query.is_empty() {
            self.ui.type_text(query, std::time::Duration::ZERO);
            let _ = self.ui.take_events();
        }
        let list = self.ui.add(
            self.content,
            Node::row().spacing(8).group().named("Layouts"),
        );
        let current = self.value("keyboard.layout").to_owned();
        let q = query.to_lowercase();
        let shown: Vec<Layout> = self
            .layouts
            .iter()
            .filter(|l| {
                l.code == current
                    || (!q.is_empty()
                        && (l.code.contains(&q) || l.description.to_lowercase().contains(&q)))
            })
            .take(6)
            .cloned()
            .collect();
        for layout in shown {
            let mut button = Node::button(layout.description.clone());
            if layout.code == current {
                button = button.accent();
            }
            let id = self.ui.add(list, button);
            self.targets
                .push((id, Target::Set("keyboard.layout", layout.code)));
        }
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// Acts on what the widgets reported.
    fn handle(&mut self, ctl: &mut Ctl) {
        let mut rebuild = false;
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => match self.target(node) {
                    Some(Target::Page(page)) => {
                        self.page = page;
                        rebuild = true;
                    }
                    Some(Target::Set(key, value)) => {
                        // Shown as chosen at once; sash-wm confirms with the new value.
                        self.values.insert(key.to_owned(), value.clone());
                        ctl.set_setting(key, &value);
                        if key == "keyboard.layout" {
                            ctl.set_setting("keyboard.variant", "");
                        }
                        rebuild = true;
                    }
                    None => {}
                },
                UiEvent::TextChanged(_) => rebuild = true,
                UiEvent::Escape => ctl.quit(),
                UiEvent::Scroll(_) => {}
            }
        }
        if rebuild {
            self.rebuild();
        }
        self.flush(ctl);
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = match self.value("accent") {
            "blue" => sash_theme::Accent::Blue,
            _ => sash_theme::Accent::Teal,
        };
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
        }
    }
}

impl App for SettingsApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => View::configure(&mut self.ui, size),
            Event::Closed { .. } => ctl.quit(),
            Event::Input { input, now, .. } => {
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.handle(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                self.apply_theme();
                self.rebuild();
                self.flush(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: std::time::Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// Builds the app with what the machine offers.
pub fn system() -> SettingsApp {
    SettingsApp::new(sources::layouts(), sources::wallpapers())
}
