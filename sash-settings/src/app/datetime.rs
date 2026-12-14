// SPDX-License-Identifier: Apache-2.0

//! The Date and time page and the computer name on About (step P2,
//! docs/polkit-investigation.md): the time zone and automatic time through
//! systemd-timedated, the name through systemd-hostnamed (sash-shell's
//! `system::host`, its own thread: a change waits for the administrator's password in
//! the polkit prompt, for up to five minutes). The 24-hour clock is a sash-wm setting
//! (`clock.24_hour`). The computer name is client text: shown, never logged.

use sash_shell::system::{
    Request as SystemRequest,
    host::{
        Change, ComputerName, Host, HostReply, HostRequest, HostState, Outcome, valid_computer_name,
    },
};
use sash_text::ClientText;
use sash_ui::{Node, NodeId, Text, TextLevel};

use super::{FocusAfter, Reaction, SettingsApp, Switch, Target, hairline};

/// The time zone choices: a slot per button and lines a page (pages cannot scroll).
const ZONE_SLOT: i32 = 150;
const ZONE_LINES: usize = 4;

const CLOCK: Switch = Switch {
    key: "clock.24_hour",
    title: "24-hour clock",
    detail: "14:30 instead of 2:30 PM, in the dock and notifications",
};

/// Zones with no region ("UTC").
const OTHER: &str = "Other";

/// "Europe/Copenhagen" -> ("Europe", "Copenhagen"); "UTC" -> ("Other", "UTC").
fn split_zone(zone: &str) -> (&str, &str) {
    zone.split_once('/').unwrap_or((OTHER, zone))
}

/// "Argentina/Buenos_Aires" -> "Argentina / Buenos Aires".
fn place(name: &str) -> String {
    name.replace('_', " ").replace('/', " / ")
}

/// The Date and time page's and the name's state.
#[derive(Default)]
pub(super) struct HostView {
    pub backend: Option<Box<dyn Host>>,
    /// main.rs gave a backend (the pages show it; tests set the state directly).
    pub offered: bool,
    /// None: not read yet.
    pub state: Option<HostState>,
    /// A change waiting for its answer (the password prompt shows meanwhile).
    pub busy: Option<Change>,
    pub note: Option<&'static str>,
    /// The region whose zones the picker lists (None: the current zone's).
    pub region: Option<String>,
    pub zones_page: usize,
    pub renaming: bool,
    pub name_field: Option<NodeId>,
    pub name_note: Option<&'static str>,
}

impl SettingsApp {
    /// The time zone, automatic time and the computer name (main.rs: systemd).
    pub fn with_host(mut self, backend: Option<Box<dyn Host>>) -> Self {
        self.host.offered = backend.is_some();
        self.host.backend = backend;
        self.rebuild();
        self
    }

    /// A new state (from the host thread; tests call it directly).
    pub fn set_host(&mut self, state: Option<HostState>) {
        self.host.offered = true;
        self.host.state = state;
        self.rebuild();
    }

    /// A change ended (from the host thread; tests call it directly).
    pub fn host_changed(&mut self, change: Change, outcome: Outcome) {
        if self.host.busy == Some(change) {
            self.host.busy = None;
        }
        let note = match outcome {
            Outcome::Done => None,
            Outcome::Refused => Some("Not changed: it needs an administrator's password."),
            Outcome::Failed => Some("Could not change it."),
        };
        match change {
            Change::ComputerName => {
                self.host.name_note = note;
                if outcome == Outcome::Done {
                    self.host.renaming = false;
                }
            }
            Change::Timezone | Change::AutomaticTime => self.host.note = note,
        }
        self.rebuild();
    }

    pub(super) fn host_replies(&mut self, replies: Vec<HostReply>) {
        for reply in replies {
            match reply {
                HostReply::State(state) => {
                    self.host.state = Some(state);
                    self.rebuild();
                }
                HostReply::Changed(change, outcome) => self.host_changed(change, outcome),
            }
        }
    }

    /// The page shows; it asks for a fresh state.
    pub(super) fn host_opened(&self, out: &mut Reaction) {
        if self.host.offered {
            out.audio.push(SystemRequest::Host(HostRequest::Read));
        }
    }

    pub(super) fn date_time_page(&mut self, column: NodeId) {
        self.section(column, "Clock", None);
        let group = self.group(column);
        self.switch(group, &CLOCK);

        self.section(column, "Date and time", None);
        let group = self.group(column);
        let Some(state) = self.host.state.clone() else {
            let row = self.ui.add(group, self.row_node());
            self.text_pair(
                row,
                if self.host.offered {
                    "Reading the time settings\u{2026}"
                } else {
                    "The time settings are not available"
                },
                None,
            );
            return;
        };
        let busy = self.host.busy.is_some();
        // Automatic time.
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Set the time automatically",
            Some(if state.can_automatic {
                "From time servers on the internet"
            } else {
                "No time service is installed"
            }),
        );
        let on = state.automatic.unwrap_or(false);
        let toggle = self.ui.add(
            row,
            Node::toggle(on)
                .disabled(busy || !state.can_automatic)
                .named("Set the time automatically"),
        );
        self.targets.push((toggle, Target::AutomaticTime(!on)));
        self.ui.add(group, hairline());

        // Region, then the zone within it.
        let current = state.timezone.clone().unwrap_or_default();
        let (current_region, _) = split_zone(&current);
        let mut regions: Vec<&str> = Vec::new();
        for zone in &state.zones {
            let (region, _) = split_zone(zone);
            if !regions.contains(&region) {
                regions.push(region);
            }
        }
        let region = self
            .host
            .region
            .clone()
            .unwrap_or_else(|| current_region.to_owned());
        let options: Vec<(Target, Text, bool)> = regions
            .iter()
            .map(|r| {
                (
                    Target::ZoneRegion((*r).to_owned()),
                    Text::from((*r).replace('_', " ")),
                    *r == region,
                )
            })
            .collect();
        let _ = self.picker_with(
            group,
            "time.region",
            "Region",
            None,
            Text::from(region.replace('_', " ")),
            options,
            5,
        );
        self.ui.add(group, hairline());
        let zones: Vec<&String> = state
            .zones
            .iter()
            .filter(|z| split_zone(z).0 == region)
            .collect();
        let options: Vec<(Target, Text, bool)> = zones
            .iter()
            .map(|z| {
                (
                    Target::SetZone((*z).clone()),
                    Text::from(place(split_zone(z).1)),
                    **z == current,
                )
            })
            .collect();
        let per_line = ((self.content_width - 2 * 16 + 8) / (ZONE_SLOT + 8)).max(1) as usize;
        let per_page = per_line * ZONE_LINES;
        let pages = options.len().div_ceil(per_page).max(1);
        let page = self.host.zones_page.min(pages - 1);
        let shown: Vec<_> = options
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .collect();
        let current_text = if current.is_empty() {
            String::from("Unknown")
        } else {
            place(&current)
        };
        let list = self.picker_with(
            group,
            "time.zone",
            "Time zone",
            None,
            Text::from(current_text),
            if busy { Vec::new() } else { shown },
            per_line,
        );
        if let Some(list) = list
            && pages > 1
            && !busy
        {
            let nav = self
                .ui
                .add(list, Node::row().spacing(13).align(sash_ui::Align::Center));
            let previous = self.ui.add(
                nav,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous time zones"),
            );
            self.targets
                .push((previous, Target::ZonesPage(page.saturating_sub(1))));
            let next = self.ui.add(
                nav,
                Node::button("More")
                    .disabled(page + 1 == pages)
                    .named("More time zones"),
            );
            self.targets
                .push((next, Target::ZonesPage((page + 1).min(pages - 1))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
        let note = if matches!(
            self.host.busy,
            Some(Change::Timezone | Change::AutomaticTime)
        ) {
            Some("Waiting for an administrator's password\u{2026}")
        } else {
            self.host.note
        };
        if let Some(note) = note {
            self.ui.add(column, super::space(10));
            self.ui
                .add(column, Node::label(note).level(TextLevel::Secondary));
        }
    }

    /// About's first section: the computer's name, with Rename.
    pub(super) fn computer_name(&mut self, column: NodeId) -> bool {
        let Some(name) = self
            .host
            .state
            .as_ref()
            .and_then(|s| s.computer_name.clone())
        else {
            return false;
        };
        self.section(column, "Computer name", None);
        let group = self.group(column);
        let busy = self.host.busy == Some(Change::ComputerName);
        if self.host.renaming {
            let row = self.ui.add(group, self.row_node());
            let field = self.ui.add(
                row,
                Node::text_field("Computer name", None)
                    .small()
                    .disabled(busy),
            );
            self.targets.push((field, Target::SaveName));
            self.host.name_field = Some(field);
            let save = self
                .ui
                .add(row, Node::button("Save").accent().disabled(busy));
            self.targets.push((save, Target::SaveName));
            let cancel = self.ui.add(row, Node::button("Cancel").disabled(busy));
            self.targets.push((cancel, Target::Rename(false)));
        } else {
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Name", Some("How this computer shows on the network"));
            self.ui.add(
                row,
                Node::label(Text::Client(name)).level(TextLevel::Secondary),
            );
            let rename = self.ui.add(row, Node::button("Rename"));
            self.targets.push((rename, Target::Rename(true)));
        }
        let note = if busy {
            Some("Waiting for an administrator's password\u{2026}")
        } else if self.host.renaming && self.host.name_note.is_none() {
            Some("Lowercase letters, digits and hyphens, at most 63.")
        } else {
            self.host.name_note
        };
        if let Some(note) = note {
            self.ui.add(column, super::space(10));
            self.ui
                .add(column, Node::label(note).level(TextLevel::Secondary));
        }
        true
    }

    /// The Date and time page's and the name's controls, acted on.
    pub(super) fn host_target(&mut self, target: &Target, out: &mut Reaction) -> bool {
        match target {
            Target::AutomaticTime(on) => {
                self.host.busy = Some(Change::AutomaticTime);
                self.host.note = None;
                out.audio
                    .push(SystemRequest::Host(HostRequest::SetAutomaticTime(*on)));
            }
            Target::ZoneRegion(region) => {
                self.host.region = Some(region.clone());
                self.host.zones_page = 0;
                self.open = Some("time.zone");
                self.focus_after = Some(FocusAfter::Opener("time.zone"));
            }
            Target::ZonesPage(page) => {
                self.focus_after = Some(if *page < self.host.zones_page {
                    FocusAfter::Previous
                } else {
                    FocusAfter::Next
                });
                self.host.zones_page = *page;
            }
            Target::SetZone(zone) => {
                self.host.busy = Some(Change::Timezone);
                self.host.note = None;
                self.open = None;
                self.focus_after = Some(FocusAfter::Opener("time.zone"));
                out.audio
                    .push(SystemRequest::Host(HostRequest::SetTimezone(zone.clone())));
            }
            Target::Rename(on) => {
                self.host.renaming = *on;
                self.host.name_note = None;
                if *on {
                    self.focus_after = Some(FocusAfter::ComputerName);
                }
            }
            Target::SaveName => {
                let typed = self
                    .host
                    .name_field
                    .and_then(|f| self.ui.field_text(f))
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                if valid_computer_name(&typed) {
                    self.host.busy = Some(Change::ComputerName);
                    self.host.name_note = None;
                    out.audio
                        .push(SystemRequest::Host(HostRequest::SetComputerName(
                            ComputerName::new(typed),
                        )));
                } else {
                    self.host.name_note =
                        Some("Use lowercase letters a to z, digits and hyphens, at most 63.");
                    self.focus_after = Some(FocusAfter::ComputerName);
                }
            }
            _ => return false,
        }
        true
    }

    /// What was typed in the name field (kept when the page is made again; a new
    /// field starts empty: the current name is client text, shown but never read back).
    pub(super) fn name_text(&self) -> Option<String> {
        self.host
            .name_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned)
    }

    pub(super) fn restore_name(&mut self, typed: Option<String>) {
        if let (Some(field), Some(text)) = (self.host.name_field, typed) {
            self.ui.set_field_text(field, &text);
        }
    }
}

/// For tests: a made-up state.
pub fn made_up_state(timezone: &str, zones: &[&str], automatic: bool, name: &str) -> HostState {
    HostState {
        timezone: Some(timezone.to_owned()),
        zones: zones.iter().map(|z| (*z).to_owned()).collect(),
        automatic: Some(automatic),
        can_automatic: true,
        computer_name: Some(ClientText::from(name)),
    }
}
