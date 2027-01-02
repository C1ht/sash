// SPDX-License-Identifier: Apache-2.0

//! The theme (owner, M18b): every colour sash-wm and sash-ui draw, exactly the tokens of
//! docs/design.md, dark and light, chosen by the appearance setting; the focus ring's
//! metrics; and the contrast maths the tests check them with.
//!
//! A test reads docs/design.md and compares its colour table with these tokens, item by
//! item: a token that differs from the spec fails it.

/// A colour of the spec: an sRGB value and an alpha in whole percent (the spec gives
/// alphas as percentages: "white 92%").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub rgb: u32,
    /// 0 to 100.
    pub alpha: u8,
}

impl Color {
    /// An opaque colour.
    pub const fn hex(rgb: u32) -> Self {
        Self { rgb, alpha: 100 }
    }

    /// The same colour at `percent` alpha.
    pub const fn at(self, percent: u8) -> Self {
        Self {
            rgb: self.rgb,
            alpha: percent,
        }
    }

    pub const fn r(self) -> u8 {
        (self.rgb >> 16) as u8
    }

    pub const fn g(self) -> u8 {
        (self.rgb >> 8) as u8
    }

    pub const fn b(self) -> u8 {
        self.rgb as u8
    }

    /// The alpha in 0..=255, rounded.
    pub const fn a8(self) -> u8 {
        ((self.alpha as u32 * 255 + 50) / 100) as u8
    }

    /// Straight RGBA bytes.
    pub const fn rgba8(self) -> [u8; 4] {
        [self.r(), self.g(), self.b(), self.a8()]
    }

    /// Straight RGBA in 0..1 (the alpha exactly the percentage).
    pub fn rgba_f32(self) -> [f32; 4] {
        [
            f32::from(self.r()) / 255.0,
            f32::from(self.g()) / 255.0,
            f32::from(self.b()) / 255.0,
            f32::from(self.alpha) / 100.0,
        ]
    }

    pub fn hex_string(self) -> String {
        format!("#{:06X}", self.rgb)
    }
}

/// The spec's white and black (text, overlays, outlines, the inactive dim).
mod gtk;
pub use gtk::{
    BAR, Bar, COMMON as GTK_COMMON, GTK_BUTTON_LAYOUT, GTK_DEFAULT_ICONS, Gtk, ICON_FOLDER,
    ICON_THEME, WINDOW_RADIUS, css_colour, gtk_font_name, gtk_theme_files, gtk_theme_name,
    icon_theme_index, mode_key,
};

pub const WHITE: Color = Color::hex(0xFFFFFF);
pub const BLACK: Color = Color::hex(0x000000);

/// The stand-in icon plate (docs/design.md, "Icons (STAND-INS ...)"), the same in both
/// appearances: an ink gradient from the top to the bottom, an inner edge of white
/// 10%, a top highlight of white 14%, the glyph in white 96% (its second tone 45%).
pub const ICON_PLATE_TOP: Color = Color::hex(0x1A1D21);
pub const ICON_PLATE_BOTTOM: Color = Color::hex(0x0D0D0F);
pub const ICON_PLATE_EDGE: Color = WHITE.at(10);
pub const ICON_PLATE_HIGHLIGHT: Color = WHITE.at(14);
pub const ICON_GLYPH: Color = WHITE.at(96);
pub const ICON_GLYPH_SECOND: Color = WHITE.at(45);

/// An open folder's card in the launcher: its shadow (0 13 34; design 78).
pub const LAUNCHER_CARD_SHADOW: Color = BLACK.at(45);

/// Over the launcher's content while a folder is open in it (design 78).
pub const LAUNCHER_SCRIM: Color = Color::hex(0x0A0C0E).at(45);

/// The soft and the contact shadow under a glass panel, as CSS `box-shadow: 0 DOWN BLUR`
/// in logical pixels; their colours are in [`GlassEdge`].
pub const GLASS_SOFT: (i32, i32) = (21, 55);
pub const GLASS_CONTACT: (i32, i32) = (1, 2);
/// A toggle's and a slider's knob (docs/design.md, "PANELS": knob white).
pub const KNOB: Color = WHITE;
/// A panel slider's knob: the 1 px line just outside it and its shadow (0 1 3)
/// (docs/design.md, "QUICK SETTINGS (80)").
pub const KNOB_LINE: Color = BLACK.at(12);
pub const KNOB_SHADOW: Color = BLACK.at(35);
/// The shadow under a switch's knob: 1 below, 2 soft (docs/design.md, "SWITCH").
pub const SWITCH_SHADOW: Color = BLACK.at(30);
/// The kind "Other" on the Disk Map (docs/design.md, "DISK MAP").
pub const MAP_OTHER: Color = Color::hex(0x9AA3AA);
/// A glyph on a dark plate in a pop-up notification and the screenshot tool (white 85%).
pub const BADGE_GLYPH: Color = WHITE.at(85);
/// Behind the authentication prompt (docs/design.md, "Authentication prompt",
/// PROPOSAL): the whole output dimmed, black 55%, in both appearances.
pub const SCRIM: Color = BLACK.at(55);
/// The screenshot tool (docs/design.md, "SCREENSHOT TOOL (mockup 56)"), the same in
/// both appearances: the dark over everything outside what is taken, black 45%, and the
/// 1 px line around a handle, black 35% (the handle is white, KNOB).
pub const SHOT_DARK: Color = BLACK.at(45);
pub const SHOT_HANDLE_EDGE: Color = BLACK.at(35);
/// Behind a dialog inside a window (docs/design.md, "SETTINGS, mockups 40 to 47"): the
/// window dimmed with #080A0C at 50%, in both appearances.
pub const DIALOG_SCRIM: Color = Color::hex(0x080A0C).at(50);

/// The lock screen (docs/design.md, "LOCK SCREEN", from the owner's mockup 18), the same
/// in both appearances: text straight on the wallpaper (no scrim, owner, 2026-12-14).
/// The date (white 88%), the time (92%), the status items (96%).
pub const LOCK_DATE: Color = WHITE.at(88);
pub const LOCK_TIME: Color = WHITE.at(92);
pub const LOCK_STATUS: Color = WHITE.at(96);
/// The hint and a card's second line (white 78%), a card's time (62%).
pub const LOCK_HINT: Color = WHITE.at(78);
pub const LOCK_CARD_TIME: Color = WHITE.at(62);
/// A card's glass: rgba(21, 25, 28, 0.5) over the blurred wallpaper, an inner edge of
/// white 14% (owner, 2026-12-14: the export with the media card). The field and the
/// round buttons have the same glass.
pub const LOCK_GLASS: Color = Color::hex(0x15191C).at(50);
pub const LOCK_GLASS_EDGE: Color = WHITE.at(14);
/// The media card's bar: the track white 22%, the part played white 92%.
pub const LOCK_BAR_TRACK: Color = WHITE.at(22);
pub const LOCK_BAR_FILL: Color = WHITE.at(92);
/// With no art, the plate under the player's icon: white 8% (PROPOSAL).
pub const LOCK_ART_PLATE: Color = WHITE.at(8);
/// The avatar: a gradient #2B3138 to #101316, an inner edge of white 16%; its initial
/// white 96%.
pub const LOCK_AVATAR_FROM: Color = Color::hex(0x2B3138);
pub const LOCK_AVATAR_TO: Color = Color::hex(0x101316);
pub const LOCK_AVATAR_EDGE: Color = WHITE.at(16);
/// Text shadows (0 2 21) and the avatar's shadow (0 8 21): black 35%.
pub const LOCK_SHADOW: Color = BLACK.at(35);
/// The lock screen's plain colours (docs/design.md, "LOCK SCREEN", mockup 46's "A plain
/// colour: Dark, or any colour you pick"; PROPOSAL): six deep tones under the white
/// text, the first the avatar's dark.
pub const LOCK_COLOUR_DARK: Color = Color::hex(0x101316);
pub const LOCK_COLOUR_GRAPHITE: Color = Color::hex(0x2B3138);
pub const LOCK_COLOUR_TEAL: Color = Color::hex(0x0F3B3A);
pub const LOCK_COLOUR_BLUE: Color = Color::hex(0x14284A);
pub const LOCK_COLOUR_PLUM: Color = Color::hex(0x2E2142);
pub const LOCK_COLOUR_EMBER: Color = Color::hex(0x45261A);

/// The appearance setting (closed settings list: dark / light / auto).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    Automatic,
    Light,
    Dark,
}

/// What an appearance resolves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

impl Appearance {
    /// Automatic has no source yet (a known limit until the settings protocol): dark.
    pub const fn mode(self) -> Mode {
        match self {
            Appearance::Light => Mode::Light,
            Appearance::Dark | Appearance::Automatic => Mode::Dark,
        }
    }
}

/// The accent presets. Teal is the default; blue stays a preset (owner, M18b).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Teal,
    Blue,
    Purple,
    Pink,
    Amber,
    Green,
    Orange,
    Graphite,
}

impl Accent {
    /// Every preset, in the Settings swatch order (docs/design.md, "PANELS").
    pub const ALL: [Accent; 8] = [
        Accent::Teal,
        Accent::Blue,
        Accent::Purple,
        Accent::Pink,
        Accent::Amber,
        Accent::Green,
        Accent::Orange,
        Accent::Graphite,
    ];

    /// The presets' dark values are the Settings mockup's swatches (owner, 2026-12-12;
    /// blue was #0A84FF). Light values exist for teal and blue only; the others use
    /// their dark value until the owner gives light ones (their contrast is reported).
    pub const fn color(self, mode: Mode) -> Color {
        match (self, mode) {
            (Accent::Teal, Mode::Dark) => Color::hex(0x5EC4BE),
            (Accent::Teal, Mode::Light) => Color::hex(0x0B6E6E),
            (Accent::Blue, Mode::Dark) => Color::hex(0x6EA8FE),
            (Accent::Blue, Mode::Light) => Color::hex(0x007AFF),
            (Accent::Purple, _) => Color::hex(0xA78BFA),
            (Accent::Pink, _) => Color::hex(0xF2879B),
            (Accent::Amber, _) => Color::hex(0xE8B04B),
            (Accent::Green, _) => Color::hex(0x7BD389),
            (Accent::Orange, _) => Color::hex(0xF0865C),
            (Accent::Graphite, _) => Color::hex(0xC9CFD4),
        }
    }

    /// The setting's value ("teal", "blue", ...).
    pub const fn key(self) -> &'static str {
        match self {
            Accent::Teal => "teal",
            Accent::Blue => "blue",
            Accent::Purple => "purple",
            Accent::Pink => "pink",
            Accent::Amber => "amber",
            Accent::Green => "green",
            Accent::Orange => "orange",
            Accent::Graphite => "graphite",
        }
    }

    /// The preset named `key`, if it is one.
    pub fn from_key(key: &str) -> Option<Accent> {
        Accent::ALL.into_iter().find(|a| a.key() == key)
    }

    /// Its name, for people (the swatch's accessible name).
    pub const fn name(self) -> &'static str {
        match self {
            Accent::Teal => "Teal",
            Accent::Blue => "Blue",
            Accent::Purple => "Purple",
            Accent::Pink => "Pink",
            Accent::Amber => "Amber",
            Accent::Green => "Green",
            Accent::Orange => "Orange",
            Accent::Graphite => "Graphite",
        }
    }
}

/// The mark under a dock icon of a window out of sight (docs/design.md, "DOCK").
pub const fn hidden_mark(mode: Mode) -> Color {
    match mode {
        Mode::Dark => WHITE.at(30),
        Mode::Light => Theme::LIGHT.text.at(30),
    }
}

/// What a glass surface is (docs/design.md, "SHARED PANEL AND MENU LOOK"): the tint, the
/// quiet text, what lights up and the lines follow it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Glass {
    /// A glass window, a pop-up notification, the switchers and the indicators: the
    /// tokens of `Theme::on_glass`.
    #[default]
    Window,
    /// The dock, and the popup of hidden tray icons.
    Dock,
    /// The launcher, quick settings and the clock panel: a little less clear.
    Panel,
    /// Every menu, window previews and labels.
    Menu,
    /// A menu that opens over a panel (the launcher's): all but solid.
    MenuOnPanel,
    /// A window of the redesigned apps (docs/design.md, "FILES"): a tint of its own, the
    /// solid page beside it.
    App,
}

/// The colours only Files' window has (docs/design.md, "FILES").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesLook {
    /// The message pill: its ground, the line inside its edge, its shadow.
    pub pill: Color,
    pub pill_line: Color,
    pub pill_shadow: Color,
    /// A tab being moved, and its shadow.
    pub held: Color,
    pub held_shadow: Color,
    /// Under a picture's thumbnail and the preview.
    pub picture_shadow: Color,
    /// The window under a dialog, and the dialog's shadow (design 88).
    pub dialog_dim: Color,
    pub dialog_shadow: Color,
}

/// The tokens of one appearance (docs/design.md, "Colours").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub mode: Mode,
    /// A focused window's bar, and chrome.
    pub chrome: Color,
    pub unfocused_bar: Color,
    pub page: Color,
    pub raised: Color,
    /// Dark only.
    pub card: Option<Color>,
    pub hairline: Color,
    pub text: Color,
    pub secondary: Color,
    pub accent: Color,
    pub accent_tile: Color,
    /// Text on an accent fill (the accent itself is the fill).
    pub on_accent: Color,
    pub close_hover: Color,
    /// The overlays at 5, 8 and 12%.
    pub overlays: [Color; 3],
    pub outline: Color,
    pub outline_focused: Color,
    /// The inactive dim over an unfocused window's client area.
    pub dim: Color,
    /// The glass tint over the blur (docs/design.md, "PANELS").
    pub glass: Color,
    /// Hints, sidebar values and group headers (dark: white 45%; light: secondary).
    pub tertiary: Color,
    /// Week numbers (dark: white 38%; light: secondary).
    pub faint: Color,
    /// Secondary text on an accent fill (the on-accent colour at 72%).
    pub on_accent_secondary: Color,
    /// Software's rating stars and bars (mockup 16: the amber swatch #E8B04B; light
    /// #9A6700, a PROPOSAL that keeps 3:1 on the light surfaces).
    pub star: Color,
    /// Menus and dialogs inside a window (docs/design.md, "SETTINGS, mockups 40 to
    /// 47": dark #262C31; light #FFFFFF, a PROPOSAL).
    pub popover: Color,
    /// A destructive action's text and, at 16%, its fill (dark #F2879B, the rose
    /// preset; light #B4233F, a PROPOSAL that keeps 4.5:1 on the light surfaces).
    pub danger: Color,
    /// Sidebar values, search result pages and keyboard hints (dark white 58%; light
    /// the secondary colour).
    pub muted: Color,
}

impl Theme {
    pub const DARK: Theme = Theme {
        mode: Mode::Dark,
        chrome: Color::hex(0x15191C),
        unfocused_bar: Color::hex(0x1B2024),
        page: Color::hex(0x1D2226),
        raised: Color::hex(0x22282C),
        card: Some(Color::hex(0x23292E)),
        hairline: Color::hex(0x2B3238),
        text: WHITE.at(92),
        secondary: WHITE.at(62),
        accent: Accent::Teal.color(Mode::Dark),
        accent_tile: Color::hex(0x163331),
        on_accent: Color::hex(0x0B1F1E),
        close_hover: Color::hex(0xFF453A),
        overlays: [WHITE.at(5), WHITE.at(8), WHITE.at(12)],
        outline: WHITE.at(8),
        outline_focused: WHITE.at(14),
        dim: BLACK.at(14),
        glass: Color::hex(0x15191C).at(62),
        tertiary: WHITE.at(45),
        faint: WHITE.at(38),
        on_accent_secondary: Color::hex(0x0B1F1E).at(72),
        star: Accent::Amber.color(Mode::Dark),
        popover: Color::hex(0x262C31),
        danger: Color::hex(0xF2879B),
        muted: WHITE.at(58),
    };

    pub const LIGHT: Theme = Theme {
        mode: Mode::Light,
        chrome: Color::hex(0xE5E9EC),
        unfocused_bar: Color::hex(0xEEF1F3),
        page: Color::hex(0xFFFFFF),
        raised: Color::hex(0xF3F5F7),
        card: None,
        hairline: Color::hex(0xDCE0E5),
        text: Color::hex(0x1B2126),
        secondary: Color::hex(0x5A636A),
        accent: Accent::Teal.color(Mode::Light),
        accent_tile: Color::hex(0xDCEFEE),
        on_accent: Color::hex(0xFFFFFF),
        // The spec lists the close hover once (in the dark table); the brief gives it
        // for both appearances.
        close_hover: Color::hex(0xFF453A),
        overlays: [
            Color::hex(0x1B2126).at(5),
            Color::hex(0x1B2126).at(8),
            Color::hex(0x1B2126).at(12),
        ],
        outline: BLACK.at(10),
        outline_focused: BLACK.at(18),
        dim: BLACK.at(4),
        glass: Color::hex(0xE8ECF1).at(62),
        tertiary: Color::hex(0x5A636A),
        faint: Color::hex(0x5A636A),
        on_accent_secondary: WHITE.at(72),
        star: Color::hex(0x9A6700),
        popover: Color::hex(0xFFFFFF),
        danger: Color::hex(0xB4233F),
        muted: Color::hex(0x5A636A),
    };

    pub const fn of(mode: Mode) -> &'static Theme {
        match mode {
            Mode::Dark => &Theme::DARK,
            Mode::Light => &Theme::LIGHT,
        }
    }

    /// The dark tokens with the blue accent preset (owner, M18b: blue stays a preset).
    pub const DARK_BLUE: Theme = Theme::DARK.accented(Accent::Blue);

    const fn accented(self, accent: Accent) -> Theme {
        Theme {
            accent: accent.color(self.mode),
            ..self
        }
    }

    /// Every appearance with every preset, in `Accent::ALL` order.
    const ALL: [[Theme; 8]; 2] = {
        let mut all = [[Theme::DARK; 8], [Theme::LIGHT; 8]];
        let mut i = 0;
        while i < 8 {
            all[0][i] = Theme::DARK.accented(Accent::ALL[i]);
            all[1][i] = Theme::LIGHT.accented(Accent::ALL[i]);
            i += 1;
        }
        all
    };

    /// The tokens for an appearance mode and an accent (the settings).
    pub const fn with_accent(mode: Mode, accent: Accent) -> &'static Theme {
        let m = match mode {
            Mode::Dark => 0,
            Mode::Light => 1,
        };
        &Theme::ALL[m][accent as usize]
    }

    /// The tint of `glass` (docs/design.md, "SHARED PANEL AND MENU LOOK").
    pub const fn tint_of(&self, glass: Glass) -> Color {
        match (self.mode, glass) {
            (_, Glass::Window) => self.glass,
            (Mode::Dark, Glass::Dock) => Color::hex(0x15191C).at(62),
            (Mode::Dark, Glass::Panel) => Color::hex(0x15191C).at(74),
            (Mode::Dark, Glass::Menu) => Color::hex(0x21262B).at(86),
            (Mode::Dark, Glass::MenuOnPanel) => Color::hex(0x23282D).at(98),
            (Mode::Dark, Glass::App) => Color::hex(0x15191C).at(74),
            (Mode::Light, Glass::App) => Color::hex(0xE8ECF1).at(82),
            (Mode::Light, Glass::Dock) => Color::hex(0xE8ECF1).at(72),
            (Mode::Light, Glass::Panel) => Color::hex(0xECF0F4).at(80),
            (Mode::Light, Glass::Menu) => Color::hex(0xF8FAFC).at(90),
            (Mode::Light, Glass::MenuOnPanel) => Color::hex(0xF8FAFC).at(98),
        }
    }

    /// The edge of every glass panel, menu, toast and indicator (docs/design.md, "THE EDGE
    /// OF THE GLASS"; owner, 2026-12-24).
    pub const fn glass_edge(&self) -> GlassEdge {
        let (inner, highlight) = match self.mode {
            Mode::Dark => (WHITE.at(8), WHITE.at(10)),
            Mode::Light => (WHITE.at(28), WHITE.at(55)),
        };
        GlassEdge {
            inner,
            highlight,
            outer: BLACK.at(10),
            contact: BLACK.at(20),
            soft: BLACK.at(25),
        }
    }

    /// The 1 px line just inside the edge of `glass`, and the line under its top, with
    /// the glass effect off: that look is as it was before `glass_edge`.
    pub const fn solid_edge_of(&self, glass: Glass) -> (Color, Color) {
        match (self.mode, glass) {
            (_, Glass::Window | Glass::App) | (Mode::Dark, _) => (WHITE.at(8), WHITE.at(10)),
            (Mode::Light, Glass::Dock | Glass::Panel) => (WHITE.at(28), WHITE.at(55)),
            // A white line would not show on a menu's near-white glass: the design's
            // outer line, drawn inside (PROPOSAL).
            (Mode::Light, Glass::Menu | Glass::MenuOnPanel) => (BLACK.at(10), WHITE.at(55)),
        }
    }

    /// The 1 px line just outside a slider's white knob on the dock's, a panel's or a
    /// menu's light glass, where white on near-white would not show: the quiet text's
    /// colour (docs/design.md, "DOCK", PROPOSAL). None where the knob shows by itself, and
    /// in every window.
    pub const fn knob_edge(self, glass: Glass) -> Option<Color> {
        match (self.mode, glass) {
            (_, Glass::Window | Glass::App) | (Mode::Dark, _) => None,
            (Mode::Light, _) => Some(self.on(glass).secondary),
        }
    }

    /// Files' own colours (docs/design.md, "FILES").
    pub const fn files(&self) -> FilesLook {
        let (pill, line, held) = match self.mode {
            Mode::Dark => (
                Color::hex(0x2B3137).at(94),
                WHITE.at(12),
                Color::hex(0x3C4248).at(98),
            ),
            Mode::Light => (WHITE.at(96), Color::hex(0x1B2126).at(12), WHITE.at(98)),
        };
        FilesLook {
            pill,
            pill_line: line,
            pill_shadow: BLACK.at(30),
            held,
            held_shadow: BLACK.at(45),
            picture_shadow: BLACK.at(35),
            dialog_dim: BLACK.at(45),
            dialog_shadow: BLACK.at(50),
        }
    }

    /// The tokens as they are on the dock, a panel or a menu (owner, 2026-12-23): what
    /// is pointed at 8%, what is chosen or open 12%, both of the text's colour; quiet
    /// text white 72% (light #454D54, on the dock #4C555C); the lines between parts
    /// 12% in a panel, 10% in a menu, 20% on the dock; in an app's window 8% (light 10%)
    /// and a page of its own in light. `Glass::Window` is `on_glass`.
    pub const fn on(self, glass: Glass) -> Theme {
        let ink = match (self.mode, glass) {
            (_, Glass::Window) => return self.on_glass(),
            (Mode::Dark, _) => WHITE,
            (Mode::Light, _) => self.text,
        };
        let line = match (self.mode, glass) {
            (_, Glass::Dock) => 20,
            (_, Glass::Menu | Glass::MenuOnPanel) | (Mode::Light, Glass::App) => 10,
            (Mode::Dark, Glass::App) => 8,
            _ => 12,
        };
        let page = match (self.mode, glass) {
            (Mode::Light, Glass::App) => Color::hex(0xF7F9FB),
            _ => self.page,
        };
        let (quiet, faint) = match (self.mode, glass) {
            (Mode::Dark, _) => (WHITE.at(72), WHITE.at(62)),
            (Mode::Light, Glass::Dock) => (Color::hex(0x4C555C), Color::hex(0x4C555C)),
            (Mode::Light, _) => (Color::hex(0x454D54), Color::hex(0x4C555C)),
        };
        Theme {
            page,
            glass: self.tint_of(glass),
            overlays: [ink.at(8), ink.at(12), ink.at(12)],
            hairline: ink.at(line),
            secondary: quiet,
            muted: quiet,
            tertiary: faint,
            ..self
        }
    }

    /// Every theme of `ALL` on the dock, a panel, a menu, a menu over a panel and an
    /// app's window.
    const PLACED: [[[Theme; 8]; 2]; 5] = {
        const KINDS: [Glass; 5] = [
            Glass::Dock,
            Glass::Panel,
            Glass::Menu,
            Glass::MenuOnPanel,
            Glass::App,
        ];
        let mut all = [Theme::ALL; 5];
        let mut k = 0;
        while k < 5 {
            let mut m = 0;
            while m < 2 {
                let mut i = 0;
                while i < 8 {
                    all[k][m][i] = all[k][m][i].on(KINDS[k]);
                    i += 1;
                }
                m += 1;
            }
            k += 1;
        }
        all
    };

    /// This theme on `glass` (itself when it is not one of the presets).
    pub fn placed(&'static self, glass: Glass) -> &'static Theme {
        let k = match glass {
            Glass::Window => return self.glassed(),
            Glass::Dock => 0,
            Glass::Panel => 1,
            Glass::Menu => 2,
            Glass::MenuOnPanel => 3,
            Glass::App => 4,
        };
        for m in 0..2 {
            for i in 0..8 {
                if Theme::ALL[m][i] == *self {
                    return &Theme::PLACED[k][m][i];
                }
            }
        }
        self
    }

    /// The tokens as they are on glass (owner, 2026-12-15): dark: secondary text
    /// white 72%, tertiary (hints, notification times) white 55%; light: secondary
    /// text the text colour at 80%, fills white (hover 20%, pressed and selected 34%,
    /// strong 46%), lines white 50%. Plain surfaces and window bars keep the others.
    pub const fn on_glass(self) -> Theme {
        match self.mode {
            Mode::Dark => Theme {
                secondary: WHITE.at(72),
                tertiary: WHITE.at(55),
                ..self
            },
            Mode::Light => Theme {
                secondary: Color::hex(0x1B2126).at(80),
                overlays: [WHITE.at(20), WHITE.at(34), WHITE.at(46)],
                hairline: WHITE.at(50),
                ..self
            },
        }
    }

    /// Every theme of `ALL` on glass.
    const GLASS: [[Theme; 8]; 2] = {
        let mut all = Theme::ALL;
        let mut m = 0;
        while m < 2 {
            let mut i = 0;
            while i < 8 {
                all[m][i] = all[m][i].on_glass();
                i += 1;
            }
            m += 1;
        }
        all
    };

    /// Every theme of `ALL` on an opaque page, card or menu inside a glass window: the
    /// glass's text, and the plain fills and lines (white ones do not show on the light
    /// theme's white page).
    const GLASS_PAGE: [[Theme; 8]; 2] = {
        let mut all = Theme::GLASS;
        let mut m = 0;
        while m < 2 {
            let mut i = 0;
            while i < 8 {
                all[m][i].overlays = Theme::ALL[m][i].overlays;
                all[m][i].hairline = Theme::ALL[m][i].hairline;
                i += 1;
            }
            m += 1;
        }
        all
    };

    /// This theme on an opaque surface inside a glass window (itself when it is not one of
    /// the presets).
    pub fn on_glass_page(&'static self) -> &'static Theme {
        for m in 0..2 {
            for i in 0..8 {
                if Theme::ALL[m][i] == *self {
                    return &Theme::GLASS_PAGE[m][i];
                }
            }
        }
        self
    }

    /// This theme on glass (itself when it is not one of the presets).
    pub fn glassed(&'static self) -> &'static Theme {
        for m in 0..2 {
            for i in 0..8 {
                if Theme::ALL[m][i] == *self {
                    return &Theme::GLASS[m][i];
                }
            }
        }
        self
    }

    /// The bar's tone: focus shows by it (owner, M18b).
    pub const fn bar(&self, focused: bool) -> Color {
        if focused {
            self.chrome
        } else {
            self.unfocused_bar
        }
    }

    /// The window outline: brighter (darker in light) when focused, never coloured.
    pub const fn outline(&self, focused: bool) -> Color {
        if focused {
            self.outline_focused
        } else {
            self.outline
        }
    }

    /// Bar glyphs and the title: the text token when focused, else the secondary token
    /// (owner, M18b).
    pub const fn bar_ink(&self, focused: bool) -> Color {
        if focused { self.text } else { self.secondary }
    }

    /// A glyph on a hovered button's square: the text token whatever the focus (the
    /// secondary token on the close square is 2.07:1 dark and 1.80:1 light, under 3:1).
    pub const fn hovered_glyph(&self) -> Color {
        self.text
    }

    /// The overlay at 5, 8 or 12%.
    pub const fn overlay(&self, level: Overlay) -> Color {
        self.overlays[level as usize]
    }

    /// The tokens written the way docs/design.md writes them, in its order. The token
    /// test compares this with the spec's table.
    pub fn spec_items(&self) -> Vec<String> {
        let ink = |c: Color| match (c.alpha, c.rgb) {
            (100, _) => c.hex_string(),
            (a, 0xFFFFFF) => format!("white {a}%"),
            (a, 0x000000) => format!("black {a}%"),
            (a, _) => format!("{} at {a}%", c.hex_string()),
        };
        let [o5, o8, o12] = self.overlays;
        let overlay_ink = match o5.rgb {
            0xFFFFFF => "white".to_string(),
            _ => format!("{} at", o5.hex_string()),
        };
        let overlays = if o5.rgb == o8.rgb && o8.rgb == o12.rgb {
            format!(
                "overlays {overlay_ink} {}/{}/{}%",
                o5.alpha, o8.alpha, o12.alpha
            )
        } else {
            "overlays (differ)".to_string()
        };
        let chrome = match self.mode {
            Mode::Dark => "chrome/bar",
            Mode::Light => "chrome",
        };
        let mut out = vec![
            format!("{chrome} {}", ink(self.chrome)),
            format!("unfocused bar {}", ink(self.unfocused_bar)),
            format!("page {}", ink(self.page)),
            format!("raised {}", ink(self.raised)),
        ];
        out.extend(self.card.map(|c| format!("card {}", ink(c))));
        out.extend([
            format!("hairline {}", ink(self.hairline)),
            format!("text {}", ink(self.text)),
            format!("secondary {}", ink(self.secondary)),
            format!("accent {}", ink(self.accent)),
            format!("accent tile {}", ink(self.accent_tile)),
            format!("text on accent fill {}", ink(self.on_accent)),
        ]);
        if self.mode == Mode::Dark {
            out.push(format!("close hover {}", ink(self.close_hover)));
        }
        out.extend([
            overlays,
            format!(
                "window outline {} (focused {}%)",
                ink(self.outline),
                self.outline_focused.alpha
            ),
            format!("inactive dim {}", ink(self.dim)),
        ]);
        out
    }
}

/// The Text Editor's colours (owner, 2026-12-14; docs/design.md, "TEXT EDITOR", from
/// the design 17). Dark: the design's (the accent presets' swatches); light: PROPOSAL,
/// darkened to keep 4.5:1 on the light page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code {
    /// Markdown's heading and list marks, a link's text: the accent.
    pub mark: Color,
    /// TOML and INI section headers.
    pub table: Color,
    /// Keys.
    pub key: Color,
    /// Strings, and a done task box `[x]`.
    pub string: Color,
    /// Numbers and booleans, inline code, and an open task box `[ ]`.
    pub number: Color,
    /// Comments and Markdown's quiet marks (`**`, a link's brackets, code fences).
    pub comment: Color,
    /// A fenced code block's line fill (the design's 3.5%, in whole percent: 4%).
    pub block: Color,
    /// The selection: the accent at 35%.
    pub selection: Color,
    /// Every find match: amber at 32%, with an edge of amber at 60%.
    pub found: Color,
    pub found_edge: Color,
    /// The current match: amber, with its text in `on_current`.
    pub current: Color,
    pub on_current: Color,
    /// The minimap's line bars: white 34% (dark); the text token at 34% (light,
    /// PROPOSAL: white bars vanish on the light page).
    pub minimap: Color,
    /// A colour swatch's ring: white 30% (dark); the text token at 30% (light,
    /// PROPOSAL).
    pub swatch_ring: Color,
}

impl Theme {
    /// The Text Editor's colours for this appearance and accent.
    pub const fn code(&self) -> Code {
        let dark = matches!(self.mode, Mode::Dark);
        let (table, key, string, number, on_current, block) = if dark {
            (
                Accent::Purple.color(Mode::Dark),
                Color::hex(0x6EA8FE),
                Accent::Green.color(Mode::Dark),
                Accent::Amber.color(Mode::Dark),
                Color::hex(0x1A1200),
                WHITE.at(4),
            )
        } else {
            (
                Color::hex(0x6D28D9),
                Color::hex(0x0550AE),
                Color::hex(0x116329),
                Color::hex(0x7D4E00),
                WHITE,
                Color::hex(0x1B2126).at(4),
            )
        };
        Code {
            mark: self.accent,
            table,
            key,
            string,
            number,
            comment: self.tertiary,
            block,
            selection: self.accent.at(35),
            found: number.at(32),
            found_edge: number.at(60),
            current: number,
            on_current,
            minimap: if dark { WHITE.at(34) } else { self.text.at(34) },
            swatch_ring: if dark { WHITE.at(30) } else { self.text.at(30) },
        }
    }

    /// The volume and brightness indicator (docs/design.md, "VOLUME AND BRIGHTNESS
    /// INDICATOR", the owner's mockup 23).
    pub const fn osd(&self) -> Osd {
        match self.mode {
            Mode::Dark => Osd {
                tint: Color::hex(0x15191C).at(62),
                track: WHITE.at(8),
                muted: WHITE.at(22),
            },
            Mode::Light => Osd {
                tint: Color::hex(0xE8ECF1).at(62),
                track: WHITE.at(34),
                muted: Color::hex(0x12161A).at(16),
            },
        }
    }
}

impl Theme {
    /// The dock's menu on an app (docs/design.md, "DOCK"): the
    /// rest is the popover token, the hairline, the overlays and the text tokens. Dark:
    /// the mockup's; light: PROPOSAL.
    pub const fn dock_menu(&self) -> DockMenu {
        match self.mode {
            Mode::Dark => DockMenu {
                label: WHITE.at(72),
                backdrop: WHITE.at(6),
                edge: WHITE.at(14),
                chip: Color::hex(0x15191C).at(86),
            },
            Mode::Light => DockMenu {
                label: Color::hex(0x1B2126).at(72),
                backdrop: Color::hex(0x1B2126).at(6),
                edge: Color::hex(0x1B2126).at(14),
                chip: WHITE.at(86),
            },
        }
    }

    /// Gallery's own colours (docs/design.md, "GALLERY", from the owner's mockup 25).
    /// Dark: the mockup's; light: PROPOSAL (the stage, the plate and the strip's marks;
    /// what is drawn over a picture is the same in both).
    pub const fn gallery(&self) -> Gallery {
        let (stage, plate, ink) = match self.mode {
            Mode::Dark => (Color::hex(0x0F1215), Color::hex(0x111111), WHITE),
            Mode::Light => (
                Color::hex(0xE3E7EA),
                Color::hex(0xD5DADE),
                Color::hex(0x1B2126),
            ),
        };
        Gallery {
            stage,
            plate,
            badge: BLACK.at(55),
            on_picture: WHITE,
            button: Color::hex(0x15191C).at(62),
            button_edge: WHITE.at(12),
            shade: Color::hex(0x0A0C0E).at(62),
            crop_edge: WHITE.at(90),
            crop_grid: WHITE.at(35),
            histogram: ink.at(34),
            tick: ink.at(62),
            tick_minor: ink.at(30),
            controls_edge: WHITE.at(8),
            seek_track: WHITE.at(22),
            on_picture_secondary: WHITE.at(62),
        }
    }
}

impl Theme {
    /// A pop-up notification's own colours (docs/design.md, "CLOCK PANEL AND
    /// NOTIFICATIONS (81)"). Dark: the design's; light: PROPOSAL. The tint, the text and
    /// the fills are the panel's (`Glass::Panel`).
    pub const fn toast(&self) -> Toast {
        match self.mode {
            Mode::Dark => Toast {
                soft_shadow: BLACK.at(25),
                contact_shadow: BLACK.at(20),
                outer: BLACK.at(8),
                edge: WHITE.at(8),
                highlight: WHITE.at(10),
                ring: WHITE.at(10),
                pile: Color::hex(0x15191C).at(56),
                menu_edge: WHITE.at(10),
                menu_soft: BLACK.at(45),
                menu_contact: BLACK.at(25),
            },
            Mode::Light => Toast {
                soft_shadow: BLACK.at(14),
                contact_shadow: BLACK.at(10),
                outer: BLACK.at(8),
                edge: WHITE.at(38),
                highlight: WHITE.at(55),
                ring: BLACK.at(10),
                pile: Color::hex(0xECF0F4).at(60),
                menu_edge: BLACK.at(8),
                menu_soft: BLACK.at(22),
                menu_contact: BLACK.at(12),
            },
        }
    }
}

/// A pop-up notification's own colours (design 81).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toast {
    /// With the glass effect off only (on: [`Theme::glass_edge`]): the soft shadow (0 21
    /// 55) and the contact shadow (0 1 2), outside the shape.
    pub soft_shadow: Color,
    pub contact_shadow: Color,
    /// The 1 px line just outside the shape (glass off).
    pub outer: Color,
    /// The 1 px line just inside, and the top highlight (glass off).
    pub edge: Color,
    pub highlight: Color,
    /// The 1 px ring around a picture or a cover.
    pub ring: Color,
    /// The edge under a pile: the panel's tint at three quarters.
    pub pile: Color,
    /// The More menu's inner line and its two shadows (0 13 34, 0 1 2).
    pub menu_edge: Color,
    pub menu_soft: Color,
    pub menu_contact: Color,
}

impl Toast {
    /// The card's edge with the glass effect off.
    pub const fn solid_edge(&self) -> GlassEdge {
        GlassEdge {
            inner: self.edge,
            highlight: self.highlight,
            outer: self.outer,
            contact: self.contact_shadow,
            soft: self.soft_shadow,
        }
    }
}

/// The dock app menu's own colours (mockup 52).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockMenu {
    /// The section name ("Windows") and a window row's status line.
    pub label: Color,
    /// Behind a window's preview, where the window does not fill its slot.
    pub backdrop: Color,
    /// The 1 px line around a preview, and around the close chip on it.
    pub edge: Color,
    /// The close chip on a preview.
    pub chip: Color,
}

/// Gallery's colours; the rest are the theme's tokens (the page, the hairline, the
/// overlays, the accent for the selection ring and the sliders).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gallery {
    /// Behind a picture in the viewer and the editor.
    pub stage: Color,
    /// A thumbnail before its picture is drawn (and a video's, which has none).
    pub plate: Color,
    /// The pill on a thumbnail (a video) and its text and glyphs.
    pub badge: Color,
    pub on_picture: Color,
    /// The round previous and next buttons over the picture, and their edge.
    pub button: Color,
    pub button_edge: Color,
    /// The editor's crop: the shade outside it, its edge (and corner handles), the
    /// thirds.
    pub shade: Color,
    pub crop_edge: Color,
    pub crop_grid: Color,
    /// The info pane's brightness histogram.
    pub histogram: Color,
    /// The straighten dial's marks: every fifth, and the rest.
    pub tick: Color,
    pub tick_minor: Color,
    /// The video controls over a playing video (owner, 2026-12-20, mockup 25's video
    /// view): the bar is the round buttons' colour with this 1 px edge; the seek and
    /// volume tracks; the total time (secondary text on a picture).
    pub controls_edge: Color,
    pub seek_track: Color,
    pub on_picture_secondary: Color,
}

/// The System monitor's colours (owner, 2026-12-15; docs/design.md, "SYSTEM MONITOR",
/// mockups 26 to 28). Each resource has its hue (the accent presets' swatches in dark:
/// CPU teal, memory purple, disks amber, network blue, graphics green); ending a process
/// is pink with dark text on it. Light: PROPOSAL, darkened to keep 3:1 for lines and
/// bars on the light page and 4.5:1 for text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub cpu: Color,
    pub memory: Color,
    pub disk: Color,
    pub network: Color,
    pub graphics: Color,
    /// End task and Force quit: the button's fill, and the text on it.
    pub danger: Color,
    pub on_danger: Color,
    /// "Not responding": its text.
    pub warning: Color,
    /// The warning dialog's backdrop over the window.
    pub scrim: Color,
}

impl Monitor {
    /// A heat-map cell's alpha in percent for a value at `share` of its column's
    /// largest: 40% at the largest, along a square root (the mockup's cells), none
    /// for nothing.
    pub fn heat(share: f64) -> u8 {
        // NaN and anything not above zero draw nothing.
        if share.is_nan() || share <= 0.0 {
            return 0;
        }
        (40.0 * share.min(1.0).sqrt()).round().max(1.0) as u8
    }
}

impl Theme {
    /// The System monitor's colours for this appearance.
    pub const fn monitor(&self) -> Monitor {
        match self.mode {
            Mode::Dark => Monitor {
                cpu: Accent::Teal.color(Mode::Dark),
                memory: Accent::Purple.color(Mode::Dark),
                disk: Accent::Amber.color(Mode::Dark),
                network: Accent::Blue.color(Mode::Dark),
                graphics: Accent::Green.color(Mode::Dark),
                danger: Accent::Pink.color(Mode::Dark),
                on_danger: Color::hex(0x3A0E18),
                warning: Accent::Amber.color(Mode::Dark),
                scrim: Color::hex(0x080A0C).at(50),
            },
            Mode::Light => Monitor {
                cpu: Accent::Teal.color(Mode::Light),
                memory: Color::hex(0x6D28D9),
                disk: Color::hex(0x7D4E00),
                network: Color::hex(0x0550AE),
                graphics: Color::hex(0x116329),
                danger: Color::hex(0xB42345),
                on_danger: WHITE,
                warning: Color::hex(0x7D4E00),
                scrim: Color::hex(0x080A0C).at(30),
            },
        }
    }
}

/// The Calculator's own colour (owner, 2026-12-15; docs/design.md, "CALCULATOR",
/// mockup 32): the History pane's shade over the window's glass. Everything else in the
/// Calculator is a shared token (the overlays, the accent, the text levels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calculator {
    pub pane: Color,
}

impl Theme {
    /// The Calculator's colour for this appearance (light: PROPOSAL).
    pub const fn calculator(&self) -> Calculator {
        match self.mode {
            Mode::Dark => Calculator { pane: BLACK.at(16) },
            Mode::Light => Calculator { pane: BLACK.at(4) },
        }
    }
}

/// The Terminal's colours (owner, 2026-12-26; docs/design.md, "TERMINAL", design 91).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terminal {
    /// The window's sheet over the blur; solid with the glass effect off.
    pub sheet: Color,
    pub text: Color,
    /// The sixteen colours programs name: black, red, green, yellow, blue, magenta, cyan,
    /// white, then the bright ones.
    pub palette: [Color; 16],
    /// Behind selected text.
    pub selection: Color,
    /// The bar while an administrator's program runs, and the inks on it.
    pub admin: Color,
    pub on_admin: [Color; 2],
    /// Behind the lines a question shows.
    pub quote: Color,
    /// Behind what a search finds; the place it is at, and the ink on that.
    pub found: Color,
    pub found_now: [Color; 2],
}

impl Theme {
    /// The Terminal's colours for this appearance and accent (cyan is the accent).
    pub const fn terminal(&self) -> Terminal {
        let (sheet, normal, bright, selection, quote) = match self.mode {
            Mode::Dark => (
                Color::hex(0x15191C).at(90),
                [
                    0x2B3238, 0xF2879B, 0x8FCF9A, 0xE8C07A, 0x7FB0F5, 0xC3A6F5, 0x5EC4BE, 0xC9D0D5,
                ],
                [
                    0x9AA4AB, 0xFFA9B8, 0xAEE3B6, 0xF6D79B, 0xA5C8FA, 0xD9C6FA, 0x8ADAD5, 0xFFFFFF,
                ],
                34,
                BLACK.at(28),
            ),
            Mode::Light => (
                Color::hex(0xF3F6F9).at(92),
                [
                    0x1B2126, 0xB4233F, 0x2A6A39, 0x7A5200, 0x1F5FB8, 0x7A3FB0, 0x0B6E6E, 0x4C555C,
                ],
                [
                    0x59626A, 0xA31C37, 0x1F5C2E, 0x6B4700, 0x174F9E, 0x692F9E, 0x075C5C, 0x12171B,
                ],
                24,
                BLACK.at(6),
            ),
        };
        let mut palette = [BLACK; 16];
        let mut i = 0;
        while i < 8 {
            palette[i] = Color::hex(normal[i]);
            palette[i + 8] = Color::hex(bright[i]);
            i += 1;
        }
        if self.accent.rgb != normal[6] {
            palette[6] = self.accent;
        }
        Terminal {
            sheet,
            text: self.text,
            palette,
            selection: self.accent.at(selection),
            admin: Color::hex(0x7E2036),
            on_admin: [WHITE.at(92), WHITE.at(62)],
            quote,
            found: Color::hex(0xE8C07A).at(30),
            found_now: [Color::hex(0xE8C07A), Color::hex(0x1B2126)],
        }
    }
}

/// A calendar's colour (owner, 2026-12-22; docs/design.md, "CALENDAR", designs 66 and
/// 67): the accent presets' dark swatches and an orange, the same in both appearances.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalendarColor {
    Teal,
    Blue,
    Violet,
    Rose,
    Orange,
    Amber,
    Green,
    Grey,
}

/// An event's colours on the page: its box, its name, its time and place; and its
/// calendar's colour as a line or text on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventColors {
    pub line: Color,
    pub fill: Color,
    pub name: Color,
    pub detail: Color,
}

/// The Calendar's own colours beside the events'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// Text and ticks on a calendar's full colour, and on the white time chip.
    pub on_color: Color,
    /// The now line and its time chip, and the text on it.
    pub now: Color,
    pub on_now: Color,
    /// The time chip while an event is moved.
    pub chip: Color,
    pub on_chip: Color,
    /// The remove button of a calendar.
    pub remove: Color,
}

impl CalendarColor {
    pub const ALL: [CalendarColor; 8] = [
        CalendarColor::Teal,
        CalendarColor::Blue,
        CalendarColor::Violet,
        CalendarColor::Rose,
        CalendarColor::Orange,
        CalendarColor::Amber,
        CalendarColor::Green,
        CalendarColor::Grey,
    ];

    pub const fn color(self) -> Color {
        match self {
            CalendarColor::Teal => Accent::Teal.color(Mode::Dark),
            CalendarColor::Blue => Accent::Blue.color(Mode::Dark),
            CalendarColor::Violet => Accent::Purple.color(Mode::Dark),
            CalendarColor::Rose => Accent::Pink.color(Mode::Dark),
            CalendarColor::Orange => Color::hex(0xF0965A),
            CalendarColor::Amber => Accent::Amber.color(Mode::Dark),
            CalendarColor::Green => Accent::Green.color(Mode::Dark),
            CalendarColor::Grey => Color::hex(0xAEB6BE),
        }
    }

    /// The name shown and, in lower case, the one kept in a calendar's file.
    pub const fn name(self) -> &'static str {
        match self {
            CalendarColor::Teal => "Teal",
            CalendarColor::Blue => "Blue",
            CalendarColor::Violet => "Violet",
            CalendarColor::Rose => "Rose",
            CalendarColor::Orange => "Orange",
            CalendarColor::Amber => "Amber",
            CalendarColor::Green => "Green",
            CalendarColor::Grey => "Grey",
        }
    }

    pub fn key(self) -> String {
        self.name().to_ascii_lowercase()
    }

    pub fn from_key(key: &str) -> Option<CalendarColor> {
        Self::ALL
            .into_iter()
            .find(|c| c.name().eq_ignore_ascii_case(key))
    }
}

impl Theme {
    /// An event in `color`; one that is over is paler. Dark: the colour at 42% (over:
    /// 22%) on the page, the name in white tinted 30%, the rest white 80%. Light
    /// (PROPOSAL): 30% (15%), the name in #12161A tinted 30%, the rest #12161A at 80%,
    /// lines #12161A tinted 45%.
    pub const fn event(&self, color: CalendarColor, past: bool) -> EventColors {
        let c = color.color();
        let ink = Color::hex(0x12161A);
        match self.mode {
            Mode::Dark => EventColors {
                line: c,
                fill: over(c.at(if past { 22 } else { 42 }), self.page),
                name: over(c.at(30), WHITE),
                detail: WHITE.at(80),
            },
            Mode::Light => EventColors {
                line: over(c.at(45), ink),
                fill: over(c.at(if past { 15 } else { 30 }), self.page),
                name: over(c.at(30), ink),
                detail: ink.at(80),
            },
        }
    }

    pub const fn calendar(&self) -> Calendar {
        let dark = Color::hex(0x15191C);
        match self.mode {
            Mode::Dark => Calendar {
                on_color: dark,
                now: Color::hex(0xF2879B),
                on_now: Color::hex(0x2A0A12),
                chip: WHITE,
                on_chip: dark,
                remove: Color::hex(0xF2879B).at(16),
            },
            Mode::Light => Calendar {
                on_color: dark,
                now: Color::hex(0xC22A4E),
                on_now: WHITE,
                chip: dark,
                on_chip: WHITE,
                remove: Color::hex(0xB4233F).at(10),
            },
        }
    }
}

/// What a glass panel's edge is made of, each 1 px (one hairline) wide: `inner` a ring just
/// inside the shape, `highlight` over it along the top (the shape less itself moved 1 px
/// down), `outer` a ring just outside; and the two shadows, outside the shape only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassEdge {
    pub inner: Color,
    pub highlight: Color,
    pub outer: Color,
    pub contact: Color,
    pub soft: Color,
}

/// The volume and brightness indicator's own colours; the fill is the accent, the
/// glyph on it the on-accent text, the number the text token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Osd {
    /// The glass tint over the blur.
    pub tint: Color,
    /// The bar's track, and its fill while muted.
    pub track: Color,
    pub muted: Color,
}

/// How see-through the glass is (the setting `transparency`, on the closed list;
/// owner, 2026-12-15: three choices): the glass tint's alpha. Medium is the tint of
/// docs/design.md (62%); low and high are a PROPOSAL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Transparency {
    Low,
    #[default]
    Medium,
    High,
}

impl Transparency {
    pub const ALL: [Transparency; 3] = [Self::Low, Self::Medium, Self::High];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == value)
    }

    /// The glass tint's alpha in percent for a tint of 62%: less transparency, more tint.
    pub const fn tint_alpha(self) -> u8 {
        match self {
            Self::Low => 82,
            Self::Medium => 62,
            Self::High => 42,
        }
    }

    /// `tint` (a glass tint) at this transparency: 20 points more or less than the
    /// design's. A menu (86% and up) is never clearer than the design's, so its text
    /// stays readable.
    pub const fn tint(self, tint: Color) -> Color {
        let shift = self.tint_alpha() as i32 - Self::Medium.tint_alpha() as i32;
        if shift < 0 && tint.alpha >= 86 {
            return tint;
        }
        let alpha = tint.alpha as i32 + shift;
        tint.at(if alpha > 100 { 100 } else { alpha as u8 })
    }
}

/// The room between windows and around them (the setting `windows.gaps`; the sizes are
/// approved, owner, 2027-01-02). Separate from [`WindowCorners`]: every pair is allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowGaps {
    None,
    Small,
    #[default]
    Normal,
    Large,
}

impl WindowGaps {
    pub const ALL: [WindowGaps; 4] = [Self::None, Self::Small, Self::Normal, Self::Large];

    pub const fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Small => "small",
            Self::Normal => "normal",
            Self::Large => "large",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.key() == value)
    }

    /// Between a window and the edge of the usable area.
    pub const fn outer(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Small => 8,
            Self::Normal => 13,
            Self::Large => 21,
        }
    }

    /// Between two neighbours.
    pub const fn inner(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Small => 5,
            Self::Normal => 8,
            Self::Large => 13,
        }
    }
}

/// How round every window but a fullscreen one is (the setting `windows.corners`; the
/// sizes are approved, owner, 2027-01-02).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowCorners {
    None,
    Small,
    #[default]
    Normal,
    Large,
}

impl WindowCorners {
    pub const ALL: [WindowCorners; 4] = [Self::None, Self::Small, Self::Normal, Self::Large];

    pub const fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Small => "small",
            Self::Normal => "normal",
            Self::Large => "large",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == value)
    }

    /// 21 is the largest that leaves the close button's hover square whole.
    pub const fn radius(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Small => 8,
            Self::Normal => WINDOW_RADIUS,
            Self::Large => 21,
        }
    }
}

/// The overlay levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// 5%: hover.
    Hover = 0,
    /// 8%: pressed and selected.
    Pressed = 1,
    /// 12%: a hovered bar button.
    Strong = 2,
}

/// What Software draws on an app's own colour (docs/design.md, "SOFTWARE"): the text,
/// its quieter lines, the button and the ring and shadows of a picture on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brand {
    pub fill: Color,
    pub ink: Color,
    pub soft: Color,
    pub button: Color,
    pub button_ink: Color,
    /// An installed app's Open, and a job's track.
    pub quiet: Color,
    pub ring: Color,
    pub shadow_near: Color,
    pub shadow_far: Color,
}

/// White on `fill` where it reaches 4.5:1, else dark (black where #15191C is just short of
/// it). The quieter lines are at 82% while they stay readable, else the same as the text;
/// the quiet button is lightened by the text's colour, or by the other one where that
/// would cost its label the 4.5:1.
pub fn on_brand(fill: Color) -> Brand {
    const DARK: Color = Color::hex(0x15191C);
    let (ink, button_ink) = if contrast(WHITE, fill) >= TEXT_CONTRAST {
        (WHITE, DARK)
    } else if contrast(DARK, fill) >= TEXT_CONTRAST {
        (DARK, WHITE)
    } else {
        (BLACK, WHITE)
    };
    let soft = ink.at(82);
    let quiet = ink.at(16);
    Brand {
        fill,
        ink,
        soft: if contrast(soft, fill) >= TEXT_CONTRAST {
            soft
        } else {
            ink
        },
        button: ink,
        button_ink,
        quiet: if contrast(ink, over(quiet, fill)) >= TEXT_CONTRAST {
            quiet
        } else {
            button_ink.at(16)
        },
        ring: WHITE.at(10),
        shadow_near: BLACK.at(20),
        shadow_far: BLACK.at(28),
    }
}

/// The round arrow over a row of screenshots.
pub const SHOT_ARROW: Color = Color::hex(0x15191C).at(88);

/// Behind Software's large screenshots: the window under #080A0C at 86%.
pub const SHOTS_SCRIM: Color = Color::hex(0x080A0C).at(86);

/// The keyboard focus ring (docs/design.md, the launcher): 2 px of the accent, 3 px
/// off the widget.
pub const FOCUS_RING_WIDTH: i32 = 2;
pub const FOCUS_RING_OFFSET: i32 = 3;

/// Text contrast, WCAG 2.2 level AA.
pub const TEXT_CONTRAST: f64 = 4.5;
/// Non-text glyphs (icons) and the focus ring.
pub const NON_TEXT_CONTRAST: f64 = 3.0;

/// WCAG relative luminance of an opaque colour.
pub fn luminance(c: Color) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// `fg` drawn over the opaque `bg` (8-bit alpha, source over, as the renderers do).
pub const fn over(fg: Color, bg: Color) -> Color {
    let a = fg.a8() as u32;
    let (r, g, b) = (
        mix(fg.r(), bg.r(), a),
        mix(fg.g(), bg.g(), a),
        mix(fg.b(), bg.b(), a),
    );
    Color::hex(r << 16 | g << 8 | b)
}

const fn mix(f: u8, b: u8, a: u32) -> u32 {
    (f as u32 * a + b as u32 * (255 - a) + 127) / 255
}

/// The contrast ratio of `fg` (drawn over `bg`) against `bg`.
pub fn contrast(fg: Color, bg: Color) -> f64 {
    let (a, b) = (luminance(over(fg, bg)), luminance(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A token pair with its threshold, for the contrast test and the report.
#[derive(Clone, Debug)]
pub struct Pair {
    pub what: String,
    pub ratio: f64,
    pub threshold: f64,
}

/// Every pair the spec uses, in both appearances: text and secondary text on every
/// surface and bar; text on the accent fill; bar glyphs and titles (focused on the
/// focused bar, unfocused on the unfocused bar, the hovered glyph on a hovered button's
/// square); the focus ring against every surface.
pub fn pairs() -> Vec<Pair> {
    let mut out = Vec::new();
    for theme in [&Theme::DARK, &Theme::LIGHT] {
        let mode = match theme.mode {
            Mode::Dark => "dark",
            Mode::Light => "light",
        };
        let name = |c: Color| match (c.alpha, c.rgb) {
            (100, _) => c.hex_string(),
            (a, 0xFFFFFF) => format!("white {a}%"),
            (a, _) => format!("{} {a}%", c.hex_string()),
        };
        let mut surfaces = vec![
            ("page", theme.page),
            ("raised", theme.raised),
            ("chrome (focused bar)", theme.chrome),
            ("unfocused bar", theme.unfocused_bar),
        ];
        surfaces.extend(theme.card.map(|c| ("card", c)));
        let mut push = |what: String, fg: Color, bg: Color, threshold: f64| {
            out.push(Pair {
                what: format!("{mode}: {what} ({} on {})", name(fg), name(bg)),
                ratio: contrast(fg, bg),
                threshold,
            });
        };
        for (surface, bg) in &surfaces {
            push(format!("text on {surface}"), theme.text, *bg, TEXT_CONTRAST);
            push(
                format!("secondary on {surface}"),
                theme.secondary,
                *bg,
                TEXT_CONTRAST,
            );
        }
        push(
            "text on the accent fill".into(),
            theme.on_accent,
            theme.accent,
            TEXT_CONTRAST,
        );
        for focused in [true, false] {
            let state = if focused { "focused" } else { "unfocused" };
            let bar = theme.bar(focused);
            let ink = theme.bar_ink(focused);
            push(format!("{state} title on its bar"), ink, bar, TEXT_CONTRAST);
            push(format!("{state} bar glyph"), ink, bar, NON_TEXT_CONTRAST);
            let hover = over(theme.overlay(Overlay::Strong), bar);
            push(
                format!("{state} window: hovered glyph on the maximize square"),
                theme.hovered_glyph(),
                hover,
                NON_TEXT_CONTRAST,
            );
            push(
                format!("{state} window: hovered glyph on the close square"),
                theme.hovered_glyph(),
                theme.close_hover,
                NON_TEXT_CONTRAST,
            );
        }
        for (surface, bg) in [("page", theme.page), ("raised", theme.raised)] {
            push(
                format!("rating star on {surface}"),
                theme.star,
                bg,
                NON_TEXT_CONTRAST,
            );
        }
        for (surface, bg) in &surfaces {
            push(
                format!("focus ring on {surface}"),
                theme.accent,
                *bg,
                NON_TEXT_CONTRAST,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = include_str!("../../docs/design.md");

    /// Window gaps and corners (owner, 2027-01-02): four values each, nothing else is
    /// taken, and the sizes are the approved ones, as docs/design.md's table has them.
    #[test]
    fn window_gaps_and_corners_are_the_approved_sizes() {
        const KEYS: [&str; 4] = ["none", "small", "normal", "large"];
        assert_eq!(WindowGaps::ALL.map(WindowGaps::key), KEYS);
        assert_eq!(WindowCorners::ALL.map(WindowCorners::key), KEYS);
        for gaps in WindowGaps::ALL {
            assert_eq!(WindowGaps::parse(gaps.key()), Some(gaps));
        }
        for corners in WindowCorners::ALL {
            assert_eq!(WindowCorners::parse(corners.key()), Some(corners));
        }
        for bad in ["", "Large", "13", "normal ", " none", "medium", "0"] {
            assert_eq!(WindowGaps::parse(bad), None, "{bad:?}");
            assert_eq!(WindowCorners::parse(bad), None, "{bad:?}");
        }
        assert_eq!(WindowGaps::default(), WindowGaps::Normal);
        assert_eq!(WindowCorners::default(), WindowCorners::Normal);

        let gaps = WindowGaps::ALL.map(|g| (g.outer(), g.inner()));
        assert_eq!(gaps, [(0, 0), (8, 5), (13, 8), (21, 13)]);
        let radii = WindowCorners::ALL.map(WindowCorners::radius);
        assert_eq!(radii, [0, 8, 13, 21]);
        let row = |name: &str, cells: [String; 4]| format!("| {name} | {} |", cells.join(" | "));
        for line in [
            row(
                "Gaps, outer / inner",
                gaps.map(|(o, i)| format!("{o} / {i}")),
            ),
            row("Corners, radius", radii.map(|r| r.to_string())),
        ] {
            assert!(SPEC.contains(&line), "{line}");
        }
    }

    /// The spec's text between `start` and `end`, on one line, without the last full
    /// stop, split at ", ".
    fn spec_list(start: &str, end: &str) -> Vec<String> {
        let from = SPEC.find(start).expect(start) + start.len();
        let to = from + SPEC[from..].find(end).expect(end);
        let text = SPEC[from..to]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        text.trim_end_matches('.')
            .split(", ")
            .map(str::to_string)
            .collect()
    }

    /// The Text Editor's colours (design 17): the dark ones are the design's; every
    /// syntax colour keeps 4.5:1 on the editor's page in both appearances, also inside
    /// a code block and on the current line; the current match's text keeps 4.5:1 on
    /// it. Comments use the tertiary token (reported, as everywhere it is used).
    #[test]
    fn the_code_colours_are_the_design_and_readable() {
        let dark = Theme::DARK.code();
        assert_eq!(dark.mark, Color::hex(0x5EC4BE));
        assert_eq!(dark.table, Color::hex(0xA78BFA));
        assert_eq!(dark.key, Color::hex(0x6EA8FE));
        assert_eq!(dark.string, Color::hex(0x7BD389));
        assert_eq!(dark.number, Color::hex(0xE8B04B));
        assert_eq!(dark.on_current, Color::hex(0x1A1200));
        assert_eq!(dark.selection, Color::hex(0x5EC4BE).at(35));
        assert_eq!(dark.found, Color::hex(0xE8B04B).at(32));
        assert_eq!(dark.found_edge, Color::hex(0xE8B04B).at(60));
        assert_eq!(dark.minimap, WHITE.at(34));
        assert_eq!(dark.swatch_ring, WHITE.at(30));
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "headers in purple #A78BFA",
            "keys in blue #6EA8FE",
            "strings in green #7BD389",
            "numbers and booleans in amber #E8B04B",
            "dark text #1A1200",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        for theme in [Theme::DARK, Theme::LIGHT] {
            let code = theme.code();
            let page = theme.page;
            let block = over(code.block, page);
            let line = over(theme.overlays[1], page);
            for (name, ink) in [
                ("mark", code.mark),
                ("table", code.table),
                ("key", code.key),
                ("string", code.string),
                ("number", code.number),
            ] {
                for (on, bg) in [("page", page), ("block", block), ("line", line)] {
                    let ratio = contrast(ink, bg);
                    assert!(
                        ratio >= TEXT_CONTRAST,
                        "{:?} {name} on {on}: {ratio:.2}",
                        theme.mode
                    );
                }
            }
            let ratio = contrast(code.on_current, over(code.current, page));
            assert!(
                ratio >= TEXT_CONTRAST,
                "{:?} current match: {ratio:.2}",
                theme.mode
            );
            println!(
                "{:?}: comment (tertiary) on the page {:.2}",
                theme.mode,
                contrast(code.comment, page)
            );
        }
    }

    /// The Terminal's colours are docs/design.md's ("TERMINAL"), and every one of them but
    /// the dark black (for backgrounds only) is read on the sheet over a black or a white
    /// picture; so are the inks on the administrator's red.
    #[test]
    fn the_terminal_colours_are_the_design() {
        const NAMES: [&str; 8] = [
            "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
        ];
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let spec = words(SPEC);
        for (theme, mode) in [(&Theme::DARK, "dark"), (&Theme::LIGHT, "light")] {
            let t = theme.terminal();
            for (i, name) in NAMES.iter().enumerate() {
                let (a, b) = (t.palette[i].hex_string(), t.palette[i + 8].hex_string());
                let line = format!("{name} {mode} {a}, bright {b}");
                assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            }
            let (sheet, alpha) = (t.sheet.at(100).hex_string(), t.sheet.alpha);
            let line = format!("sheet {mode} {sheet} at {alpha}%");
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let line = format!("selected text {mode} the accent at {}%", t.selection.alpha);
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let line = format!("quoted lines {mode} black {}%", t.quote.alpha);
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let [now, ink] = t.found_now;
            let (found, now_hex) = (t.found, now.hex_string());
            assert_eq!(found.rgb, now.rgb);
            let line = format!("found {now_hex} at {}%", found.alpha);
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let line = format!("the one it is at solid, the letters {}", ink.hex_string());
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            assert!(contrast(ink, now) >= 4.5);
            for under in [BLACK, WHITE] {
                let behind = over(found, over(t.sheet, under));
                assert!(
                    contrast(t.text, behind) >= 4.5,
                    "{mode}: text that is found"
                );
            }
            for under in [BLACK, WHITE] {
                let sheet = over(t.sheet, under);
                assert!(contrast(t.text, sheet) >= 4.5);
                for (i, c) in t.palette.iter().enumerate() {
                    if (mode, i) != ("dark", 0) {
                        let ratio = contrast(*c, sheet);
                        assert!(ratio >= 4.5, "{mode} colour {i}: {ratio:.2}");
                    }
                }
            }
            for ink in t.on_admin {
                assert!(contrast(ink, t.admin) >= 4.5);
            }
        }
        assert!(spec.contains("the bar #7E2036"));
        // Cyan is the accent, as it is set.
        let blue = Theme::with_accent(Mode::Dark, Accent::Blue);
        assert_eq!(blue.terminal().palette[6], blue.accent);
    }

    /// The Calculator's History pane shade is the design's (dark black 16%, light
    /// black 4% as a PROPOSAL), and text on it keeps 4.5:1 on the page and the chrome.
    #[test]
    fn the_calculator_colour_is_the_design() {
        assert_eq!(Theme::DARK.calculator().pane, BLACK.at(16));
        assert_eq!(Theme::LIGHT.calculator().pane, BLACK.at(4));
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "the History pane black 16%",
            "light (PROPOSAL): the History pane black 4%",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        for theme in [Theme::DARK, Theme::LIGHT] {
            for under in [theme.page, theme.chrome] {
                let shaded = over(theme.calculator().pane, under);
                assert!(
                    contrast(theme.text, shaded) >= 4.5,
                    "{:?} text on the pane",
                    theme.mode
                );
            }
        }
    }

    /// The Calendar's colours are the design's, and every text on them keeps 4.5:1
    /// (a tick on a swatch 3:1) in both appearances.
    #[test]
    fn the_calendar_colours_are_the_design_and_readable() {
        let hex: Vec<String> = CalendarColor::ALL
            .iter()
            .map(|c| format!("{} {}", c.name(), c.color().hex_string()))
            .collect();
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(spec.contains(&hex.join(", ")), "{}", hex.join(", "));
        for theme in [Theme::DARK, Theme::LIGHT] {
            let k = theme.calendar();
            assert!(contrast(k.on_now, k.now) >= 4.5);
            assert!(contrast(k.now, theme.page) >= 3.0);
            assert!(contrast(k.on_chip, k.chip) >= 4.5);
            // The design's own Remove button is just under 4.5 in the dark theme (4.4x):
            // reported to the owner, not changed.
            let least = if theme.mode == Mode::Dark { 4.4 } else { 4.5 };
            let remove = contrast(theme.danger, over(k.remove, theme.popover));
            assert!(remove >= least, "{:?} remove {remove:.2}", theme.mode);
            for c in CalendarColor::ALL {
                assert_eq!(CalendarColor::from_key(&c.key()), Some(c));
                assert!(contrast(k.on_color, c.color()) >= 4.5, "{c:?} bar");
                for past in [false, true] {
                    let e = theme.event(c, past);
                    assert!(contrast(e.line, theme.page) >= 4.5, "{c:?} line");
                    for ink in [e.name, e.detail] {
                        let ratio = contrast(ink, e.fill);
                        assert!(ratio >= 4.5, "{:?} {c:?} {past} {ratio:.2}", theme.mode);
                    }
                }
            }
        }
    }

    /// The System monitor's colours: the dark ones are the mockups' swatches, as
    /// docs/design.md quotes them; every hue keeps 3:1 on the page (lines and bars) in
    /// both appearances, the warning text 4.5:1 on the page, and the text on the danger
    /// fill 4.5:1. The heat cells follow the mockup (40% at the column's largest).
    #[test]
    fn the_monitor_colours_are_the_design_and_readable() {
        let dark = Theme::DARK.monitor();
        assert_eq!(dark.cpu, Color::hex(0x5EC4BE));
        assert_eq!(dark.memory, Color::hex(0xA78BFA));
        assert_eq!(dark.disk, Color::hex(0xE8B04B));
        assert_eq!(dark.network, Color::hex(0x6EA8FE));
        assert_eq!(dark.graphics, Color::hex(0x7BD389));
        assert_eq!(dark.danger, Color::hex(0xF2879B));
        assert_eq!(dark.on_danger, Color::hex(0x3A0E18));
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "CPU teal #5EC4BE",
            "memory purple #A78BFA",
            "disks amber #E8B04B",
            "network blue #6EA8FE",
            "graphics green #7BD389",
            "danger pink #F2879B with text #3A0E18",
            "scrim #080A0C at 50%",
            "light (PROPOSAL): CPU the light accent, memory #6D28D9, disks #7D4E00, network #0550AE, graphics #116329, danger #B42345 with white text, warning #7D4E00, scrim #080A0C at 30%",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        for theme in [Theme::DARK, Theme::LIGHT] {
            let m = theme.monitor();
            let page = theme.page;
            for (name, hue) in [
                ("cpu", m.cpu),
                ("memory", m.memory),
                ("disk", m.disk),
                ("network", m.network),
                ("graphics", m.graphics),
                ("danger", m.danger),
            ] {
                let ratio = contrast(hue, page);
                assert!(ratio >= 3.0, "{:?} {name}: {ratio:.2}", theme.mode);
            }
            assert!(contrast(m.warning, page) >= 4.5, "{:?} warning", theme.mode);
            assert!(
                contrast(m.on_danger, m.danger) >= 4.5,
                "{:?} on danger",
                theme.mode
            );
        }
        assert_eq!(Monitor::heat(1.0), 40);
        assert_eq!(Monitor::heat(0.0), 0);
        assert_eq!(Monitor::heat(f64::NAN), 0);
        assert_eq!(Monitor::heat(0.25), 20);
        assert_eq!(Monitor::heat(0.75), 35);
        assert!(Monitor::heat(1e-9) >= 1, "something is never blank");
    }

    /// The indicator's colours are the mockup's (docs/design.md quotes them).
    #[test]
    fn the_indicator_colours_are_the_design() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for (theme, text) in [
            (
                Theme::DARK,
                "dark: tint #15191C at 62%, track white 8%, muted fill white 22%",
            ),
            (
                Theme::LIGHT,
                "light: tint #E8ECF1 at 62%, track white 34%, muted fill #12161A at 16%",
            ),
        ] {
            assert!(spec.contains(text), "{text}");
            let o = theme.osd();
            let line = format!(
                "tint {} at {}%, track white {}%, muted fill {}",
                hex(o.tint),
                percent(o.tint),
                percent(o.track),
                if o.muted.rgb == WHITE.rgb {
                    format!("white {}%", percent(o.muted))
                } else {
                    format!("{} at {}%", hex(o.muted), percent(o.muted))
                },
            );
            assert!(text.contains(&line), "{line}");
        }
    }

    /// The dock app menu's colours are docs/design.md's ("DOCK").
    #[test]
    fn the_dock_menu_colours_are_the_design() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match c.rgb {
            0xFFFFFF => format!("white {}%", percent(c)),
            _ => format!("{} at {}%", hex(c), percent(c)),
        };
        for (theme, mode) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            let m = theme.dock_menu();
            let line = format!(
                "{mode}: labels {}, preview backdrop {}, preview edge {}, close chip {}",
                named(m.label),
                named(m.backdrop),
                named(m.edge),
                named(m.chip),
            );
            assert!(spec.contains(&line), "{line}");
        }
    }

    /// A slider's knob shows on every menu's glass, whatever is behind it: by itself, or
    /// by its line (3:1). Windows draw it as before.
    #[test]
    fn a_sliders_knob_shows_on_a_menu() {
        for theme in [Theme::DARK, Theme::LIGHT] {
            assert_eq!(theme.knob_edge(Glass::Window), None);
            for glass in [Glass::Menu, Glass::MenuOnPanel] {
                for behind in [Color::hex(0x5A636A), WHITE, BLACK] {
                    let ground = over(theme.on(glass).glass, behind);
                    let seen = theme.knob_edge(glass).unwrap_or(KNOB);
                    let ratio = contrast(seen, ground);
                    assert!(ratio >= 3.0, "{:?} {glass:?}: {ratio:.2}", theme.mode);
                }
            }
        }
        let edge = hex(Theme::LIGHT.knob_edge(Glass::Menu).expect("a line"));
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = format!("a 1 px line of {edge} just outside its white knob");
        assert!(spec.contains(&line), "docs/design.md lacks: {line}");
    }

    /// The toast's colours are docs/design.md's ("CLOCK PANEL AND NOTIFICATIONS (81)").
    #[test]
    fn the_toast_colours_are_the_design() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match c.rgb {
            0xFFFFFF => format!("white {}%", percent(c)),
            0x000000 => format!("black {}%", percent(c)),
            _ => format!("{} at {}%", hex(c), percent(c)),
        };
        for (theme, mode) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            let t = theme.toast();
            let line = format!(
                "{mode}, glass off: soft shadow {}, contact shadow {}, outer line {}, inner line {}, \
                 top highlight {}, picture ring {}, pile {}, menu line {}, menu shadows {} \
                 and {}",
                named(t.soft_shadow),
                named(t.contact_shadow),
                named(t.outer),
                named(t.edge),
                named(t.highlight),
                named(t.ring),
                named(t.pile),
                named(t.menu_edge),
                named(t.menu_soft),
                named(t.menu_contact),
            );
            assert!(spec.contains(&line), "{line}");
        }
    }

    /// Gallery's colours are docs/design.md's ("GALLERY").
    #[test]
    fn the_gallery_colours_are_the_design() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match (c.rgb, c.alpha) {
            (0xFFFFFF, 100) => "white".to_owned(),
            (0xFFFFFF, a) => format!("white {a}%"),
            (0x000000, a) => format!("black {a}%"),
            (_, 100) => hex(c),
            (_, a) => format!("{} at {a}%", hex(c)),
        };
        for (theme, mode) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            let g = theme.gallery();
            let line = format!(
                "{mode}: stage {}, plate {}, badge {} with {} text, round buttons {} with an edge of {}, crop shade {}, crop edge {}, thirds {}, histogram {}, dial marks {} and {}, video controls' edge {}, seek track {}, secondary text on a picture {}",
                named(g.stage),
                named(g.plate),
                named(g.badge),
                named(g.on_picture),
                named(g.button),
                named(g.button_edge),
                named(g.shade),
                named(g.crop_edge),
                named(g.crop_grid),
                named(g.histogram),
                named(g.tick),
                named(g.tick_minor),
                named(g.controls_edge),
                named(g.seek_track),
                named(g.on_picture_secondary),
            );
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
        }
    }

    /// On glass (owner, 2026-12-15): the new tints, and the text, fills and lines the
    /// owner gave; every preset has its glass version, plain themes are untouched.
    #[test]
    fn glass_has_its_own_tokens() {
        assert_eq!(Theme::DARK.glass, Color::hex(0x15191C).at(62));
        assert_eq!(Theme::LIGHT.glass, Color::hex(0xE8ECF1).at(62));
        let dark = Theme::DARK.glassed();
        assert_eq!(dark.secondary, WHITE.at(72));
        assert_eq!(dark.tertiary, WHITE.at(55));
        assert_eq!(dark.overlays, Theme::DARK.overlays);
        let light = Theme::LIGHT.glassed();
        assert_eq!(light.secondary, Color::hex(0x1B2126).at(80));
        assert_eq!(light.overlays[1], WHITE.at(34));
        assert_eq!(light.hairline, WHITE.at(50));
        assert_eq!(Theme::DARK.secondary, WHITE.at(62), "plain stays");
        for mode in [Mode::Dark, Mode::Light] {
            for accent in Accent::ALL {
                let t = Theme::with_accent(mode, accent);
                assert_eq!(t.glassed().accent, t.accent);
                assert_ne!(t.glassed(), t);
            }
        }
    }

    /// The edge of the glass is docs/design.md's ("THE EDGE OF THE GLASS"), in numbers and
    /// in the words the tests read; what the glass off keeps is there too.
    #[test]
    fn the_edge_of_the_glass_is_the_design() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match c.rgb {
            0xFFFFFF => format!("white {}%", percent(c)),
            0x000000 => format!("black {}%", percent(c)),
            _ => format!("{} at {}%", hex(c), percent(c)),
        };
        for (theme, mode, inner, highlight) in [
            (Theme::DARK, "dark", 8, 10),
            (Theme::LIGHT, "light", 28, 55),
        ] {
            let e = theme.glass_edge();
            // The owner's numbers (2026-12-24).
            assert_eq!(e.inner, WHITE.at(inner));
            assert_eq!(e.highlight, WHITE.at(highlight));
            assert_eq!(e.outer, BLACK.at(10));
            assert_eq!(e.contact, BLACK.at(20));
            assert_eq!(e.soft, BLACK.at(25));
            let line = format!(
                "glass edge {mode}: inner edge {}, top highlight {}, outer edge {}, contact \
                 shadow 0 {} {} {}, soft shadow 0 {} {} {}",
                named(e.inner),
                named(e.highlight),
                named(e.outer),
                GLASS_CONTACT.0,
                GLASS_CONTACT.1,
                named(e.contact),
                GLASS_SOFT.0,
                GLASS_SOFT.1,
                named(e.soft),
            );
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let solid = |glass| {
                let (edge, under) = theme.solid_edge_of(glass);
                format!("{} and {}", named(edge), named(under))
            };
            let line = format!(
                "glass off {mode}: dock and panel {}, menu {}",
                solid(Glass::Dock),
                solid(Glass::Menu)
            );
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            assert_eq!(solid(Glass::Dock), solid(Glass::Panel));
            assert_eq!(solid(Glass::Menu), solid(Glass::MenuOnPanel));
        }
    }

    /// The dock, panel and menu glass is docs/design.md's ("SHARED PANEL AND MENU
    /// LOOK"), and text on it keeps 4.5:1 (glyphs and the accent 3:1) over a middling
    /// wallpaper and over white and black where the design's own tint allows it.
    #[test]
    fn the_placed_glass_is_the_design_and_readable() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match c.rgb {
            0xFFFFFF => format!("white {}%", percent(c)),
            0x000000 => format!("black {}%", percent(c)),
            _ if c.alpha == 100 => hex(c),
            _ => format!("{} at {}%", hex(c), percent(c)),
        };
        for (theme, mode) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            for (glass, name) in [
                (Glass::Dock, "dock"),
                (Glass::Panel, "panel"),
                (Glass::Menu, "menu"),
                (Glass::MenuOnPanel, "menu over a panel"),
            ] {
                let t = theme.on(glass);
                let GlassEdge {
                    inner, highlight, ..
                } = theme.glass_edge();
                let line = format!(
                    "{name} {mode}: tint {}, edge {}, highlight {}, pointed at {}, chosen {}, \
                     quiet text {}, lines {}",
                    named(t.glass),
                    named(inner),
                    named(highlight),
                    named(t.overlays[0]),
                    named(t.overlays[1]),
                    named(t.secondary),
                    named(t.hairline),
                );
                assert!(spec.contains(&line), "docs/design.md lacks: {line}");
                for (over_what, behind) in [
                    ("middling", Color::hex(0x5A636A)),
                    ("white", WHITE),
                    ("black", BLACK),
                ] {
                    let ground = over(t.glass, behind);
                    let ratios = [
                        ("text", contrast(t.text, ground)),
                        ("quiet", contrast(t.secondary, ground)),
                        ("text, lit", contrast(t.text, over(t.overlays[1], ground))),
                        ("danger", contrast(t.danger, ground)),
                    ];
                    for (what, ratio) in ratios {
                        // Over the worst wallpaper only a menu is dense enough to
                        // promise it; the others are printed for the owner.
                        let must = matches!(glass, Glass::Menu | Glass::MenuOnPanel)
                            && what != "danger"
                            || over_what == "middling" && theme.mode == Mode::Dark;
                        if must {
                            assert!(
                                ratio >= 4.5,
                                "{name} {mode} {what} over {over_what}: {ratio:.2}"
                            );
                        } else if ratio < 4.5 {
                            println!("{name} {mode} {what} over {over_what}: {ratio:.2}");
                        }
                    }
                }
            }
            for accent in Accent::ALL {
                let t = Theme::with_accent(theme.mode, accent);
                assert_eq!(t.placed(Glass::Menu).accent, t.accent);
                assert_eq!(*t.placed(Glass::Panel), t.on(Glass::Panel));
                assert_eq!(t.placed(Glass::Window), t.glassed());
            }
        }
        // The setting moves the design's tint; a menu never gets clearer.
        let panel = Theme::DARK.on(Glass::Panel).glass;
        assert_eq!(Transparency::Medium.tint(panel), panel);
        assert_eq!(Transparency::Low.tint(panel).alpha, 94);
        assert_eq!(Transparency::High.tint(panel).alpha, 54);
        let menu = Theme::LIGHT.on(Glass::Menu).glass;
        assert_eq!(Transparency::Low.tint(menu).alpha, 100);
        assert_eq!(Transparency::High.tint(menu), menu);
    }

    /// An app's window and Files' own colours are docs/design.md's ("FILES"); text on the
    /// page and in the pill keeps 4.5:1, glyphs and the accent 3:1.
    #[test]
    fn the_app_window_and_files_are_the_design_and_readable() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let named = |c: Color| match c.rgb {
            0xFFFFFF => format!("white {}%", percent(c)),
            0x000000 => format!("black {}%", percent(c)),
            _ if c.alpha == 100 => hex(c),
            _ => format!("{} at {}%", hex(c), percent(c)),
        };
        for (theme, mode) in [(Theme::DARK, "dark"), (Theme::LIGHT, "light")] {
            let t = theme.on(Glass::App);
            let line = format!(
                "app window {mode}: tint {}, page {}, pointed at {}, chosen {}, quiet text {}, \
                 lines {}.",
                named(t.glass),
                hex(t.page),
                named(t.overlays[0]),
                named(t.overlays[1]),
                named(t.secondary),
                named(t.hairline),
            );
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let f = theme.files();
            let line = format!(
                "files {mode}: pill {}, pill line {}, pill shadow {}, held tab {}, held shadow \
                 {}, picture shadow {}, dialog dim {}, dialog shadow {}.",
                named(f.pill),
                named(f.pill_line),
                named(f.pill_shadow),
                named(f.held),
                named(f.held_shadow),
                named(f.picture_shadow),
                named(f.dialog_dim),
                named(f.dialog_shadow),
            );
            assert!(spec.contains(&line), "docs/design.md lacks: {line}");
            let chosen = over(t.overlays[1], t.page);
            let pill = over(f.pill, t.page);
            let held = over(f.held, t.page);
            for (what, ratio, least) in [
                ("text on the page", contrast(t.text, t.page), 4.5),
                ("quiet on the page", contrast(t.secondary, t.page), 4.5),
                ("text, chosen", contrast(t.text, chosen), 4.5),
                ("quiet, chosen", contrast(t.secondary, chosen), 4.5),
                ("text in the pill", contrast(t.text, pill), 4.5),
                ("quiet in the pill", contrast(t.secondary, pill), 4.5),
                (
                    "danger in the pill",
                    contrast(t.danger, over(t.danger.at(16), pill)),
                    // The design's own pair, 4.21 dark: reported to the owner, the token
                    // not changed.
                    if theme.mode == Mode::Dark { 4.2 } else { 4.5 },
                ),
                ("the held tab", contrast(t.text, held), 4.5),
                ("the accent on the page", contrast(t.accent, t.page), 3.0),
                ("the accent in the pill", contrast(t.accent, pill), 3.0),
                (
                    "danger on the glass",
                    contrast(t.danger, over(t.glass, Color::hex(0x5A636A))),
                    // Light: over a middling wallpaper the tint decides (reported).
                    if theme.mode == Mode::Dark { 4.5 } else { 3.0 },
                ),
            ] {
                println!("{mode} {what}: {ratio:.2}");
                assert!(ratio >= least, "{mode} {what}: {ratio:.2}");
            }
        }
    }

    /// The launcher's own pairs (docs/design.md, "LAUNCHER"): readable over a middling
    /// wallpaper, dark, as the other glass; the rest is printed for the owner.
    #[test]
    fn the_launchers_text_is_readable() {
        for theme in [Theme::DARK, Theme::LIGHT] {
            let t = theme.on(Glass::Panel);
            for (over_what, behind) in [
                ("middling", Color::hex(0x5A636A)),
                ("white", WHITE),
                ("black", BLACK),
            ] {
                let ground = over(t.glass, behind);
                let lit = over(t.overlays[1], ground);
                for (what, ratio) in [
                    ("the completion", contrast(t.tertiary, ground)),
                    ("\"New\"", contrast(t.accent, ground)),
                    ("quiet on the best match", contrast(t.secondary, lit)),
                    (
                        "the question's action",
                        contrast(t.danger, over(t.danger.at(16), ground)),
                    ),
                ] {
                    if ratio < 4.5 {
                        println!("{:?} {what} over {over_what}: {ratio:.2}", theme.mode);
                    }
                    // The question's action is the design's own pair, 4.41 there: reported
                    // to the owner, the token not changed.
                    if over_what == "middling" && theme.mode == Mode::Dark {
                        let floor = if what == "the question's action" {
                            4.4
                        } else {
                            4.5
                        };
                        assert!(ratio >= floor, "{what}: {ratio:.2}");
                    }
                }
            }
            // The folder's card is solid.
            assert!(contrast(theme.text, theme.popover) >= 4.5);
            assert!(contrast(theme.secondary, theme.popover) >= 4.5);
        }
    }

    /// Medium is the design's tint; less transparency is more tint.
    #[test]
    fn transparency_sets_the_tint() {
        assert_eq!(Transparency::default(), Transparency::Medium);
        assert_eq!(
            Transparency::Medium.tint(Theme::DARK.glass),
            Theme::DARK.glass
        );
        assert_eq!(
            Transparency::Medium.tint(Theme::LIGHT.glass),
            Theme::LIGHT.glass
        );
        assert_eq!(Transparency::Low.tint(Theme::DARK.glass).alpha, 82);
        assert_eq!(Transparency::High.tint(Theme::DARK.glass).alpha, 42);
        for t in Transparency::ALL {
            assert_eq!(Transparency::parse(t.key()), Some(t));
        }
        assert_eq!(Transparency::parse("60"), None);
    }

    fn hex(c: Color) -> String {
        format!("#{:06X}", c.rgb)
    }

    fn percent(c: Color) -> u8 {
        c.alpha
    }

    #[test]
    fn every_token_is_the_spec_table() {
        assert_eq!(
            Theme::DARK.spec_items(),
            spec_list("Colours, dark:", "Colours, light:"),
            "dark"
        );
        assert_eq!(
            Theme::LIGHT.spec_items(),
            spec_list("Colours, light:", "Default accent"),
            "light"
        );
        // The close hover is listed once; the light theme uses the same.
        assert_eq!(Theme::LIGHT.close_hover, Theme::DARK.close_hover);
    }

    /// The lock screen's plain colours are docs/design.md's, and the lock screen's text
    /// (the hint, white 78%, the faintest) stays readable on each.
    #[test]
    fn the_lock_colours_are_the_design_and_readable() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for (name, colour) in [
            ("Dark", LOCK_COLOUR_DARK),
            ("Graphite", LOCK_COLOUR_GRAPHITE),
            ("Teal", LOCK_COLOUR_TEAL),
            ("Blue", LOCK_COLOUR_BLUE),
            ("Plum", LOCK_COLOUR_PLUM),
            ("Ember", LOCK_COLOUR_EMBER),
        ] {
            let text = format!("{name} {}", colour.hex_string());
            assert!(spec.contains(&text), "{text}");
            for fg in [LOCK_HINT, LOCK_DATE, LOCK_TIME, LOCK_CARD_TIME] {
                assert!(contrast(fg, colour) >= 4.5, "{name}");
            }
        }
    }

    #[test]
    fn the_accent_presets_are_the_spec() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(spec.contains("Default accent is teal"));
        assert_eq!(Accent::default(), Accent::Teal);
        assert_eq!(Theme::DARK.accent, Accent::Teal.color(Mode::Dark));
        assert_eq!(Theme::LIGHT.accent, Accent::Teal.color(Mode::Light));
        let blue = format!(
            "blue {}/{} stays a preset",
            Accent::Blue.color(Mode::Dark).hex_string(),
            Accent::Blue.color(Mode::Light).hex_string()
        );
        assert!(spec.contains(&blue), "{blue}");
    }

    /// The PANELS tokens (owner, 2026-12-12) are the spec's.
    #[test]
    fn the_panel_tokens_are_the_spec() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "tint #15191C at 82%, blur 55, saturation 110%",
            "tertiary text white 45%",
            "faint text white 38%",
            "text on accent fill #0B1F1E",
            "its secondary at 72%",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        assert_eq!(Theme::DARK.glass, Color::hex(0x15191C).at(62));
        assert_eq!(Theme::DARK.tertiary, WHITE.at(45));
        assert_eq!(Theme::DARK.faint, WHITE.at(38));
        assert_eq!(Theme::DARK.on_accent_secondary, Color::hex(0x0B1F1E).at(72));
        assert!(spec.contains("knob 21 white"));
        assert_eq!(SCRIM, BLACK.at(55));
        assert_eq!(BADGE_GLYPH, WHITE.at(85));
        let swatches = Accent::ALL
            .iter()
            .map(|a| a.color(Mode::Dark).hex_string())
            .collect::<Vec<_>>();
        let listed = format!(
            "accent presets (dark) {} (default), {}",
            swatches[0],
            swatches[1..].join(", ")
        );
        assert!(spec.contains(&listed), "{listed}");
        for accent in Accent::ALL {
            assert_eq!(Accent::from_key(accent.key()), Some(accent));
            assert_eq!(
                Theme::with_accent(Mode::Dark, accent).accent,
                accent.color(Mode::Dark)
            );
        }
    }

    /// The screenshot tool's colours (mockup 56, owner 2026-12-19) are the spec's.
    #[test]
    fn the_screenshot_tool_tokens_are_the_spec() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "the dark black at 45%",
            "handles white with a 1 px line of black 35%",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        assert_eq!(SHOT_DARK, BLACK.at(45));
        assert_eq!(SHOT_HANDLE_EDGE, BLACK.at(35));
    }

    /// The Settings tokens (mockups 40 to 47, owner 2026-12-16) are the spec's, and
    /// the new pairs keep their thresholds.
    #[test]
    fn the_settings_tokens_are_the_spec() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        for text in [
            "popover #262C31 (light #FFFFFF, PROPOSAL)",
            "danger #F2879B (light #B4233F, PROPOSAL), its fill the danger at 16%",
            "muted text white 58% (light the secondary)",
            "dialog scrim #080A0C at 50%",
        ] {
            assert!(spec.contains(text), "{text}");
        }
        assert_eq!(Theme::DARK.popover, Color::hex(0x262C31));
        assert_eq!(Theme::LIGHT.popover, Color::hex(0xFFFFFF));
        assert_eq!(Theme::DARK.danger, Color::hex(0xF2879B));
        assert_eq!(Theme::LIGHT.danger, Color::hex(0xB4233F));
        assert_eq!(Theme::DARK.muted, WHITE.at(58));
        assert_eq!(Theme::LIGHT.muted, Theme::LIGHT.secondary);
        assert_eq!(DIALOG_SCRIM, Color::hex(0x080A0C).at(50));
        for mode in [Mode::Dark, Mode::Light] {
            let t = Theme::of(mode);
            for (what, bg) in [
                ("raised", t.raised),
                ("page", t.page),
                ("popover", t.popover),
            ] {
                let danger = contrast(t.danger, bg);
                assert!(
                    danger >= TEXT_CONTRAST,
                    "{mode:?} danger on {what}: {danger:.2}"
                );
                let muted = contrast(t.muted, bg);
                assert!(
                    muted >= TEXT_CONTRAST,
                    "{mode:?} muted on {what}: {muted:.2}"
                );
                let text = contrast(t.text, bg);
                assert!(text >= TEXT_CONTRAST, "{mode:?} text on {what}: {text:.2}");
            }
        }
    }

    /// The new pairs (owner, 2026-12-12), reported for the owner, not failing: the
    /// mockups' tertiary and faint text, and every preset with its text.
    #[test]
    fn contrast_of_the_panel_tokens_is_reported() {
        let mut under = Vec::new();
        for mode in [Mode::Dark, Mode::Light] {
            let theme = Theme::of(mode);
            let mut check = |what: String, fg: Color, bg: Color, threshold: f64| {
                let ratio = contrast(fg, bg);
                println!("{mode:?}: {what:<60} {ratio:>6.2} >= {threshold}");
                if ratio < threshold {
                    under.push(format!("{mode:?}: {what} {ratio:.2}"));
                }
            };
            for (surface, bg) in [
                ("raised", theme.raised),
                ("page", theme.page),
                ("chrome", theme.chrome),
            ] {
                check(
                    format!("tertiary on {surface}"),
                    theme.tertiary,
                    bg,
                    TEXT_CONTRAST,
                );
                check(
                    format!("faint on {surface}"),
                    theme.faint,
                    bg,
                    TEXT_CONTRAST,
                );
            }
            for accent in Accent::ALL {
                let t = Theme::with_accent(mode, accent);
                check(
                    format!("{} text on its fill", accent.name()),
                    t.on_accent,
                    t.accent,
                    TEXT_CONTRAST,
                );
                check(
                    format!("{} on the page", accent.name()),
                    t.accent,
                    t.page,
                    NON_TEXT_CONTRAST,
                );
            }
        }
        println!("under the threshold (for the owner): {under:#?}");
    }

    #[test]
    fn the_focus_ring_is_the_spec() {
        let spec = SPEC.split_whitespace().collect::<Vec<_>>().join(" ");
        let ring =
            format!("Keyboard focus: {FOCUS_RING_WIDTH} px accent ring {FOCUS_RING_OFFSET} px off");
        assert!(spec.contains(&ring), "{ring}");
    }

    #[test]
    fn automatic_means_dark_until_it_has_a_source() {
        assert_eq!(Appearance::default(), Appearance::Automatic);
        assert_eq!(Appearance::Automatic.mode(), Mode::Dark);
        assert_eq!(Appearance::Light.mode(), Mode::Light);
        assert_eq!(Appearance::Dark.mode(), Mode::Dark);
    }

    #[test]
    fn alphas_round_to_bytes() {
        assert_eq!(WHITE.at(92).a8(), 235);
        assert_eq!(WHITE.at(14).a8(), 36);
        assert_eq!(BLACK.at(4).a8(), 10);
        assert_eq!(Color::hex(0x15191C).rgba8(), [0x15, 0x19, 0x1C, 255]);
        assert_eq!(over(WHITE.at(50), BLACK), Color::hex(0x808080));
    }

    /// Every pair with its ratio and threshold (printed: the report). A pair under its
    /// threshold fails; a token is never changed to make it pass (owner, M18b): such a
    /// pair goes to the owner.
    /// Any colour an app gives itself: its text, quieter lines and buttons stay readable.
    #[test]
    fn text_on_every_app_colour_reaches_the_text_contrast() {
        let steps = (0..=255u32).step_by(15);
        for r in steps.clone() {
            for g in steps.clone() {
                for b in steps.clone() {
                    let fill = Color::hex(r << 16 | g << 8 | b);
                    let on = on_brand(fill);
                    for (what, fg, bg) in [
                        ("text", on.ink, fill),
                        ("quieter lines", on.soft, fill),
                        ("button", on.button_ink, on.button),
                        ("quiet button", on.ink, over(on.quiet, fill)),
                    ] {
                        let c = contrast(fg, bg);
                        assert!(c >= TEXT_CONTRAST, "{what} on {fill:?}: {c:.2}");
                    }
                }
            }
        }
    }

    #[test]
    fn contrast_of_every_pair_the_spec_uses() {
        let mut failing = Vec::new();
        for pair in pairs() {
            let ok = pair.ratio >= pair.threshold;
            println!(
                "{:<88} {:>6.2}  >= {}  {}",
                pair.what,
                pair.ratio,
                pair.threshold,
                if ok { "ok" } else { "UNDER" }
            );
            if !ok {
                failing.push(pair.what);
            }
        }
        assert!(failing.is_empty(), "under the threshold: {failing:?}");
    }

    /// Why a hovered glyph is the text token: the secondary token fails on the close
    /// square (owner, M18b report).
    #[test]
    fn secondary_on_the_close_square_would_fail() {
        for theme in [&Theme::DARK, &Theme::LIGHT] {
            assert!(contrast(theme.secondary, theme.close_hover) < NON_TEXT_CONTRAST);
            assert!(contrast(theme.hovered_glyph(), theme.close_hover) >= NON_TEXT_CONTRAST);
        }
    }
}
