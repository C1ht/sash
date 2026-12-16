// SPDX-License-Identifier: Apache-2.0

//! The Sound page: the output and input with their volume, the default devices,
//! and each app's volume (wpctl through sash-shell's system thread).

#[allow(unused_imports)]
use super::*;
use sash_ui::controls;

impl SettingsApp {
    /// The machine's volume (main.rs: wpctl when it is there).
    pub fn with_audio(mut self, backend: Option<Box<dyn Backend>>) -> Self {
        self.sound = backend.is_some();
        self.audio_backend = backend;
        self.rebuild();
        self
    }

    /// New levels (from the system thread; tests call it directly): moved in place
    /// when only values changed, so a drag goes on; else the page is made again.
    pub fn set_audio(&mut self, output: Option<Level>, input: Option<Level>) {
        let held = self.level_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
        let new = match (held, self.audio) {
            (true, Some((o, i))) => (o.or(output), i.or(input)),
            _ => (output, input),
        };
        let shape = |a: Option<(Option<Level>, Option<Level>)>| {
            a.map(|(o, i)| (o.map(|l| l.muted), i.map(|l| l.muted)))
        };
        let same = shape(self.audio) == shape(Some(new));
        self.audio = Some(new);
        if self.page != Page::Sound {
            return;
        }
        if same {
            for (device, level) in [(Device::Output, new.0), (Device::Input, new.1)] {
                if let (Some((slider, label)), Some(level)) =
                    (self.level_nodes.get(&device).copied(), level)
                {
                    self.ui.set_slider_value(slider, audio::stop(level.percent));
                    self.ui.set_text(
                        label,
                        format!("{}%", audio::percent(audio::stop(level.percent))),
                    );
                }
            }
        } else {
            self.rebuild();
        }
    }

    /// The Sound page (mockup 40's Sound view): per device, where sound goes (or comes
    /// from), the volume (5% steps, "Muted" for the value while muted) and a mute
    /// switch; then each app playing sound. The mockup's balance, input level meter and
    /// alerts are not built (nothing reads or sets them yet).
    pub(super) fn sound_page(&mut self, column: NodeId) {
        if !self.sound {
            self.section(column, "Not available yet", None);
            let group = self.group(column);
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("Sound needs WirePlumber's wpctl, which is not installed.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
            return;
        }
        for (device, title, missing) in [
            (Device::Output, "Output", "No output device found."),
            (Device::Input, "Input", "No microphone found."),
        ] {
            self.section(column, title, None);
            let group = self.group(column);
            if self.device_picker(group, device) {
                self.ui.add(group, hairline());
            }
            let level = match self.audio {
                None => {
                    let row = self.ui.add(group, self.row_node());
                    self.ui
                        .add(row, Node::label("Reading…").level(TextLevel::Secondary));
                    continue;
                }
                Some((o, i)) => match device {
                    Device::Output => o,
                    Device::Input => i,
                },
            };
            let Some(level) = level else {
                let row = self.ui.add(group, self.row_node());
                self.ui
                    .add(row, Node::label(missing).level(TextLevel::Secondary));
                continue;
            };
            let (title, volume_name, mute_name) = match device {
                Device::Output => ("Volume", "Output volume", "Mute output"),
                Device::Input => ("Input volume", "Input volume", "Mute microphone"),
            };
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, title, None);
            let stop = audio::stop(level.percent);
            let (slider, label) = controls::add_slider_value(
                &mut self.ui,
                row,
                volume_name,
                stop,
                audio::STOPS,
                shown_level(stop, level.muted),
            );
            self.targets.push((slider, Target::Level(device)));
            self.level_nodes.insert(device, (slider, label));
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Mute", None);
            let id = self.ui.add(row, Node::toggle(level.muted).named(mute_name));
            self.targets.push((id, Target::Mute(device)));
        }
        self.apps_volume(column);
    }

    /// The output or input chooser (when PipeWire lists any device); true if drawn.
    /// Device names are client text.
    pub(super) fn device_picker(&mut self, group: NodeId, device: Device) -> bool {
        let Some(list) = self.endpoints.as_ref().map(|e| e.of(device).to_vec()) else {
            return false;
        };
        if list.is_empty() {
            return false;
        }
        let (key, title) = match device {
            Device::Output => ("sound.output", "Play sound through"),
            Device::Input => ("sound.input", "Record with"),
        };
        let current = list
            .iter()
            .find(|x| x.default)
            .map_or(Text::from("None chosen"), |x| Text::Client(x.name.clone()));
        let options = list
            .iter()
            .map(|x| {
                (
                    Target::UseDevice(x.id),
                    Text::Client(x.name.clone()),
                    x.default,
                )
            })
            .collect();
        self.dropdown_row(group, key, title, None, current, options);
        true
    }

    /// A new list of outputs and inputs (from the system thread; tests call it).
    /// An app's level read back within LEVEL_HOLD of a change here keeps the value
    /// shown (the read may predate the change). Only levels changed (the same devices,
    /// apps and mutes): the sliders move in place, so a drag is never cut off.
    pub fn set_endpoints(&mut self, endpoints: Option<Endpoints>) {
        let mut endpoints = endpoints;
        let held = self.stream_set.is_some_and(|t| t.elapsed() < LEVEL_HOLD);
        if let (true, Some(new), Some(old)) = (held, endpoints.as_mut(), self.endpoints.as_ref()) {
            for stream in &mut new.streams {
                if let Some(was) = old.streams.iter().find(|s| s.id == stream.id) {
                    stream.level = was.level;
                }
            }
        }
        if endpoints == self.endpoints {
            return;
        }
        // The list without the app volumes: equal means only volumes changed.
        let shape = |e: &Option<Endpoints>| {
            e.as_ref().map(|e| {
                let mut e = e.clone();
                for s in &mut e.streams {
                    s.level = s.level.map(|l| audio::Level { percent: 0, ..l });
                }
                e
            })
        };
        let same = shape(&endpoints) == shape(&self.endpoints);
        self.endpoints = endpoints;
        if self.page != Page::Sound {
            return;
        }
        if !same {
            self.rebuild();
            return;
        }
        let streams = self
            .endpoints
            .as_ref()
            .map(|e| e.streams.clone())
            .unwrap_or_default();
        for stream in streams {
            if let (Some((slider, label)), Some(level)) =
                (self.stream_nodes.get(&stream.id).copied(), stream.level)
            {
                let stop = audio::stop(level.percent);
                self.ui.set_slider_value(slider, stop);
                self.ui
                    .set_text(label, format!("{}%", audio::percent(stop)));
            }
        }
    }

    /// The Sound page's Apps section (the list quick settings' volume arrow opens):
    /// each app playing sound with its icon (a press mutes or unmutes it), its name,
    /// and its volume (5% steps; "Muted" for the value while muted). App names are
    /// client text.
    pub(super) fn apps_volume(&mut self, column: NodeId) {
        let Some(streams) = self.endpoints.as_ref().map(|e| e.streams.clone()) else {
            return;
        };
        self.section(
            column,
            "Apps",
            Some("The same list the volume arrow opens in quick settings".into()),
        );
        let group = self.group(column);
        if streams.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No app is playing sound.").level(TextLevel::Secondary),
            );
            return;
        }
        for (n, stream) in streams.iter().enumerate() {
            if n > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let icon = self
                .stream_icon(&stream.name)
                .unwrap_or_else(|| self.symbol(Symbol::App));
            let muted = stream.level.is_some_and(|l| l.muted);
            let mut plate = Node::stack()
                .width(Size::Fixed(controls::ITEM_ICON))
                .height(Size::Fixed(controls::ITEM_ICON))
                .align(Align::Center);
            if stream.level.is_some() {
                plate = plate
                    .pressable(Text::Client(stream.name.prefixed(if muted {
                        "Unmute"
                    } else {
                        "Mute"
                    })))
                    .checked(muted);
            }
            let plate = self.ui.add(row, plate);
            self.ui
                .add(plate, Node::icon(icon).icon_size(controls::ITEM_ICON));
            if stream.level.is_some() {
                self.targets.push((plate, Target::StreamMute(stream.id)));
            }
            self.ui.add(
                row,
                Node::label(Text::Client(stream.name.clone()))
                    .text_style(TextStyle::LABEL)
                    .level(if muted {
                        TextLevel::Secondary
                    } else {
                        TextLevel::Primary
                    })
                    .width(Size::Flex(1)),
            );
            let Some(level) = stream.level else {
                self.ui.add(
                    row,
                    Node::label("Volume not known").level(TextLevel::Secondary),
                );
                continue;
            };
            let stop = audio::stop(level.percent);
            let (slider, label) = controls::add_slider_value(
                &mut self.ui,
                row,
                Text::Client(stream.name.prefixed("Volume of")),
                stop,
                audio::STOPS,
                shown_level(stop, level.muted),
            );
            self.targets.push((slider, Target::StreamLevel(stream.id)));
            self.stream_nodes.insert(stream.id, (slider, label));
        }
    }

    /// An app's icon for its stream, as quick settings finds it: the installed app
    /// whose name, desktop id or window class is the stream's name (case ignored).
    /// Names are client text, compared only.
    fn stream_icon(&self, name: &sash_text::ClientText) -> Option<Rc<dyn sash_ui::IconSource>> {
        let apps = &self.apps_data.as_ref()?.apps;
        let same = |t: &str| {
            sash_text::ClientText::from(t).cmp_caseless(name) == std::cmp::Ordering::Equal
        };
        let (index, entry) = apps.entries.iter().enumerate().find(|(_, e)| {
            e.name.cmp_caseless(name) == std::cmp::Ordering::Equal
                || same(e.id.trim_end_matches(".desktop"))
                || e.startup_wm_class.as_deref().is_some_and(same)
        })?;
        match sash_ui::icon::AppIcon::of(apps, index) {
            Some(own) => Some(own.source()),
            None => entry
                .icon
                .as_deref()
                .filter(|n| !n.starts_with('/'))
                .and_then(|n| sash_ui::icon::IconName::parse(n.as_bytes()).ok())
                .map(|name| {
                    sash_ui::icon::ThemedIcon::new(self.loader.clone(), name)
                        as Rc<dyn sash_ui::IconSource>
                }),
        }
    }
}

/// A volume's value: "62%", or "Muted".
fn shown_level(stop: u16, muted: bool) -> String {
    if muted {
        "Muted".into()
    } else {
        format!("{}%", audio::percent(stop))
    }
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Sound,
    "Sound",
    Symbol::Volume,
    "Where sound goes, where it comes from, and how loud each app is.",
    SettingsApp::sound_page,
)
.terms("volume microphone speakers headphones apps")
.rows(&[
    find("Play sound through", "output device speakers headphones"),
    find("Volume", "output speakers headphones loud"),
    find("Record with", "input device microphone"),
    find("Input volume", "microphone loud"),
    find("Mute", "silent quiet"),
    find("Apps", "app volume per-app"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Sound(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(_app: &mut SettingsApp, action: Action, _out: &mut Reaction) -> bool {
    match action {}
}

/// The page's own state (`SettingsApp::own.sound`).
#[derive(Default)]
pub(super) struct State {}
