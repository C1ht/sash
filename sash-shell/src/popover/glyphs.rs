// SPDX-License-Identifier: Apache-2.0

//! The dock panels' own glyphs (docs/design.md, "QUICK SETTINGS (80)" and "CLOCK PANEL
//! (81)"): the designs' shapes on their 24 grid (Tabler's, MIT: NOTICE), drawn as masks,
//! so they take the colour of the text level they are given (no colour of their own).
//! The Wi-Fi arcs a network lacks are drawn at 35% of the glyph's own opacity.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_ui::icon::{IconRaster, IconSource, svg};

use crate::system::bluetooth::Kind;

/// A missing arc's opacity, relative to the lit ones.
const DIM: f32 = 0.35;

/// The arcs of the signal glyph, smallest first.
const ARCS: [&str; 3] = [
    "M9.172 15.172a4 4 0 0 1 5.656 0",
    "M6.343 12.343a8 8 0 0 1 11.314 0",
    "M3.515 9.515c4.686 -4.687 12.284 -4.687 17 0",
];

/// The panels' glyphs, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Wifi,
    WifiOff,
    Wired,
    Bluetooth,
    Moon,
    HalfCircle,
    Microphone,
    MicrophoneOff,
    Cup,
    Speaker,
    SpeakerOff,
    Sun,
    Split,
    Gear,
    Tick,
    Right,
    Left,
    Down,
    Lock,
    Eye,
    Calendar,
    Close,
    Send,
    Bolt,
}

impl Shape {
    /// The paths, one after the other.
    fn paths(self) -> &'static [&'static str] {
        match self {
            Shape::Wifi => &["M12 18l.01 0", ARCS[0], ARCS[1], ARCS[2]],
            Shape::WifiOff => &[
                "M12 18l.01 0",
                ARCS[0],
                "M6.343 12.343a7.963 7.963 0 0 1 3.864 -2.14m4.163 .155a7.965 7.965 0 0 1 3.287 2",
                "M3.515 9.515a12 12 0 0 1 3.544 -2.455m3.101 -.92a12 12 0 0 1 10.325 3.374",
                "M3 3l18 18",
            ],
            Shape::Wired => &[
                "M6 9a6 6 0 1 0 12 0a6 6 0 0 0 -12 0",
                "M12 3c1.333 .333 2 2.333 2 6s-.667 5.667 -2 6",
                "M12 3c-1.333 .333 -2 2.333 -2 6s.667 5.667 2 6",
                "M6 9h12",
                "M3 20h7",
                "M14 20h7",
                "M10 20a2 2 0 1 0 4 0a2 2 0 0 0 -4 0",
                "M12 15v3",
            ],
            Shape::Bluetooth => &["M7 8l10 8l-5 4l0 -16l5 4l-10 8"],
            Shape::Moon => &[
                "M12 3c.132 0 .263 0 .393 0a7.5 7.5 0 0 0 7.92 12.446a9 9 0 1 1 -8.313 -12.454l0 .008",
            ],
            Shape::HalfCircle => &[
                "M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0",
                "M12 3v18",
                "M12 14l7 -7",
                "M12 19l8.5 -8.5",
                "M12 9l4.5 -4.5",
            ],
            Shape::Microphone => &[
                "M9 5a3 3 0 0 1 3 -3a3 3 0 0 1 3 3v5a3 3 0 0 1 -3 3a3 3 0 0 1 -3 -3l0 -5",
                "M5 10a7 7 0 0 0 14 0",
                "M8 21l8 0",
                "M12 17l0 4",
            ],
            Shape::MicrophoneOff => &[
                "M3 3l18 18",
                "M9 5a3 3 0 0 1 6 0v5a3 3 0 0 1 -.13 .874m-2 2a3 3 0 0 1 -3.87 -2.872v-1",
                "M5 10a7 7 0 0 0 10.846 5.85m2 -2a6.967 6.967 0 0 0 1.152 -3.85",
                "M8 21l8 0",
                "M12 17l0 4",
            ],
            Shape::Cup => &[
                "M3 14c.83 .642 2.077 1.017 3.5 1c1.423 .017 2.67 -.358 3.5 -1c.83 -.642 2.077 -1.017 3.5 -1c1.423 -.017 2.67 .358 3.5 1",
                "M8 3a2.4 2.4 0 0 0 -1 2a2.4 2.4 0 0 0 1 2",
                "M12 3a2.4 2.4 0 0 0 -1 2a2.4 2.4 0 0 0 1 2",
                "M3 10h14v5a6 6 0 0 1 -6 6h-2a6 6 0 0 1 -6 -6v-5",
                "M16.746 16.726a3 3 0 1 0 .252 -5.555",
            ],
            Shape::Speaker => &[
                "M15 8a5 5 0 0 1 0 8",
                "M17.7 5a9 9 0 0 1 0 14",
                "M6 15h-2a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1h2l3.5 -4.5a.8 .8 0 0 1 1.5 .5v14a.8 .8 0 0 1 -1.5 .5l-3.5 -4.5",
            ],
            Shape::SpeakerOff => &[
                "M6 15h-2a1 1 0 0 1 -1 -1v-4a1 1 0 0 1 1 -1h2l3.5 -4.5a.8 .8 0 0 1 1.5 .5v14a.8 .8 0 0 1 -1.5 .5l-3.5 -4.5",
                "M16 10l4 4m0 -4l-4 4",
            ],
            Shape::Sun => &[
                "M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0",
                "M3 12h1m8 -9v1m8 8h1m-9 8v1m-6.4 -15.4l.7 .7m12.1 -.7l-.7 .7m0 11.4l.7 .7m-12.1 -.7l-.7 .7",
            ],
            Shape::Split => &[
                "M4 6a2 2 0 0 1 2 -2h12a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2l0 -12",
                "M12 4l0 16",
            ],
            Shape::Gear => &[
                "M10.325 4.317c.426 -1.756 2.924 -1.756 3.35 0a1.724 1.724 0 0 0 2.573 1.066c1.543 -.94 3.31 .826 2.37 2.37a1.724 1.724 0 0 0 1.065 2.572c1.756 .426 1.756 2.924 0 3.35a1.724 1.724 0 0 0 -1.066 2.573c.94 1.543 -.826 3.31 -2.37 2.37a1.724 1.724 0 0 0 -2.572 1.065c-.426 1.756 -2.924 1.756 -3.35 0a1.724 1.724 0 0 0 -2.573 -1.066c-1.543 .94 -3.31 -.826 -2.37 -2.37a1.724 1.724 0 0 0 -1.065 -2.572c-1.756 -.426 -1.756 -2.924 0 -3.35a1.724 1.724 0 0 0 1.066 -2.573c-.94 -1.543 .826 -3.31 2.37 -2.37c1 .608 2.296 .07 2.572 -1.065",
                "M9 12a3 3 0 1 0 6 0a3 3 0 0 0 -6 0",
            ],
            Shape::Tick => &["M5 12l5 5l10 -10"],
            Shape::Right => &["M9 6l6 6l-6 6"],
            Shape::Left => &["M15 6l-6 6l6 6"],
            Shape::Down => &["M6 9l6 6l6 -6"],
            Shape::Lock => &[
                "M5 13a2 2 0 0 1 2 -2h10a2 2 0 0 1 2 2v6a2 2 0 0 1 -2 2h-10a2 2 0 0 1 -2 -2v-6",
                "M11 16a1 1 0 1 0 2 0a1 1 0 0 0 -2 0",
                "M8 11v-4a4 4 0 1 1 8 0v4",
            ],
            Shape::Eye => &[
                "M10 12a2 2 0 1 0 4 0a2 2 0 0 0 -4 0",
                "M21 12c-2.4 4 -5.4 6 -9 6c-3.6 0 -6.6 -2 -9 -6c2.4 -4 5.4 -6 9 -6c3.6 0 6.6 2 9 6",
            ],
            Shape::Calendar => &[
                "M4 7a2 2 0 0 1 2 -2h12a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-12",
                "M16 3v4",
                "M8 3v4",
                "M4 11h16",
                "M11 15h1",
                "M12 15v3",
            ],
            Shape::Close => &["M18 6l-12 12", "M6 6l12 12"],
            Shape::Send => &["M12 5l0 14", "M18 11l-6 -6", "M6 11l6 -6"],
            Shape::Bolt => &[
                "M16 7h1a2 2 0 0 1 2 2v.5a.5 .5 0 0 0 .5 .5a.5 .5 0 0 1 .5 .5v3a.5 .5 0 0 1 -.5 .5a.5 .5 0 0 0 -.5 .5v.5a2 2 0 0 1 -2 2h-2",
                "M8 7h-2a2 2 0 0 0 -2 2v6a2 2 0 0 0 2 2h1",
                "M12 8l-2 4h3l-2 4",
            ],
        }
    }
}

/// A panel glyph at `stroke` (on the 24 grid).
pub fn shape(shape: Shape, stroke: f32) -> Rc<Glyph> {
    drawn(stroke, shape.paths())
}

fn drawn(stroke: f32, paths: &[&str]) -> Rc<Glyph> {
    let body: String = paths.iter().map(|d| format!("<path d=\"{d}\"/>")).collect();
    Glyph::new(stroke, &body)
}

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
    body.push_str("<path d=\"M12 18l.01 0\"/>");
    Glyph::new(1.75, &body)
}

/// Something being done (17, stroke 2.6): a quarter of a circle over a faint one.
pub fn busy() -> Rc<Glyph> {
    Glyph::new(
        2.6,
        "<circle cx=\"12\" cy=\"12\" r=\"9\" stroke-opacity=\".25\"/>\
         <path d=\"M12 3a9 9 0 019 9\"/>",
    )
}

/// A Bluetooth device's glyph by its kind (None: the Bluetooth shape or the theme's
/// computer is used instead).
pub fn device(kind: Kind) -> Option<Rc<Glyph>> {
    let paths: &[&str] = match kind {
        Kind::Audio => &[
            "M4 15a2 2 0 0 1 2 -2h1a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-1a2 2 0 0 1 -2 -2l0 -3",
            "M15 15a2 2 0 0 1 2 -2h1a2 2 0 0 1 2 2v3a2 2 0 0 1 -2 2h-1a2 2 0 0 1 -2 -2l0 -3",
            "M4 15v-3a8 8 0 0 1 16 0v3",
        ],
        Kind::Speaker => &[
            "M5 5a2 2 0 0 1 2 -2h10a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-10a2 2 0 0 1 -2 -2l0 -14",
            "M9 14a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
            "M12 7l0 .01",
        ],
        Kind::Keyboard => &[
            "M2 8a2 2 0 0 1 2 -2h16a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2l0 -8",
            "M6 10l0 .01",
            "M10 10l0 .01",
            "M14 10l0 .01",
            "M18 10l0 .01",
            "M6 14l0 .01",
            "M18 14l0 .01",
            "M10 14l4 .01",
        ],
        Kind::Mouse => &[
            "M6 7a4 4 0 0 1 4 -4h4a4 4 0 0 1 4 4v10a4 4 0 0 1 -4 4h-4a4 4 0 0 1 -4 -4l0 -10",
            "M12 7l0 4",
        ],
        Kind::Phone => &[
            "M6 5a2 2 0 0 1 2 -2h8a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-8a2 2 0 0 1 -2 -2v-14",
            "M11 4h2",
            "M12 17v.01",
        ],
        Kind::Display => &[
            "M3 5a1 1 0 0 1 1 -1h16a1 1 0 0 1 1 1v10a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1v-10",
            "M7 20h10",
            "M9 16v4",
            "M15 16v4",
        ],
        Kind::Computer | Kind::Other => return None,
    };
    Some(drawn(1.75, paths))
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
        let mut all: Vec<Rc<Glyph>> = vec![signal(1), signal(2), signal(3), busy()];
        for kind in [
            Kind::Audio,
            Kind::Speaker,
            Kind::Keyboard,
            Kind::Mouse,
            Kind::Phone,
            Kind::Display,
        ] {
            all.push(device(kind).expect("a glyph"));
        }
        use Shape::*;
        for s in [
            Wifi,
            WifiOff,
            Wired,
            Bluetooth,
            Moon,
            HalfCircle,
            Microphone,
            MicrophoneOff,
            Cup,
            Speaker,
            SpeakerOff,
            Sun,
            Split,
            Gear,
            Tick,
            Right,
            Left,
            Down,
            Lock,
            Eye,
            Calendar,
            Close,
            Send,
            Bolt,
        ] {
            all.push(shape(s, 1.75));
        }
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
        assert!(device(Kind::Other).is_none());
    }
}
