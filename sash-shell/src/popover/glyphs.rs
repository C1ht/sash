// SPDX-License-Identifier: Apache-2.0

//! The quick settings lists' own glyphs (mockup 50, docs/design.md, "QUICK SETTINGS
//! LISTS"): the mockup's shapes on its 24 grid, drawn as masks, so they take the
//! colour of the text level they are given (no colour of their own). The Wi-Fi arcs
//! a network lacks are drawn at 35% of the glyph's own opacity (the mockup's white 30%
//! next to its 85%).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_ui::icon::{IconRaster, IconSource, svg};

use crate::system::bluetooth::Kind;

/// A missing arc's opacity, relative to the lit ones (the mockup: 30% against 85%).
const DIM: f32 = 0.35;

/// The arcs of the signal glyph, smallest first (as the status button's).
const ARCS: [&str; 3] = [
    "M8.8 16a4.7 4.7 0 016.4 0",
    "M5.6 12.6a9.2 9.2 0 0112.8 0",
    "M2.5 9.2a13.5 13.5 0 0119 0",
];

/// A glyph from an SVG body on the 24 grid, drawn once per size as a mask.
pub struct Glyph {
    svg: String,
    drawn: RefCell<HashMap<u32, Option<Rc<IconRaster>>>>,
}

impl Glyph {
    pub(crate) fn new(stroke: f32, body: &str) -> Rc<Self> {
        Rc::new(Self {
            svg: format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" \
                 viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" \
                 stroke-width=\"{stroke}\" stroke-linecap=\"round\" \
                 stroke-linejoin=\"round\">{body}</svg>"
            ),
            drawn: RefCell::new(HashMap::new()),
        })
    }
}

impl IconSource for Glyph {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        self.drawn
            .borrow_mut()
            .entry(px)
            .or_insert_with(|| {
                svg::render(self.svg.as_bytes(), px, svg::GUARD)
                    .ok()
                    .map(|p| {
                        Rc::new(IconRaster::Mask(
                            p.data().as_chunks::<4>().0.iter().map(|c| c[3]).collect(),
                        ))
                    })
            })
            .clone()
    }
}

/// The signal: `lit` of the three arcs lit (1 to 3), the rest dim; the dot always.
pub fn signal(lit: usize) -> Rc<Glyph> {
    let mut body = String::new();
    for (i, d) in ARCS.iter().enumerate() {
        if i < lit {
            body.push_str(&format!("<path d=\"{d}\"/>"));
        } else {
            body.push_str(&format!("<path d=\"{d}\" stroke-opacity=\"{DIM}\"/>"));
        }
    }
    body.push_str(
        "<circle cx=\"12\" cy=\"19.4\" r=\"1.2\" fill=\"currentColor\" stroke=\"none\"/>",
    );
    Glyph::new(1.7, &body)
}

/// The lock on a secured network (15, stroke 1.8).
pub fn lock() -> Rc<Glyph> {
    Glyph::new(
        1.8,
        "<rect x=\"5\" y=\"10.5\" width=\"14\" height=\"9.5\" rx=\"2.5\"/>\
         <path d=\"M8 10.5V8a4 4 0 018 0v2.5\"/>",
    )
}

/// A connection being made (15, stroke 2): three quarters of a circle.
pub fn busy() -> Rc<Glyph> {
    Glyph::new(2.0, "<path d=\"M12 4a8 8 0 108 8\"/>")
}

/// A cable (the status button's wired glyph).
pub fn wired() -> Rc<Glyph> {
    Glyph::new(
        1.7,
        "<rect x=\"9\" y=\"3.6\" width=\"6\" height=\"5\" rx=\"1.4\"/>\
         <rect x=\"3.2\" y=\"15.4\" width=\"6\" height=\"5\" rx=\"1.4\"/>\
         <rect x=\"14.8\" y=\"15.4\" width=\"6\" height=\"5\" rx=\"1.4\"/>\
         <path d=\"M12 8.6V12M6.2 15.4V12h11.6v3.4\"/>",
    )
}

/// A Bluetooth device's glyph by its kind (None: the theme's Bluetooth or computer
/// symbol is used instead).
pub fn device(kind: Kind, connected: bool) -> Option<Rc<Glyph>> {
    let body = match kind {
        // Connected audio is the mockup's headphones; one in the list its earbuds.
        Kind::Audio if connected => {
            "<path d=\"M4.5 14.5V12a7.5 7.5 0 0115 0v2.5\"/>\
             <rect x=\"3.5\" y=\"13.5\" width=\"4\" height=\"6.5\" rx=\"1.8\"/>\
             <rect x=\"16.5\" y=\"13.5\" width=\"4\" height=\"6.5\" rx=\"1.8\"/>"
        }
        Kind::Audio => {
            "<path d=\"M8.2 4.5a3.7 3.7 0 00-3.7 3.7v2.3a2.6 2.6 0 002.6 2.6h1.1V19.5\"/>\
             <path d=\"M15.8 4.5a3.7 3.7 0 013.7 3.7v2.3a2.6 2.6 0 01-2.6 2.6h-1.1V19.5\"/>"
        }
        Kind::Keyboard => {
            "<rect x=\"2.5\" y=\"6.5\" width=\"19\" height=\"11\" rx=\"2.6\"/>\
             <path d=\"M6.5 10.4h.01M10.2 10.4h.01M13.8 10.4h.01M17.5 10.4h.01M8.5 13.8h7\"/>"
        }
        Kind::Mouse => {
            "<rect x=\"7\" y=\"3.5\" width=\"10\" height=\"17\" rx=\"5\"/>\
             <path d=\"M12 7.2v3\"/>"
        }
        Kind::Phone => {
            "<rect x=\"7\" y=\"3\" width=\"10\" height=\"18\" rx=\"2.6\"/>\
             <path d=\"M11 17.6h2\"/>"
        }
        Kind::Display => {
            "<rect x=\"3\" y=\"5\" width=\"18\" height=\"11.5\" rx=\"2.4\"/>\
             <path d=\"M8.5 20h7\"/>"
        }
        Kind::Computer | Kind::Other => return None,
    };
    Some(Glyph::new(1.7, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(g: &Glyph, px: u32) -> Vec<u8> {
        match &*g.raster(px, 1.0).expect("drawn") {
            IconRaster::Mask(m) => m.clone(),
            IconRaster::Color(_) => panic!("a mask"),
        }
    }

    /// Every glyph draws within the SVG caps, as a mask of its size; a weaker signal
    /// draws less ink.
    #[test]
    fn every_glyph_draws() {
        let mut all: Vec<Rc<Glyph>> =
            vec![signal(1), signal(2), signal(3), lock(), busy(), wired()];
        for kind in [
            Kind::Audio,
            Kind::Keyboard,
            Kind::Mouse,
            Kind::Phone,
            Kind::Display,
        ] {
            all.push(device(kind, false).expect("a glyph"));
        }
        all.push(device(Kind::Audio, true).expect("headphones"));
        for g in &all {
            let m = mask(g, 21);
            assert_eq!(m.len(), 21 * 21);
            assert!(m.iter().any(|&a| a > 0));
        }
        let ink = |lit| {
            mask(&signal(lit), 21)
                .iter()
                .map(|&a| u32::from(a))
                .sum::<u32>()
        };
        assert!(ink(1) < ink(2) && ink(2) < ink(3));
        assert!(device(Kind::Other, false).is_none());
    }
}
