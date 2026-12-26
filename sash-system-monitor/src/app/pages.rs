// SPDX-License-Identifier: Apache-2.0

//! The resource pages (CPU, Memory, Disks, Network, Graphics) and Startup apps
//! (docs/design.md, "SYSTEM MONITOR"). A page is a list of sections; the wheel moves
//! by whole sections (a page taller than the window shows from a later section on).

use std::rc::Rc;

use sash_text::ClientText;
use sash_ui::{
    Symbol, Text,
    theme::{Overlay, Surface, TextLevel},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use super::{
    Control, MonitorApp, Page, StartupNote,
    build::{BUTTON, RADIUS, hairline, insets, space},
    chart::{Chart, Level, PartsBar, Series, shares},
};
use crate::{format, model::Column, system::Vendor};

const PAGE_PADDING: (i32, i32) = (26, 34);
const CARD_RADIUS: f32 = 13.0;
const CARD_HEAD: i32 = 62;
const CPU_CHART: i32 = 280;
const MEMORY_CHART: i32 = 250;
const OTHER_CHART: i32 = 200;
const CORE: (i32, i32) = (193, 70);
const CORE_CHART: i32 = 40;
const GAP: i32 = 8;
const TOP_ROWS: usize = 5;
const TOP_NAME: i32 = 150;
const TOP_FIGURE: i32 = 76;
const STARTUP_ROW: i32 = 55;
const STARTUP_ICON: i32 = 34;

impl MonitorApp {
    /// Whether section `i` of a page is shown (the wheel hides the ones above).
    fn section(&self, i: usize) -> bool {
        i >= self.top
    }

    pub(super) fn build_resource(&mut self, content: NodeId, page: Page) {
        let page_box = self.ui.add(
            content,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                    PAGE_PADDING.0,
                    PAGE_PADDING.1,
                ))
                // Each page scrolls on its own when the window is too short.
                .scrolls(page_key(page))
                .named(page_name(page))
                .group(),
        );
        let width = self.size.0 - self.side_width() - 2 * PAGE_PADDING.1;
        match page {
            Page::Cpu => self.cpu_page(page_box, width),
            Page::Memory => self.memory_page(page_box),
            Page::Disks => self.disks_page(page_box),
            Page::Network => self.network_page(page_box),
            Page::Graphics => self.graphics_page(page_box),
            Page::Startup => self.startup_page(page_box),
            Page::Processes => {}
        }
    }

    fn title(&mut self, parent: NodeId, title: &'static str, note: String) {
        if !self.section(0) {
            return;
        }
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .spacing(10)
                .align(Align::End)
                .padding(insets(0, 0, 16, 0)),
        );
        self.ui
            .add(row, Node::label(title).text_style(TextStyle::TITLE));
        self.ui
            .add(row, Node::label(note).level(TextLevel::Secondary));
    }

    fn card(&mut self, parent: NodeId, padding: Insets) -> NodeId {
        self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .padding(padding)
                .radius(CARD_RADIUS)
                .fill(Paint::Surface(Surface::Raised))
                .ring(Paint::Hairline, 1.0),
        )
    }

    /// The history card: a figure and a note, the chart with its scale, the foot.
    #[allow(clippy::too_many_arguments)]
    fn history_card(
        &mut self,
        parent: NodeId,
        figure: String,
        note: String,
        series: Vec<Series>,
        height: i32,
        scale: (String, String),
    ) {
        let card = self.card(parent, Insets::all(0));
        let head = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(CARD_HEAD))
                .padding(insets(16, 21, 0, 21))
                .spacing(10)
                .align(Align::Center),
        );
        self.ui.add(
            head,
            Node::label(figure).text_style(TextStyle::DISPLAY).steady(),
        );
        self.ui
            .add(head, Node::label(note).level(TextLevel::Secondary));
        let chart = self.ui.add(
            card,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .align(Align::End)
                .painter(Rc::new(Chart {
                    series,
                    span: self.span,
                    width: 2.0,
                    grid: Some(self.theme.tokens.hairline),
                })),
        );
        let labels = self.ui.add(
            chart,
            Node::column()
                .height(Size::Fixed(height))
                .padding(insets(5, 13, 0, 0))
                .align(Align::End),
        );
        self.ui
            .add(labels, Node::label(scale.0).level(TextLevel::Tertiary));
        self.ui.add(labels, space((height / 2 - 18).max(0)));
        self.ui
            .add(labels, Node::label(scale.1).level(TextLevel::Tertiary));
        self.ui.add(card, hairline());
        let foot = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(8, 21, 10, 21)),
        );
        self.ui.add(
            foot,
            Node::label(self.span.ago()).level(TextLevel::Tertiary),
        );
        self.ui.add(foot, Node::spacer());
        self.ui
            .add(foot, Node::label("Now").level(TextLevel::Tertiary));
    }

    /// A row of figures: a name over a value and its unit, divided by hairlines.
    fn figures(&mut self, parent: NodeId, figures: &[(&'static str, String, &'static str)]) {
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 21, 0))
                .spacing(21)
                .align(Align::Center),
        );
        for (i, (name, value, unit)) in figures.iter().enumerate() {
            if i > 0 {
                self.ui.add(
                    row,
                    Node::row()
                        .width(Size::Fixed(1))
                        .height(Size::Fixed(44))
                        .fill(Paint::Hairline),
                );
            }
            let f = self.ui.add(row, Node::column().spacing(2));
            self.ui
                .add(f, Node::label(*name).level(TextLevel::Secondary));
            let v = self.ui.add(f, Node::row().spacing(5).align(Align::End));
            self.ui.add(
                v,
                Node::label(value.clone())
                    .text_style(TextStyle::TITLE)
                    .steady(),
            );
            if !unit.is_empty() {
                self.ui
                    .add(v, Node::label(*unit).level(TextLevel::Secondary));
            }
        }
    }

    /// "Using the most CPU" and its five rows.
    fn top_list(&mut self, parent: NodeId, title: &'static str, column: Column) {
        let head = self.ui.add(
            parent,
            Node::row().width(Size::Flex(1)).align(Align::Center),
        );
        self.ui
            .add(head, Node::label(title).text_style(TextStyle::HEADER));
        self.ui.add(head, Node::spacer());
        let link = self.ui.add(
            head,
            Node::row()
                .radius(RADIUS)
                .padding(insets(2, 4, 2, 4))
                .pressable("All processes"),
        );
        self.ui
            .add(link, Node::label("All processes").level(TextLevel::Accent));
        self.targets.push((link, Control::AllProcesses(column)));
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter(|r| r.value(column).is_some_and(|v| v > 0.0))
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            b.value(column)
                .unwrap_or(0.0)
                .total_cmp(&a.value(column).unwrap_or(0.0))
        });
        let most = rows
            .first()
            .and_then(|r| r.value(column))
            .unwrap_or(1.0)
            .max(f64::MIN_POSITIVE);
        let hue = self.hue(column);
        let track = self.theme.tokens.overlay(Overlay::Pressed);
        if rows.is_empty() {
            self.ui.add(parent, space(8));
            self.ui.add(
                parent,
                Node::label("Nothing is using it now.").level(TextLevel::Secondary),
            );
        }
        for r in rows.iter().take(TOP_ROWS) {
            let line = self.ui.add(
                parent,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(BUTTON))
                    .spacing(10)
                    .align(Align::Center),
            );
            match r.entry {
                Some(e) => {
                    let icon = self.app_icon(e);
                    self.ui.add(line, Node::icon(icon).icon_size(21));
                }
                None => {
                    let tile = self.ui.add(
                        line,
                        Node::stack()
                            .width(Size::Fixed(21))
                            .height(Size::Fixed(21))
                            .align(Align::Center)
                            .radius(5.0)
                            .fill(Paint::Overlay(Overlay::Pressed)),
                    );
                    self.ui.add(
                        tile,
                        Node::icon(self.symbol(Symbol::Apps))
                            .icon_size(14)
                            .level(TextLevel::Secondary),
                    );
                }
            }
            self.ui.add(
                line,
                Node::label(Text::Client(r.name.clone()))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Fixed(TOP_NAME)),
            );
            let value = r.value(column).unwrap_or(0.0);
            self.ui.add(
                line,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(5))
                    .painter(Rc::new(Level {
                        share: value / most,
                        track,
                        fill: hue,
                        radius: 3.0,
                    })),
            );
            let text = match column {
                Column::Cpu | Column::Graphics => format::share(value),
                Column::Memory => format::bytes(value),
                _ => format::rate(value),
            };
            let fig = self.ui.add(
                line,
                Node::row()
                    .width(Size::Fixed(TOP_FIGURE))
                    .align(Align::Center),
            );
            self.ui.add(fig, Node::spacer());
            self.ui.add(fig, Node::label(text));
        }
    }

    fn percent_scale() -> (String, String) {
        ("100%".into(), "50%".into())
    }

    // ---- CPU -----------------------------------------------------------------------

    fn cpu_page(&mut self, page: NodeId, width: i32) {
        let s = &self.snapshot;
        let threads = s.cores.len();
        let note = if threads == 0 {
            String::new()
        } else {
            format!("{} cores, {} threads", s.physical_cores, threads)
        };
        self.title(page, "CPU", note);
        let hue = self.monitor_colours_pub().cpu;
        if self.section(0) {
            let figure = format::whole(self.snapshot.cpu * 100.0);
            self.history_card(
                page,
                figure,
                "in use".into(),
                vec![Series {
                    values: self.histories.cpu.values(self.span),
                    line: hue,
                    fill: hue.at(34),
                }],
                CPU_CHART,
                Self::percent_scale(),
            );
        }
        if self.section(1) && threads > 0 {
            let h = self.ui.add(page, Node::row().padding(insets(21, 0, 8, 0)));
            self.ui
                .add(h, Node::label("Cores").text_style(TextStyle::HEADER));
            let per_row = ((width + GAP) / (CORE.0 + GAP)).max(1) as usize;
            let grid = self.ui.add(page, Node::column().spacing(GAP));
            let mut line = None;
            for i in 0..threads {
                if i % per_row == 0 {
                    line = Some(self.ui.add(grid, Node::row().spacing(GAP)));
                }
                let Some(line) = line else { continue };
                let value = self.snapshot.cores.get(i).copied().unwrap_or(0.0);
                let values = self
                    .histories
                    .cores
                    .get(i)
                    .map(|h| h.values(self.span))
                    .unwrap_or_default();
                let tile = self.ui.add(
                    line,
                    Node::column()
                        .width(Size::Fixed(CORE.0))
                        .height(Size::Fixed(CORE.1))
                        .radius(RADIUS)
                        .fill(Paint::Surface(Surface::Raised))
                        .ring(Paint::Hairline, 1.0),
                );
                let top = self.ui.add(
                    tile,
                    Node::row()
                        .width(Size::Flex(1))
                        .padding(insets(7, 10, 0, 10)),
                );
                self.ui.add(
                    top,
                    Node::label(format!("Core {}", i + 1)).level(TextLevel::Secondary),
                );
                self.ui.add(top, Node::spacer());
                self.ui.add(
                    top,
                    Node::label(format::whole(value * 100.0)).text_style(TextStyle::HEADER),
                );
                self.ui.add(tile, Node::spacer());
                self.ui.add(
                    tile,
                    Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(CORE_CHART))
                        .painter(Rc::new(Chart {
                            series: vec![Series {
                                values,
                                line: hue,
                                fill: hue.at(30),
                            }],
                            span: self.span,
                            width: 1.5,
                            grid: None,
                        })),
                );
            }
        }
        if self.section(2) {
            let s = &self.snapshot;
            let processes = self.rows.iter().map(|r| r.members.len()).sum::<usize>();
            let figures = [
                (
                    "Speed",
                    s.speed.map_or("\u{2013}".into(), |g| format!("{g:.2}")),
                    if s.speed.is_some() { "GHz" } else { "" },
                ),
                (
                    "Temperature",
                    s.temperature
                        .map_or("\u{2013}".into(), |t| format!("{t:.0}")),
                    if s.temperature.is_some() {
                        "\u{B0}C"
                    } else {
                        ""
                    },
                ),
                ("Load", format!("{:.2}", s.load), ""),
                ("Processes", format::count(processes as u64), ""),
                ("Threads", format::count(s.threads), ""),
            ];
            self.figures(page, &figures);
        }
        if self.section(3) {
            self.top_list(page, "Using the most CPU", Column::Cpu);
        }
    }

    pub(super) fn monitor_colours_pub(&self) -> sash_theme::Monitor {
        self.theme.tokens.monitor()
    }

    // ---- Memory --------------------------------------------------------------------

    fn memory_page(&mut self, page: NodeId) {
        let mem = self.snapshot.memory;
        let total = mem.total as f64;
        self.title(
            page,
            "Memory",
            format!("{} installed", format::gigabytes(total)),
        );
        let hue = self.monitor_colours_pub().memory;
        let track = self.theme.tokens.overlay(Overlay::Pressed);
        if self.section(0) {
            let used = mem.used() as f64;
            let apps = mem.apps() as f64;
            let system = mem.system() as f64;
            let cache = mem.cache() as f64;
            let free = (total - used - cache).max(0.0);
            let card = self.card(page, insets(16, 21, 16, 21));
            let head = self.ui.add(card, Node::row().spacing(10).align(Align::End));
            self.ui.add(
                head,
                Node::label(format::gigabytes(used))
                    .text_style(TextStyle::DISPLAY)
                    .steady(),
            );
            self.ui.add(
                head,
                Node::label(format!("of {} in use", format::gigabytes(total)))
                    .level(TextLevel::Secondary),
            );
            self.ui.add(card, space(13));
            let parts = [
                ("Apps", apps, hue),
                ("System", system, hue.at(55)),
                ("Cache", cache, hue.at(22)),
                ("Free", free, track),
            ];
            self.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(21))
                    .painter(Rc::new(PartsBar {
                        parts: parts.iter().map(|(_, v, c)| (*v, *c)).collect(),
                        gap: 2,
                        radius: 6.0,
                    })),
            );
            self.ui.add(card, space(13));
            let legend = self.ui.add(card, Node::row().spacing(34));
            for (name, value, c) in parts {
                let item = self
                    .ui
                    .add(legend, Node::row().spacing(8).align(Align::Center));
                self.ui.add(
                    item,
                    Node::row()
                        .width(Size::Fixed(9))
                        .height(Size::Fixed(9))
                        .radius(3.0)
                        .fill(Paint::Token(c)),
                );
                self.ui
                    .add(item, Node::label(name).level(TextLevel::Secondary));
                self.ui.add(
                    item,
                    Node::label(format::gigabytes(value))
                        .text_style(TextStyle::HEADER)
                        .steady(),
                );
            }
            self.ui.add(page, space(13));
        }
        if self.section(1) {
            let used = format::whole(self.histories.memory.last() as f64 * 100.0);
            self.history_card(
                page,
                used,
                "in use".into(),
                vec![Series {
                    values: self.histories.memory.values(self.span),
                    line: hue,
                    fill: hue.at(34),
                }],
                MEMORY_CHART,
                Self::percent_scale(),
            );
            let swap = self.ui.add(
                page,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(insets(21, 0, 0, 0))
                    .spacing(16)
                    .align(Align::Center),
            );
            self.ui.add(
                swap,
                Node::label("Swap")
                    .text_style(TextStyle::HEADER)
                    .width(Size::Fixed(55)),
            );
            let share = if mem.swap_total > 0 {
                mem.swap_used() as f64 / mem.swap_total as f64
            } else {
                0.0
            };
            self.ui.add(
                swap,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(5))
                    .painter(Rc::new(Level {
                        share,
                        track,
                        fill: hue,
                        radius: 3.0,
                    })),
            );
            let text = if mem.swap_total == 0 {
                "No swap".to_owned()
            } else {
                format!(
                    "{} of {}",
                    format::gigabytes(mem.swap_used() as f64),
                    format::gigabytes(mem.swap_total as f64)
                )
            };
            self.ui.add(
                swap,
                Node::label(text)
                    .level(TextLevel::Secondary)
                    .steady()
                    .text_end(),
            );
        }
        if self.section(2) {
            let (avail, avail_unit) = format::bytes_split(mem.available as f64);
            let (cache, cache_unit) = format::bytes_split(mem.cache() as f64);
            let (swap, swap_unit) = format::bytes_split(mem.swap_used() as f64);
            let pressure = match self.snapshot.pressure {
                None => "\u{2013}",
                Some(p) if p < 5.0 => "Low",
                Some(p) if p < 20.0 => "Medium",
                Some(_) => "High",
            };
            self.figures(
                page,
                &[
                    ("Available", avail, avail_unit),
                    ("Cache", cache, cache_unit),
                    ("Swap in use", swap, swap_unit),
                    ("Pressure", pressure.into(), ""),
                ],
            );
        }
        if self.section(3) {
            self.top_list(page, "Using the most memory", Column::Memory);
        }
    }

    // ---- Disks ---------------------------------------------------------------------

    fn disks_page(&mut self, page: NodeId) {
        let drives = self.snapshot.drives.clone();
        let n = drives.len();
        self.title(
            page,
            "Disks",
            match n {
                1 => "1 drive".into(),
                n => format!("{n} drives"),
            },
        );
        let hue = self.monitor_colours_pub().disk;
        if self.section(0) {
            let s = &self.snapshot;
            let figure = format::rate(s.disk_read + s.disk_written);
            let note = format!(
                "{} read, {} written",
                format::rate(s.disk_read),
                format::rate(s.disk_written)
            );
            let h = &self.histories;
            let ([written, read], peak) = shares([&h.disk_written, &h.disk_read], self.span);
            self.history_card(
                page,
                figure,
                note,
                vec![
                    Series {
                        values: written,
                        line: hue,
                        fill: hue.at(34),
                    },
                    Series {
                        values: read,
                        line: hue.at(55),
                        fill: hue.at(14),
                    },
                ],
                OTHER_CHART,
                (format::rate(peak), format::rate(peak / 2.0)),
            );
        }
        if self.section(1) && n > 0 {
            let h = self.ui.add(page, Node::row().padding(insets(21, 0, 8, 0)));
            self.ui
                .add(h, Node::label("Drives").text_style(TextStyle::HEADER));
            let row = self
                .ui
                .add(page, Node::row().width(Size::Flex(1)).spacing(13));
            for d in drives.iter().take(4) {
                let card = self.card(row, insets(16, 21, 16, 21));
                let name: Text = match d.mount.to_str() {
                    Some("/") => "System".into(),
                    Some("/home") => "Home".into(),
                    _ => Text::Client(ClientText::new(
                        d.mount
                            .file_name()
                            .map(|n| n.as_encoded_bytes())
                            .unwrap_or_default(),
                    )),
                };
                self.ui
                    .add(card, Node::label(name).text_style(TextStyle::SUBTITLE));
                let kind = if d.usb {
                    "USB drive"
                } else if d.removable {
                    "Removable drive"
                } else if d.rotational {
                    "Hard disk"
                } else {
                    "Solid-state drive"
                };
                let kind = match d.temperature {
                    Some(t) => format!("{kind}, {t:.0} \u{B0}C"),
                    None => kind.into(),
                };
                self.ui
                    .add(card, Node::label(kind).level(TextLevel::Secondary));
                self.ui.add(card, space(16));
                let share = if d.total > 0 {
                    d.used as f64 / d.total as f64
                } else {
                    0.0
                };
                self.ui.add(
                    card,
                    Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(8))
                        .painter(Rc::new(Level {
                            share,
                            track: self.theme.tokens.overlay(Overlay::Pressed),
                            fill: hue,
                            radius: 4.0,
                        })),
                );
                self.ui.add(card, space(8));
                let line = self.ui.add(card, Node::row().width(Size::Flex(1)));
                self.ui.add(
                    line,
                    Node::label(format!(
                        "{} of {} used",
                        format::bytes(d.used as f64),
                        format::bytes(d.total as f64)
                    ))
                    .level(TextLevel::Secondary),
                );
                self.ui.add(line, Node::spacer());
                self.ui.add(
                    line,
                    Node::label(format!(
                        "{} free",
                        format::bytes(d.total.saturating_sub(d.used) as f64)
                    ))
                    .level(TextLevel::Secondary),
                );
                self.ui.add(card, space(16));
                self.ui.add(card, hairline());
                self.ui.add(card, space(13));
                let io = self.ui.add(card, Node::row().spacing(34));
                for (label, v) in [("Writing", d.written), ("Reading", d.read)] {
                    let c = self.ui.add(io, Node::column().spacing(2));
                    self.ui
                        .add(c, Node::label(label).level(TextLevel::Secondary));
                    self.ui.add(
                        c,
                        Node::label(format::rate(v))
                            .text_style(TextStyle::HEADER)
                            .steady(),
                    );
                }
            }
            self.ui.add(page, space(21));
        }
        if self.section(2) {
            self.top_list(page, "Using the disks most", Column::Disk);
        }
    }

    // ---- Network -------------------------------------------------------------------

    fn network_page(&mut self, page: NodeId) {
        let interfaces = self.snapshot.interfaces.clone();
        let connected = interfaces.iter().filter(|i| i.connected).count();
        self.title(
            page,
            "Network",
            match connected {
                0 => "Not connected".into(),
                1 => "1 connection".into(),
                n => format!("{n} connections"),
            },
        );
        let hue = self.monitor_colours_pub().network;
        if self.section(0) {
            let s = &self.snapshot;
            let figure = format::rate(s.net_in + s.net_out);
            let note = format!(
                "{} in, {} out",
                format::rate(s.net_in),
                format::rate(s.net_out)
            );
            let h = &self.histories;
            let ([come, sent], peak) = shares([&h.net_in, &h.net_out], self.span);
            self.history_card(
                page,
                figure,
                note,
                vec![
                    Series {
                        values: come,
                        line: hue,
                        fill: hue.at(34),
                    },
                    Series {
                        values: sent,
                        line: hue.at(55),
                        fill: hue.at(14),
                    },
                ],
                OTHER_CHART,
                (format::rate(peak), format::rate(peak / 2.0)),
            );
        }
        if self.section(1) {
            let h = self.ui.add(page, Node::row().padding(insets(21, 0, 8, 0)));
            self.ui
                .add(h, Node::label("Connections").text_style(TextStyle::HEADER));
            if interfaces.is_empty() {
                self.ui.add(
                    page,
                    Node::label("No network adapters were found.").level(TextLevel::Secondary),
                );
            }
            let row = self
                .ui
                .add(page, Node::row().width(Size::Flex(1)).spacing(13));
            for i in interfaces.iter().take(4) {
                let card = self.card(row, insets(16, 21, 16, 21));
                let name = if i.wireless { "Wi-Fi" } else { "Wired" };
                let head = self.ui.add(card, Node::row().spacing(8).align(Align::End));
                self.ui
                    .add(head, Node::label(name).text_style(TextStyle::SUBTITLE));
                self.ui.add(
                    head,
                    Node::label(Text::Client(ClientText::new(i.name.as_bytes())))
                        .level(TextLevel::Tertiary),
                );
                let state = match (i.connected, i.wireless) {
                    (true, _) => "Connected",
                    (false, true) => "Not connected.",
                    (false, false) => "No cable plugged in.",
                };
                self.ui
                    .add(card, Node::label(state).level(TextLevel::Secondary));
                self.ui.add(card, space(16));
                self.ui.add(card, hairline());
                self.ui.add(card, space(13));
                let io = self.ui.add(card, Node::row().spacing(34));
                let address = i
                    .address
                    .map_or_else(|| "\u{2013}".to_owned(), |a| a.to_string());
                for (label, v) in [
                    ("In", format::rate(i.received)),
                    ("Out", format::rate(i.sent)),
                    ("Address", address),
                ] {
                    let c = self.ui.add(io, Node::column().spacing(2));
                    self.ui
                        .add(c, Node::label(label).level(TextLevel::Secondary));
                    let value = Node::label(v).text_style(TextStyle::HEADER);
                    let changes = label != "Address";
                    self.ui.add(c, if changes { value.steady() } else { value });
                }
            }
            self.ui.add(page, space(21));
            let text = ClientText::from(
                "How much each app sends and receives is not readable without \
                 administrator rights, so the processes list shows no network figure for \
                 each app.",
            );
            self.paragraph(page, &text, TextLevel::Tertiary, 560, false);
        }
    }

    // ---- Graphics ------------------------------------------------------------------

    fn graphics_page(&mut self, page: NodeId) {
        let gpus = self.snapshot.gpus.clone();
        let main = super::main_gpu(&gpus).cloned();
        self.title(
            page,
            "Graphics",
            match gpus.len() {
                0 => "No graphics card found".into(),
                1 => "1 card".into(),
                n => format!("{n} cards"),
            },
        );
        let hue = self.monitor_colours_pub().graphics;
        if self.section(0) {
            let (figure, note) = match main.as_ref().and_then(|g| g.busy) {
                Some(b) => (format::whole(b), "in use".to_owned()),
                None => (
                    "Unavailable".to_owned(),
                    "The driver does not say how busy the card is.".to_owned(),
                ),
            };
            self.history_card(
                page,
                figure,
                note,
                vec![Series {
                    values: self.histories.graphics.values(self.span),
                    line: hue,
                    fill: hue.at(34),
                }],
                OTHER_CHART,
                Self::percent_scale(),
            );
        }
        if self.section(1) {
            for g in gpus.iter().take(3) {
                self.ui.add(page, space(13));
                let card = self.card(page, insets(16, 21, 16, 21));
                let maker = match g.vendor {
                    Vendor::Amd => "AMD",
                    Vendor::Intel => "Intel",
                    Vendor::Nvidia => "NVIDIA",
                    Vendor::Other => "Graphics card",
                };
                let head = self.ui.add(card, Node::row().spacing(10).align(Align::End));
                self.ui.add(
                    head,
                    Node::label("Video memory").text_style(TextStyle::SUBTITLE),
                );
                self.ui
                    .add(head, Node::label(maker).level(TextLevel::Tertiary));
                let (text, share) = match (g.memory_used, g.memory_total) {
                    (Some(u), Some(t)) if t > 0 => (
                        format!(
                            "{} of {} in use",
                            format::gigabytes(u as f64),
                            format::gigabytes(t as f64)
                        ),
                        u as f64 / t as f64,
                    ),
                    _ => ("Unavailable".to_owned(), 0.0),
                };
                self.ui
                    .add(card, Node::label(text).level(TextLevel::Secondary));
                self.ui.add(card, space(8));
                self.ui.add(
                    card,
                    Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(8))
                        .painter(Rc::new(Level {
                            share,
                            track: self.theme.tokens.overlay(Overlay::Pressed),
                            fill: hue,
                            radius: 4.0,
                        })),
                );
                let unavailable = || ("Unavailable".to_owned(), "");
                let temp = g
                    .temperature
                    .map_or_else(unavailable, |t| (format!("{t:.0}"), "\u{B0}C"));
                let power = g
                    .power
                    .map_or_else(unavailable, |p| (format!("{p:.0}"), "W"));
                self.figures(
                    card,
                    &[
                        ("Temperature", temp.0, temp.1),
                        ("Power", power.0, power.1),
                        ("Screens", g.screens.to_string(), ""),
                    ],
                );
                self.ui.add(page, space(13));
            }
        }
        if self.section(2) {
            if self.rows.iter().any(|r| r.graphics.is_some()) {
                self.top_list(page, "Using graphics most", Column::Graphics);
                self.ui.add(page, space(13));
            }
            let text = ClientText::from(
                "Figures for each app come from the graphics driver, and some drivers do \
                 not report them.",
            );
            self.paragraph(page, &text, TextLevel::Tertiary, 560, false);
        }
    }

    // ---- Startup apps --------------------------------------------------------------

    /// What the last change did, over the list: Undo for an app just added, or why it
    /// could not be.
    fn startup_notice(&mut self, page: NodeId) {
        let (text, undo) = match &self.startup_note {
            None => return,
            Some(StartupNote::Added(id)) => {
                let Some(app) = self.startups.iter().find(|s| s.id == *id) else {
                    return;
                };
                let name = &app.entry.name;
                (Text::Client(name.suffixed(" opens when you log in")), true)
            }
            Some(StartupNote::Failed(why)) => (Text::from(*why), false),
        };
        let row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(BUTTON))
            .spacing(13)
            .align(Align::Center);
        let row = self.ui.add(page, row);
        self.ui.add(row, Node::label(text));
        if undo {
            let button = Node::button("Undo").named("Undo adding the app");
            let button = self.ui.add(row, button);
            self.targets.push((button, Control::UndoAdd));
        }
        self.ui.add(page, space(13));
    }

    fn startup_page(&mut self, page: NodeId) {
        self.title(
            page,
            "Startup apps",
            "Apps that open when you log in.".into(),
        );
        if !self.section(0) {
            return;
        }
        self.startup_notice(page);
        let card = self.card(page, insets(8, 21, 5, 21));
        let head = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center),
        );
        self.ui
            .add(head, Node::label("App").level(TextLevel::Secondary));
        self.ui.add(head, Node::spacer());
        self.ui.add(
            head,
            Node::label("Opens at login").level(TextLevel::Secondary),
        );
        let query = self.startup_search.trim();
        let shown: Vec<usize> = (0..self.startups.len())
            .filter(|i| self.startups[*i].entry.name.contains_caseless(query))
            .collect();
        if shown.is_empty() {
            let none = if self.startups.is_empty() {
                "No apps open when you log in."
            } else {
                "No startup app matches."
            };
            self.ui.add(card, hairline());
            let r = self.ui.add(
                card,
                Node::row()
                    .height(Size::Fixed(STARTUP_ROW))
                    .align(Align::Center),
            );
            self.ui
                .add(r, Node::label(none).level(TextLevel::Secondary));
        }
        let editable = self.autostart.0.is_some();
        let rows: Vec<_> = shown
            .into_iter()
            .map(|i| {
                let s = &self.startups[i];
                (
                    i,
                    s.entry.name.clone(),
                    sash_ui::icon::entry_icon(&self.loader, &s.entry),
                    s.enabled,
                    s.user_file && s.system_file.is_none(),
                )
            })
            .collect();
        for (i, name, icon, enabled, own) in rows {
            self.ui.add(card, hairline());
            let r = self.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(STARTUP_ROW))
                    .spacing(13)
                    .align(Align::Center),
            );
            self.ui.add(r, Node::icon(icon).icon_size(STARTUP_ICON));
            let names = self
                .ui
                .add(r, Node::column().width(Size::Flex(1)).spacing(2));
            self.ui.add(
                names,
                Node::label(Text::Client(name.clone())).text_style(TextStyle::HEADER),
            );
            self.ui.add(
                names,
                Node::label(if own {
                    "Added by you"
                } else {
                    "Set by the app"
                })
                .level(TextLevel::Secondary),
            );
            let toggle = self.ui.add(
                r,
                Node::toggle(enabled)
                    .named(Text::Client(name.prefixed("Open at login:")))
                    .disabled(!editable),
            );
            self.targets.push((toggle, Control::Startup(i)));
        }
    }
}

fn page_name(page: Page) -> &'static str {
    match page {
        Page::Processes => "Processes",
        Page::Cpu => "CPU",
        Page::Memory => "Memory",
        Page::Disks => "Disks",
        Page::Network => "Network",
        Page::Graphics => "Graphics",
        Page::Startup => "Startup apps",
    }
}

/// The scroll key of a resource page (its offset is forgotten when another shows).
fn page_key(page: Page) -> &'static str {
    match page {
        Page::Cpu => "monitor.cpu",
        Page::Memory => "monitor.memory",
        Page::Disks => "monitor.disks",
        Page::Network => "monitor.network",
        Page::Graphics => "monitor.graphics",
        Page::Startup => "monitor.startup",
        Page::Processes => "monitor.processes",
    }
}
