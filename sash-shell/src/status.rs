// SPDX-License-Identifier: Apache-2.0

//! The dock's status button (docs/design.md, "Dock", the bottom dock close-up 10): one
//! 55 x 55 button that opens quick settings, showing the network in use, the volume
//! and the power source. Network and volume sit side by side (21 each, 3 apart, at
//! 6,7 and 28,7), power centred beneath them (21 x 11 at 17,33).
//!
//! The glyphs are the mockup's own shapes, drawn from the live state:
//! - network: the wired glyph whenever a cable is in (even with Wi-Fi on); else Wi-Fi,
//!   its arcs lit by the signal's strength and the rest dim; else offline (dim arcs
//!   crossed by a slash);
//! - volume: the speaker with two waves, lit by the level; a cross while muted;
//! - power: the battery filled to its level, red under 15%; a bolt while it charges;
//!   a plug on a computer with no battery.
//!
//! The colours are the theme's text token (at 85%, dim parts at 40%) and the danger
//! token; the picture is drawn again only when the state or the theme changes.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_ui::icon::{IconRaster, IconSource, svg};

/// The button's side and corner radius.
pub const BUTTON: i32 = 55;
pub const RADIUS: f32 = 13.0;
/// The glyphs' opacity, lit and dim (the mockup's white 85% and 40%).
const LIT: f32 = 0.85;
const DIM: f32 = 0.40;
/// Under this many percent the battery is drawn in the danger colour.
pub const LOW_BATTERY: u8 = 15;

/// The network in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    Offline,
    /// A Wi-Fi connection is being made.
    Connecting,
    Wired,
    /// Connected to Wi-Fi, at this signal strength (0 to 100).
    Wifi(u8),
}

/// The output's volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// Where the power comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Power {
    /// No battery: it runs from the wall.
    #[default]
    Mains,
    Battery {
        percent: u8,
        charging: bool,
    },
}

/// What the button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub network: Network,
    /// None: not known yet (or no sound server): the speaker with dim waves.
    pub volume: Option<Volume>,
    pub power: Power,
}

/// How many Wi-Fi arcs are lit at a strength (the dot always is): one from any
/// signal, two from 40%, three from 70%.
pub fn wifi_arcs(strength: u8) -> usize {
    match strength {
        70.. => 3,
        40.. => 2,
        _ => 1,
    }
}

/// How many speaker waves are lit at a volume: none at 0, one up to 49%, two from 50%.
pub fn volume_waves(percent: u8) -> usize {
    match percent {
        0 => 0,
        1..=49 => 1,
        _ => 2,
    }
}

impl Status {
    /// The button's accessible name: what it opens and what it shows.
    pub fn name(&self) -> String {
        let network = match self.network {
            Network::Offline => "offline".to_owned(),
            Network::Connecting => "connecting".to_owned(),
            Network::Wired => "wired".to_owned(),
            Network::Wifi(s) => format!("Wi-Fi {s}%"),
        };
        let volume = match self.volume {
            None => String::new(),
            Some(v) if v.muted => ", sound muted".to_owned(),
            Some(v) => format!(", volume {}%", v.percent),
        };
        let power = match self.power {
            Power::Mains => String::new(),
            Power::Battery { percent, charging } => format!(
                ", battery {percent}%{}",
                if charging { ", charging" } else { "" }
            ),
        };
        format!("Quick settings: {network}{volume}{power}")
    }

    /// The picture as SVG, in `text` (the theme's text token) and `danger`.
    pub fn svg(&self, text: sash_theme::Color, danger: sash_theme::Color) -> String {
        let ink = hex(text);
        let red = hex(danger);
        let lit = format!("stroke=\"{ink}\" stroke-opacity=\"{LIT}\"");
        let dim = format!("stroke=\"{ink}\" stroke-opacity=\"{DIM}\"");
        let fill_lit = format!("fill=\"{ink}\" fill-opacity=\"{LIT}\" stroke=\"none\"");
        let fill_dim = format!("fill=\"{ink}\" fill-opacity=\"{DIM}\" stroke=\"none\"");
        let mut out = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"55\" height=\"55\" \
             viewBox=\"0 0 55 55\" fill=\"none\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\">",
        );
        // Network: a 24 grid drawn 21 wide at 5,8.
        out.push_str("<g transform=\"translate(6 7) scale(0.875)\" stroke-width=\"1.7\">");
        const ARCS: [&str; 3] = [
            "M8.8 16a4.7 4.7 0 016.4 0",
            "M5.6 12.6a9.2 9.2 0 0112.8 0",
            "M2.5 9.2a13.5 13.5 0 0119 0",
        ];
        match self.network {
            Network::Wired => {
                for (x, y) in [(9.0, 3.6), (3.2, 15.4), (14.8, 15.4)] {
                    out.push_str(&format!(
                        "<rect x=\"{x}\" y=\"{y}\" width=\"6\" height=\"5\" rx=\"1.4\" {lit}/>"
                    ));
                }
                out.push_str(&format!(
                    "<path d=\"M12 8.6V12M6.2 15.4V12h11.6v3.4\" {lit}/>"
                ));
            }
            Network::Wifi(strength) => {
                let shown = wifi_arcs(strength);
                for (i, d) in ARCS.iter().enumerate() {
                    let paint = if i < shown { &lit } else { &dim };
                    out.push_str(&format!("<path d=\"{d}\" {paint}/>"));
                }
                out.push_str(&format!(
                    "<circle cx=\"12\" cy=\"19.4\" r=\"1.2\" {fill_lit}/>"
                ));
            }
            Network::Connecting | Network::Offline => {
                for d in ARCS {
                    out.push_str(&format!("<path d=\"{d}\" {dim}/>"));
                }
                out.push_str(&format!(
                    "<circle cx=\"12\" cy=\"19.4\" r=\"1.2\" {fill_dim}/>"
                ));
                if self.network == Network::Offline {
                    out.push_str(&format!("<path d=\"M4.6 3.8l14.8 16.4\" {lit}/>"));
                }
            }
        }
        out.push_str("</g>");
        // Volume: at 28,7.
        out.push_str("<g transform=\"translate(28 7) scale(0.875)\" stroke-width=\"1.7\">");
        out.push_str(&format!(
            "<path d=\"M4 9.6h3.4L12 6v12l-4.6-3.6H4z\" {lit}/>"
        ));
        const WAVES: [&str; 2] = ["M15.4 9.2a4.2 4.2 0 010 5.6", "M18 6.8a7.8 7.8 0 010 10.4"];
        match self.volume {
            Some(v) if v.muted => {
                out.push_str(&format!(
                    "<path d=\"M15.6 9.6l4.8 4.8M20.4 9.6l-4.8 4.8\" {lit}/>"
                ));
            }
            volume => {
                let shown = volume.map_or(0, |v| volume_waves(v.percent));
                for (i, d) in WAVES.iter().enumerate() {
                    let paint = if i < shown { &lit } else { &dim };
                    out.push_str(&format!("<path d=\"{d}\" {paint}/>"));
                }
            }
        }
        out.push_str("</g>");
        // Power: a 23 x 12 grid drawn 21 x 11 at 17,33.
        out.push_str("<g transform=\"translate(17 33) scale(0.913 0.917)\" stroke-width=\"1.63\">");
        match self.power {
            Power::Mains => {
                out.push_str(&format!("<path d=\"M1 6h4.6\" {lit}/>"));
                out.push_str(&format!(
                    "<path d=\"M5.6 6c0-2.5 2-4.5 4.5-4.5h4.2v9h-4.2c-2.5 0-4.5-2-4.5-4.5z\" \
                     {lit}/>"
                ));
                out.push_str(&format!("<path d=\"M14.3 3.7h5.2M14.3 8.3h5.2\" {lit}/>"));
            }
            Power::Battery { percent, charging } => {
                let low = percent < LOW_BATTERY && !charging;
                let (edge, body) = if low {
                    (
                        format!("stroke=\"{red}\""),
                        format!("fill=\"{red}\" stroke=\"none\""),
                    )
                } else {
                    (lit.clone(), fill_lit.clone())
                };
                out.push_str(&format!(
                    "<rect x=\"0.9\" y=\"0.9\" width=\"18.4\" height=\"10.2\" rx=\"3.2\" {edge}/>"
                ));
                out.push_str(&format!("<path d=\"M21.7 4.3v3.4\" {edge}/>"));
                if charging {
                    out.push_str(&format!(
                        "<path d=\"M11.4 2.7L7.5 6.5h2.6L8.8 9.3l3.9-3.8h-2.6z\" {body}/>"
                    ));
                } else {
                    // The inside is 13.6 wide; the level fills it from the left, never
                    // narrower than its own height's rounding allows.
                    let width = (13.6 * f32::from(percent.min(100)) / 100.0).max(2.4);
                    out.push_str(&format!(
                        "<rect x=\"3.3\" y=\"3.3\" width=\"{width:.2}\" height=\"5.4\" rx=\"1.3\" \
                         {body}/>"
                    ));
                }
            }
        }
        out.push_str("</g></svg>");
        out
    }
}

fn hex(c: sash_theme::Color) -> String {
    format!("#{:06X}", c.rgb & 0xFF_FFFF)
}

/// The status picture for an icon node: drawn once per size.
pub struct StatusIcon {
    svg: String,
    drawn: RefCell<HashMap<u32, Option<Rc<IconRaster>>>>,
}

impl StatusIcon {
    pub fn new(status: &Status, text: sash_theme::Color, danger: sash_theme::Color) -> Rc<Self> {
        Rc::new(Self {
            svg: status.svg(text, danger),
            drawn: RefCell::new(HashMap::new()),
        })
    }
}

impl IconSource for StatusIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        self.drawn
            .borrow_mut()
            .entry(px)
            .or_insert_with(|| {
                svg::render(self.svg.as_bytes(), px, svg::GUARD)
                    .ok()
                    .map(|p| Rc::new(IconRaster::Color(p.take())))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: sash_theme::Color = sash_theme::Theme::DARK.text;
    const DANGER: sash_theme::Color = sash_theme::Theme::DARK.danger;

    #[test]
    fn levels_light_their_parts() {
        assert_eq!(wifi_arcs(10), 1);
        assert_eq!(wifi_arcs(40), 2);
        assert_eq!(wifi_arcs(69), 2);
        assert_eq!(wifi_arcs(100), 3);
        assert_eq!(volume_waves(0), 0);
        assert_eq!(volume_waves(30), 1);
        assert_eq!(volume_waves(50), 2);
    }

    /// Every state draws within the SVG caps, and different states draw differently.
    #[test]
    fn every_state_draws() {
        let states = [
            Status::default(),
            Status {
                network: Network::Wired,
                volume: Some(Volume {
                    percent: 80,
                    muted: false,
                }),
                power: Power::Battery {
                    percent: 50,
                    charging: true,
                },
            },
            Status {
                network: Network::Wifi(30),
                volume: Some(Volume {
                    percent: 80,
                    muted: true,
                }),
                power: Power::Battery {
                    percent: 9,
                    charging: false,
                },
            },
            Status {
                network: Network::Wifi(90),
                volume: Some(Volume {
                    percent: 20,
                    muted: false,
                }),
                power: Power::Battery {
                    percent: 100,
                    charging: false,
                },
            },
        ];
        let mut seen = Vec::new();
        for s in states {
            let raster = StatusIcon::new(&s, TEXT, DANGER)
                .raster(55, 1.0)
                .expect("drawn");
            let IconRaster::Color(data) = &*raster else {
                panic!("a colour picture");
            };
            assert_eq!(data.len(), 55 * 55 * 4);
            assert!(data.chunks(4).any(|p| p[3] > 0), "{s:?}: something drawn");
            assert!(!seen.contains(data), "{s:?}: its own picture");
            seen.push(data.clone());
        }
    }

    /// A low battery uses the danger colour, a charging one never does.
    #[test]
    fn a_low_battery_is_red() {
        let low = |charging| Status {
            power: Power::Battery {
                percent: 9,
                charging,
            },
            ..Status::default()
        };
        let red = hex(DANGER);
        assert!(low(false).svg(TEXT, DANGER).contains(&red));
        assert!(!low(true).svg(TEXT, DANGER).contains(&red));
    }

    #[test]
    fn the_name_says_what_it_shows() {
        let s = Status {
            network: Network::Wifi(62),
            volume: Some(Volume {
                percent: 40,
                muted: false,
            }),
            power: Power::Battery {
                percent: 81,
                charging: true,
            },
        };
        assert_eq!(
            s.name(),
            "Quick settings: Wi-Fi 62%, volume 40%, battery 81%, charging"
        );
        assert_eq!(Status::default().name(), "Quick settings: offline");
    }
}
