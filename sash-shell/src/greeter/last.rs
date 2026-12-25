// SPDX-License-Identifier: Apache-2.0

//! The login screen's last picture (owner, 2026-12-25). When the login screen stays until
//! the desktop shows, and the desktop is Sash, everything but the lock screen's clock and its
//! picture fades out where it is; then this program ends. What stays on the display is what
//! the other displays show already (`LockScreen::clock_view`), and what the user's own shell
//! draws once more over the desktop, to rise off it as at an unlock (shell/arrival.rs).
//!
//! The two pictures are mixed, only where they differ, so the clock stands still and the end
//! is that view pixel for pixel. The program ends when sash-wm has shown the end, at the
//! latest LONGEST after the start: a display that shows nothing holds up no login.

use std::time::Duration;

use sash_ui::{Canvas, Rect, anim::Tween, app::Ctl};

use super::{Greeter, LEAVE_TIMER};
use crate::lockscreen::{LockScreen, OUT};

/// The longest it takes (PROPOSAL).
pub(super) const LONGEST: Duration = Duration::from_millis(377);
/// The pictures are compared, and drawn, in squares of this many pixels.
const SQUARE: usize = 64;

/// A strip in which the two pictures differ.
struct Strip {
    at: Rect,
    from: Vec<u8>,
    to: Vec<u8>,
}

pub(super) struct Last {
    to: Vec<u8>,
    size: (u32, u32),
    scale: f32,
    strips: Vec<Strip>,
    mix: Tween<f32>,
    now: Duration,
    /// The end was drawn; the next frame says that it shows.
    drawn: bool,
}

/// The part `at` of a picture `width` pixels wide.
fn cut(pixels: &[u8], width: usize, at: Rect) -> Vec<u8> {
    let (x, w) = (at.x as usize * 4, at.w as usize * 4);
    (at.y as usize..at.bottom() as usize)
        .flat_map(|y| &pixels[y * width * 4 + x..][..w])
        .copied()
        .collect()
}

/// Where `a` and `b` (`width` x `height`) differ: squares side by side are one strip.
fn differences(a: &[u8], b: &[u8], (width, height): (usize, usize)) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    for y in (0..height).step_by(SQUARE) {
        let h = SQUARE.min(height - y);
        let mut open = false;
        for x in (0..width).step_by(SQUARE) {
            let w = SQUARE.min(width - x);
            let differs = (y..y + h).any(|row| {
                let from = (row * width + x) * 4;
                a[from..from + w * 4] != b[from..from + w * 4]
            });
            match out.last_mut().filter(|_| open && differs) {
                Some(strip) => strip.w += w as i32,
                None if differs => {
                    out.push(Rect::new(x as i32, y as i32, w as i32, h as i32));
                }
                None => {}
            }
            open = differs;
        }
    }
    out
}

impl Last {
    pub fn new(from: &[u8], to: Vec<u8>, size: (u32, u32), scale: f32, now: Duration) -> Self {
        let width = size.0 as usize;
        let strips = differences(from, &to, (width, size.1 as usize))
            .into_iter()
            .map(|at| Strip {
                at,
                from: cut(from, width, at),
                to: cut(&to, width, at),
            })
            .collect();
        let mut mix = Tween::at(0.0).lasting(OUT);
        mix.retarget(1.0, now);
        Self {
            to,
            size,
            scale,
            strips,
            mix,
            now,
            drawn: false,
        }
    }

    /// A frame at `now`: what to draw again (logical); None once the end was shown.
    pub fn frame(&mut self, now: Duration) -> Option<Vec<Rect>> {
        if self.drawn {
            return None;
        }
        self.now = now;
        let logical = |v: i32| (v as f32 / self.scale).floor() as i32;
        let beyond = |v: i32| (v as f32 / self.scale).ceil() as i32;
        Some(
            self.strips
                .iter()
                .map(|s| {
                    let (x, y) = (logical(s.at.x), logical(s.at.y));
                    Rect::new(x, y, beyond(s.at.right()) - x, beyond(s.at.bottom()) - y)
                })
                .collect(),
        )
    }

    pub fn draw(&mut self, canvas: &mut Canvas) {
        let mix = self.mix.value(self.now).clamp(0.0, 1.0);
        let done = mix >= 1.0;
        canvas.pixels(&self.to, self.size.0, self.size.1, 0, 0);
        if !done {
            let k = (mix * 256.0).round() as u32;
            for s in &self.strips {
                let mixed: Vec<u8> = s
                    .from
                    .iter()
                    .zip(&s.to)
                    .map(|(a, b)| {
                        ((u32::from(*a) * (256 - k) + u32::from(*b) * k + 128) >> 8) as u8
                    })
                    .collect();
                canvas.pixels(&mixed, s.at.w as u32, s.at.h as u32, s.at.x, s.at.y);
            }
        }
        self.drawn |= done;
    }
}

impl Greeter {
    /// Starts the last fade; false: there is none (the login screen does not stay, another
    /// desktop comes, animations off, nothing shown).
    pub(super) fn fade_to_last(&mut self, ctl: &mut Ctl) -> bool {
        let sash = self
            .screen
            .as_ref()
            .and_then(LockScreen::chosen_session)
            .and_then(|i| self.sessions.get(i))
            .is_some_and(|s| s.id == super::data::SASH_SESSION);
        let Some(surface) = self.surface.filter(|_| sash && self.stays) else {
            return false;
        };
        let Some((logical, px)) = self.sizes.get(&surface).copied() else {
            return false;
        };
        if !self.animations() {
            return false;
        }
        let scale = ctl.scale(surface) as f32;
        let Some(from) = picture(px, scale, |c| self.draw_screen(c)) else {
            return false;
        };
        let look = self.look.preset.look();
        let mut view = LockScreen::clock_view(self.loader.clone(), self.clock_shown(), look);
        view.configure(logical);
        let Some(paper) = &self.paper else {
            return false;
        };
        let to = picture(px, scale, |c| view.draw(c, paper.wallpaper(&self.look)));
        let Some(to) = to else {
            return false;
        };
        self.last = Some(Last::new(&from, to, px, scale, ctl.now()));
        self.leaving = Some(ctl.now());
        ctl.damage_all(surface);
        ctl.timer(LEAVE_TIMER, LONGEST);
        true
    }
}

/// What `draw` draws on a canvas of `size` at `scale`.
fn picture(size: (u32, u32), scale: f32, draw: impl FnOnce(&mut Canvas)) -> Option<Vec<u8>> {
    let mut pixels = vec![0u8; size.0 as usize * size.1 as usize * 4];
    let all = Rect::new(0, 0, size.0 as i32, size.1 as i32);
    let mut canvas = Canvas::new(&mut pixels, size.0, size.1, all)?.with_scale(scale);
    draw(&mut canvas);
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (200, 130);

    fn plain(value: u8) -> Vec<u8> {
        vec![value; (SIZE.0 * SIZE.1 * 4) as usize]
    }

    fn drawn(last: &mut Last) -> Vec<u8> {
        picture(SIZE, 1.0, |c| last.draw(c)).unwrap()
    }

    #[test]
    fn only_what_differs_is_mixed_and_the_end_is_exact() {
        let (mut from, to) = (plain(200), plain(200));
        // One pixel in the last, cut square, and one in the first.
        for (x, y) in [(199, 129), (3, 3)] {
            from[((y * SIZE.0 + x) * 4) as usize] = 0;
        }
        let start = Duration::from_secs(9);
        let mut last = Last::new(&from, to.clone(), SIZE, 1.0, start);
        let strips: Vec<Rect> = last.strips.iter().map(|s| s.at).collect();
        assert_eq!(strips, [Rect::new(0, 0, 64, 64), Rect::new(192, 128, 8, 2)]);
        assert_eq!(drawn(&mut last), from, "it starts as what was shown");
        assert_eq!(last.frame(start + OUT / 2), Some(strips));
        let half = drawn(&mut last);
        assert!(half[(3 * 200 + 3) * 4] > 0 && half[(3 * 200 + 3) * 4] < 200);
        assert_eq!(half[(3 * 200 + 4) * 4], 200, "the rest stands still");
        assert!(last.frame(start + OUT).is_some());
        assert_eq!(drawn(&mut last), to);
        assert_eq!(last.frame(start + OUT + OUT), None, "the end was shown");
    }

    #[test]
    fn squares_side_by_side_are_one_strip() {
        let found = differences(&plain(1), &plain(2), (SIZE.0 as usize, SIZE.1 as usize));
        let rows: Vec<Rect> = [(0, 64), (64, 64), (128, 2)]
            .map(|(y, h)| Rect::new(0, y, 200, h))
            .into();
        assert_eq!(found, rows);
    }
}
