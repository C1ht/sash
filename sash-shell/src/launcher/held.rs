// SPDX-License-Identifier: Apache-2.0

//! The icon under the pointer while a pinned app or folder is moved (design 78): turned
//! 3 degrees to the left, over its shadow (0 13 13, black 40%). Made once a size.

use std::{cell::RefCell, rc::Rc};

use sash_ui::icon::{IconRaster, IconSource};

/// The picture's side for an icon of 72: room for the turn and the shadow.
pub const SIDE: i32 = 136;
/// Where the icon is in it.
pub const INSET: i32 = (SIDE - super::ICON) / 2;
const TURN: f32 = -3.0;
const SHADOW_DOWN: f32 = 13.0;
const SHADOW_BLUR: f32 = 13.0;

pub struct Held {
    /// The icon, or a folder's plate drawn with its apps.
    icon: Rc<dyn IconSource>,
    made: RefCell<Option<(u32, Rc<IconRaster>)>>,
}

impl Held {
    pub fn new(icon: Rc<dyn IconSource>) -> Rc<Self> {
        Rc::new(Self {
            icon,
            made: RefCell::new(None),
        })
    }
}

impl IconSource for Held {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        if let Some((made, raster)) = &*self.made.borrow()
            && *made == px
        {
            return Some(raster.clone());
        }
        let side = (px as f32 * super::ICON as f32 / SIDE as f32).round() as u32;
        let icon = self.icon.raster(side, scale)?;
        // A symbolic icon (no app has one here) is not turned: its colour is the
        // theme's, not known to this picture.
        let IconRaster::Color(icon) = &*icon else {
            return Some(icon);
        };
        let raster = Rc::new(IconRaster::Color(turned(icon, side, px)));
        *self.made.borrow_mut() = Some((px, raster.clone()));
        Some(raster)
    }
}

/// `icon` (`side` a side, premultiplied) turned in the middle of a `px` picture, over
/// its shadow.
fn turned(icon: &[u8], side: u32, px: u32) -> Vec<u8> {
    let (sin, cos) = TURN.to_radians().sin_cos();
    let (n, half, middle) = (side as i32, side as f32 / 2.0, px as f32 / 2.0);
    let texel = |x: i32, y: i32, c: usize| -> f32 {
        if x < 0 || y < 0 || x >= n || y >= n {
            return 0.0;
        }
        f32::from(icon[((y * n + x) * 4) as usize + c])
    };
    let mut out = vec![0u8; (px * px * 4) as usize];
    for y in 0..px {
        for x in 0..px {
            let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
            let (u, v) = (
                dx * cos + dy * sin + half - 0.5,
                dy * cos - dx * sin + half - 0.5,
            );
            let (u0, v0) = (u.floor(), v.floor());
            let (fu, fv) = (u - u0, v - v0);
            let (u0, v0) = (u0 as i32, v0 as i32);
            for c in 0..4 {
                let top = texel(u0, v0, c) * (1.0 - fu) + texel(u0 + 1, v0, c) * fu;
                let low = texel(u0, v0 + 1, c) * (1.0 - fu) + texel(u0 + 1, v0 + 1, c) * fu;
                out[((y * px + x) * 4) as usize + c] = (top * (1.0 - fv) + low * fv).round() as u8;
            }
        }
    }
    // The shadow: the turned icon's coverage, moved down and blurred, black at 40%.
    let unit = side as f32 / super::ICON as f32;
    let down = (SHADOW_DOWN * unit).round() as u32;
    let mut shadow = vec![0u8; out.len()];
    for y in down..px {
        for x in 0..px {
            shadow[((y * px + x) * 4 + 3) as usize] = out[(((y - down) * px + x) * 4 + 3) as usize];
        }
    }
    // CSS drop-shadow's blur radius is twice its sigma.
    sash_ui::canvas::blur(&mut shadow, px, px, SHADOW_BLUR * unit / 2.0);
    let pairs = out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(shadow.as_chunks::<4>().0);
    for (o, s) in pairs {
        let under = f32::from(s[3]) * 0.4 * (1.0 - f32::from(o[3]) / 255.0);
        o[3] = (f32::from(o[3]) + under).round().min(255.0) as u8;
    }
    out
}

/// A folder's picture for the pointer: its plate with up to four of its apps, as its
/// cell draws them.
pub struct Plate {
    pub fill: sash_ui::Color,
    pub apps: Vec<Rc<dyn IconSource>>,
}

impl IconSource for Plate {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let mut out = vec![0u8; (px * px * 4) as usize];
        let whole = sash_ui::Rect::new(0, 0, px as i32, px as i32);
        let unit = px as f32 / super::ICON as f32;
        let mut canvas = sash_ui::Canvas::new(&mut out, px, px, whole)?;
        canvas.fill_rounded(whole, super::PLATE_RADIUS * unit, self.fill);
        let small = (super::FOLDER_ICON as f32 * unit).round() as u32;
        let gap = (super::FOLDER_GAP as f32 * unit).round() as i32;
        let start = (px as i32 - 2 * small as i32 - gap) / 2;
        for (i, app) in self.apps.iter().take(4).enumerate() {
            let Some(raster) = app.raster(small, scale) else {
                continue;
            };
            if let IconRaster::Color(rgba) = &*raster {
                let step = small as i32 + gap;
                let (x, y) = ((i % 2) as i32, (i / 2) as i32);
                canvas.image(rgba, small, start + x * step, start + y * step);
            }
        }
        Some(Rc::new(IconRaster::Color(out)))
    }
}
