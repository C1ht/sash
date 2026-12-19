// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the screenshot keys (crate::screenshot) and the screenshot tool
//! (crate::screenshot_tool; owner, 2026-12-19, mockup 56): Print's frozen picture opens
//! the tool; Shift+Print's and Alt+Print's are kept at once. A picture is saved and
//! copied on a worker (the PNG takes a while at 5120 x 1440); then the clipboard gets
//! it (sash_shell_v1's set_screenshot_selection: no keyboard needed) and the card shows
//! it with Open, Show in Files and Delete. A delayed capture counts down in the bar's
//! place, then asks sash-wm again (take_screenshot, take_window_screenshot) with an id
//! of the shell's own. Nothing of it stays or starts while the session is locked.
//! Pictures and paths are never logged.

use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use sash_ui::{
    Canvas, Edges, Input, Keyboard, Layer, PanelSpec, Pointer, Rect, View,
    app::{Ctl, OutputId, Screenshot, ScreenshotKind, SurfaceId, Transfer},
};

use super::Shell;
use crate::{
    notifications::{Note, NoteIcon, Urgency},
    screenshot::{self, Outcome, Selector},
    screenshot_tool::{
        self, Capture, Card, CardAction, CardPicture, CardState, Countdown, DockPlace, Remembered,
        Tool,
    },
};

/// A saved picture came back from the worker.
pub(super) const SCREENSHOT_WAKE: u64 = 40;
/// A second of the countdown went by.
pub(super) const COUNTDOWN_TIMER: u64 = 46;
/// The card's time is up.
pub(super) const CARD_TIMER: u64 = 47;
/// The tool's own take_screenshot ids start here (the portal's count up from 1).
const OWN_SHOTS: u32 = 0x8000_0000;
/// A timer firing this early still counts (timers are not exact).
const EARLY: Duration = Duration::from_millis(50);
/// The countdown's step.
const SECOND: Duration = Duration::from_secs(1);
/// The card's small copy of the picture, at most this big (3x its largest slot).
const CARD_COPY: (u32, u32) = (
    3 * screenshot_tool::CARD_PICTURE_MAX as u32,
    3 * screenshot_tool::CARD_PICTURE_HEIGHT as u32,
);
/// Notification ids of the shell's own notes start here (the server's never get this
/// high in a session: they count up from 1).
const OWN_NOTES: u32 = 0xF000_0000;

/// Who asked for the picture the selector shows (the keys use the screenshot tool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    /// The Screenshot portal's request with this id (crate::portal).
    Portal(u32),
}

pub(super) struct SelectorSurface {
    pub surface: SurfaceId,
    pub selector: Selector,
    pub purpose: Purpose,
}

/// What the worker did with a picture.
pub(super) struct Kept {
    pub png: Option<Vec<u8>>,
    pub path: Option<PathBuf>,
    pub thumbnail: (u32, u32, Vec<u8>),
    /// The card's small copy, and the picture's own size.
    pub card: (u32, u32, Vec<u8>),
    pub size: (u32, u32),
    /// Whether it goes on the clipboard (the tool's option).
    pub copy: bool,
}

pub(super) struct ToolSurface {
    pub surface: SurfaceId,
    pub tool: Tool,
    /// The monitor whose frozen picture it shows (None: the only one).
    pub output: Option<OutputId>,
}

pub(super) struct CountdownSurface {
    pub surface: SurfaceId,
    pub countdown: Countdown,
    /// What it takes at 0, and of which monitor.
    pub capture: Capture,
    pub output: Option<OutputId>,
    /// When the next second is up (a timer firing before it is an older one).
    pub next: Instant,
}

pub(super) struct CardSurface {
    pub surface: SurfaceId,
    pub card: Card,
    /// The file it shows (None: not saved).
    pub path: Option<PathBuf>,
    /// Where Delete put it, for Undo.
    pub trashed: Option<sash_files::ops::Trashed>,
    /// Under the pointer: it stays.
    pub hovered: bool,
    /// When it goes (a timer firing before it is an older one; None while hovered).
    pub until: Option<Instant>,
}

/// What one of the tool's own requests to sash-wm is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OwnShot {
    /// The whole screen, cut to this area (picture pixels).
    Area(Rect),
    Whole,
}

/// Print's frozen pictures of the monitors other than the primary waiting for the
/// primary's (they may come first), at most this many.
const EXTRA_PICTURES: usize = 16;

pub(super) struct Shots {
    /// The Screenshots folder (main.rs: the user's; tests: theirs; None: not saved).
    pub folder: Option<PathBuf>,
    pub selector: Option<SelectorSurface>,
    done_tx: Sender<Kept>,
    done_rx: Receiver<Kept>,
    /// The shell's own notes: the file each opens.
    pub notes: HashMap<u32, Option<PathBuf>>,
    next_note: u32,
    /// Pictures saved (tests).
    pub saved: Vec<PathBuf>,
    /// The screenshot tool, one per monitor (multi-monitor M1.8b; the first over the
    /// primary), the one in use (the pointer's: it has the bar and the keyboard), its
    /// countdown and its card.
    pub tools: Vec<ToolSurface>,
    pub lead: usize,
    /// Print's pictures of the other monitors that came before the primary's.
    extra: Vec<(OutputId, Screenshot)>,
    pub countdown: Option<CountdownSurface>,
    pub card: Option<CardSurface>,
    /// What the tool keeps between openings (the session only).
    pub remembered: Remembered,
    /// The tool's own requests waiting for sash-wm.
    own: HashMap<u32, OwnShot>,
    next_own: u32,
    /// The Trash, for the card's Delete (main.rs; tests: theirs; None: Delete hidden
    /// behind a failure note).
    pub trash: Option<sash_files::ops::Roots>,
}

impl Default for Shots {
    fn default() -> Self {
        let (done_tx, done_rx) = mpsc::channel();
        Self {
            folder: None,
            selector: None,
            done_tx,
            done_rx,
            notes: HashMap::new(),
            next_note: OWN_NOTES,
            saved: Vec::new(),
            tools: Vec::new(),
            lead: 0,
            extra: Vec::new(),
            countdown: None,
            card: None,
            remembered: Remembered::default(),
            own: HashMap::new(),
            next_own: OWN_SHOTS,
            trash: None,
        }
    }
}

/// The selector's surface: the whole output, above everything, with the keyboard.
fn selector_spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "screenshot".into(),
        keyboard: Keyboard::Exclusive,
        output: None,
    }
}

impl Shell {
    /// Where screenshots are saved (main.rs only passes the user's folder).
    pub fn with_screenshots(mut self, folder: Option<PathBuf>) -> Self {
        self.shots.folder = folder;
        self
    }

    /// The Trash the card's Delete uses (main.rs only passes the user's).
    pub fn with_screenshot_trash(mut self, trash: Option<sash_files::ops::Roots>) -> Self {
        self.shots.trash = trash;
        self
    }

    /// The screenshot tool's surface while it is open (the one in use: with several
    /// monitors, the pointer's).
    pub fn screenshot_tool(&self) -> Option<SurfaceId> {
        self.shots.tools.get(self.shots.lead).map(|t| t.surface)
    }

    /// The tool itself (the one in use; tests).
    pub fn screenshot_tool_state(&self) -> Option<&Tool> {
        self.shots.tools.get(self.shots.lead).map(|t| &t.tool)
    }

    /// Every monitor's tool: its surface and whether it is the one in use (tests).
    pub fn screenshot_tools(&self) -> Vec<(SurfaceId, bool)> {
        self.shots
            .tools
            .iter()
            .enumerate()
            .map(|(k, t)| (t.surface, k == self.shots.lead))
            .collect()
    }

    /// The countdown's surface and seconds left while it counts.
    pub fn screenshot_countdown(&self) -> Option<(SurfaceId, u32)> {
        self.shots
            .countdown
            .as_ref()
            .map(|c| (c.surface, c.countdown.left()))
    }

    /// The card's surface and state while it shows.
    pub fn screenshot_card(&self) -> Option<(SurfaceId, CardState)> {
        self.shots
            .card
            .as_ref()
            .map(|c| (c.surface, c.card.state()))
    }

    /// The screenshots saved so far (tests).
    pub fn screenshots_saved(&self) -> &[PathBuf] {
        &self.shots.saved
    }

    /// The selector's surface while it is open.
    pub fn screenshot_selector(&self) -> Option<SurfaceId> {
        self.shots.selector.as_ref().map(|s| s.surface)
    }

    /// A picture from sash-wm.
    pub(super) fn screenshot_arrived(&mut self, shot: Screenshot, ctl: &mut Ctl) {
        if shot.id >= OWN_SHOTS {
            self.own_picture(shot, ctl);
            return;
        }
        if shot.id != 0 {
            self.portal_picture(shot, ctl);
            return;
        }
        // A key pressed while choosing or counting: its picture would show the tool.
        if self.shots.selector.is_some()
            || !self.shots.tools.is_empty()
            || self.shots.countdown.is_some()
            || self.lock.phase != super::lock::LockPhase::Unlocked
        {
            return;
        }
        match shot.kind {
            ScreenshotKind::Region => self.open_tool(shot, ctl),
            ScreenshotKind::Screen | ScreenshotKind::Window => {
                let copy = self.shots.remembered.copy;
                self.keep_screenshot(shot.pixels, shot.width, shot.height, copy, ctl)
            }
        }
    }

    /// A take_screenshot sash-wm could not serve: one of the tool's says so in a note;
    /// else the portal's.
    pub(super) fn screenshot_failed(&mut self, id: u32, ctl: &mut Ctl) {
        if id >= OWN_SHOTS {
            if self.shots.own.remove(&id).is_some() {
                self.screenshot_note(
                    "Screenshot failed",
                    "The picture could not be made",
                    None,
                    (0, 0, Vec::new()),
                    ctl,
                );
            }
            return;
        }
        self.portal_failed(id);
    }

    /// Where the dock is, for the tool's bar and the countdown.
    fn dock_place(&self) -> DockPlace {
        DockPlace {
            side: self.dock().side,
            zone: if self.dock_autohide {
                0
            } else {
                self.dock().zone()
            },
        }
    }

    /// Print's picture: the tool over it, in the mode used last, with the last area;
    /// with several monitors, over every monitor's frozen picture (the others come on
    /// their own objects, before or after), the pointer's in use.
    fn open_tool(&mut self, shot: Screenshot, ctl: &mut Ctl) {
        // The last card would only wait under the tool.
        self.close_card(ctl);
        let primary = self.primary_output();
        self.add_tool(primary, shot, ctl);
        for (output, shot) in std::mem::take(&mut self.shots.extra) {
            self.add_tool(Some(output), shot, ctl);
        }
    }

    /// One monitor's tool (the first is the primary's; the active monitor's leads).
    fn add_tool(&mut self, output: Option<OutputId>, shot: Screenshot, ctl: &mut Ctl) {
        if output.is_some() && self.shots.tools.iter().any(|t| t.output == output) {
            return;
        }
        let dock = self.dock_place();
        let first = self.shots.tools.is_empty();
        // The remembered area is the primary's (it was drawn there or kept there).
        let remembered = if first {
            self.shots.remembered
        } else {
            Remembered {
                area: None,
                ..self.shots.remembered
            }
        };
        let mut tool = Tool::new(self.theme, shot, remembered, dock);
        tool.set_blur(self.glass() && ctl.has_blur());
        let active = self.outputs.iter().find(|o| o.active).map(|o| o.id);
        let leads = first || (output.is_some() && output == active);
        if !leads {
            tool.set_lead(false);
        }
        let mut spec = screenshot_tool::tool_spec();
        spec.output = output;
        let surface = ctl.create_layer(spec);
        self.shots.tools.push(ToolSurface {
            surface,
            tool,
            output,
        });
        if leads && !first {
            self.set_lead(self.shots.tools.len() - 1, ctl);
        }
    }

    /// Print's picture of a monitor other than the primary, or one of the tool's own
    /// pictures of it.
    pub(super) fn output_screenshot_arrived(
        &mut self,
        output: OutputId,
        shot: Screenshot,
        ctl: &mut Ctl,
    ) {
        if shot.id >= OWN_SHOTS {
            self.own_picture(shot, ctl);
            return;
        }
        if shot.id == 0 && shot.kind != ScreenshotKind::Region {
            // Shift+Print of the active monitor, or Alt+Print of a window on it, when
            // that is not the primary: kept at once, as the primary's.
            self.screenshot_arrived(shot, ctl);
            return;
        }
        if shot.id != 0
            || self.shots.selector.is_some()
            || self.shots.countdown.is_some()
            || self.lock.phase != super::lock::LockPhase::Unlocked
            || Some(output) == self.primary_output()
        {
            return;
        }
        if self.shots.tools.is_empty() {
            self.shots.extra.retain(|(o, _)| *o != output);
            if self.shots.extra.len() < EXTRA_PICTURES {
                self.shots.extra.push((output, shot));
            }
        } else {
            self.add_tool(Some(output), shot, ctl);
        }
    }

    /// Tool `k` becomes the one in use: it takes the bar, the options and the keyboard's
    /// input; the one before goes dark.
    fn set_lead(&mut self, k: usize, ctl: &mut Ctl) {
        let old = self.shots.lead;
        if k == old || k >= self.shots.tools.len() {
            return;
        }
        let options = self.shots.tools.get(old).map(|t| t.tool.remembered());
        if let Some(t) = self.shots.tools.get_mut(old) {
            t.tool.set_lead(false);
        }
        self.shots.lead = k;
        let t = &mut self.shots.tools[k];
        t.tool.set_lead(true);
        if let Some(options) = options {
            t.tool.take_options(options);
        }
        self.flush_tools(ctl);
    }

    /// Every tool's damage, and the bar's blur.
    fn flush_tools(&mut self, ctl: &mut Ctl) {
        for t in &mut self.shots.tools {
            for rect in t.tool.take_damage() {
                ctl.damage(t.surface, rect);
            }
        }
        self.tool_blur(ctl);
    }

    /// Closes the tool (nothing taken), keeping what it remembers.
    fn close_tool(&mut self, ctl: &mut Ctl) {
        self.forget_tools(ctl);
    }

    /// Every monitor's tool goes; what the one in use remembers is kept (its area only
    /// when it is the primary's: the area is kept over the primary).
    fn forget_tools(&mut self, ctl: &mut Ctl) {
        if let Some(t) = self.shots.tools.get(self.shots.lead) {
            let r = t.tool.remembered();
            self.shots.remembered = if self.shots.lead == 0 {
                r
            } else {
                Remembered {
                    area: self.shots.remembered.area,
                    ..r
                }
            };
        }
        for t in std::mem::take(&mut self.shots.tools) {
            self.blurred.remove(&t.surface);
            ctl.destroy(t.surface);
        }
        self.shots.lead = 0;
        self.shots.extra.clear();
    }

    /// The session locks: the tool, the countdown and the card go; nothing waiting is
    /// taken (a picture arriving for an old request is dropped).
    pub(super) fn screenshots_lock(&mut self, ctl: &mut Ctl) {
        self.close_tool(ctl);
        if let Some(c) = self.shots.countdown.take() {
            self.blurred.remove(&c.surface);
            ctl.destroy(c.surface);
        }
        self.close_card(ctl);
        self.shots.own.clear();
    }

    /// Asks sash-wm for one of the tool's pictures (of monitor `output`; None: the
    /// primary, the only one).
    fn ask_own(&mut self, capture: &Capture, output: Option<OutputId>, ctl: &mut Ctl) {
        let id = self.shots.next_own;
        self.shots.next_own = self.shots.next_own.wrapping_add(1).max(OWN_SHOTS);
        let other = output.filter(|o| Some(*o) != self.primary_output());
        let take = |ctl: &mut Ctl, kind| match other {
            Some(output) => ctl.take_output_screenshot(output, id, kind),
            None => ctl.take_screenshot(id, kind),
        };
        match capture {
            Capture::Area(rect) => {
                self.shots.own.insert(id, OwnShot::Area(*rect));
                take(ctl, ScreenshotKind::Region);
            }
            Capture::Screen => {
                self.shots.own.insert(id, OwnShot::Whole);
                take(ctl, ScreenshotKind::Screen);
            }
            Capture::Window(identifier, _) => {
                self.shots.own.insert(id, OwnShot::Whole);
                if ctl.can_take_window_screenshots() {
                    ctl.take_window_screenshot(id, identifier);
                } else {
                    self.shots.own.remove(&id);
                }
            }
        }
    }

    /// One of the tool's pictures arrived.
    fn own_picture(&mut self, shot: Screenshot, ctl: &mut Ctl) {
        let Some(own) = self.shots.own.remove(&shot.id) else {
            return;
        };
        if self.lock.phase != super::lock::LockPhase::Unlocked {
            return;
        }
        let copy = self.shots.remembered.copy;
        match own {
            OwnShot::Whole => self.keep_screenshot(shot.pixels, shot.width, shot.height, copy, ctl),
            OwnShot::Area(rect) => {
                let bounds = Rect::sized(shot.width as i32, shot.height as i32);
                let r = rect.intersect(&bounds);
                if r.is_empty() {
                    return;
                }
                let pixels = screenshot::crop(&shot.pixels, shot.width, r);
                self.keep_screenshot(pixels, r.w as u32, r.h as u32, copy, ctl);
            }
        }
    }

    /// The tool's Capture: taken from the frozen picture at once, a window asked for
    /// alone, or the count started.
    fn tool_capture(&mut self, capture: Capture, delay: screenshot_tool::Delay, ctl: &mut Ctl) {
        if self.shots.tools.is_empty() {
            return;
        }
        let lead = self.shots.lead.min(self.shots.tools.len() - 1);
        // What it remembers is kept (as forget_tools), then every tool's surface goes
        // first: a picture asked for after it never has one.
        let t = self.shots.tools.remove(lead);
        let output = t.output;
        let r = t.tool.remembered();
        self.shots.remembered = if lead == 0 {
            r
        } else {
            Remembered {
                area: self.shots.remembered.area,
                ..r
            }
        };
        self.blurred.remove(&t.surface);
        ctl.destroy(t.surface);
        for other in std::mem::take(&mut self.shots.tools) {
            self.blurred.remove(&other.surface);
            ctl.destroy(other.surface);
        }
        self.shots.lead = 0;
        self.shots.extra.clear();
        let copy = self.shots.remembered.copy;
        if delay.seconds() > 0 {
            let mut countdown = Countdown::new(self.theme, delay.seconds());
            let size = countdown.size();
            // On the monitor it will take.
            let mut spec = screenshot_tool::countdown_spec(size, self.dock_place());
            spec.output = output;
            let surface = ctl.create_layer(spec);
            self.shots.countdown = Some(CountdownSurface {
                surface,
                countdown,
                capture,
                output,
                next: Instant::now() + SECOND,
            });
            ctl.timer(COUNTDOWN_TIMER, SECOND);
            return;
        }
        match capture {
            Capture::Window(..) => self.ask_own(&capture, output, ctl),
            Capture::Screen => {
                let (w, h, pixels) = t.tool.take(None);
                self.keep_screenshot(pixels, w, h, copy, ctl);
            }
            Capture::Area(rect) => {
                let (w, h, pixels) = t.tool.take(Some(rect));
                if w > 0 && h > 0 {
                    self.keep_screenshot(pixels, w, h, copy, ctl);
                }
            }
        }
    }

    /// A second of the countdown: at 0 its surface goes and the picture is asked for.
    pub(super) fn countdown_tick(&mut self, ctl: &mut Ctl) {
        let Some(c) = &mut self.shots.countdown else {
            return;
        };
        let now = Instant::now();
        if now + EARLY < c.next {
            // A timer of a countdown cancelled before this one.
            return;
        }
        let surface = c.surface;
        if !c.countdown.tick() {
            for rect in c.countdown.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            c.next = now + SECOND;
            ctl.timer(COUNTDOWN_TIMER, SECOND);
            return;
        }
        let Some(c) = self.shots.countdown.take() else {
            return;
        };
        self.blurred.remove(&c.surface);
        ctl.destroy(c.surface);
        if self.lock.phase != super::lock::LockPhase::Unlocked {
            return;
        }
        // A card still showing would be in the picture.
        self.close_card(ctl);
        self.ask_own(&c.capture, c.output, ctl);
    }

    /// Whether `surface` is one of the tool's, its countdown's or its card's.
    pub(super) fn is_screenshot_surface(&self, surface: SurfaceId) -> bool {
        self.shots.tools.iter().any(|t| t.surface == surface)
            || self
                .shots
                .countdown
                .as_ref()
                .is_some_and(|c| c.surface == surface)
            || self
                .shots
                .card
                .as_ref()
                .is_some_and(|c| c.surface == surface)
    }

    /// Draws one of them; false if `surface` is none of them.
    pub(super) fn screenshot_draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) -> bool {
        if let Some(t) = self.shots.tools.iter_mut().find(|t| t.surface == surface) {
            t.tool.ui.draw(canvas);
        } else if let Some(c) = self
            .shots
            .countdown
            .as_mut()
            .filter(|c| c.surface == surface)
        {
            c.countdown.ui.draw(canvas);
        } else if let Some(c) = self.shots.card.as_mut().filter(|c| c.surface == surface) {
            c.card.ui.draw(canvas);
        } else {
            return false;
        }
        true
    }

    /// One of them was given a size.
    pub(super) fn screenshot_configured(
        &mut self,
        surface: SurfaceId,
        size: (u32, u32),
        ctl: &mut Ctl,
    ) {
        if let Some(t) = self.shots.tools.iter_mut().find(|t| t.surface == surface) {
            t.tool.configure(size);
            let _ = t.tool.take_damage();
            self.tool_blur(ctl);
        } else if let Some(c) = self
            .shots
            .countdown
            .as_mut()
            .filter(|c| c.surface == surface)
        {
            View::configure(&mut c.countdown.ui, size);
            self.blur(
                Some(surface),
                size,
                screenshot_tool::BAR_HEIGHT as u32 * 21 / 50,
                ctl,
            );
        } else if let Some(c) = self.shots.card.as_mut().filter(|c| c.surface == surface) {
            View::configure(&mut c.card.ui, size);
            self.blur(Some(surface), size, 21, ctl);
        }
    }

    /// The tools' blur: behind the bar only (the one in use has it), while glass is on.
    fn tool_blur(&mut self, ctl: &mut Ctl) {
        let glass = self.glass() && ctl.has_blur();
        let wanted: Vec<_> = self
            .shots
            .tools
            .iter()
            .map(|t| {
                let region = glass.then(|| t.tool.bar_rect()).flatten().map(|r| (r, 21));
                (t.surface, region)
            })
            .collect();
        for (surface, region) in wanted {
            if self.blurred.get(&surface) != Some(&region) {
                self.blurred.insert(surface, region);
                ctl.set_blur(surface, region);
            }
        }
    }

    /// One of them was closed by the compositor.
    pub(super) fn screenshot_closed(&mut self, surface: SurfaceId) {
        if let Some(k) = self.shots.tools.iter().position(|t| t.surface == surface) {
            if k == self.shots.lead {
                self.shots.remembered = self.shots.tools[k].tool.remembered();
            }
            self.shots.tools.remove(k);
            // The one in use is the first again when it was this one (or after it).
            if self.shots.lead >= k {
                self.shots.lead = self.shots.lead.saturating_sub(1);
            }
            if let Some(t) = self.shots.tools.get_mut(self.shots.lead) {
                t.tool.set_lead(true);
            }
        }
        if self
            .shots
            .countdown
            .as_ref()
            .is_some_and(|c| c.surface == surface)
        {
            self.shots.countdown = None;
        }
        if self
            .shots
            .card
            .as_ref()
            .is_some_and(|c| c.surface == surface)
        {
            self.shots.card = None;
        }
        self.blurred.remove(&surface);
    }

    /// Input on one of them.
    pub(super) fn screenshot_input(&mut self, surface: SurfaceId, input: Input, ctl: &mut Ctl) {
        if let Some(k) = self.shots.tools.iter().position(|t| t.surface == surface) {
            let Some(outcome) = self.tools_input(k, input, ctl) else {
                return;
            };
            match outcome {
                screenshot_tool::Outcome::Choosing => {}
                screenshot_tool::Outcome::Close => self.close_tool(ctl),
                screenshot_tool::Outcome::Capture(capture, delay) => {
                    self.tool_capture(capture, delay, ctl)
                }
            }
        } else if let Some(c) = self
            .shots
            .countdown
            .as_mut()
            .filter(|c| c.surface == surface)
        {
            let cancel = c.countdown.input(input);
            for rect in c.countdown.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            if cancel && let Some(c) = self.shots.countdown.take() {
                self.blurred.remove(&c.surface);
                ctl.destroy(c.surface);
            }
        } else if let Some(c) = self.shots.card.as_mut().filter(|c| c.surface == surface) {
            match input {
                Input::Pointer(Pointer::Leave) => {
                    c.hovered = false;
                    c.until = Some(Instant::now() + crate::notifications::TIMEOUT);
                    ctl.timer(CARD_TIMER, crate::notifications::TIMEOUT);
                }
                Input::Pointer(_) => {
                    c.hovered = true;
                    c.until = None;
                }
                _ => {}
            }
            let actions = c.card.input(input);
            for rect in c.card.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            for action in actions {
                self.card_action(action, ctl);
            }
        }
    }

    /// The card's time is up (not while under the pointer).
    pub(super) fn card_timer(&mut self, ctl: &mut Ctl) {
        let Some(c) = &self.shots.card else {
            return;
        };
        match c.until {
            Some(until) if !c.hovered && Instant::now() + EARLY >= until => self.close_card(ctl),
            // Under the pointer, or a timer of an earlier card or time.
            _ => {}
        }
    }

    fn close_card(&mut self, ctl: &mut Ctl) {
        if let Some(c) = self.shots.card.take() {
            self.blurred.remove(&c.surface);
            ctl.destroy(c.surface);
        }
    }

    fn card_action(&mut self, action: CardAction, ctl: &mut Ctl) {
        let Some(c) = &mut self.shots.card else {
            return;
        };
        let path = c.path.clone();
        match action {
            CardAction::Close => self.close_card(ctl),
            CardAction::Open => {
                if let Some(path) = path {
                    self.close_card(ctl);
                    self.open_picture(&path, "", ctl);
                }
            }
            CardAction::ShowInFiles => {
                let Some(path) = path.and_then(|p| p.to_str().map(str::to_owned)) else {
                    return;
                };
                let folder = std::path::Path::new(&path)
                    .parent()
                    .and_then(|p| p.to_str())
                    .map(str::to_owned)
                    .unwrap_or_default();
                self.close_card(ctl);
                self.show_one(
                    crate::file_manager::Show {
                        folder,
                        item: Some(path),
                        token: None,
                    },
                    ctl,
                );
            }
            CardAction::Delete => {
                let (Some(path), Some(roots)) = (path, self.shots.trash.clone()) else {
                    return;
                };
                let now = sash_ui::clock::epoch_now() as i64;
                match sash_files::ops::trash(&path, &roots, now) {
                    Ok(trashed) => {
                        c.trashed = Some(trashed);
                        self.shots.saved.retain(|p| *p != path);
                        c.card.set_state(CardState::Trashed);
                        self.resize_card(ctl);
                    }
                    Err(_) => eprintln!("sash-shell: the screenshot could not go to the Trash"),
                }
            }
            CardAction::Undo => {
                let Some(trashed) = c.trashed.take() else {
                    return;
                };
                match sash_files::ops::restore(&trashed.trash, &trashed.name) {
                    Ok(back) => {
                        c.path = Some(back.clone());
                        self.shots.saved.push(back);
                        c.card.set_state(CardState::Saved {
                            copied: self.shots.remembered.copy,
                        });
                        self.resize_card(ctl);
                    }
                    Err(_) => eprintln!("sash-shell: the screenshot could not come back"),
                }
            }
        }
    }

    /// The card's surface follows its size after its state changed.
    fn resize_card(&mut self, ctl: &mut Ctl) {
        if let Some(c) = &mut self.shots.card {
            let size = c.card.size();
            ctl.resize(c.surface, size, 0);
            ctl.damage_all(c.surface);
            if !c.hovered {
                c.until = Some(Instant::now() + crate::notifications::TIMEOUT);
                ctl.timer(CARD_TIMER, crate::notifications::TIMEOUT);
            }
        }
    }

    /// Shows the card for a kept picture (replacing one that shows).
    fn show_card(&mut self, kept: &Kept, ctl: &mut Ctl) {
        self.close_card(ctl);
        let (cw, ch, small) = &kept.card;
        if *cw == 0 || *ch == 0 {
            return;
        }
        let picture = Rc::new(CardPicture::from_small(small.clone(), *cw, *ch));
        let slot = CardPicture::slot_width(kept.size.0, kept.size.1);
        let state = match (&kept.path, kept.png.is_some() && kept.copy) {
            (Some(_), copied) => CardState::Saved { copied },
            (None, _) => CardState::Copied,
        };
        let mut card = Card::new(self.theme, picture, slot, state);
        // No Trash to put it in (tests without one): no Delete.
        card.set_delete(self.shots.trash.is_some());
        let size = card.size();
        let surface = ctl.create_layer(self.on_primary(screenshot_tool::card_spec(size)));
        self.shots.card = Some(CardSurface {
            surface,
            card,
            path: kept.path.clone(),
            trashed: None,
            hovered: false,
            until: Some(Instant::now() + crate::notifications::TIMEOUT),
        });
        ctl.timer(CARD_TIMER, crate::notifications::TIMEOUT);
    }

    pub(super) fn open_selector(&mut self, shot: Screenshot, purpose: Purpose, ctl: &mut Ctl) {
        self.close_selector(ctl);
        let selector = Selector::new(self.theme, shot);
        let surface = ctl.create_layer(self.on_primary(selector_spec()));
        self.shots.selector = Some(SelectorSurface {
            surface,
            selector,
            purpose,
        });
    }

    /// Closes the selector without taking anything (a portal request is told it was
    /// cancelled).
    pub(super) fn close_selector(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.shots.selector.take() {
            ctl.destroy(s.surface);
            let Purpose::Portal(id) = s.purpose;
            self.portal_cancelled(id);
        }
    }

    pub(super) fn selector_configured(&mut self, size: (u32, u32)) {
        if let Some(s) = &mut self.shots.selector {
            s.selector.configure(size);
        }
    }

    pub(super) fn selector_closed(&mut self) {
        if let Some(s) = self.shots.selector.take()
            && let Purpose::Portal(id) = s.purpose
        {
            self.portal_cancelled(id);
        }
    }

    pub(super) fn selector_input(&mut self, input: Input, ctl: &mut Ctl) {
        let Some(s) = &mut self.shots.selector else {
            return;
        };
        let outcome = s.selector.input(input);
        let surface = s.surface;
        for rect in s.selector.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
        match outcome {
            Outcome::Choosing => {}
            Outcome::Cancel => self.close_selector(ctl),
            Outcome::Take(rect) => {
                let Some(s) = self.shots.selector.take() else {
                    return;
                };
                ctl.destroy(s.surface);
                let (w, h, pixels) = s.selector.take(rect);
                let Purpose::Portal(id) = s.purpose;
                if w == 0 || h == 0 {
                    self.portal_cancelled(id);
                    return;
                }
                self.portal_taken(id, pixels, w, h);
            }
        }
    }

    /// Saves (when a folder is set) and encodes on a worker; the clipboard (when `copy`)
    /// and the card follow when it is done.
    pub(super) fn keep_screenshot(
        &mut self,
        pixels: Vec<u8>,
        w: u32,
        h: u32,
        copy: bool,
        ctl: &mut Ctl,
    ) {
        let folder = self.shots.folder.clone();
        let tx = self.shots.done_tx.clone();
        let waker = ctl.waker();
        let spawned = std::thread::Builder::new()
            .name("sash-screenshot".into())
            .spawn(move || {
                let thumbnail = screenshot::thumbnail(&pixels, w, h);
                let card = screenshot_tool::card_copy(&pixels, w, h, CARD_COPY);
                let png = screenshot::encode_png(&pixels, w, h).ok();
                let path = match (&png, &folder, sash_ui::clock::now()) {
                    (Some(png), Some(folder), Some(local)) => {
                        screenshot::save(folder, &local, png).ok()
                    }
                    _ => None,
                };
                let _ = tx.send(Kept {
                    png,
                    path,
                    thumbnail,
                    card,
                    size: (w, h),
                    copy,
                });
                waker.wake(SCREENSHOT_WAKE);
            });
        if spawned.is_err() {
            eprintln!("sash-shell: no thread for the screenshot");
        }
    }

    /// The worker finished: the clipboard, then the card (a note when nothing could
    /// be made).
    pub(super) fn screenshots_done(&mut self, ctl: &mut Ctl) {
        while let Ok(kept) = self.shots.done_rx.try_recv() {
            if self.lock.phase != super::lock::LockPhase::Unlocked {
                // Saved, but nothing is shown or copied over the lock screen.
                if let Some(path) = &kept.path {
                    self.shots.saved.push(path.clone());
                }
                continue;
            }
            if kept.copy
                && let Some(png) = &kept.png
            {
                ctl.set_screenshot_clipboard(Transfer {
                    data: vec![("image/png".to_owned(), png.clone())],
                });
            }
            if let Some(path) = &kept.path {
                self.shots.saved.push(path.clone());
            }
            if kept.png.is_none() {
                self.screenshot_note(
                    "Screenshot failed",
                    "The picture could not be made",
                    None,
                    (0, 0, Vec::new()),
                    ctl,
                );
                continue;
            }
            if kept.path.is_none() && !kept.copy {
                // Neither saved nor copied: say so.
                self.screenshot_note(
                    "Screenshot not saved",
                    "It could not be saved in Pictures, Screenshots",
                    None,
                    kept.thumbnail,
                    ctl,
                );
                continue;
            }
            self.show_card(&kept, ctl);
        }
        self.apply_center(ctl);
    }

    /// A note of the shell's own about a screenshot (with Open when `path` is given).
    fn screenshot_note(
        &mut self,
        summary: &str,
        body: &str,
        path: Option<PathBuf>,
        thumbnail: (u32, u32, Vec<u8>),
        ctl: &mut Ctl,
    ) {
        let (tw, th, rgba) = thumbnail;
        let id = self.next_own_note();
        let default_action = path.is_some();
        self.shots.notes.insert(id, path);
        let note = Note {
            id,
            app: "Screenshots".into(),
            summary: summary.into(),
            body: body.into(),
            default_action,
            actions: Vec::new(),
            icon: if tw > 0 && th > 0 {
                NoteIcon::Image {
                    width: tw,
                    height: th,
                    rgba: Arc::from(rgba),
                }
            } else {
                NoteIcon::None
            },
            urgency: Urgency::Normal,
            entry: None,
            timeout: Some(crate::notifications::TIMEOUT),
            transient: false,
            resident: false,
            arrived: sash_ui::clock::epoch_now(),
        };
        let now = self.epoch.elapsed();
        self.center.add(note, now);
        self.apply_center(ctl);
    }

    /// A new id for one of the shell's own notes (screenshots', drives').
    pub(super) fn next_own_note(&mut self) -> u32 {
        let id = self.shots.next_note;
        self.shots.next_note = self.shots.next_note.wrapping_add(1).max(OWN_NOTES);
        id
    }

    /// Whether `id` is one of the shell's own notes (their signals go nowhere).
    pub(super) fn own_note(&self, id: u32) -> bool {
        id >= OWN_NOTES
    }

    /// A note of the shell's own closed: what it would open is forgotten.
    pub(super) fn forget_own_note(&mut self, id: u32) {
        self.shots.notes.remove(&id);
    }

    /// Open on a screenshot's note: the picture in Gallery (through sash-wm), else in
    /// the default app for PNG pictures, with the press's token.
    pub(super) fn open_own_note(&mut self, id: u32, token: &str, ctl: &mut Ctl) {
        let Some(Some(path)) = self.shots.notes.remove(&id) else {
            return;
        };
        self.open_picture(&path, token, ctl);
    }

    /// Opens a saved picture: in Gallery (through sash-wm), else in the default app for
    /// PNG pictures, with `token` when there is one.
    fn open_picture(&mut self, path: &std::path::Path, token: &str, ctl: &mut Ctl) {
        let Some(path) = path.to_str() else {
            return;
        };
        if ctl.has_gallery() {
            ctl.open_in_gallery(path);
            return;
        }
        let lists = crate::recent_files::mimeapps_lists();
        if let Some(app) = crate::recent_files::default_app(&self.apps, "image/png", &lists)
            && let Some(entry) = self.apps.entries.get(app)
        {
            let token = (!token.is_empty()).then_some(token);
            crate::apps::launch_with(entry, &[path], token);
        }
    }
}

impl Shell {
    /// Input on monitor `k`'s tool (multi-monitor M1.8b): the pointer coming to another
    /// monitor's tool makes it the one in use (in Area mode, while an area is drawn,
    /// only a press there, which starts a new area and forgets the old); keys go to
    /// the one in use whichever surface has the keyboard. Its outcome, if it had one.
    fn tools_input(
        &mut self,
        k: usize,
        input: Input,
        ctl: &mut Ctl,
    ) -> Option<screenshot_tool::Outcome> {
        let lead = self.shots.lead;
        let target = match &input {
            Input::Pointer(p) if k != lead => {
                let lead_tool = &self.shots.tools.get(lead)?.tool;
                let kept_area =
                    lead_tool.mode() == screenshot_tool::Mode::Area && lead_tool.area().is_some();
                let press = matches!(p, Pointer::Press { .. });
                let moves = matches!(p, Pointer::Motion { .. } | Pointer::Press { .. });
                if press || (moves && !kept_area) {
                    if press && let Some(t) = self.shots.tools.get_mut(lead) {
                        t.tool.clear_area();
                    }
                    self.set_lead(k, ctl);
                }
                k
            }
            Input::Pointer(_) => k,
            // The keyboard's input is the one in use's.
            _ => lead,
        };
        let t = self.shots.tools.get_mut(target)?;
        let outcome = t.tool.input(input);
        self.flush_tools(ctl);
        Some(outcome)
    }

    /// The screenshot tool and its picture, card and region selector go on the primary
    /// monitor (multi-monitor M1: the frozen picture the shell gets is the primary's).
    fn on_primary(&self, mut spec: sash_ui::PanelSpec) -> sash_ui::PanelSpec {
        spec.output = self.primary_output();
        spec
    }
}
