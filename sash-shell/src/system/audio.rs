// SPDX-License-Identifier: Apache-2.0

//! Volume and the microphone (docs/dbus-investigation.md: PipeWire is not on D-Bus):
//! WirePlumber's `/usr/bin/wpctl`, by absolute path, no shell, with only
//! XDG_RUNTIME_DIR in its environment (where the PipeWire socket is). Run:
//! `get-volume`, `set-volume` and `set-mute` on the two default targets, and for
//! choosing the default device (docs/settings-investigation.md, S1) `status` (its
//! "Audio" section only: the outputs and inputs with their ids, names and which is the
//! default) and `set-default` with an id from it. Device names are client text, never
//! logged; nothing else of `status` (programs, the user and host in its first line) is
//! kept. `inspect` is never run. The output is parsed strictly and read up to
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

/// The outputs and the inputs, in wpctl's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Endpoints {
    pub outputs: Vec<Endpoint>,
    pub inputs: Vec<Endpoint>,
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
    /// The devices to choose from (None: not known).
    fn endpoints(&mut self) -> Option<Endpoints> {
        None
    }
    /// Makes the device with this id the default of its direction.
    fn set_default(&mut self, _id: u32) -> bool {
        false
    }
}

/// The "Audio" section of `wpctl status`: its "Sinks" (outputs) and "Sources"
/// (inputs). An entry is `[box] [*] <id>. <name> [vol: <v>[ MUTED]]`; the name may hold
/// brackets of its own, so only the last ` [vol:` ends it. Nothing outside the section
/// is read. None when there is no Audio section.
pub fn parse_status(output: &[u8]) -> Option<Endpoints> {
    let text = String::from_utf8_lossy(output);
    let mut lines = text.lines();
    lines.find(|l| l.trim_end() == "Audio")?;
    let mut found = Endpoints::default();
    let mut into: Option<Device> = None;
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
    Some(found)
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

/// wpctl, run by absolute path.
pub struct WpCtl {
    program: PathBuf,
    runtime_dir: OsString,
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
        }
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

    fn endpoints(&mut self) -> Option<Endpoints> {
        parse_status(&self.run_capped(&["status"], STATUS_CAP)?)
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
    use super::*;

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
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("sash-wpctl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let script = dir.join("wpctl");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$*|$(env | grep -v '^PWD=\\|^SHLVL=\\|^_=' | sort | tr '\\n' ' ')\" >> {}\ncase \"$1\" in get-volume) echo 'Volume: 0.25 [MUTED]';; esac\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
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
        std::fs::write(&hang, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o700)).unwrap();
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
}
