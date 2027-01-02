// SPDX-License-Identifier: Apache-2.0

//! Every part of sash-ui in every state, dark beside light: the page of the components
//! window, and of the pictures the tests compare (sash-ui/tests/components.rs). A new
//! part is added to `PARTS`.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Canvas, Input, Node, NodeId, Paint, Pointer, Rect, Size, Surface, Theme, Ui, View,
    controls::{self, Dropdown, Icons, Menu, MenuItem, Push, Radio, Tick, Tone},
    group_heading::{GroupHeading, HEIGHT as GROUP_HEIGHT, LIST_INDENT},
    icon::{IconLoader, IconSource, Symbol, SymbolIcon},
    rows,
    theme::TextLevel,
    tree::{Align, Insets, Kind, LineLook, Text, TextStyle},
    window_bar::{self, Bar, Button, Entry, Place, Row, Tab, Thing},
};

pub const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

/// One theme's half, in logical pixels, and the space around a part (its focus ring is
/// 5 out).
const HALF: i32 = 760;
const AROUND: i32 = 13;
const NAME: i32 = 34;
const STATE: i32 = 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Normal,
    Hover,
    Pressed,
    Focus,
    Disabled,
}

/// A part that is worked, and one that only shows something.
const ALL: &[State] = &[
    State::Normal,
    State::Hover,
    State::Pressed,
    State::Focus,
    State::Disabled,
];
const SHOWN: &[State] = &[State::Normal];

/// Builds a part in a column; the flag is what a click on it changed.
type Make = fn(&mut Ui, NodeId, &Icons, bool);

pub struct Part {
    pub name: &'static str,
    /// How many of its states stand side by side.
    across: i32,
    /// Its height, when it fills its place (a menu, a dialog) and is not as high as it is.
    high: Option<i32>,
    pub states: &'static [State],
    make: Make,
}

const fn part(name: &'static str, across: i32, make: Make) -> Part {
    Part {
        name,
        across,
        high: None,
        states: ALL,
        make,
    }
}

const fn shown(name: &'static str, high: Option<i32>, make: Make) -> Part {
    Part {
        name,
        across: 1,
        high,
        states: SHOWN,
        make,
    }
}

fn glyph(icons: &Icons, s: Symbol) -> Rc<dyn IconSource> {
    SymbolIcon::new(icons.clone(), s)
}

fn button(ui: &mut Ui, at: NodeId, label: &'static str, tone: Tone) {
    controls::add_button(ui, at, label, tone, None);
}

fn dropdown(ui: &mut Ui, at: NodeId, icons: &Icons, open: bool, bare: bool) -> NodeId {
    let d = Dropdown {
        name: "Refresh rate".into(),
        value: "240 Hz".into(),
        icon: None,
        width: 140,
        open,
        bare,
    };
    controls::add_dropdown(ui, at, d, icons)
}

fn radio(ui: &mut Ui, at: NodeId, chosen: bool, detail: Option<&'static str>) {
    let group = controls::add_radio_group(ui, at, "Theme", Node::column());
    let mut r = Radio::new("Dark", chosen);
    if let Some(detail) = detail {
        r = r.detail(detail);
    }
    controls::add_radio(ui, group, r);
}

const NIGHT: Option<&str> = Some("Easier on the eyes at night");

fn group_heading(ui: &mut Ui, at: NodeId, icons: &Icons, folded: bool) {
    let place = Node::stack().width(Size::Flex(1));
    let place = ui.add(at, place.height(Size::Fixed(GROUP_HEIGHT)));
    let heading = GroupHeading::new("Earlier this week", 2, folded);
    heading.add(ui, place, icons, LIST_INDENT, (0, GROUP_HEIGHT));
}

fn a_row(ui: &mut Ui, at: NodeId, detail: Option<&'static str>) -> NodeId {
    let row = rows::add_row(ui, at);
    rows::add_text(ui, row, "Smooth scrolling", detail.map(Text::from));
    row
}

fn slider(ui: &mut Ui, at: NodeId, node: Node) {
    ui.add(at, node.named("Volume").width(Size::Flex(1)));
}

pub const PARTS: &[Part] = &[
    part("Button", 5, |ui, at, _, _| {
        button(ui, at, "Rename", Tone::Plain)
    }),
    part("Button, the one to press", 5, |ui, at, _, _| {
        button(ui, at, "Install", Tone::Accent);
    }),
    part("Button that removes", 5, |ui, at, _, _| {
        button(ui, at, "Remove", Tone::Danger);
    }),
    part("Button with a glyph", 5, |ui, at, icons, _| {
        let b = Push::new("New event", Tone::Plain).glyph(glyph(icons, Symbol::Plus));
        controls::add_push(ui, at, b);
    }),
    part("Quiet button", 5, |ui, at, _, _| {
        button(ui, at, "Show all", Tone::Bare);
    }),
    part("Icon button", 5, |ui, at, icons, _| {
        ui.add(at, Node::icon_button(glyph(icons, Symbol::Search), "Find"));
    }),
    part("Icon button, one of several", 5, |ui, at, icons, on| {
        let node = Node::icon_button(glyph(icons, Symbol::Apps), "Grid view");
        ui.add(at, node.checked(!on));
    }),
    shown("Icon buttons in a row", None, |ui, at, icons, _| {
        let row = ui.add(at, Node::row().spacing(controls::ICON_BUTTONS_GAP));
        for (symbol, name) in [
            (Symbol::ChevronLeft, "Back"),
            (Symbol::ChevronRight, "Forward"),
            (Symbol::Restart, "Reload"),
        ] {
            ui.add(row, Node::icon_button(glyph(icons, symbol), name));
        }
    }),
    part("Button with a menu", 5, |ui, at, icons, open| {
        let b = Push::new("New", Tone::Plain).glyph(glyph(icons, Symbol::Plus));
        controls::add_menu_button(ui, at, b, open, icons);
    }),
    part("Button in two parts", 5, |ui, at, icons, open| {
        let b = Push::new("Extract", Tone::Accent);
        controls::add_split_button(ui, at, b, "More ways to extract", open, icons);
    }),
    shown("Button at work", None, |ui, at, _, _| {
        controls::add_push(ui, at, Push::new("Installing", Tone::Plain).working(true));
    }),
    part("Switch, on", 5, |ui, at, _, on| {
        ui.add(at, Node::toggle(!on).named("Sounds"));
    }),
    part("Switch, off", 5, |ui, at, _, on| {
        ui.add(at, Node::toggle(on).named("Sounds"));
    }),
    part("Checkbox, ticked", 5, |ui, at, icons, on| {
        controls::add_checkbox(ui, at, "Hidden files", !on, icons);
    }),
    part("Checkbox", 5, |ui, at, icons, on| {
        controls::add_checkbox(ui, at, "Hidden files", on, icons);
    }),
    part("Checkbox, some of them", 5, |ui, at, icons, on| {
        let tick = if on { Tick::On } else { Tick::Some };
        controls::add_checkbox(ui, at, "All folders", tick, icons);
    }),
    part("Radio button, chosen", 5, |ui, at, _, _| {
        radio(ui, at, true, None);
    }),
    part("Radio button", 5, |ui, at, _, on| radio(ui, at, on, None)),
    part("Radio button with a second line", 3, |ui, at, _, on| {
        radio(ui, at, !on, NIGHT);
    }),
    part("Segmented control", 3, |ui, at, _, on| {
        let names = ["Small".into(), "Large".into(), "Huge".into()];
        controls::add_segmented(ui, at, "Size", &names, Some(usize::from(on)));
    }),
    part("Segmented control, numbers", 3, |ui, at, _, on| {
        let names = ["Workspace 1".into(), "Workspace 2".into()];
        controls::add_segmented_numbers(ui, at, "Workspaces", &names, Some(on.into()), false);
    }),
    part("Slider with its value", 2, |ui, at, _, _| {
        controls::add_slider_value(ui, at, "Volume", 12, 21, "60%");
    }),
    part("Slider with words", 2, |ui, at, _, _| {
        controls::add_slider_words(ui, at, "Scroll speed", 2, 5, "Normal");
    }),
    part("Slider from the middle", 3, |ui, at, _, _| {
        slider(ui, at, Node::slider(70, 101).centred());
    }),
    part("Slider of a panel, muted", 3, |ui, at, _, _| {
        slider(ui, at, Node::slider(12, 21).line(LineLook::Muted));
    }),
    part("Video's seek bar", 3, |ui, at, _, _| {
        // It lies over the picture; here on the dark viewer in both themes.
        let gallery = sash_theme::Theme::DARK.gallery();
        let under = Node::row()
            .width(Size::Flex(1))
            .padding(Insets::all(AROUND))
            .fill(Paint::Token(gallery.stage));
        let under = ui.add(at, under);
        slider(
            ui,
            under,
            Node::slider(400, 1001).seek_track(gallery.seek_track),
        );
    }),
    part("Level bar", 3, |ui, at, icons, _| {
        let level = Node::slider(12, 21).level_bar(glyph(icons, Symbol::Volume));
        slider(ui, at, level);
    }),
    part("Level bar, small", 3, |ui, at, _, _| {
        slider(ui, at, Node::slider(12, 21).compact_bar());
    }),
    part("Text field", 3, |ui, at, _, _| {
        ui.add(at, Node::text_field("Name", None).small());
    }),
    part("Search field", 3, |ui, at, icons, _| {
        let find = Some(glyph(icons, Symbol::Search));
        ui.add(at, Node::text_field("Search", find));
    }),
    part("Password field", 3, |ui, at, icons, shown| {
        let (field, _) = controls::add_password(ui, at, "Password", shown, icons);
        ui.set_field_text(field, "made up");
    }),
    part("Dropdown", 5, |ui, at, icons, open| {
        dropdown(ui, at, icons, open, false);
    }),
    part("Dropdown at a row's end", 5, |ui, at, icons, open| {
        dropdown(ui, at, icons, open, true);
    }),
    shown("Dropdown, open", Some(250), |ui, at, icons, _| {
        let from = dropdown(ui, at, icons, true, false);
        let size = ui.logical_size();
        ui.resize(size.0, size.1);
        let from = ui.tree().get(from).map_or(Rect::sized(1, 1), Node::rect);
        let items: Vec<_> = ["60 Hz", "120 Hz", "144 Hz", "240 Hz"]
            .into_iter()
            .map(|l| MenuItem::new(l).chosen(l == "240 Hz"))
            .collect();
        let menu = Menu {
            name: "Refresh rate".into(),
            items: &items,
            search: None,
            search_name: "Search".into(),
            first: 0,
            rows: controls::MENU_ROWS,
            width: 0,
        };
        let root = ui.root();
        controls::add_menu(ui, root, from, menu, icons);
    }),
    shown("Section heading", None, |ui, at, _, _| {
        rows::add_heading(ui, at, "Pointer", Some("Mouse and touchpad".into()));
    }),
    part("Row with a switch", 2, |ui, at, _, on| {
        let row = a_row(ui, at, Some("Pages glide instead of jumping"));
        ui.add(row, Node::toggle(!on).named("Smooth scrolling"));
    }),
    part("Row with a dropdown", 2, |ui, at, icons, open| {
        let row = a_row(ui, at, None);
        dropdown(ui, row, icons, open, true);
    }),
    part("Row that leads somewhere", 2, |ui, at, icons, _| {
        let row = rows::add(ui, at, rows::row().pressable("Shortcuts"));
        rows::add_glyph(ui, row, icons, Symbol::Settings);
        rows::add_text(ui, row, "Shortcuts", None);
        rows::add_way(ui, row, icons, Some("84 set".into()));
    }),
    part("Row with a slider (only it works)", 2, |ui, at, _, _| {
        let row = rows::add_row(ui, at);
        rows::add_text(ui, row, "Volume", None);
        ui.add(
            row,
            Node::slider(12, 21).named("Volume").width(Size::Fixed(144)),
        );
    }),
    part(
        "Row with a button (only it works)",
        2,
        |ui, at, icons, _| {
            let row = rows::add_row(ui, at);
            rows::add_picture(ui, row, glyph(icons, Symbol::Folder));
            rows::add_text(ui, row, "Ledger", Some("12.1 MB".into()));
            button(ui, row, "Remove", Tone::Danger);
        },
    ),
    shown("Rows that say something", None, |ui, at, _, _| {
        rows::add_fact(ui, at, "Size", "132 bytes");
        rows::add_fact(ui, at, "Modified", "3 Apr 2025");
        rows::add_note(ui, at, "No other networks were found.", HALF - 2 * AROUND);
        let row = rows::add_row(ui, at);
        let long = "A second line that needs more room than the row has goes on under itself, \
                    and the row is as high as its words are, so nothing is cut in the middle.";
        rows::add_long_text(ui, row, "A long row", long, HALF - 2 * AROUND);
    }),
    part("List row", 3, |ui, at, icons, _| {
        let icon = glyph(icons, Symbol::Folder);
        ui.add(at, Node::list_row(icon, "Holiday", "12 items"));
    }),
    part("Tile", 5, |ui, at, icons, _| {
        ui.add(
            at,
            Node::tile(glyph(icons, Symbol::Folder), "Files", 55, true),
        );
    }),
    shown("Window bar", None, |ui, at, icons, _| {
        let tab = |name: &'static str, unsaved| Tab {
            name: name.into(),
            action: 0,
            close: 0,
            unsaved,
            pointed: false,
            mark: None,
        };
        let bar = Bar {
            from: 0,
            left: vec![
                Thing::Button(Button::glyph(Symbol::ChevronLeft, "Back", 0)),
                Thing::Tabs(vec![tab("Notes", false), tab("List", true)], 0, None),
            ],
            middle: None,
            right: vec![Thing::Button(Button::glyph(Symbol::Search, "Find", 0))],
            menu: 0,
            has_menu: true,
            menu_open: false,
        };
        window_bar::add_in(ui, at, icons, &bar, Place::default(), HALF - 2 * AROUND);
    }),
    shown("Menu under the bar", Some(233), |ui, _, icons, _| {
        let rows = [
            Entry::Row(Row::new("New window", 0).glyph(Symbol::Plus).keys("Ctrl+N")),
            Entry::Row(Row::new("Show hidden files", 0).checked(true)),
            Entry::Row(Row::new("Paste", 0).keys("Ctrl+V").disabled(true)),
            Entry::Divider,
            Entry::Stepper {
                name: "Text size".into(),
                value: "13".into(),
                less: ("Smaller".into(), 0),
                more: ("Larger".into(), 0),
            },
        ];
        let layer = ui.root();
        let under = Rect::new(0, 0, 233, 28);
        window_bar::add_menu(ui, layer, under, false, "Menu", &rows, icons);
    }),
    part("Group heading", 2, |ui, at, icons, folded| {
        group_heading(ui, at, icons, folded);
    }),
    part("Group heading, folded", 2, |ui, at, icons, open| {
        group_heading(ui, at, icons, !open);
    }),
    shown("Group heading at the top", Some(89), |ui, _, icons, _| {
        // The list below it is scrolled by 8.
        let root = ui.root();
        let list = Node::column().width(Size::Flex(1)).height(Size::Fixed(89));
        let list = ui.add(root, list.scrolls("components.group"));
        let place = Node::stack().width(Size::Flex(1));
        let place = ui.add(list, place.height(Size::Fixed(GROUP_HEIGHT)));
        let heading = GroupHeading::new("October", 31, false);
        heading.add(ui, place, icons, LIST_INDENT, (0, 233));
        for name in ["Concert tickets.pdf", "Logo pack.zip", "Rooftop.jpg"] {
            let row = Node::row().width(Size::Flex(1)).height(Size::Fixed(34));
            let row = row.align(Align::Center).padding(Insets {
                left: LIST_INDENT,
                ..Insets::default()
            });
            let row = ui.add(list, row);
            ui.add(row, Node::label(name).text_style(TextStyle::LABEL));
        }
        ui.resize(HALF, 89);
        ui.set_scroll_offset("components.group", 8);
    }),
    shown("Sub-page's header", None, |ui, at, _, _| {
        controls::add_sub_header(ui, at, "Displays", "Night light hours");
    }),
    shown("Shortcut", None, |ui, at, _, _| {
        let row = ui.add(at, Node::row().spacing(controls::GAP));
        controls::add_keycap(ui, row, "Super");
        controls::add_keycap(ui, row, "L");
        ui.add(at, Node::row().height(Size::Fixed(13)));
        let held = ["Super".into()];
        controls::add_capture(ui, at, &held, "then the next key", "Esc to cancel");
    }),
    shown("Code", None, |ui, at, _, _| {
        controls::add_code(ui, at, "492817");
    }),
    shown("Dialog", Some(300), |ui, _, _, _| {
        let layer = ui.root();
        let message = "Its settings and files on this computer go too.";
        let d = controls::add_dialog(ui, layer, "Remove Ledger?", Some(message.into()));
        controls::add_dialog_buttons(ui, &d, "Cancel", "Remove", Tone::Danger);
    }),
];

/// One picture of the page: a part in a state, or words.
struct Cell {
    ui: Ui,
    /// Its place on the page, in the picture's pixels.
    place: Rect,
    part: Option<(usize, State)>,
    theme: Theme,
    changed: bool,
    /// What it shows now; empty: to be drawn.
    pixels: Vec<u8>,
}

/// The page at one scale.
pub struct Sheet {
    scale: f32,
    icons: Icons,
    cells: Vec<Cell>,
    height: i32,
    /// The cell the pointer is in, and the one the keyboard is in.
    pointed: Option<usize>,
    held: Option<usize>,
    changed: bool,
}

/// Long after any movement ended.
const LATER: Duration = Duration::from_secs(5);

impl Sheet {
    pub fn new(scale: f32) -> Self {
        Self::of(scale, |_| true)
    }

    /// The parts `wanted` only.
    pub fn of(scale: f32, wanted: impl Fn(&Part) -> bool) -> Self {
        // Sash's own glyphs only: no theme is read.
        let icons: Icons = Rc::new(RefCell::new(IconLoader::system()));
        let mut sheet = Self {
            scale,
            icons,
            cells: Vec::new(),
            height: 0,
            pointed: None,
            held: None,
            changed: true,
        };
        let mut y = 0;
        for (i, part) in PARTS.iter().enumerate().filter(|(_, p)| wanted(p)) {
            let mut below = y;
            for (half, theme) in [Theme::dark(), Theme::light()].into_iter().enumerate() {
                let left = half as i32 * HALF;
                below = sheet.add_part(i, part, theme, (left, y));
            }
            y = below;
        }
        sheet.height = y;
        sheet
    }

    fn add_part(&mut self, i: usize, part: &Part, theme: Theme, (x, y): (i32, i32)) -> i32 {
        let head = words(theme, part.name, TextStyle::HEADER, TextLevel::Primary);
        self.push(head, (x, y, HALF, NAME), None, theme);
        let mut y = y + NAME;
        let wide = HALF / part.across;
        for line in part.states.chunks(part.across as usize) {
            let mut high = 0;
            let mut made = Vec::new();
            for state in line {
                let (ui, h) = make(part, *state, theme, false, wide, &self.icons, self.scale);
                high = high.max(h);
                made.push((ui, *state));
            }
            let one = part.states.len() == 1;
            for n in 0..part.across {
                let x = x + n * wide;
                // The last one takes what the division left.
                let w = if n + 1 == part.across {
                    HALF - n * wide
                } else {
                    wide
                };
                let name = line.get(n as usize).map_or("", |s| match s {
                    State::Normal if one => "",
                    State::Normal => "normal",
                    State::Hover => "pointed at",
                    State::Pressed => "pressed",
                    State::Focus => "keyboard",
                    State::Disabled => "disabled",
                });
                let caption = words(theme, name, TextStyle::SMALL, TextLevel::Muted);
                self.push(caption, (x, y, w, STATE), None, theme);
                if made.is_empty() || n as usize >= line.len() {
                    let empty = words(theme, "", TextStyle::SMALL, TextLevel::Muted);
                    self.push(empty, (x, y + STATE, w, high), None, theme);
                    continue;
                }
                let (ui, state) = made.remove(0);
                self.push(ui, (x, y + STATE, w, high), Some((i, state)), theme);
            }
            y += STATE + high;
        }
        y
    }

    fn push(
        &mut self,
        mut ui: Ui,
        (x, y, w, h): (i32, i32, i32, i32),
        part: Option<(usize, State)>,
        theme: Theme,
    ) {
        ui.set_scale(self.scale);
        ui.resize(w, h);
        self.cells.push(Cell {
            ui,
            place: sash_ui::canvas::to_device(Rect::new(x, y, w, h), self.scale),
            part,
            theme,
            changed: false,
            pixels: Vec::new(),
        });
    }

    /// The page in pixels.
    pub fn size(&self) -> (u32, u32) {
        let all = Rect::sized(2 * HALF, self.height);
        let all = sash_ui::canvas::to_device(all, self.scale);
        (all.w as u32, all.h as u32)
    }

    /// Draws what shows with `top` of the page above the canvas.
    pub fn draw(&mut self, canvas: &mut Canvas, top: i32) {
        let clip = canvas.clip();
        for cell in &mut self.cells {
            let at = Rect {
                y: cell.place.y - top,
                ..cell.place
            };
            if at.intersect(&clip).is_empty() {
                continue;
            }
            let (w, h) = (at.w as u32, at.h as u32);
            if cell.pixels.is_empty() {
                cell.pixels = vec![0; (w * h * 4) as usize];
                let all = Rect::sized(at.w, at.h);
                if let Some(c) = Canvas::new(&mut cell.pixels, w, h, all) {
                    cell.ui.draw(&mut c.with_scale(self.scale));
                }
            }
            canvas.pixels(&cell.pixels, w, h, at.x, at.y);
        }
    }

    /// Whether something changed since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn animating(&self) -> bool {
        self.cells.iter().any(|c| c.ui.animating())
    }

    pub fn frame(&mut self, now: Duration) {
        for i in 0..self.cells.len() {
            if self.cells[i].ui.animating() {
                View::frame(&mut self.cells[i].ui, now);
                self.dirty(i);
            }
        }
    }

    fn dirty(&mut self, i: usize) {
        self.cells[i].pixels.clear();
        self.changed = true;
    }

    /// Input for the cell `i`, and what a click on its part does.
    fn give(&mut self, i: usize, input: Input, now: Duration) {
        let cell = &mut self.cells[i];
        let damage = View::input(&mut cell.ui, input, now);
        let worked = cell
            .ui
            .take_events()
            .iter()
            .any(|e| matches!(e, sash_ui::UiEvent::Activated(_)));
        if !damage.rects().is_empty() || worked {
            self.dirty(i);
        }
        let cell = &mut self.cells[i];
        let Some((part, state)) = cell.part.filter(|_| worked) else {
            return;
        };
        cell.changed = !cell.changed;
        let (w, h) = cell.ui.logical_size();
        let (theme, on) = (cell.theme, cell.changed);
        let part = &PARTS[part];
        let (ui, _) = make(part, state, theme, on, w, &self.icons, self.scale);
        cell.ui = ui;
        cell.ui.resize(w, h);
        if self.held == Some(i) {
            let first = first_control(&cell.ui);
            cell.ui.set_focus(first);
        }
    }

    fn works(&self, i: usize) -> bool {
        let cell = &self.cells[i];
        matches!(cell.part, Some((p, State::Normal)) if PARTS[p].states.len() > 1)
    }

    /// The pointer, in the page's pixels. Only the parts in the normal state follow it.
    pub fn pointer(&mut self, p: Pointer, now: Duration) {
        let (Pointer::Motion { x, y } | Pointer::Press { x, y } | Pointer::Release { x, y }) = p
        else {
            if let Some(i) = self.pointed.take() {
                self.give(i, Input::Pointer(Pointer::Leave), now);
            }
            return;
        };
        let inside = |r: Rect| {
            (r.x..r.right()).contains(&(x as i32)) && (r.y..r.bottom()).contains(&(y as i32))
        };
        let over = (0..self.cells.len()).find(|&i| self.works(i) && inside(self.cells[i].place));
        if over != self.pointed
            && let Some(i) = self.pointed.take()
        {
            self.give(i, Input::Pointer(Pointer::Leave), now);
        }
        self.pointed = over;
        let Some(i) = over else { return };
        let place = self.cells[i].place;
        let x = (x - f64::from(place.x)) / f64::from(self.scale);
        let y = (y - f64::from(place.y)) / f64::from(self.scale);
        let p = match p {
            Pointer::Press { .. } => Pointer::Press { x, y },
            Pointer::Release { .. } => Pointer::Release { x, y },
            _ => Pointer::Motion { x, y },
        };
        if matches!(p, Pointer::Press { .. }) && self.held != Some(i) {
            self.let_go();
            self.held = Some(i);
        }
        self.give(i, Input::Pointer(p), now);
    }

    fn let_go(&mut self) {
        if let Some(i) = self.held.take() {
            self.cells[i].ui.set_focus(None);
            self.dirty(i);
        }
    }

    /// Any key but Tab, for the part the keyboard is in.
    pub fn keyboard(&mut self, input: Input, now: Duration) {
        if let Some(i) = self.held {
            self.give(i, input, now);
        }
    }

    /// Tab: the next part that can be worked; where it is on the page (from, to).
    pub fn step(&mut self, on: bool) -> Option<(i32, i32)> {
        let all: Vec<usize> = (0..self.cells.len()).filter(|&i| self.works(i)).collect();
        let at = self.held.and_then(|h| all.iter().position(|&i| i == h));
        let next = match (at, on) {
            (Some(p), true) => (p + 1) % all.len(),
            (Some(p), false) => (p + all.len() - 1) % all.len(),
            (None, true) => 0,
            (None, false) => all.len().checked_sub(1)?,
        };
        let i = *all.get(next)?;
        self.let_go();
        self.held = Some(i);
        let cell = &mut self.cells[i];
        let first = first_control(&cell.ui);
        cell.ui.set_focus(first);
        self.dirty(i);
        let place = self.cells[i].place;
        Some((place.y, place.bottom()))
    }

    /// What each part looks like in each state, dark first, for the tests.
    pub fn looks(&mut self) -> Vec<(State, Vec<u8>)> {
        let mut looks = Vec::new();
        for cell in &mut self.cells {
            let Some((part, state)) = cell.part else {
                continue;
            };
            // The last one of a line may be a pixel wider.
            let wide = HALF / PARTS[part].across;
            let wide = sash_ui::canvas::to_device(Rect::sized(wide, 1), self.scale).w;
            let all = Rect::sized(wide, cell.place.h);
            let (w, h) = (all.w as u32, all.h as u32);
            let mut pixels = vec![0; (w * h * 4) as usize];
            if let Some(c) = Canvas::new(&mut pixels, w, h, all) {
                cell.ui.draw(&mut c.with_scale(self.scale));
            }
            looks.push((state, pixels));
        }
        looks
    }

    /// The `Ui`s of the parts, for the tests.
    pub fn uis(&self) -> impl Iterator<Item = (&'static str, State, &Ui)> {
        self.cells
            .iter()
            .filter_map(|c| c.part.map(|(p, state)| (PARTS[p].name, state, &c.ui)))
    }
}

fn first_control(ui: &Ui) -> Option<NodeId> {
    let tree = ui.tree();
    tree.order().into_iter().find(|n| tree.is_focusable(*n))
}

/// Words on a page of their own.
fn words(theme: Theme, text: &'static str, style: TextStyle, level: TextLevel) -> Ui {
    let root = Node::row()
        .align(Align::Center)
        .padding(Insets {
            top: 0,
            bottom: 0,
            ..Insets::all(AROUND)
        })
        .radius(0.0);
    let mut ui = Ui::new(root, theme, Surface::Page);
    let root = ui.root();
    ui.add(root, Node::label(text).text_style(style).level(level));
    ui
}

/// A part in a state, `wide`; and how high it is.
fn make(
    part: &Part,
    state: State,
    theme: Theme,
    changed: bool,
    wide: i32,
    icons: &Icons,
    scale: f32,
) -> (Ui, i32) {
    let root = Node::stack().width(Size::Flex(1)).height(Size::Flex(1));
    let mut ui = Ui::new(root, theme, Surface::Page);
    ui.set_scale(scale);
    ui.resize(wide, part.high.unwrap_or(1));
    let root = ui.root();
    let column = Node::column()
        .width(Size::Fixed(wide))
        .padding(Insets::all(AROUND));
    let column = ui.add(root, column);
    (part.make)(&mut ui, column, icons, changed);
    let high = part.high.unwrap_or_else(|| ui.natural_size_of(column).1);
    ui.resize(wide, high);
    let control = first_control(&ui);
    let at = |ui: &Ui| {
        // A row that works its control is pointed at beside it: there it shows.
        let node = control?;
        let shows = ui.tree().row_working(node);
        let r = ui.tree().get(shows.unwrap_or(node))?.rect();
        let x = if shows.is_some() {
            r.x + 21
        } else {
            r.x + r.w / 2
        };
        Some((f64::from(x), f64::from(r.y + r.h / 2)))
    };
    let point = |ui: &mut Ui, press: bool| {
        if let Some((x, y)) = at(ui) {
            View::input(ui, Input::Pointer(Pointer::Motion { x, y }), Duration::ZERO);
            if press {
                View::input(ui, Input::Pointer(Pointer::Press { x, y }), Duration::ZERO);
            }
            View::frame(ui, LATER);
        }
    };
    match state {
        State::Normal => {}
        State::Hover => point(&mut ui, false),
        State::Pressed => point(&mut ui, true),
        State::Focus => ui.set_focus(control),
        State::Disabled => {
            let all: Vec<_> = {
                let tree = ui.tree();
                let all = tree.order().into_iter();
                all.filter(|n| tree.is_focusable(*n)).collect()
            };
            for n in all {
                // Several in one box (segments, a split button): the box.
                let tree = ui.tree();
                let up = tree.get(n).and_then(Node::parent);
                let boxed = |&p: &NodeId| {
                    matches!(tree.get(p).map(|n| &n.kind),
                        Some(Kind::Container(c)) if c.off.is_some())
                };
                let n = up.filter(boxed).unwrap_or(n);
                ui.set_disabled(n, true);
            }
        }
    }
    (ui, high)
}
