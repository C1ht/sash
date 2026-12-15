// SPDX-License-Identifier: Apache-2.0

//! The Calculator's own glyphs, drawn from the mockup's shapes (mockup 32; docs/design.md
//! "CALCULATOR"): the operators, equals, backspace, pi, the square root, history, swap
//! and copy, which the bundled Tabler set does not have. Each is a small SVG in a 24
//! box with the mockup's stroke, drawn through sash-ui's SVG path with its caps, and
//! used as a mask (tinted with the text level like every symbolic icon). Each size is
//! drawn once and kept.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_ui::{
    IconSource,
    icon::{IconRaster, svg},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Divide,
    Times,
    Minus,
    Plus,
    Equals,
    Backspace,
    Pi,
    Sqrt,
    History,
    Swap,
    Copy,
    Chevron,
    /// The chevron of a unit's code (a heavier stroke).
    SmallChevron,
    Check,
}

impl Glyph {
    pub const ALL: [Glyph; 14] = [
        Glyph::Divide,
        Glyph::Times,
        Glyph::Minus,
        Glyph::Plus,
        Glyph::Equals,
        Glyph::Backspace,
        Glyph::Pi,
        Glyph::Sqrt,
        Glyph::History,
        Glyph::Swap,
        Glyph::Copy,
        Glyph::Chevron,
        Glyph::SmallChevron,
        Glyph::Check,
    ];

    /// The shape: (stroke width in the 24 box, the SVG's inside).
    fn shape(self) -> (&'static str, &'static str) {
        match self {
            Glyph::Divide => (
                "1.9",
                r#"<path d="M5.5 12h13"/><circle cx="12" cy="6.7" r="1.25" fill="currentColor" stroke="none"/><circle cx="12" cy="17.3" r="1.25" fill="currentColor" stroke="none"/>"#,
            ),
            Glyph::Times => ("1.9", r#"<path d="M7.2 7.2l9.6 9.6M16.8 7.2l-9.6 9.6"/>"#),
            Glyph::Minus => ("1.9", r#"<path d="M5.5 12h13"/>"#),
            Glyph::Plus => ("1.9", r#"<path d="M12 5.5v13M5.5 12h13"/>"#),
            Glyph::Equals => ("1.9", r#"<path d="M5.5 9.2h13M5.5 14.8h13"/>"#),
            Glyph::Backspace => (
                "1.7",
                r#"<path d="M9.2 5.5h9.3a2 2 0 012 2v9a2 2 0 01-2 2H9.2L3.5 12z"/><path d="M12.2 9.6l4.8 4.8M17 9.6l-4.8 4.8"/>"#,
            ),
            Glyph::Pi => (
                "1.7",
                r#"<path d="M4.4 9.3c.9-1.4 1.9-1.9 3.3-1.9h11.9"/><path d="M9.4 7.4c0 4.2-.6 7.7-2.2 10.6"/><path d="M14.9 7.4v7.9c0 1.9.8 2.9 2.2 2.9.7 0 1.3-.3 1.8-.8"/>"#,
            ),
            Glyph::Sqrt => ("1.7", r#"<path d="M3.4 12.6h3.1l3.1 6.6 4-14.4h7"/>"#),
            Glyph::History => (
                "1.8",
                r#"<path d="M4.6 12a7.4 7.4 0 102.2-5.3L4.6 8.9"/><path d="M4.4 4.9v4.2h4.2"/><path d="M12 8.3v4l2.7 1.6"/>"#,
            ),
            Glyph::Swap => (
                "1.7",
                r#"<path d="M8 19V5M8 5L4.5 8.5M8 5l3.5 3.5"/><path d="M16 5v14M16 19l-3.5-3.5M16 19l3.5-3.5"/>"#,
            ),
            Glyph::Copy => (
                "1.7",
                r#"<rect x="8.5" y="8.5" width="11" height="11" rx="2.5"/><path d="M5.6 15.5A1.6 1.6 0 014.5 14V6.1a1.6 1.6 0 011.6-1.6H14a1.6 1.6 0 011.5 1.1"/>"#,
            ),
            Glyph::Chevron => ("2", r#"<path d="M6.5 9.5L12 15l5.5-5.5"/>"#),
            Glyph::SmallChevron => ("2.2", r#"<path d="M6.5 9.5L12 15l5.5-5.5"/>"#),
            Glyph::Check => ("2.1", r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#),
        }
    }

    fn svg(self) -> String {
        let (stroke, inside) = self.shape();
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">{inside}</svg>"#
        )
    }

    pub fn source(self) -> Rc<dyn IconSource> {
        Rc::new(GlyphSource {
            glyph: self,
            drawn: RefCell::new(HashMap::new()),
        })
    }
}

struct GlyphSource {
    glyph: Glyph,
    drawn: RefCell<HashMap<u32, Option<Rc<IconRaster>>>>,
}

impl IconSource for GlyphSource {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        self.drawn
            .borrow_mut()
            .entry(px)
            .or_insert_with(|| {
                let pixmap = svg::render(self.glyph.svg().as_bytes(), px, svg::GUARD).ok()?;
                let alpha = pixmap
                    .data()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[3])
                    .collect();
                Some(Rc::new(IconRaster::Mask(alpha)))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every glyph draws as a mask within the SVG caps, with ink and a clear corner.
    #[test]
    fn every_glyph_draws() {
        for g in Glyph::ALL {
            for px in [13, 15, 21, 23, 46] {
                let r = g.source().raster(px, 1.0).expect("drawn");
                let IconRaster::Mask(a) = &*r else {
                    panic!("{g:?}: a mask");
                };
                assert_eq!(a.len(), (px * px) as usize);
                assert_eq!(a[0], 0, "{g:?} {px}: a clear corner");
                assert!(a.iter().any(|&v| v > 64), "{g:?} {px}: ink");
            }
        }
    }
}
