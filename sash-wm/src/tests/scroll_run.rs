// SPDX-License-Identifier: Apache-2.0

//! Measurement only (ignored, needs a GPU): Files, its file dialog's list and Settings
//! scrolled by a real wheel through sash-wm, a fresh app each time (nothing drawn or
//! decoded before), sash-wm drawing and blurring each frame 240 times a second. What the
//! app did for every frame and where its list was drawn go to `SASH_SCROLL_OUT`.
//! `SASH_SCROLL_HOME` is a made-up home whose Downloads has pictures to link.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use sash_files::{
    app::{FilesApp, Place},
    chooser::{ChooserApp, wire},
};
use sash_settings::app::{Page, SettingsApp};
use sash_ui::{
    Canvas,
    app::{App, Ctl, Event, Runtime, SurfaceId},
    ui::Ui,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        input::{Axis, KeyState},
        renderer::{Bind, Offscreen, damage::OutputDamageTracker, gles::GlesTexture},
    },
    input::pointer::AxisFrame,
    utils::{Physical, Size, Transform},
};

use super::{gpu::renderer, harness::Harness};
use crate::{layout::WindowId, render, trust::Role};

const OUT: (i32, i32) = (2700, 1600);
const REFRESH: Duration = Duration::from_nanos(1_000_000_000 / 240);

/// One frame of the app.
#[derive(Clone, Default)]
struct Frame {
    at: f64,
    /// Work since the last frame: events (the wheel, thumbnails), the frame step, drawing.
    event: f64,
    step: f64,
    draw: f64,
    pixels: i64,
    offset: f32,
}

type Begin<A> = (Arc<AtomicU8>, fn(&mut A));

/// The app, timed.
struct Probe<A> {
    app: A,
    key: &'static str,
    ui: fn(&A) -> &Ui,
    start: Instant,
    now: Frame,
    frames: Arc<Mutex<Vec<Frame>>>,
    /// Done to the app before its next event, once.
    begin: Option<Begin<A>>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

impl<A: App> Probe<A> {
    /// The frame drawn last is over (something else happens).
    fn close(&mut self) {
        if self.now.pixels > 0 {
            let done = std::mem::take(&mut self.now);
            self.frames.lock().unwrap().push(done);
        }
    }
}

impl<A: App> App for Probe<A> {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        let t = Instant::now();
        self.app.draw(surface, canvas);
        self.now.draw += ms(t.elapsed());
        self.now.at = ms(self.start.elapsed());
        let c = canvas.clip();
        self.now.pixels += i64::from(c.w) * i64::from(c.h);
        self.now.offset = (self.ui)(&self.app).drawn_scroll(self.key);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        self.close();
        if self
            .begin
            .as_ref()
            .is_some_and(|b| b.0.load(Ordering::SeqCst) > 0)
            && let Some((_, begin)) = self.begin.take()
        {
            begin(&mut self.app);
        }
        let t = Instant::now();
        self.app.event(event, ctl);
        self.now.event += ms(t.elapsed());
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        self.app.animating(surface)
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        self.close();
        let t = Instant::now();
        self.app.frame(surface, now, ctl);
        self.now.step += ms(t.elapsed());
    }
}

/// What sash-wm did for a frame.
struct Shown {
    at: f64,
    draw: f64,
    damaged: i64,
    blurs: u64,
}

/// The wheel: (notches, milliseconds between them).
const ROLLS: [(&str, i32, u64); 3] = [("one", 1, 0), ("roll", 10, 45), ("flick", 30, 12)];

#[allow(clippy::too_many_arguments)]
fn measure<A: App>(
    out: &mut String,
    name: &str,
    size: (i32, i32),
    role: Role,
    key: &'static str,
    ui: fn(&A) -> &Ui,
    make: impl Fn() -> A + Send + Clone + 'static,
    start: fn(&mut A, &mut Ctl),
    begin: fn(&mut A),
) {
    for (roll, notches, every) in ROLLS {
        let mut harness = Harness::new();
        harness.timeout = Duration::from_secs(60);
        harness.wait = Duration::from_micros(200);
        let state = &mut harness.server.state;
        state.trust.fake_starts = true;
        state.set_layout_area(OUT.into());
        crate::output::set_size(&harness.outputs[0], OUT.into());
        let stream = harness
            .server
            .state
            .privileged_connection_for_tests_as(role);
        let began = Instant::now();
        let go = Arc::new(AtomicU8::new(0));
        let went = go.clone();
        let frames: Arc<Mutex<Vec<Frame>>> = Arc::default();
        let kept = frames.clone();
        let make = make.clone();
        let app = std::thread::spawn(move || {
            let probe = Probe {
                app: make(),
                key,
                ui,
                start: began,
                now: Frame::default(),
                frames: kept,
                begin: Some((went.clone(), begin)),
            };
            let mut rt = Runtime::connect(stream, probe, |p, ctl| start(&mut p.app, ctl)).unwrap();
            while went.load(Ordering::SeqCst) < 2 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("app");
            }
        });
        let mut gles = renderer();
        let size_px: Size<i32, Physical> = OUT.into();
        let mut target: GlesTexture = gles.create_buffer(Fourcc::Abgr8888, OUT.into()).unwrap();
        let mut damage = OutputDamageTracker::new(size_px, 1.0, Transform::Normal);
        let shown: Arc<Mutex<Vec<Shown>>> = Arc::default();
        let mut next = Instant::now();
        // One refresh: what came since the last is drawn and shown at its slot.
        let mut run = |h: &mut Harness, until: Duration| {
            let end = Instant::now() + until;
            while Instant::now() < end {
                h.presenting = false;
                while Instant::now() < next {
                    h.step();
                }
                next += REFRESH;
                h.presenting = true;
                let before = h.frames;
                h.wait = Duration::ZERO;
                h.step();
                h.wait = Duration::from_micros(200);
                if h.frames == before {
                    continue;
                }
                let passes = h.server.state.blur.borrow().passes;
                let t = Instant::now();
                let elements = render::output_elements(&h.server.state, &mut gles, 1.0);
                let mut fb = gles.bind(&mut target).expect("bind");
                let result = damage
                    .render_output(
                        &mut gles,
                        &mut fb,
                        1,
                        &elements,
                        render::clear_color(&h.server.state),
                    )
                    .expect("render");
                result.sync.wait().expect("GPU");
                let damaged = result.damage.map_or(0, |d| {
                    d.iter()
                        .map(|r| i64::from(r.size.w) * i64::from(r.size.h))
                        .sum()
                });
                shown.lock().unwrap().push(Shown {
                    at: ms(began.elapsed()),
                    draw: ms(t.elapsed()),
                    damaged,
                    blurs: h.server.state.blur.borrow().passes - passes,
                });
            }
        };
        run(&mut harness, Duration::from_millis(700));
        {
            use super::harness::keys::{ALT, F};
            harness.key(ALT, KeyState::Pressed);
            harness.key(F, KeyState::Pressed);
            harness.key(F, KeyState::Released);
            harness.key(ALT, KeyState::Released);
            let rect = crate::layout::Rect::new(40, 40, size.0, size.1);
            let state = &mut harness.server.state;
            state.windows.layout.set_floating_rect(WindowId(1), rect);
            state.focus_window(WindowId(1));
            state.arrange();
        }
        run(&mut harness, Duration::from_millis(500));
        go.store(1, Ordering::SeqCst);
        let middle = (
            40.0 + f64::from(size.0) * 0.6,
            40.0 + f64::from(size.1) * 0.6,
        );
        harness.pointer_to(middle.0, middle.1);
        run(&mut harness, Duration::from_millis(1800));
        shown.lock().unwrap().clear();
        let zero = ms(began.elapsed());
        for _ in 0..notches {
            harness.server.state.pointer_axis(
                AxisFrame::new(0)
                    .value(Axis::Vertical, 15.0)
                    .v120(Axis::Vertical, 120),
            );
            harness.server.flush();
            run(&mut harness, Duration::from_millis(every));
        }
        let rolled = ms(began.elapsed()) - zero;
        run(&mut harness, Duration::from_millis(700));
        go.store(2, Ordering::SeqCst);
        harness.run_until("the app to end", |_| app.is_finished());
        app.join().expect("the app");
        let mut frames = std::mem::take(&mut *frames.lock().unwrap());
        frames.retain(|f| f.at >= zero);
        report(
            out,
            &format!("{name} {}x{} {roll}", size.0, size.1),
            zero,
            rolled,
            &frames,
            &shown.lock().unwrap(),
        );
    }
}

fn q(values: &mut [f64], p: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values
        .get(((values.len().max(1) - 1) as f64 * p) as usize)
        .copied()
        .unwrap_or(0.0)
}

fn report(out: &mut String, name: &str, zero: f64, rolled: f64, frames: &[Frame], shown: &[Shown]) {
    let _ = writeln!(out, "## {name}");
    let moving: Vec<&Frame> = {
        let last = frames
            .windows(2)
            .rposition(|w| w[0].offset != w[1].offset)
            .map_or(0, |i| i + 1);
        frames.iter().take(last + 1).collect()
    };
    let mut work: Vec<f64> = moving.iter().map(|f| f.event + f.step + f.draw).collect();
    let mut gaps: Vec<f64> = moving.windows(2).map(|w| w[1].at - w[0].at).collect();
    let mut steps: Vec<f64> = moving
        .windows(2)
        .map(|w| f64::from((w[1].offset - w[0].offset).abs()))
        .collect();
    let mut wm: Vec<f64> = shown.iter().map(|s| s.draw).collect();
    let late = gaps.iter().filter(|g| **g > 6.3).count();
    let sum: f64 = moving.iter().map(|f| f.event + f.step + f.draw).sum();
    let _ = writeln!(
        out,
        "SUM {name} | first {:.1} ms | {} frames, {} moving, {late} late | gap p50 {:.1} p95 {:.1} max {:.1} | \
         work p50 {:.2} p95 {:.2} max {:.2} total {sum:.0} | event max {:.2} step max {:.2} draw max {:.2} | \
         px a frame {:.2} M | step px max {:.0} | wm p50 {:.2} p95 {:.2} max {:.2}, {:.2} M px, {:.1} blurs a frame",
        moving.first().map_or(0.0, |f| f.at - zero),
        frames.len(),
        moving.len(),
        q(&mut gaps, 0.5),
        q(&mut gaps, 0.95),
        q(&mut gaps, 1.0),
        q(&mut work, 0.5),
        q(&mut work, 0.95),
        q(&mut work, 1.0),
        moving.iter().map(|f| f.event).fold(0.0, f64::max),
        moving.iter().map(|f| f.step).fold(0.0, f64::max),
        moving.iter().map(|f| f.draw).fold(0.0, f64::max),
        moving.iter().map(|f| f.pixels).sum::<i64>() as f64 / moving.len().max(1) as f64 / 1e6,
        q(&mut steps, 1.0),
        q(&mut wm, 0.5),
        q(&mut wm, 0.95),
        q(&mut wm, 1.0),
        shown.iter().map(|s| s.damaged).sum::<i64>() as f64 / shown.len().max(1) as f64 / 1e6,
        shown.iter().map(|s| s.blurs).sum::<u64>() as f64 / shown.len().max(1) as f64,
    );
    let _ = writeln!(
        out,
        "(rolled {rolled:.0} ms) at, offset, event, step, draw, Mpx"
    );
    for f in frames {
        let _ = writeln!(
            out,
            "{:7.1} {:8.1} {:6.2} {:6.2} {:6.2} {:5.2}",
            f.at - zero,
            f.offset,
            f.event,
            f.step,
            f.draw,
            f.pixels as f64 / 1e6
        );
    }
    for s in shown {
        let _ = writeln!(
            out,
            "WM {:7.1} {:6.2} {:5.2} {}",
            s.at - zero,
            s.draw,
            s.damaged as f64 / 1e6,
            s.blurs
        );
    }
}

/// A made-up folder of `n` items like a real Downloads, its pictures linked from `from`.
fn folder(from: &Path, root: &Path, n: usize) -> PathBuf {
    let dir = root.join(format!("Downloads {n}"));
    if dir.is_dir() {
        return dir;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let mut pictures: Vec<PathBuf> = std::fs::read_dir(from)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    pictures.sort();
    for i in 0..n {
        let kinds = [
            "pdf", "", "txt", "", "zip", "", "odt", "", "deb", "", "mp4", "",
        ];
        match kinds[i % kinds.len()] {
            "" => {
                let p = &pictures[i / 2 % pictures.len()];
                let ext = p.extension().unwrap().to_string_lossy();
                std::fs::hard_link(
                    p,
                    dir.join(format!("{:03} holiday {i}.{ext}", i * 7 % 1000)),
                )
                .unwrap();
            }
            ext => std::fs::write(
                dir.join(format!("{:03} Made up report {i}.{ext}", i * 7 % 1000)),
                b"made up",
            )
            .unwrap(),
        }
        if i % 25 == 0 {
            std::fs::create_dir_all(dir.join(format!("Folder {i}"))).unwrap();
        }
    }
    dir
}

#[test]
#[ignore = "a measurement; needs a GPU"]
fn files_scrolls_like_settings() {
    let home = PathBuf::from(std::env::var_os("SASH_SCROLL_HOME").expect("SASH_SCROLL_HOME"));
    let to = std::env::var_os("SASH_SCROLL_OUT").expect("SASH_SCROLL_OUT");
    let only = std::env::var("SASH_SCROLL_ONLY").unwrap_or_default();
    let mut out = String::new();
    for size in [(900, 600), (1400, 900), (2560, 1440)] {
        measure(
            &mut out,
            "Settings",
            size,
            Role::Settings,
            "settings.page",
            |a: &SettingsApp| &a.ui,
            SettingsApp::default,
            |a, ctl| a.start(ctl),
            |a| a.open_for_tests(Page::Keyboard),
        );
        for n in [20, 200, 1000] {
            let dir = folder(&home.join("Downloads"), &home, n);
            for grid in [true, false] {
                let name = format!("Files {} {n}", if grid { "grid" } else { "list" });
                if !name.contains(&only) {
                    continue;
                }
                let (home, dir) = (home.clone(), dir.clone());
                measure(
                    &mut out,
                    &name,
                    size,
                    Role::Files,
                    "files.items",
                    |a: &FilesApp| &a.ui,
                    move || {
                        let mut a =
                            FilesApp::new(Some(home.clone()), Place::Folder(dir.clone()), None)
                                .with_mime(sash_files::mime::Mime::system())
                                .with_drives(
                                    Box::new(sash_files::drives::NoDrives),
                                    sash_files::drives::POLL,
                                );
                        a.remembered.grid = grid;
                        a
                    },
                    |a, ctl| {
                        a.launch = false;
                        a.start(ctl);
                    },
                    |_| {},
                );
            }
        }
        let (dir, h) = (folder(&home.join("Downloads"), &home, 200), home.clone());
        if "Dialog list 200".contains(&only) {
            measure(
                &mut out,
                "Dialog list 200",
                size,
                Role::FileChooser,
                "chooser.items",
                |a: &ChooserApp| &a.ui,
                move || {
                    let ask = wire::Ask {
                        title: "Open a file".into(),
                        current_folder: Some(dir.as_os_str().as_encoded_bytes().to_vec()),
                        ..wire::Ask::default()
                    };
                    ChooserApp::new(ask, Some(h.clone()), None)
                        .with_mime(sash_files::mime::Mime::system())
                },
                |a, ctl| a.start(ctl),
                |_| {},
            );
        }
        std::fs::write(&to, &out).unwrap();
    }
    for line in out.lines().filter(|l| l.starts_with("SUM")) {
        eprintln!("{line}");
    }
}
