// SPDX-License-Identifier: Apache-2.0

//! Graphics cards: what their drivers say in /sys (amdgpu: how busy, video memory,
//! temperature, power), and for NVIDIA's driver, which says nothing there, what
//! /usr/bin/nvidia-smi says (by absolute path, on a thread of its own, a clean
//! environment, like the shell runs wpctl). Intel's i915 and xe say nothing a user can
//! read without privileges: "Unavailable".

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::{
    proc::parse_number,
    system::{Gpu, Vendor, read},
};

/// nvidia-smi, by absolute path only.
pub const NVIDIA_SMI: &str = "/usr/bin/nvidia-smi";
/// How often nvidia-smi is asked, while the window wants it.
pub const NVIDIA_EVERY: Duration = Duration::from_secs(2);
/// At most this long for an answer; then it is killed (the pid it was started with).
const NVIDIA_TIMEOUT: Duration = Duration::from_secs(3);
/// At most this much of its output is read.
const NVIDIA_OUTPUT: usize = 16 * 1024;

/// The cards in /sys/class/drm ("card0", "card1"; not their connectors).
pub fn cards(sys: &Path) -> Vec<Gpu> {
    let Ok(dir) = std::fs::read_dir(sys.join("class/drm")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| {
            n.strip_prefix("card")
                .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
        })
        .collect();
    names.sort();
    let class = sys.join("class/drm");
    names
        .into_iter()
        .map(|card| {
            let dev = class.join(&card).join("device");
            let num = |f: &str| read(&dev.join(f)).and_then(|t| parse_number(&t));
            let vendor = match read(&dev.join("vendor"))
                .map(|t| String::from_utf8_lossy(&t).trim().to_owned())
                .as_deref()
            {
                Some("0x1002") => Vendor::Amd,
                Some("0x8086") => Vendor::Intel,
                Some("0x10de") => Vendor::Nvidia,
                _ => Vendor::Other,
            };
            let hwmon = first_hwmon(&dev);
            let hw = |f: &str| {
                hwmon
                    .as_ref()
                    .and_then(|h| read(&h.join(f)))
                    .and_then(|t| parse_number(&t))
            };
            let screens = std::fs::read_dir(&class)
                .map(|d| {
                    d.flatten()
                        .filter(|e| {
                            let n = e.file_name().to_string_lossy().into_owned();
                            n.starts_with(&format!("{card}-"))
                                && read(&e.path().join("status"))
                                    .is_some_and(|s| s.starts_with(b"connected"))
                        })
                        .count()
                })
                .unwrap_or(0);
            let bus = std::fs::canonicalize(&dev)
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            Gpu {
                busy: num("gpu_busy_percent").map(|v| v.min(100) as f64),
                memory_used: num("mem_info_vram_used"),
                memory_total: num("mem_info_vram_total"),
                temperature: hw("temp1_input").map(|t| t as f64 / 1000.0),
                power: hw("power1_average")
                    .or_else(|| hw("power1_input"))
                    .map(|p| p as f64 / 1e6),
                screens,
                bus,
                card,
                vendor,
            }
        })
        .collect()
}

fn first_hwmon(dev: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dev.join("hwmon"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .next()
}

/// One card as nvidia-smi reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct NvidiaCard {
    /// The PCI address in sysfs's form ("0000:01:00.0").
    pub bus: String,
    pub busy: Option<f64>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub temperature: Option<f64>,
    pub power: Option<f64>,
}

/// nvidia-smi's CSV (`--query-gpu=pci.bus_id,utilization.gpu,memory.used,memory.total,
/// temperature.gpu,power.draw --format=csv,noheader,nounits`): one line per card,
/// memory in MiB, "[N/A]" where it does not know.
pub fn parse_nvidia(text: &[u8]) -> Vec<NvidiaCard> {
    let Ok(text) = std::str::from_utf8(text) else {
        return Vec::new();
    };
    text.lines()
        .take(16)
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            if f.len() < 6 {
                return None;
            }
            let num = |i: usize| {
                f[i].parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
            };
            // "00000000:01:00.0" -> "0000:01:00.0" (sysfs's domain is 4 digits).
            let raw = f[0].to_ascii_lowercase();
            let bus = match raw.split_once(':') {
                Some((domain, rest)) if domain.len() > 4 => {
                    format!("{}:{rest}", &domain[domain.len() - 4..])
                }
                _ => raw,
            };
            if bus.len() > 32 {
                return None;
            }
            Some(NvidiaCard {
                bus,
                busy: num(1).map(|v| v.min(100.0)),
                memory_used: num(2).map(|m| (m * 1024.0 * 1024.0) as u64),
                memory_total: num(3).map(|m| (m * 1024.0 * 1024.0) as u64),
                temperature: num(4),
                power: num(5),
            })
        })
        .collect()
}

/// Fills NVIDIA cards with what nvidia-smi said.
pub fn merge(gpus: &mut [Gpu], nvidia: &[NvidiaCard]) {
    for g in gpus.iter_mut().filter(|g| g.vendor == Vendor::Nvidia) {
        let Some(n) = nvidia.iter().find(|n| {
            g.bus
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(&n.bus))
        }) else {
            continue;
        };
        g.busy = g.busy.or(n.busy);
        g.memory_used = g.memory_used.or(n.memory_used);
        g.memory_total = g.memory_total.or(n.memory_total);
        g.temperature = g.temperature.or(n.temperature);
        g.power = g.power.or(n.power);
    }
}

/// A thread asking nvidia-smi every `NVIDIA_EVERY` while `wanted` is set; the last
/// answer is kept for the window, which is woken with each.
pub struct Nvidia {
    pub last: Arc<Mutex<Vec<NvidiaCard>>>,
    wanted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Nvidia {
    /// None when nvidia-smi is not installed.
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        if !Path::new(NVIDIA_SMI).is_file() {
            return None;
        }
        let last = Arc::new(Mutex::new(Vec::new()));
        let wanted = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let (l, w, s) = (last.clone(), wanted.clone(), stop.clone());
        std::thread::Builder::new()
            .name("nvidia-smi".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    if w.load(Ordering::Relaxed)
                        && let Some(out) = run_nvidia_smi()
                    {
                        if let Ok(mut last) = l.lock() {
                            *last = parse_nvidia(&out);
                        }
                        wake();
                    }
                    std::thread::sleep(NVIDIA_EVERY);
                }
            })
            .ok()?;
        Some(Self { last, wanted, stop })
    }

    /// Whether the window wants answers (it is shown).
    pub fn want(&self, on: bool) {
        self.wanted.store(on, Ordering::Relaxed);
    }

    pub fn cards(&self) -> Vec<NvidiaCard> {
        self.last.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run_nvidia_smi() -> Option<Vec<u8>> {
    use std::{io::Read, process::Stdio};
    let mut child = std::process::Command::new(NVIDIA_SMI)
        .args([
            "--query-gpu=pci.bus_id,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = (&mut stdout)
            .take(NVIDIA_OUTPUT as u64)
            .read_to_end(&mut out);
        out
    });
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < NVIDIA_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                // Only the child this thread started.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_smi_csv() {
        let cards = parse_nvidia(
            b"00000000:01:00.0, 20, 1604, 12282, 44, 13.23\n00000000:02:00.0, [N/A], [N/A], 8192, [N/A], [N/A]\nbad line\n",
        );
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].bus, "0000:01:00.0");
        assert_eq!(cards[0].busy, Some(20.0));
        assert_eq!(cards[0].memory_used, Some(1604 * 1024 * 1024));
        assert_eq!(cards[0].temperature, Some(44.0));
        assert_eq!(cards[1].busy, None, "[N/A] is unknown");
        assert_eq!(cards[1].memory_total, Some(8192 * 1024 * 1024));
        assert!(parse_nvidia(&[0xff; 64]).is_empty());
    }

    /// A fake /sys: an AMD card that reports, an Intel one that does not, and an
    /// NVIDIA one filled from nvidia-smi.
    #[test]
    fn cards_from_sysfs_and_nvidia_smi() {
        let root = std::env::temp_dir().join(format!("sash-monitor-gpu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let card = |n: &str, vendor: &str, files: &[(&str, &str)]| {
            let dev = root.join("devices").join(format!("0000:0{n}:00.0"));
            std::fs::create_dir_all(&dev).unwrap();
            std::fs::write(dev.join("vendor"), vendor).unwrap();
            for (f, v) in files {
                let p = dev.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, v).unwrap();
            }
            let c = root.join("class/drm").join(format!("card{n}"));
            std::fs::create_dir_all(&c).unwrap();
            std::os::unix::fs::symlink(&dev, c.join("device")).unwrap();
        };
        card(
            "1",
            "0x1002\n",
            &[
                ("gpu_busy_percent", "8\n"),
                ("mem_info_vram_used", "2000000000\n"),
                ("mem_info_vram_total", "12000000000\n"),
                ("hwmon/hwmon3/temp1_input", "47000\n"),
                ("hwmon/hwmon3/power1_average", "38000000\n"),
            ],
        );
        card("2", "0x8086\n", &[]);
        card("3", "0x10de\n", &[]);
        let connector = root.join("class/drm/card1-DP-1");
        std::fs::create_dir_all(&connector).unwrap();
        std::fs::write(connector.join("status"), "connected\n").unwrap();
        let mut gpus = cards(&root);
        assert_eq!(gpus.len(), 3, "connectors are not cards");
        assert_eq!(gpus[0].vendor, Vendor::Amd);
        assert_eq!(gpus[0].busy, Some(8.0));
        assert_eq!(gpus[0].memory_total, Some(12_000_000_000));
        assert_eq!(gpus[0].temperature, Some(47.0));
        assert_eq!(gpus[0].power, Some(38.0));
        assert_eq!(gpus[0].screens, 1);
        assert_eq!(gpus[1].vendor, Vendor::Intel);
        assert_eq!(gpus[1].busy, None, "Intel says nothing: unavailable");
        assert_eq!(gpus[2].busy, None);
        merge(
            &mut gpus,
            &parse_nvidia(b"00000000:03:00.0, 55, 100, 200, 60, 70.5\n"),
        );
        assert_eq!(gpus[2].busy, Some(55.0));
        assert_eq!(gpus[2].power, Some(70.5));
        assert_eq!(gpus[1].busy, None, "only NVIDIA cards are filled");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
