// SPDX-License-Identifier: Apache-2.0

//! The Terminal's window with a fixed shell in place of the user's, for sash-wm's tests of a
//! real process: /bin/sh running the script it is given, in $HOME, with the environment it is
//! started with. It writes down how long each picture took and what is drawn while nothing
//! happens, then ends. Never installed.
//!
//! measured <script file> <report file>

use std::{
    path::Path,
    time::{Duration, Instant},
};

use sash_terminal::{
    app::TerminalApp,
    shell::{Spec, environment},
};
use sash_ui::{
    Canvas,
    app::{App, Ctl, Event, Runtime, SurfaceId, TextCursor},
};

/// The example's own timer.
const TICK: u64 = u64::MAX;
/// Nothing drawn for this many seconds: the script is done, and the window idle.
const QUIET: u32 = 3;

struct Measured {
    app: TerminalApp,
    report: std::path::PathBuf,
    /// The work since the last picture.
    work: Duration,
    /// For each picture: all the work it took, and its drawing alone (microseconds).
    pictures: Vec<(u64, u64)>,
    at_last_tick: usize,
    quiet: u32,
    size: (u32, u32),
}

impl App for Measured {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        let start = Instant::now();
        self.app.draw(surface, canvas);
        let drawing = start.elapsed();
        self.size = canvas.size();
        let all = std::mem::take(&mut self.work) + drawing;
        self.pictures
            .push((all.as_micros() as u64, drawing.as_micros() as u64));
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        if let Event::Timer { tag: TICK, .. } = event {
            self.quiet = if self.pictures.len() == self.at_last_tick {
                self.quiet + 1
            } else {
                0
            };
            self.at_last_tick = self.pictures.len();
            if self.quiet >= QUIET && !self.pictures.is_empty() {
                let said = self.said();
                std::fs::write(&self.report, said).expect("the report");
                ctl.quit();
            } else {
                ctl.timer(TICK, Duration::from_secs(1));
            }
            return;
        }
        let start = Instant::now();
        self.app.event(event, ctl);
        self.work += start.elapsed();
    }

    fn raw_keys(&self, surface: SurfaceId) -> bool {
        self.app.raw_keys(surface)
    }

    fn animating(&self, surface: SurfaceId) -> bool {
        self.app.animating(surface)
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        self.app.frame(surface, now, ctl);
    }

    fn text_cursor(&self, surface: SurfaceId) -> Option<TextCursor> {
        self.app.text_cursor(surface)
    }
}

impl Measured {
    fn said(&mut self) -> String {
        let memory = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
        let memory: Vec<_> = memory
            .lines()
            .filter(|l| l.starts_with("Rss:") || l.starts_with("Pss:"))
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        let grid = self.app.engine().size();
        // The first ones start the window.
        let after: Vec<_> = self.pictures.iter().skip(5).copied().collect();
        let of = |mut v: Vec<u64>| {
            v.sort_unstable();
            let at = |p: usize| v.get(v.len().saturating_sub(1) * p / 100).copied();
            [50, 95, 99].map(|p| at(p).unwrap_or(0))
        };
        format!(
            "{}x{} px, {}x{} cells, {} pictures, all {:?} us, drawing {:?} us, idle {} s, {}\n",
            self.size.0,
            self.size.1,
            grid.columns,
            grid.lines,
            self.pictures.len(),
            of(after.iter().map(|p| p.0).collect()),
            of(after.iter().map(|p| p.1).collect()),
            QUIET,
            memory.join(", "),
        )
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [script, report] = &args[..] else {
        panic!("measured <script file> <report file>");
    };
    let home = std::env::var_os("HOME").expect("HOME");
    let spec = Spec {
        program: "/bin/sh".into(),
        args: vec![script.clone()],
        env: environment(sash_ui::apps::clean_environment(), Path::new("/bin/sh")),
        folder: home.into(),
        cores: None,
    };
    let app = Measured {
        app: TerminalApp::new(spec),
        report: report.into(),
        work: Duration::ZERO,
        pictures: Vec::new(),
        at_last_tick: 0,
        quiet: 0,
        size: (0, 0),
    };
    let start = |m: &mut Measured, ctl: &mut Ctl| {
        m.app.start(ctl);
        ctl.timer(TICK, Duration::from_secs(1));
    };
    Runtime::connect_env(app, start)
        .and_then(Runtime::run)
        .expect("the window");
}
