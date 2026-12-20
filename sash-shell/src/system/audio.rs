// SPDX-License-Identifier: Apache-2.0

//! Volume and the microphone (docs/dbus-investigation.md: PipeWire is not on D-Bus):
//! WirePlumber's `/usr/bin/wpctl`, by absolute path, no shell, with only
//! XDG_RUNTIME_DIR in its environment (where the PipeWire socket is). Run:
//! `get-volume`, `set-volume` and `set-mute` on the two default targets, and for
//! choosing the default device (docs/settings-investigation.md, S1) `status` (its
//! "Audio" section only: the outputs and inputs with their ids, names and which is the
//! default) and `set-default` with an id from it; for each app's volume (owner,
//! 2026-12-14) the "Streams" of that section that play to an output, and `get-volume`,
//! `set-volume` and `set-mute` on a stream id `status` lists. Device and app names are
//! client text, never logged; nothing else of `status` (the user and host in its first
//! line) is kept. `inspect` runs once per new app stream (and once on its client) and
//! only four properties are kept, for its icon (owner, 2026-12-20, "Icons everywhere"):
//! `pipewire.access.portal.app_id`, `application.id`, `application.icon-name` (or
//! `application.icon_name`) and `application.process.binary`; never `media.name` or
//! anything else. They are client text, never logged. The output is parsed strictly and read up to
//! OUTPUT_CAP bytes (STATUS_CAP for `status`); a run longer than TIMEOUT is killed (our
//! own child, by its handle) and reaped. Runs only on the system thread, never the UI
//! thread.

use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// WirePlumber's command-line tool (trixie: the wireplumber package).
pub const WPCTL: &str = "/usr/bin/wpctl";
/// A wpctl run is killed after this.
pub const TIMEOUT: Duration = Duration::from_secs(2);
/// At most this much of wpctl's output is read.
const OUTPUT_CAP: u64 = 256;
/// At most this much of `wpctl status` is read (it lists every program too).
const STATUS_CAP: u64 = 64 * 1024;
/// Devices kept per direction.
pub const ENDPOINTS: usize = 32;
/// Apps playing sound kept (each costs one `get-volume` run, about 5 ms, per read).
pub const STREAMS: usize = 16;
/// At most this much of `wpctl inspect` is read.
const INSPECT_CAP: u64 = 32 * 1024;
/// A kept property's longest value (bytes); longer ones are dropped.
pub const PROP_BYTES: usize = 255;

/// The default output (speakers, headphones) or input (the microphone).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Output,
    Input,
}

impl Device {
    fn target(self) -> &'static str {
        match self {
            Device::Output => "@DEFAULT_AUDIO_SINK@",
            Device::Input => "@DEFAULT_AUDIO_SOURCE@",
        }
    }
}

/// A device's volume (0 to 100 percent; above 100 is shown as 100) and mute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub percent: u8,
    pub muted: bool,
}

/// Volume sliders (quick settings and Settings): 0 to 100% in 5% steps (a proposal,
/// docs/design.md).
pub const STOPS: u16 = 21;
pub const STEP: u8 = 5;

/// A slider's stop for a volume in percent (rounded to 5%).
pub fn stop(percent: u8) -> u16 {
    u16::from((percent.min(100) + STEP / 2) / STEP)
}

/// The volume in percent at a slider's stop.
pub fn percent(stop: u16) -> u8 {
    (stop.min(STOPS - 1) as u8).saturating_mul(STEP)
}

/// An output or input device PipeWire offers.
#[derive(Clone, PartialEq)]
pub struct Endpoint {
    /// PipeWire's object id (what `set-default` takes).
    pub id: u32,
    pub name: sash_text::ClientText,
    pub default: bool,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("id", &self.id)
            .field("default", &self.default)
            .finish_non_exhaustive()
    }
}

/// An app playing sound (a PipeWire stream with a port to an output).
#[derive(Clone, PartialEq)]
pub struct Stream {
    /// PipeWire's object id (what `get-volume`, `set-volume` and `set-mute` take).
    pub id: u32,
    pub name: sash_text::ClientText,
    /// What it says about itself (for its icon; client text).
    pub identity: sash_ui::apps::StreamIdentity,
    /// Its volume (None: not read, or wpctl did not answer).
    pub level: Option<Level>,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("id", &self.id)
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

/// The outputs, the inputs and the apps playing sound, in wpctl's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Endpoints {
    pub outputs: Vec<Endpoint>,
    pub inputs: Vec<Endpoint>,
    pub streams: Vec<Stream>,
}

impl Endpoints {
    pub fn of(&self, device: Device) -> &[Endpoint] {
        match device {
            Device::Output => &self.outputs,
            Device::Input => &self.inputs,
        }
    }
}

/// Where volume comes from (wpctl, or a stand-in in tests).
pub trait Backend: Send {
    fn get(&mut self, device: Device) -> Option<Level>;
    /// Sets the volume (0 to 100 percent); false if it failed.
    fn set_volume(&mut self, device: Device, percent: u8) -> bool;
    fn set_mute(&mut self, device: Device, muted: bool) -> bool;
    /// Up or down by `by` percent, kept within 0 to 100 (a key; the level is read
    /// and set unless the backend steps by itself).
    fn step_volume(&mut self, device: Device, by: i8) -> bool {
        let Some(level) = self.get(device) else {
            return false;
        };
        let to = (i16::from(level.percent) + i16::from(by)).clamp(0, 100) as u8;
        self.set_volume(device, to)
    }
    /// Muted becomes unmuted and back.
    fn toggle_mute(&mut self, device: Device) -> bool {
        match self.get(device) {
            Some(level) => self.set_mute(device, !level.muted),
            None => false,
        }
    }
    /// The devices to choose from (None: not known).
    fn endpoints(&mut self) -> Option<Endpoints> {
        None
    }
    /// Makes the device with this id the default of its direction.
    fn set_default(&mut self, _id: u32) -> bool {
        false
    }
    /// Sets an app's volume (a stream id from `endpoints`); false if it failed.
    fn set_stream_volume(&mut self, _id: u32, _percent: u8) -> bool {
        false
    }
    fn set_stream_mute(&mut self, _id: u32, _muted: bool) -> bool {
        false
    }
}

/// The "Audio" section of `wpctl status`: its "Sinks" (outputs) and "Sources"
/// (inputs), and its "Streams" that play to an output. A device is `[box] [*] <id>.
/// <name> [vol: <v>[ MUTED]]`; the name may hold brackets of its own, so only the last
/// ` [vol:` ends it. A stream is `<id>. <name>`, followed by its ports, indented
/// further: `<id>. <port> > <target> [<state>]` for a port to an output (` < ` from an
/// input); only streams with a ` > ` port are kept. Nothing outside the section is
/// read. None when there is no Audio section.
pub fn parse_status(output: &[u8]) -> Option<Endpoints> {
    let text = String::from_utf8_lossy(output);
    let mut lines = text.lines();
    lines.find(|l| l.trim_end() == "Audio")?;
    let mut found = Endpoints::default();
    let mut into: Option<Device> = None;
    let mut in_streams = false;
    // The stream being read: its indent, and whether a port plays to an output.
    let mut stream: Option<(usize, Stream, bool)> = None;
    let keep = |found: &mut Endpoints, stream: Option<(usize, Stream, bool)>| {
        if let Some((_, s, true)) = stream
            && found.streams.len() < STREAMS
        {
            found.streams.push(s);
        }
    };
    for line in lines {
        // The section ends at the next top-level heading.
        if !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        // Box-drawing and spaces off the front.
        let rest = line.trim_start_matches([' ', '│', '├', '└', '─']);
        if let Some(heading) = rest.strip_suffix(':') {
            into = match heading {
                "Sinks" => Some(Device::Output),
                "Sources" => Some(Device::Input),
                _ => None,
            };
            in_streams = heading == "Streams";
            continue;
        }
        if in_streams {
            let indent = line.chars().take_while(|c| *c == ' ').count();
            let parsed = rest
                .trim_end()
                .split_once(". ")
                .and_then(|(id, name)| Some((id.parse::<u32>().ok()?, name)));
            let Some((id, name)) = parsed else {
                // A line at stream level that is not a stream ends the one being read.
                if stream.as_ref().is_some_and(|(at, ..)| indent <= *at) {
                    keep(&mut found, stream.take());
                }
                continue;
            };
            match &mut stream {
                // A port of the stream being read.
                Some((at, _, plays)) if indent > *at => {
                    if name.contains(" > ") {
                        *plays = true;
                    }
                }
                _ => {
                    keep(&mut found, stream.take());
                    let name = name.trim();
                    if !name.is_empty() {
                        stream = Some((
                            indent,
                            Stream {
                                id,
                                name: sash_text::ClientText::new(name.as_bytes()),
                                identity: Default::default(),
                                level: None,
                            },
                            false,
                        ));
                    }
                }
            }
            continue;
        }
        let Some(device) = into else { continue };
        let (default, rest) = match rest.strip_prefix('*') {
            Some(r) => (true, r.trim_start()),
            None => (false, rest),
        };
        let Some((id, rest)) = rest.split_once(". ") else {
            continue;
        };
        let Ok(id) = id.parse::<u32>() else { continue };
        let Some(at) = rest.rfind(" [vol:") else {
            continue;
        };
        let name = rest[..at].trim();
        if name.is_empty() {
            continue;
        }
        let list = match device {
            Device::Output => &mut found.outputs,
            Device::Input => &mut found.inputs,
        };
        if list.len() < ENDPOINTS {
            list.push(Endpoint {
                id,
                name: sash_text::ClientText::new(name.as_bytes()),
                default,
            });
        }
    }
    keep(&mut found, stream);
    Some(found)
}

/// The properties of `wpctl inspect` an app's icon is found by, and its client's id:
/// lines `key = "value"` (a leading `*` marks a common key). Only the four keys are
/// kept, each a quoted value of at most [`PROP_BYTES`] bytes with no control
/// characters; everything else (the media name above all) is skipped unread.
pub fn parse_inspect(output: &[u8]) -> (sash_ui::apps::StreamIdentity, Option<u32>) {
    let mut found = sash_ui::apps::StreamIdentity::default();
    let mut client = None;
    let text = String::from_utf8_lossy(output);
    for line in text.lines() {
        let line = line.trim_start().trim_start_matches('*').trim_start();
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let slot = match key.trim() {
            "pipewire.access.portal.app_id" => &mut found.portal_app_id,
            "application.id" => &mut found.app_id,
            "application.icon-name" | "application.icon_name" => &mut found.icon_name,
            "application.process.binary" => &mut found.binary,
            "client.id" => {
                client = value.trim().trim_matches('"').parse().ok();
                continue;
            }
            _ => continue,
        };
        let Some(v) = value
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
        else {
            continue;
        };
        if slot.is_none()
            && !v.is_empty()
            && v.len() <= PROP_BYTES
            && !v.chars().any(|c| c.is_control() || c == '\u{fffd}')
        {
            *slot = Some(v.to_owned());
        }
    }
    (found, client)
}

/// `wpctl get-volume`'s answer: "Volume: 0.40" or "Volume: 0.40 [MUTED]", one line.
/// Anything else is None.
pub fn parse(output: &[u8]) -> Option<Level> {
    let text = std::str::from_utf8(output).ok()?;
    let line = text.strip_suffix('\n').unwrap_or(text);
    let rest = line.strip_prefix("Volume: ")?;
    let (number, muted) = match rest.strip_suffix(" [MUTED]") {
        Some(n) => (n, true),
        None => (rest, false),
    };
    let (whole, fraction) = number.split_once('.')?;
    if whole.is_empty()
        || whole.len() > 3
        || fraction.is_empty()
        || fraction.len() > 4
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    let percent = (value * 100.0).round().clamp(0.0, 100.0) as u8;
    Some(Level { percent, muted })
}

/// wpctl's arguments for a step: `set-volume -l 1.0 <target> 5%+` (or `5%-`).
fn step_args(device: Device, by: i8) -> [String; 5] {
    let value = format!("{}%{}", by.unsigned_abs(), if by < 0 { '-' } else { '+' });
    [
        "set-volume".into(),
        "-l".into(),
        "1.0".into(),
        device.target().into(),
        value,
    ]
}

/// wpctl, run by absolute path.
pub struct WpCtl {
    program: PathBuf,
    runtime_dir: OsString,
    /// What each stream listed said about itself (read once per stream id).
    identities: std::collections::HashMap<u32, sash_ui::apps::StreamIdentity>,
}

impl WpCtl {
    /// The system's wpctl, if it is there and the session has a runtime directory.
    pub fn system() -> Option<Self> {
        let runtime_dir =
            std::env::var_os("XDG_RUNTIME_DIR").filter(|d| Path::new(d).is_absolute())?;
        Path::new(WPCTL)
            .is_file()
            .then(|| Self::with_program(PathBuf::from(WPCTL), runtime_dir))
    }

    /// Another program in wpctl's place (tests).
    pub fn with_program(program: PathBuf, runtime_dir: OsString) -> Self {
        Self {
            program,
            runtime_dir,
            identities: std::collections::HashMap::new(),
        }
    }

    /// What stream `id` says about itself: its node's properties, then its client's
    /// for what the node does not say (the portal's app id is on the client).
    fn identity(&self, id: u32) -> sash_ui::apps::StreamIdentity {
        let inspect = |id: u32| {
            self.run_capped(&["inspect", &id.to_string()], INSPECT_CAP)
                .map(|out| parse_inspect(&out))
        };
        let Some((mut found, client)) = inspect(id) else {
            return Default::default();
        };
        if let Some((more, _)) = client.filter(|c| *c != id).and_then(inspect) {
            found.portal_app_id = found.portal_app_id.or(more.portal_app_id);
            found.app_id = found.app_id.or(more.app_id);
            found.icon_name = found.icon_name.or(more.icon_name);
            found.binary = found.binary.or(more.binary);
        }
        found
    }

    /// Runs wpctl with `args`; its output if it succeeded within TIMEOUT.
    fn run(&self, args: &[&str]) -> Option<Vec<u8>> {
        self.run_capped(args, OUTPUT_CAP)
    }

    fn run_capped(&self, args: &[&str], cap: u64) -> Option<Vec<u8>> {
        let mut child = Command::new(&self.program)
            .args(args)
            .env_clear()
            .env("XDG_RUNTIME_DIR", &self.runtime_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if started.elapsed() < TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                _ => {
                    // Our own child, by its handle; then reaped.
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        }?;
        let mut out = Vec::new();
        child.stdout.take()?.take(cap).read_to_end(&mut out).ok()?;
        status.success().then_some(out)
    }
}

impl WpCtl {
    fn is_stream(&self, id: u32) -> bool {
        self.run_capped(&["status"], STATUS_CAP)
            .and_then(|out| parse_status(&out))
            .is_some_and(|e| e.streams.iter().any(|s| s.id == id))
    }
}

impl Backend for WpCtl {
    fn get(&mut self, device: Device) -> Option<Level> {
        parse(&self.run(&["get-volume", device.target()])?)
    }

    fn set_volume(&mut self, device: Device, percent: u8) -> bool {
        let value = format!("{:.2}", f64::from(percent.min(100)) / 100.0);
        self.run(&["set-volume", device.target(), &value]).is_some()
    }

    fn set_mute(&mut self, device: Device, muted: bool) -> bool {
        let value = if muted { "1" } else { "0" };
        self.run(&["set-mute", device.target(), value]).is_some()
    }

    /// wpctl's own step, limited to 100%: no read first, so presses never race.
    fn step_volume(&mut self, device: Device, by: i8) -> bool {
        let args = step_args(device, by);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.run(&args).is_some()
    }

    fn toggle_mute(&mut self, device: Device) -> bool {
        self.run(&["set-mute", device.target(), "toggle"]).is_some()
    }

    fn endpoints(&mut self) -> Option<Endpoints> {
        let mut found = parse_status(&self.run_capped(&["status"], STATUS_CAP)?)?;
        self.identities
            .retain(|id, _| found.streams.iter().any(|s| s.id == *id));
        for stream in &mut found.streams {
            if !self.identities.contains_key(&stream.id) {
                let identity = self.identity(stream.id);
                self.identities.insert(stream.id, identity);
            }
            stream.identity = self.identities[&stream.id].clone();
            stream.level = self
                .run(&["get-volume", &stream.id.to_string()])
                .and_then(|out| parse(&out));
        }
        Some(found)
    }

    /// Only a stream id `status` lists now.
    fn set_stream_volume(&mut self, id: u32, percent: u8) -> bool {
        let value = format!("{:.2}", f64::from(percent.min(100)) / 100.0);
        self.is_stream(id) && self.run(&["set-volume", &id.to_string(), &value]).is_some()
    }

    fn set_stream_mute(&mut self, id: u32, muted: bool) -> bool {
        let value = if muted { "1" } else { "0" };
        self.is_stream(id) && self.run(&["set-mute", &id.to_string(), value]).is_some()
    }

    /// Only an id `status` lists now.
    fn set_default(&mut self, id: u32) -> bool {
        let listed = self.endpoints().is_some_and(|e| {
            e.outputs
                .iter()
                .chain(&e.inputs)
                .any(|endpoint| endpoint.id == id)
        });
        listed && self.run(&["set-default", &id.to_string()]).is_some()
    }
}

#[cfg(test)]
mod tests {

    /// A key's step: wpctl's relative form, limited to 100%, on the default device.
    #[test]
    fn step_arguments() {
        assert_eq!(
            step_args(Device::Output, 5),
            ["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]
        );
        assert_eq!(
            step_args(Device::Input, -5)[3..],
            ["@DEFAULT_AUDIO_SOURCE@", "5%-"]
        );
    }
    use super::*;

    /// `wpctl inspect`: only the four properties are kept, quoted, short and clean; the
    /// media name (the song, the page) is never kept or printed.
    #[test]
    fn inspect_keeps_only_the_identity_properties() {
        const MARKER: &str = "song-title-marker-8086";
        let out = format!(
            "id 80, type PipeWire:Interface:Node\n\
             \x20   application.icon-name = \"resonance-rust\"\n\
             \x20   application.id = \"resonance-rust\"\n\
             \x20 * application.name = \"Resonance\"\n\
             \x20   application.process.binary = \"pipewire\"\n\
             \x20 * client.id = \"79\"\n\
             \x20 * media.name = \"{MARKER}\"\n\
             \x20   pipewire.access.portal.app_id = \"org.example.App\"\n\
             \x20   application.id = \"second\"\n"
        );
        let (found, client) = parse_inspect(out.as_bytes());
        assert_eq!(
            found.app_id.as_deref(),
            Some("resonance-rust"),
            "the first wins"
        );
        assert_eq!(found.icon_name.as_deref(), Some("resonance-rust"));
        assert_eq!(found.binary.as_deref(), Some("pipewire"));
        assert_eq!(found.portal_app_id.as_deref(), Some("org.example.App"));
        assert_eq!(client, Some(79));
        for v in [
            &found.app_id,
            &found.icon_name,
            &found.binary,
            &found.portal_app_id,
        ] {
            assert!(!v.as_deref().unwrap_or("").contains(MARKER));
        }
        assert!(
            !format!("{found:?}").contains("resonance"),
            "no Debug output of values"
        );
        // The other spelling of the icon key; unquoted, overlong or control values dropped.
        let long = "x".repeat(PROP_BYTES + 1);
        let out = format!(
            "  application.icon_name = \"alt\"\n  application.id = bare\n  \
             application.process.binary = \"{long}\"\n  \
             pipewire.access.portal.app_id = \"a\x07b\"\n"
        );
        let (found, client) = parse_inspect(out.as_bytes());
        assert_eq!(found.icon_name.as_deref(), Some("alt"));
        assert_eq!(
            (found.app_id, found.binary, found.portal_app_id, client),
            (None, None, None, None)
        );
        assert_eq!(
            parse_inspect(b"\xff\xfe garbage"),
            (Default::default(), None)
        );
    }

    #[test]
    fn get_volume_is_parsed_strictly() {
        assert_eq!(
            parse(b"Volume: 0.40\n"),
            Some(Level {
                percent: 40,
                muted: false
            })
        );
        assert_eq!(
            parse(b"Volume: 1.00 [MUTED]\n"),
            Some(Level {
                percent: 100,
                muted: true
            })
        );
        // Above 100% (wpctl allows 1.5) shows as 100.
        assert_eq!(parse(b"Volume: 1.50").map(|l| l.percent), Some(100));
        assert_eq!(parse(b"Volume: 0.333").map(|l| l.percent), Some(33));
        for bad in [
            &b""[..],
            b"Volume:",
            b"Volume: ",
            b"Volume: .5",
            b"Volume: 5.",
            b"Volume: -0.5",
            b"Volume: 0.40 [muted]",
            b"Volume: 0.40\nVolume: 0.50\n",
            b"Volume: 1e3.0",
            b"Volume: 9999.0",
            b"Error: no such node",
            b"Volume: 0.4\xff",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    /// A stand-in wpctl (a script) gets exactly the documented arguments and only
    /// XDG_RUNTIME_DIR; one that hangs is killed after TIMEOUT; one that is missing
    /// gives nothing. The machine's own audio is never touched.
    #[test]
    fn wpctl_runs_with_its_arguments_and_a_bare_environment() {
        let dir = std::env::temp_dir().join(format!("sash-wpctl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let script = dir.join("wpctl");
        crate::test_script::write(
            &script,
            &format!(
                "#!/bin/sh\necho \"$*|$(env | grep -v '^PWD=\\|^SHLVL=\\|^_=' | sort | tr '\\n' ' ')\" >> {}\ncase \"$1\" in get-volume) echo 'Volume: 0.25 [MUTED]';; esac\n",
                log.display()
            ),
        );
        let mut w = WpCtl::with_program(script.clone(), "/run/user/test".into());
        assert_eq!(
            w.get(Device::Output),
            Some(Level {
                percent: 25,
                muted: true
            })
        );
        assert!(w.set_volume(Device::Input, 70));
        assert!(w.set_mute(Device::Output, false));
        let lines = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = lines.lines().collect();
        assert_eq!(
            lines,
            [
                "get-volume @DEFAULT_AUDIO_SINK@|XDG_RUNTIME_DIR=/run/user/test ",
                "set-volume @DEFAULT_AUDIO_SOURCE@ 0.70|XDG_RUNTIME_DIR=/run/user/test ",
                "set-mute @DEFAULT_AUDIO_SINK@ 0|XDG_RUNTIME_DIR=/run/user/test ",
            ]
        );
        // A hung wpctl.
        let hang = dir.join("hang");
        crate::test_script::write(&hang, "#!/bin/sh\nexec sleep 30\n");
        let started = Instant::now();
        assert_eq!(
            WpCtl::with_program(hang, "/run/user/test".into()).get(Device::Output),
            None
        );
        assert!(started.elapsed() < TIMEOUT + Duration::from_secs(1));
        // Missing.
        assert_eq!(
            WpCtl::with_program(dir.join("missing"), "/x".into()).get(Device::Input),
            None
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A made-up `wpctl status` in the layout WirePlumber 0.5 prints (the client list,
    /// a name with brackets of its own, a three-digit id, a muted device, filters and
    /// streams, then the Video section, which is not read).
    const STATUS: &str = "PipeWire 'pipewire-0' [1.4.2, alex@desk, cookie:1]
 \u{2514}\u{2500} Clients:
        33. WirePlumber                         [1.4.2, alex@desk, pid:1095]

Audio
 \u{251c}\u{2500} Devices:
 \u{2502}      55. Built-in Audio                      [alsa]
 \u{2502}  
 \u{251c}\u{2500} Sinks:
 \u{2502}      34. Built-in Audio Analog Stereo (Pro) [vol: 0.30]
 \u{2502}      60. HDMI Monitor [Pro 1] Output          [vol: 0.40 MUTED]
 \u{2502}  *  120. Travel Headphones                   [vol: 0.57]
 \u{2502}  
 \u{251c}\u{2500} Sources:
 \u{2502}  *   46. Built-in Audio Analog Stereo        [vol: 1.00]
 \u{2502}  
 \u{251c}\u{2500} Filters:
 \u{2502}    - loopback-1094-18
 \u{2502}  *   75. bluez_input.00:00:00:00:00:01                [Audio/Source]
 \u{2502}  
 \u{2514}\u{2500} Streams:
        73. Music Player
             77. output_FL       > Travel Headphones:playback_FL	[active]

Video
 \u{251c}\u{2500} Devices:
 \u{2502}  
 \u{251c}\u{2500} Sinks:
 \u{2502}      99. Not Audio                          [vol: 1.00]
";

    #[test]
    fn status_gives_the_outputs_and_inputs_only() {
        let e = parse_status(STATUS.as_bytes()).expect("an Audio section");
        let plain = |list: &[Endpoint]| -> Vec<(u32, bool)> {
            list.iter().map(|x| (x.id, x.default)).collect()
        };
        assert_eq!(plain(&e.outputs), [(34, false), (60, false), (120, true)]);
        assert_eq!(plain(&e.inputs), [(46, true)]);
        let names: Vec<_> = e.outputs.iter().map(|x| x.name.clone()).collect();
        assert!(
            names
                == [
                    sash_text::ClientText::from("Built-in Audio Analog Stereo (Pro)"),
                    sash_text::ClientText::from("HDMI Monitor [Pro 1] Output"),
                    sash_text::ClientText::from("Travel Headphones"),
                ],
            "names, their own brackets kept"
        );
        assert!(!format!("{e:?}").contains("Travel"), "names never print");
        assert_eq!(parse_status(b"PipeWire\nVideo\n"), None);
        assert_eq!(parse_status(b""), None);
        // Garbage inside the section is skipped, never a panic.
        let odd = "Audio\n \u{251c}\u{2500} Sinks:\n \u{2502}  * x. y [vol: 1]\n \u{2502} 7. [vol: 1]\n \u{2502} 8. ok\n";
        assert_eq!(parse_status(odd.as_bytes()), Some(Endpoints::default()));
    }

    /// The Streams block as WirePlumber prints it (made-up names): a player with two
    /// ports to an output, a recorder (` < `, from an input) and a stream with no ports
    /// are told apart; padding, states and odd lines do not confuse it.
    #[test]
    fn status_gives_the_apps_playing_sound() {
        let status = "Audio
 \u{251c}\u{2500} Sinks:
 \u{2502}  *   40. Desk Speakers                        [vol: 0.50]
 \u{2502}  
 \u{251c}\u{2500} Filters:
 \u{2502}    - loopback-1-18
 \u{2502}  *   41. some filter                          [Audio/Source]
 \u{2502}  
 \u{2514}\u{2500} Streams:
        80. Tune Box                                        
             81. output_FL       > Desk Speakers:playback_FL\t[active]
             82. output_FR       > Desk Speakers:playback_FR\t[active]
        90. Voice Notes
             91. input_MONO      < Desk Mic:capture_MONO\t[active]
        95. Idle Thing
        x7. not a stream
             97. output_FL       > Desk Speakers:playback_FL\t[init]
       100. Film [HD] Player
            101. output_FL       > Desk Speakers:playback_FL\t[init]

Video
";
        let e = parse_status(status.as_bytes()).expect("an Audio section");
        let ids: Vec<u32> = e.streams.iter().map(|s| s.id).collect();
        assert_eq!(ids, [80, 100], "only streams that play to an output");
        assert!(e.streams[0].name == sash_text::ClientText::from("Tune Box"));
        assert!(e.streams[1].name == sash_text::ClientText::from("Film [HD] Player"));
        assert!(
            e.streams.iter().all(|s| s.level.is_none()),
            "levels are read apart"
        );
        assert!(!format!("{e:?}").contains("Tune"), "names never print");
        // At most STREAMS kept.
        let mut many = String::from("Audio\n \u{2514}\u{2500} Streams:\n");
        for n in 0..40 {
            many += &format!(
                "        {}. App\n             {}. out > Spk:p\t[active]\n",
                1000 + 2 * n,
                1001 + 2 * n
            );
        }
        assert_eq!(
            parse_status(many.as_bytes()).unwrap().streams.len(),
            STREAMS
        );
    }

    /// An app's volume and mute go only to a stream `status` lists now; each listed
    /// stream's level is read with `get-volume <id>`.
    #[test]
    fn stream_levels_are_read_and_set_by_listed_id_only() {
        let dir = std::env::temp_dir().join(format!("sash-wpctl-streams-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let script = dir.join("wpctl");
        crate::test_script::write(
            &script,
            &format!(
                "#!/bin/sh\necho \"$*\" >> {}\ncase \"$1\" in\n status) printf 'Audio\\n \\342\\224\\224\\342\\224\\200 Streams:\\n        80. Tune Box\\n             81. out > Spk:p\\t[active]\\n';;\n get-volume) echo 'Volume: 0.35';;\n inspect) if [ \"$2\" = 80 ]; then printf '  application.id = \"tune-box\"\\n  * client.id = \"79\"\\n  * media.name = \"secret\"\\n'; else printf '  pipewire.access.portal.app_id = \"org.example.Tune\"\\n  application.process.binary = \"tune\"\\n'; fi;;\nesac\n",
                log.display()
            ),
        );
        let mut w = WpCtl::with_program(script, "/run/user/test".into());
        let e = w.endpoints().expect("a list");
        assert_eq!(e.streams.len(), 1);
        assert_eq!(
            e.streams[0].level,
            Some(Level {
                percent: 35,
                muted: false
            })
        );
        // Its identity: the node's application id, then its client's portal id and
        // program; inspected once per stream id (a second read asks again for nothing).
        let id = &e.streams[0].identity;
        assert_eq!(id.app_id.as_deref(), Some("tune-box"));
        assert_eq!(id.portal_app_id.as_deref(), Some("org.example.Tune"));
        assert_eq!(id.binary.as_deref(), Some("tune"));
        assert_eq!(id.icon_name, None);
        let again = w.endpoints().expect("a list");
        assert_eq!(&again.streams[0].identity, id);
        let inspects = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("inspect"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(inspects, ["inspect 80", "inspect 79"]);
        assert!(w.set_stream_volume(80, 60));
        assert!(w.set_stream_mute(80, true));
        assert!(!w.set_stream_volume(81, 60), "a port, not a listed stream");
        assert!(!w.set_stream_mute(5, true), "not listed");
        let lines = std::fs::read_to_string(&log).unwrap();
        let sets: Vec<&str> = lines.lines().filter(|l| l.starts_with("set-")).collect();
        assert_eq!(sets, ["set-volume 80 0.60", "set-mute 80 1"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
