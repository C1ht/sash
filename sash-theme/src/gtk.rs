// SPDX-License-Identifier: Apache-2.0

//! The GTK theme (owner, 2026-12-17; docs/gtk-theme-investigation.md): window chrome
//! (header bars, their buttons and title, the window's rounding) and the accent
//! (selection, focus, suggested buttons, switches and checks) for GTK 3 and GTK 4, in
//! Sash's tokens. Not a full widget restyle: everything else is GTK's built-in Adwaita
//! (GTK 3) or Default (GTK 4) theme, imported at run time, so no LGPL source enters the
//! repository.
//!
//! - Pure string formatting from the tokens: the CSS templates below hold placeholders
//!   (`@@bar@@`) for the bar metrics and named colours (`@sash_bar`) for the tokens, and
//!   no colour literal (a test proves it); the generated files define the named colours
//!   from `Theme` and are committed under data/gtk/themes/ (a test proves them current;
//!   `SASH_WRITE_GTK_THEME=1` rewrites them).
//! - Themes: `Sash` and `Sash-dark` (the default accent, teal), `Sash-<accent>` and
//!   `Sash-<accent>-dark` for the other presets; each holds a few lines (the accent, and
//!   imports) and imports the shared, mode-specific chrome in `Sash-common`. Every
//!   theme's `gtk-dark.css` (an app that prefers dark, and GTK 4 under a dark colour
//!   scheme, which reads only that file) imports the dark theme of its accent.
//! - The bar's glyphs are SVGs in `Sash-common/assets/<mode>/`, written by sash-wm from
//!   its own glyph shapes (sash-wm/src/glyphs.rs), so they are the bar's by construction.
//! - GTK cannot be told the button side by CSS: the portal's `button-layout`
//!   (`GTK_BUTTON_LAYOUT`) does it (sash-shell).

use crate::{Accent, Color, Mode, Overlay, Theme};

/// The window bar's metrics (docs/design.md, "Windows"), shared by sash-wm's bar and
/// the GTK theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    /// The bar's height.
    pub height: i32,
    /// A button's hit area is `button` x `button`.
    pub button: i32,
    /// The glyph's size and its stroke.
    pub glyph: i32,
    pub glyph_stroke: i32,
    /// The square a hovered button shows behind its glyph, and its radius.
    pub hover_square: i32,
    pub hover_radius: i32,
    /// Button slots: close, maximize, minimize.
    pub slots: i32,
    /// Between the slots and the title's area.
    pub title_margin: i32,
    /// The title: size, and weight focused and not.
    pub title_size: i32,
    pub title_weight_focused: i32,
    pub title_weight_unfocused: i32,
    /// The outline's width on every side.
    pub border: i32,
}

/// The bar (owner, M18b).
pub const BAR: Bar = Bar {
    height: 34,
    button: 34,
    glyph: 15,
    glyph_stroke: 2,
    hover_square: 21,
    hover_radius: 5,
    slots: 3,
    title_margin: 8,
    title_size: 13,
    title_weight_focused: 500,
    title_weight_unfocused: 400,
    border: 1,
};

/// A resizable window's corner radius (docs/design.md: 13; owner, M18a).
pub const WINDOW_RADIUS: i32 = 13;

/// GTK's button layout: Sash's buttons on the left, close then maximize (minimize is
/// the reserved slot, not offered yet), nothing on the right.
pub const GTK_BUTTON_LAYOUT: &str = "close,maximize:";

/// Every theme name, `[mode][Accent::ALL index]` (dark first).
const NAMES: [[&str; 8]; 2] = [
    [
        "Sash-dark",
        "Sash-blue-dark",
        "Sash-purple-dark",
        "Sash-pink-dark",
        "Sash-amber-dark",
        "Sash-green-dark",
        "Sash-orange-dark",
        "Sash-graphite-dark",
    ],
    [
        "Sash",
        "Sash-blue",
        "Sash-purple",
        "Sash-pink",
        "Sash-amber",
        "Sash-green",
        "Sash-orange",
        "Sash-graphite",
    ],
];

/// The GTK theme for an appearance mode and an accent: what the portal answers as
/// `org.gnome.desktop.interface gtk-theme`.
pub const fn gtk_theme_name(mode: Mode, accent: Accent) -> &'static str {
    let m = match mode {
        Mode::Dark => 0,
        Mode::Light => 1,
    };
    NAMES[m][accent as usize]
}

/// The folder of the shared chrome and the glyphs.
pub const COMMON: &str = "Sash-common";

/// The interface font for GTK, as `org.gnome.desktop.interface font-name` writes it:
/// Manrope at the interface font size, in points (GTK reads the size as points at 96
/// dpi: 13 px is 9.75 pt). PROPOSAL: the mapping of `font.size` (px) to points.
pub fn gtk_font_name(px: u32) -> String {
    let pt = f64::from(px) * 0.75;
    let text = format!("{pt:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("Manrope {text}")
}

/// The GTK major versions the theme covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gtk {
    Three,
    Four,
}

impl Gtk {
    pub const ALL: [Gtk; 2] = [Gtk::Three, Gtk::Four];

    /// The theme's folder for this version.
    pub const fn folder(self) -> &'static str {
        match self {
            Gtk::Three => "gtk-3.0",
            Gtk::Four => "gtk-4.0",
        }
    }

    /// GTK's built-in theme the chrome is laid over (a resource inside libgtk).
    const fn base(self, mode: Mode) -> &'static str {
        match (self, mode) {
            (Gtk::Three, Mode::Dark) => {
                "resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained-dark.css"
            }
            (Gtk::Three, Mode::Light) => {
                "resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained.css"
            }
            (Gtk::Four, Mode::Dark) => "resource:///org/gtk/libgtk/theme/Default/Default-dark.css",
            (Gtk::Four, Mode::Light) => {
                "resource:///org/gtk/libgtk/theme/Default/Default-light.css"
            }
        }
    }

    const fn template(self) -> &'static str {
        match self {
            Gtk::Three => GTK3,
            Gtk::Four => GTK4,
        }
    }
}

/// The mode's folder name under `Sash-common/assets` and its CSS file's stem.
pub const fn mode_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Dark => "dark",
        Mode::Light => "light",
    }
}

/// A colour as GTK CSS writes it: `#RRGGBB`, or `rgba(r, g, b, a)` when translucent.
pub fn css_colour(c: Color) -> String {
    if c.alpha >= 100 {
        c.hex_string()
    } else {
        let a = format!("{:.2}", f64::from(c.alpha) / 100.0);
        let a = a.trim_end_matches('0').trim_end_matches('.');
        format!("rgba({}, {}, {}, {a})", c.r(), c.g(), c.b())
    }
}

const HEADER: &str = "/* SPDX-License-Identifier: Apache-2.0 */\n/* Generated by sash-theme (sash-theme/src/gtk.rs) from docs/design.md's tokens. Do not edit. */\n";

/// The named colours of a mode's shared chrome, from its tokens.
fn mode_colours(theme: &Theme) -> Vec<(&'static str, Color)> {
    vec![
        ("sash_bar", theme.bar(true)),
        ("sash_unfocused_bar", theme.bar(false)),
        ("sash_ink", theme.bar_ink(true)),
        ("sash_unfocused_ink", theme.bar_ink(false)),
        ("sash_close_hover", theme.close_hover),
        ("sash_hover", theme.overlay(Overlay::Strong)),
        ("sash_on_accent", theme.on_accent),
    ]
}

/// The metrics the templates read.
fn metrics(mode: Mode) -> Vec<(&'static str, String)> {
    let b = BAR;
    vec![
        ("bar", b.height.to_string()),
        ("button", b.button.to_string()),
        ("glyph", b.glyph.to_string()),
        ("hover_pad", ((b.hover_square - b.glyph) / 2).to_string()),
        ("hover_inset", ((b.button - b.hover_square) / 2).to_string()),
        (
            "hover_inset_end",
            (b.button - b.hover_square - (b.button - b.hover_square) / 2).to_string(),
        ),
        ("hover_radius", b.hover_radius.to_string()),
        ("title_margin", b.title_margin.to_string()),
        ("title_size", b.title_size.to_string()),
        ("title_weight", b.title_weight_focused.to_string()),
        (
            "title_weight_unfocused",
            b.title_weight_unfocused.to_string(),
        ),
        ("radius", WINDOW_RADIUS.to_string()),
        ("focus_ring", crate::FOCUS_RING_WIDTH.to_string()),
        ("assets", format!("../assets/{}", mode_key(mode))),
    ]
}

/// Fills `@@name@@` placeholders.
fn fill(template: &str, values: &[(&'static str, String)]) -> String {
    let mut out = template.to_string();
    for (name, value) in values {
        out = out.replace(&format!("@@{name}@@"), value);
    }
    out
}

/// `Sash-common/<gtk>/<mode>.css`: the chrome of one mode.
pub fn common_css(gtk: Gtk, mode: Mode) -> String {
    let theme = Theme::of(mode);
    let mut out = String::from(HEADER);
    out.push_str(&format!(
        "/* Sash's window chrome and accent for {}, {} (docs/gtk-theme-investigation.md). */\n\n",
        gtk.folder(),
        mode_key(mode)
    ));
    for (name, colour) in mode_colours(theme) {
        out.push_str(&format!("@define-color {name} {};\n", css_colour(colour)));
    }
    out.push('\n');
    out.push_str(&fill(gtk.template(), &metrics(mode)));
    out
}

/// `<theme>/<gtk>/gtk.css`: GTK's base, the shared chrome, then the accent.
pub fn theme_css(gtk: Gtk, mode: Mode, accent: Accent) -> String {
    let theme = Theme::with_accent(mode, accent);
    format!(
        "{HEADER}/* {}: {} with the {} accent. */\n\n@import url(\"{}\");\n@import url(\"../../{COMMON}/{}/{}.css\");\n\n@define-color sash_accent {};\n",
        gtk_theme_name(mode, accent),
        mode_key(mode),
        accent.key(),
        gtk.base(mode),
        gtk.folder(),
        mode_key(mode),
        css_colour(theme.accent),
    )
}

/// A light theme's `gtk-dark.css` (an app that prefers dark): its dark twin.
fn dark_variant_css(gtk: Gtk, accent: Accent) -> String {
    format!(
        "{HEADER}\n@import url(\"../../{}/{}/gtk.css\");\n",
        gtk_theme_name(Mode::Dark, accent),
        gtk.folder()
    )
}

/// Every generated CSS file, as (path under the themes folder, contents). The glyph
/// SVGs (`Sash-common/assets`) are sash-wm's.
pub fn gtk_theme_files() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for gtk in Gtk::ALL {
        for mode in [Mode::Dark, Mode::Light] {
            out.push((
                format!("{COMMON}/{}/{}.css", gtk.folder(), mode_key(mode)),
                common_css(gtk, mode),
            ));
            for accent in Accent::ALL {
                let name = gtk_theme_name(mode, accent);
                out.push((
                    format!("{name}/{}/gtk.css", gtk.folder()),
                    theme_css(gtk, mode, accent),
                ));
                // GTK 4 with a dark colour scheme reads gtk-dark.css only (no fallback
                // to gtk.css: found by the probe), so every theme has one.
                out.push((
                    format!("{name}/{}/gtk-dark.css", gtk.folder()),
                    dark_variant_css(gtk, accent),
                ));
            }
        }
    }
    out
}

/// GTK 3's chrome. Named colours: the `sash_*` of `mode_colours` and `sash_accent`.
const GTK3: &str = r#"/* The header bar is Sash's bar: its tone shows focus, no line under it. */
.titlebar:not(headerbar), headerbar {
  min-height: @@bar@@px;
  padding: 0;
  border: none;
  background: none;
  background-color: @sash_bar;
  box-shadow: none;
  color: @sash_ink;
}
.titlebar:backdrop:not(headerbar), headerbar:backdrop {
  background-color: @sash_unfocused_bar;
  color: @sash_unfocused_ink;
}
.background .titlebar, .background .titlebar:backdrop,
window headerbar:first-child, window headerbar:first-child:backdrop {
  border-top-left-radius: @@radius@@px;
  border-top-right-radius: @@radius@@px;
}

/* The title: Manrope, weight shows focus. */
.titlebar .title, headerbar .title {
  padding: 0 @@title_margin@@px;
  font-family: Manrope, sans-serif;
  font-size: @@title_size@@px;
  font-weight: @@title_weight@@;
  color: @sash_ink;
}
.titlebar:backdrop .title, headerbar:backdrop .title {
  font-weight: @@title_weight_unfocused@@;
  color: @sash_unfocused_ink;
}
.titlebar .subtitle, headerbar .subtitle {
  color: @sash_unfocused_ink;
}

/* Title buttons: a @@button@@ px square; the glyph is Sash's (the icon theme's is made
   transparent); a hovered button shows a rounded square behind its glyph. */
.titlebar button.titlebutton, headerbar button.titlebutton,
button.titlebutton:not(.appmenu) {
  min-width: @@button@@px;
  min-height: @@button@@px;
  margin: 0;
  padding: 0;
  border: none;
  border-radius: 0;
  background: none;
  box-shadow: none;
  text-shadow: none;
  -gtk-icon-shadow: none;
}
/* GTK 3 packs the buttons with the header bar's spacing (a property, not CSS): each
   button gives it back, so they sit side by side as on Sash's bar. */
.titlebar button.titlebutton, headerbar button.titlebutton {
  margin-right: -6px;
}
button.titlebutton image {
  color: transparent;
  -gtk-icon-shadow: none;
  /* GTK 3 gives the image the whole button: the margins leave the hover square (GTK 4
     sizes the image to its content and centres it). */
  margin: @@hover_inset@@px @@hover_inset_end@@px @@hover_inset_end@@px @@hover_inset@@px;
  min-width: @@glyph@@px;
  min-height: @@glyph@@px;
  padding: @@hover_pad@@px;
  border-radius: @@hover_radius@@px;
  background-repeat: no-repeat;
  background-position: center;
  background-size: @@glyph@@px @@glyph@@px;
}
button.titlebutton.close image { background-image: url("@@assets@@/close.svg"); }
button.titlebutton.maximize image { background-image: url("@@assets@@/maximize.svg"); }
button.titlebutton.minimize image { background-image: url("@@assets@@/minimize.svg"); }
.maximized button.titlebutton.maximize image { background-image: url("@@assets@@/restore.svg"); }
button.titlebutton.close:backdrop image { background-image: url("@@assets@@/close-backdrop.svg"); }
button.titlebutton.maximize:backdrop image { background-image: url("@@assets@@/maximize-backdrop.svg"); }
button.titlebutton.minimize:backdrop image { background-image: url("@@assets@@/minimize-backdrop.svg"); }
.maximized button.titlebutton.maximize:backdrop image { background-image: url("@@assets@@/restore-backdrop.svg"); }
button.titlebutton.close:hover image { background-image: url("@@assets@@/close.svg"); background-color: @sash_close_hover; }
button.titlebutton.maximize:hover image { background-image: url("@@assets@@/maximize.svg"); background-color: @sash_hover; }
button.titlebutton.minimize:hover image { background-image: url("@@assets@@/minimize.svg"); background-color: @sash_hover; }
.maximized button.titlebutton.maximize:hover image { background-image: url("@@assets@@/restore.svg"); }
.titlebar separator.titlebutton, headerbar separator.titlebutton { opacity: 0; }

/* The frame: Sash rounds and outlines the window (sash-wm), with no shadow of GTK's. */
decoration, decoration:backdrop {
  margin: 0;
  border-radius: @@radius@@px;
  box-shadow: none;
}

/* The accent: selection, keyboard focus, suggested buttons, switches and checks. */
selection, label selection, entry selection, textview text selection,
.view:selected, .view:selected:focus, iconview:selected, row:selected,
treeview.view:selected, flowbox flowboxchild:selected,
.view text:selected, textview text:selected, label:selected {
  background-color: @sash_accent;
  color: @sash_on_accent;
}
button:focus, button.flat:focus, check:focus, radio:focus, switch:focus, entry:focus,
spinbutton:focus, row:focus, scale:focus, notebook tab:focus, *:focus {
  outline-color: @sash_accent;
  outline-style: solid;
  outline-width: @@focus_ring@@px;
}
entry:focus, spinbutton:focus:not(.vertical) {
  border-color: @sash_accent;
  box-shadow: none;
}
button.suggested-action, button.suggested-action:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
  text-shadow: none;
  -gtk-icon-shadow: none;
  box-shadow: none;
}
button.suggested-action:hover, button.suggested-action:active, button.suggested-action:checked {
  background-image: linear-gradient(@sash_hover, @sash_hover);
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
button.suggested-action label, button.suggested-action image { color: @sash_on_accent; }
switch:checked, switch:checked:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
check:checked, radio:checked, check:indeterminate, radio:indeterminate,
check:checked:backdrop, radio:checked:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
"#;

/// GTK 4's chrome (the same rules on GTK 4's nodes: windowcontrols, window.csd).
const GTK4: &str = r#"/* The header bar is Sash's bar: its tone shows focus, no line under it. */
.titlebar:not(headerbar), headerbar {
  min-height: @@bar@@px;
  padding: 0;
  border: none;
  background: none;
  background-color: @sash_bar;
  box-shadow: none;
  color: @sash_ink;
}
.titlebar:backdrop:not(headerbar), headerbar:backdrop {
  background-color: @sash_unfocused_bar;
  color: @sash_unfocused_ink;
}
headerbar > windowhandle > box {
  border-spacing: 0;
}

/* The title: Manrope, weight shows focus. */
headerbar .title, windowtitle .title {
  padding: 0 @@title_margin@@px;
  font-family: Manrope, sans-serif;
  font-size: @@title_size@@px;
  font-weight: @@title_weight@@;
  color: @sash_ink;
}
headerbar:backdrop .title, headerbar:backdrop windowtitle .title {
  font-weight: @@title_weight_unfocused@@;
  color: @sash_unfocused_ink;
}
headerbar .subtitle, windowtitle .subtitle {
  color: @sash_unfocused_ink;
}

/* Window controls: a @@button@@ px square; the glyph is Sash's (the icon theme's is made
   transparent); a hovered button shows a rounded square behind its glyph. */
windowcontrols, windowcontrols:not(.empty).start, windowcontrols:not(.empty).end {
  border-spacing: 0;
  margin: 0;
}
windowcontrols button, headerbar windowcontrols > button,
headerbar windowcontrols.end > button:last-child {
  min-width: @@button@@px;
  min-height: @@button@@px;
  margin: 0;
  padding: 0;
  border: none;
  border-radius: 0;
  background: none;
  box-shadow: none;
}
windowcontrols button > image {
  color: transparent;
  -gtk-icon-size: @@glyph@@px;
  min-width: @@glyph@@px;
  min-height: @@glyph@@px;
  padding: @@hover_pad@@px;
  border-radius: @@hover_radius@@px;
  background-repeat: no-repeat;
  background-position: center;
  background-size: @@glyph@@px @@glyph@@px;
}
windowcontrols button:hover > image, windowcontrols button:active > image {
  background-color: transparent;
}
windowcontrols button.close > image { background-image: url("@@assets@@/close.svg"); }
windowcontrols button.maximize > image { background-image: url("@@assets@@/maximize.svg"); }
windowcontrols button.minimize > image { background-image: url("@@assets@@/minimize.svg"); }
window.maximized windowcontrols button.maximize > image { background-image: url("@@assets@@/restore.svg"); }
windowcontrols button.close:backdrop > image { background-image: url("@@assets@@/close-backdrop.svg"); }
windowcontrols button.maximize:backdrop > image { background-image: url("@@assets@@/maximize-backdrop.svg"); }
windowcontrols button.minimize:backdrop > image { background-image: url("@@assets@@/minimize-backdrop.svg"); }
window.maximized windowcontrols button.maximize:backdrop > image { background-image: url("@@assets@@/restore-backdrop.svg"); }
windowcontrols button.close:hover > image { background-image: url("@@assets@@/close.svg"); background-color: @sash_close_hover; }
windowcontrols button.maximize:hover > image { background-image: url("@@assets@@/maximize.svg"); background-color: @sash_hover; }
windowcontrols button.minimize:hover > image { background-image: url("@@assets@@/minimize.svg"); background-color: @sash_hover; }
window.maximized windowcontrols button.maximize:hover > image { background-image: url("@@assets@@/restore.svg"); }

/* The frame: Sash rounds and outlines the window (sash-wm), with no shadow of GTK's. */
window.csd, window.csd:backdrop {
  margin: 0;
  border-radius: @@radius@@px;
  box-shadow: none;
}
window.csd > .titlebar, window.csd > headerbar {
  border-top-left-radius: @@radius@@px;
  border-top-right-radius: @@radius@@px;
}

/* The accent: selection, keyboard focus, suggested buttons, switches and checks. */
selection, label > selection, text > selection, textview > text > selection,
.view:selected, .view:selected:focus, row:selected, columnview.view:selected,
treeview.view:selected, flowbox > flowboxchild:selected, gridview > child:selected,
textview > text:selected, label:selected {
  background-color: @sash_accent;
  color: @sash_on_accent;
}
button:focus-visible, button.flat:focus-visible, check:focus-visible, radio:focus-visible,
switch:focus-visible, row:focus-visible, scale:focus-visible, notebook tab:focus-visible,
*:focus-visible {
  outline-color: @sash_accent;
  outline-style: solid;
  outline-width: @@focus_ring@@px;
}
entry:focus-within, spinbutton:focus-within:not(.vertical) {
  outline-color: @sash_accent;
  border-color: @sash_accent;
  box-shadow: none;
}
button.suggested-action, button.suggested-action:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
  box-shadow: none;
}
button.suggested-action:hover, button.suggested-action:active, button.suggested-action:checked {
  background-image: linear-gradient(@sash_hover, @sash_hover);
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
switch:checked, switch:checked:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
check:checked, radio:checked, check:indeterminate, radio:indeterminate,
check:checked:backdrop, radio:checked:backdrop {
  background-image: none;
  background-color: @sash_accent;
  border-color: @sash_accent;
  color: @sash_on_accent;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    const THEMES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/gtk/themes");

    /// The committed theme files are the generator's (run with SASH_WRITE_GTK_THEME=1
    /// to rewrite them), and no other CSS file lies beside them.
    #[test]
    fn the_committed_gtk_theme_is_current() {
        let root = std::path::Path::new(THEMES);
        let write = std::env::var_os("SASH_WRITE_GTK_THEME").is_some_and(|v| v == "1");
        let files = gtk_theme_files();
        for (path, contents) in &files {
            let full = root.join(path);
            if write {
                std::fs::create_dir_all(full.parent().unwrap()).unwrap();
                std::fs::write(&full, contents).unwrap();
            }
            let committed = std::fs::read_to_string(&full)
                .unwrap_or_else(|_| panic!("{path} is missing: run with SASH_WRITE_GTK_THEME=1"));
            assert_eq!(
                &committed, contents,
                "{path} is stale: run with SASH_WRITE_GTK_THEME=1"
            );
        }
        // No stale CSS from a theme or file no longer generated.
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "css") {
                    found.push(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        found.sort();
        let mut wanted: Vec<String> = files.into_iter().map(|(p, _)| p).collect();
        wanted.sort();
        assert_eq!(found, wanted);
    }

    /// The templates hold no colour: every colour is a named token.
    #[test]
    fn the_templates_have_no_colour_literal() {
        for template in [GTK3, GTK4] {
            for (i, _) in template.match_indices('#') {
                let hex = template[i + 1..]
                    .chars()
                    .take_while(char::is_ascii_hexdigit)
                    .count();
                assert!(hex < 3, "a colour literal at byte {i}");
            }
            for literal in [
                "rgb(", "rgba(", "hsl(", "alpha(", "shade(", "mix(", "white", "black",
            ] {
                assert!(!template.contains(literal), "{literal}");
            }
        }
    }

    /// Every placeholder is filled and every named colour is defined.
    #[test]
    fn every_placeholder_and_colour_is_defined() {
        for gtk in Gtk::ALL {
            for mode in [Mode::Dark, Mode::Light] {
                let css = common_css(gtk, mode) + &theme_css(gtk, mode, Accent::Teal);
                assert!(!css.contains("@@"), "{gtk:?} {mode:?}: a placeholder left");
                for (i, _) in css.match_indices("@sash_") {
                    let name: String = css[i + 1..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    assert!(
                        css.contains(&format!("@define-color {name} ")),
                        "{name} is not defined"
                    );
                }
            }
        }
    }

    /// The colours come from the tokens, for every mode and accent.
    #[test]
    fn the_colours_are_the_tokens() {
        for mode in [Mode::Dark, Mode::Light] {
            let theme = Theme::of(mode);
            let css = common_css(Gtk::Three, mode);
            for (name, token) in [
                ("sash_bar", theme.chrome),
                ("sash_unfocused_bar", theme.unfocused_bar),
                ("sash_ink", theme.text),
                ("sash_unfocused_ink", theme.secondary),
                ("sash_close_hover", theme.close_hover),
                ("sash_on_accent", theme.on_accent),
            ] {
                let line = format!("@define-color {name} {};", css_colour(token));
                assert!(css.contains(&line), "{line}");
            }
            for accent in Accent::ALL {
                let css = theme_css(Gtk::Four, mode, accent);
                let line = format!(
                    "@define-color sash_accent {};",
                    css_colour(Theme::with_accent(mode, accent).accent)
                );
                assert!(css.contains(&line), "{line}");
            }
        }
        assert_eq!(
            css_colour(Theme::DARK.outline_focused),
            "rgba(255, 255, 255, 0.14)"
        );
        assert_eq!(css_colour(Theme::DARK.chrome), "#15191C");
    }

    /// The bar metrics are docs/design.md's.
    #[test]
    fn the_bar_metrics_are_the_spec() {
        let spec = include_str!("../../docs/design.md")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let b = BAR;
        let windows = format!(
            "Windows: bar {} (buttons {}, order close, maximize, minimize; glyphs {} at {} px; hover square {}, radius {}; title centred, {}/{} focused, {}/{} not;",
            b.height,
            b.button,
            b.glyph,
            b.glyph_stroke,
            b.hover_square,
            b.hover_radius,
            b.title_size,
            b.title_weight_focused,
            b.title_size,
            b.title_weight_unfocused
        );
        assert!(spec.contains(&windows), "{windows}");
        assert!(spec.contains(&format!("resizable windows {WINDOW_RADIUS}.")));
        assert_eq!(b.slots, 3, "close, maximize, minimize");
    }

    #[test]
    fn the_names_follow_the_owners_rule() {
        assert_eq!(gtk_theme_name(Mode::Light, Accent::Teal), "Sash");
        assert_eq!(gtk_theme_name(Mode::Dark, Accent::Teal), "Sash-dark");
        for accent in Accent::ALL.into_iter().skip(1) {
            assert_eq!(
                gtk_theme_name(Mode::Light, accent),
                format!("Sash-{}", accent.key())
            );
            assert_eq!(
                gtk_theme_name(Mode::Dark, accent),
                format!("Sash-{}-dark", accent.key())
            );
        }
    }

    #[test]
    fn the_font_name_is_in_points() {
        assert_eq!(gtk_font_name(13), "Manrope 9.75");
        assert_eq!(gtk_font_name(14), "Manrope 10.5");
        assert_eq!(gtk_font_name(15), "Manrope 11.25");
        assert_eq!(gtk_font_name(16), "Manrope 12");
    }
}
