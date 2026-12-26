// SPDX-License-Identifier: Apache-2.0

//! sash-text: one line of text, shaped, measured and rasterised on the CPU.
//!
//! No Wayland and no UI code; sash-ui will build on it and sash-wm may use it directly.
//! The engine is swash (owner, after M14 step 1), behind this crate's own API:
//!
//! - [`ClientText`]: untrusted text (window titles, app ids), validated once: lossy
//!   UTF-8, no control characters, at most [`MAX_TEXT_BYTES`] bytes. It has no `Debug`
//!   or `Display`, so it cannot reach a log by accident.
//! - [`TextStack::line`]: shapes one line with DM Sans and the fallback fonts
//!   ([`fonts::FALLBACK`]), at most [`MAX_GLYPHS`] glyphs, cut with an ellipsis to fit
//!   a width.
//! - [`TextStack::draw`]: rasterises a line to ARGB8888 at a scale factor, through a
//!   glyph cache of at most [`CACHE_BYTES`] (least recently used glyphs are evicted).
//!
//! Known limits (M14):
//! - Bidi: swash's shaper puts each run of a right-to-left script (Hebrew, Arabic) in
//!   visual order, so a Hebrew or Arabic title, also one with digits or after a Latin
//!   word, reads correctly; the Unicode bidi algorithm is not applied: the paragraph
//!   direction is always left-to-right, mirrored characters (brackets) are not
//!   mirrored, and neutral characters between runs of different directions keep their
//!   logical order. The Arabic result (letters joined, run in visual order) is
//!   unverified by a reader of Arabic.
//! - No IME, no vertical text; grayscale anti-aliasing only; COLRv1 colour glyphs are
//!   not drawn.
//!
//! Nothing here panics on any input (a panic inside swash is caught: the line becomes
//! an ellipsis, a glyph becomes empty).

mod cache;
pub mod fonts;
pub mod markup;
mod raster;
mod shape;
mod untrusted;

pub use raster::{CellGlyph, Image};
pub use shape::Line;

pub use markup::{Marks, Segment, StyledText};
pub use untrusted::ClientText;

/// The byte offsets where the user-perceived characters (grapheme clusters, as the
/// shaper groups them: a letter with its accents, an emoji sequence) of `text` end, in
/// order; the last is `text.len()`. For the Text Editor's caret (owner, 2026-12-14).
/// Never panics; empty text has none.
pub fn cluster_ends(text: &str) -> Vec<usize> {
    std::panic::catch_unwind(|| shape::cluster_ends(text)).unwrap_or_else(|_| {
        // Whatever happens inside swash: one cluster per character.
        text.char_indices().map(|(i, c)| i + c.len_utf8()).collect()
    })
}

/// The glyph cache's size cap, over all sizes and scale factors (owner, after M14
/// step 1).
pub const CACHE_BYTES: usize = 4 * 1024 * 1024;
/// Client text is cut to this many bytes (on a character boundary) before anything
/// else (owner, after M14 step 1).
pub const MAX_TEXT_BYTES: usize = 1024;
/// A line has at most this many glyphs; more are cut with an ellipsis.
pub const MAX_GLYPHS: usize = 256;
/// Text size for the shell's UI text, in logical pixels at scale 1. A constant, to be
/// compared by eye at 13, 14 and 15 px on real hardware (owner); no setting.
pub const UI_SIZE: f32 = 13.0;
/// Sizes and scale factors are clamped to these (a 4x scale of a 256 px line is the
/// largest image).
pub const MAX_SIZE: f32 = 256.0;
pub const MAX_SCALE: f32 = 4.0;
/// The least scale: Settings draws lock screen previews 720 logical pixels high into
/// 89 (0.124 at scale 1); a higher floor drew their text bigger than its place.
pub const MIN_SCALE: f32 = 0.1;

/// The typeface a line is set in first (the fallback fonts follow either).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Family {
    /// DM Sans: every UI text (owner, 2026-12-26). Its optical size follows the text
    /// size.
    #[default]
    DmSans,
    /// JetBrains Mono: the Text Editor's text (owner, 2026-12-14), monospaced.
    JetBrainsMono,
}

/// Letter spacing is clamped to this many logical pixels either way.
pub const MAX_TRACKING: f32 = 8.0;

/// How a line is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Font size in logical pixels.
    pub size: f32,
    /// The weight axis (DM Sans 100 to 1000; 400 regular, 500
    /// medium). The fallback fonts are static and ignore it.
    pub weight: u16,
    pub family: Family,
    /// Extra space after each cluster, in logical pixels (negative: tighter), as CSS
    /// letter-spacing.
    pub tracking: f32,
    /// Slanted (a synthetic italic: the bundled faces have no italic): each glyph's
    /// outline is sheared by [`SLANT_DEGREES`] when it is rasterised. Shaping and
    /// measurement are those of the upright text.
    pub slant: bool,
}

/// The shear of a slanted style (a notification body's `<i>`; owner, 2026-12-20).
pub const SLANT_DEGREES: f32 = 12.0;

impl Default for Style {
    fn default() -> Self {
        Self::new(UI_SIZE, 400)
    }
}

impl Style {
    /// DM Sans at `size` and `weight`, no letter spacing.
    pub const fn new(size: f32, weight: u16) -> Self {
        Self {
            size,
            weight,
            family: Family::DmSans,
            tracking: 0.0,
            slant: false,
        }
    }

    /// The size and weight, made finite and clamped (never NaN, never zero).
    fn sanitized(self) -> Self {
        let size = if self.size.is_finite() {
            self.size.clamp(1.0, MAX_SIZE)
        } else {
            UI_SIZE
        };
        let (low, high) = match self.family {
            Family::DmSans => (100, 1000),
            Family::JetBrainsMono => (100, 800),
        };
        let tracking = if self.tracking.is_finite() {
            self.tracking.clamp(-MAX_TRACKING, MAX_TRACKING)
        } else {
            0.0
        };
        Self {
            size,
            weight: self.weight.clamp(low, high),
            family: self.family,
            tracking,
            slant: self.slant,
        }
    }
}

/// Fonts, shaping and rasterisation state, and the glyph cache. One per process.
pub struct TextStack {
    fonts: fonts::Fonts,
    shaper: swash::shape::ShapeContext,
    scaler: swash::scale::ScaleContext,
    cache: cache::GlyphCache,
}

impl Default for TextStack {
    fn default() -> Self {
        Self::new()
    }
}

impl TextStack {
    /// DM Sans (always) and the fallback fonts found under /usr/share/fonts (each read
    /// when first needed).
    pub fn new() -> Self {
        Self::with_fonts(fonts::Fonts::system())
    }

    fn with_fonts(fonts: fonts::Fonts) -> Self {
        Self {
            fonts,
            shaper: swash::shape::ShapeContext::new(),
            scaler: swash::scale::ScaleContext::new(),
            cache: cache::GlyphCache::new(CACHE_BYTES),
        }
    }

    /// Shapes `text` as one line in `style`. With `max_width` (logical pixels) the line
    /// is cut at a cluster boundary and ends with an ellipsis if it does not fit; it is
    /// also cut (with an ellipsis) beyond [`MAX_GLYPHS`] or when `text` was cut.
    pub fn line(&mut self, text: &ClientText, style: Style, max_width: Option<f32>) -> Line {
        shape::line(
            &mut self.fonts,
            &mut self.shaper,
            text.as_str(),
            text.was_cut(),
            style.sanitized(),
            max_width,
        )
    }

    /// Whether `emoji` (one emoji, or a sequence that stands for one: a flag, a family, a
    /// skin tone) is one picture of the installed Noto Color Emoji. False when the font
    /// is missing, or older than the emoji (the picker leaves those out).
    pub fn has_emoji(&mut self, emoji: &str) -> bool {
        let line = self.line(&ClientText::from(emoji), Style::default(), None);
        matches!(line.glyphs.as_slice(), [g] if g.id != 0 && usize::from(g.font) == fonts::EMOJI)
    }

    /// Breaks `text` at spaces into at most `max_lines` lines of at most `width`
    /// logical pixels in `style` (a notification's body). Greedy: each line takes as
    /// many words as fit; the last line holds the rest, to be drawn cut to the width
    /// with an ellipsis ([`TextStack::line`]); a word wider than the width stands on
    /// a line of its own (cut when drawn). Empty or blank text gives no lines; a
    /// width that is not a positive number gives everything on one line. The lines
    /// stay client text (the last keeps the "was cut" mark).
    pub fn wrap(
        &mut self,
        text: &ClientText,
        style: Style,
        width: f32,
        max_lines: usize,
    ) -> Vec<ClientText> {
        let mut lines = Vec::new();
        let mut rest = text.as_str().trim_start_matches(' ');
        if max_lines == 0 || rest.trim().is_empty() {
            return lines;
        }
        let style = style.sanitized();
        let fits_width = width.is_finite() && width > 0.0;
        while lines.len() + 1 < max_lines && fits_width {
            // Ends of the words on this line, as byte offsets into `rest`.
            let mut end = None;
            for (at, _) in rest
                .match_indices(' ')
                .chain(std::iter::once((rest.len(), "")))
            {
                let candidate = rest[..at].trim_end_matches(' ');
                if candidate.is_empty() {
                    continue;
                }
                let line = shape::line(
                    &mut self.fonts,
                    &mut self.shaper,
                    candidate,
                    false,
                    style,
                    None,
                );
                if line.width() > width && end.is_some() {
                    break;
                }
                end = Some(at);
                if line.width() > width {
                    // A single word wider than the line.
                    break;
                }
            }
            let Some(at) = end else { break };
            if at >= rest.len() {
                break;
            }
            lines.push(ClientText::from_parts(
                rest[..at].trim_end_matches(' '),
                false,
            ));
            rest = rest[at..].trim_start_matches(' ');
            if rest.is_empty() {
                return lines;
            }
        }
        lines.push(ClientText::from_parts(
            rest.trim_end_matches(' '),
            text.was_cut(),
        ));
        lines
    }

    /// `text` broken into lines as [`TextStack::wrap`] does, each line in pieces of
    /// one [`Marks`] (bold pieces at `bold_weight`, slanted ones slanted; underline is
    /// the caller's). Widths are measured piece by piece. The last line holds the rest,
    /// cut after the first piece that does not fit: the caller draws every piece at its
    /// width and the last one cut to what is left, with an ellipsis.
    pub fn wrap_styled(
        &mut self,
        text: &StyledText,
        style: Style,
        bold_weight: u16,
        width: f32,
        max_lines: usize,
    ) -> Vec<Vec<Segment>> {
        let s = text.str();
        let mut lines = Vec::new();
        let mut pos = s.len() - s.trim_start_matches(' ').len();
        if max_lines == 0 || s[pos..].trim().is_empty() {
            return lines;
        }
        let style = style.sanitized();
        let fits_width = width.is_finite() && width > 0.0;
        while lines.len() + 1 < max_lines && fits_width {
            let rest = &s[pos..];
            let mut end = None;
            for (at, _) in rest
                .match_indices(' ')
                .chain(std::iter::once((rest.len(), "")))
            {
                let candidate = rest[..at].trim_end_matches(' ');
                if candidate.is_empty() {
                    continue;
                }
                let w: f32 = self
                    .styled_pieces(text, pos, pos + candidate.len(), style, bold_weight)
                    .iter()
                    .map(|p| p.width)
                    .sum();
                if w > width && end.is_some() {
                    break;
                }
                end = Some(at);
                if w > width {
                    break;
                }
            }
            let Some(at) = end else { break };
            if at >= rest.len() {
                break;
            }
            let line_end = pos + rest[..at].trim_end_matches(' ').len();
            lines.push(self.styled_pieces(text, pos, line_end, style, bold_weight));
            pos += at;
            pos += s[pos..].len() - s[pos..].trim_start_matches(' ').len();
            if pos >= s.len() {
                return lines;
            }
        }
        let end = pos + s[pos..].trim_end_matches(' ').len();
        let mut last = self.styled_pieces(text, pos, end, style, bold_weight);
        let mut used = 0.0;
        let mut keep = last.len();
        for (i, piece) in last.iter().enumerate() {
            used += piece.width;
            if fits_width && used > width {
                keep = i + 1;
                break;
            }
        }
        let cut = keep < last.len() || text.text().was_cut();
        last.truncate(keep);
        if let Some(piece) = last.last_mut() {
            piece.text = ClientText::from_parts(piece.text.as_str(), cut);
        }
        lines.push(last);
        lines
    }

    /// The pieces of `text[start..end]`, one per run of marks, measured.
    fn styled_pieces(
        &mut self,
        text: &StyledText,
        start: usize,
        end: usize,
        style: Style,
        bold_weight: u16,
    ) -> Vec<Segment> {
        text.pieces(start, end)
            .into_iter()
            .map(|(a, b, marks)| {
                let piece = Style {
                    weight: if marks.bold {
                        bold_weight
                    } else {
                        style.weight
                    },
                    slant: marks.italic,
                    ..style
                };
                let width = shape::line(
                    &mut self.fonts,
                    &mut self.shaper,
                    &text.str()[a..b],
                    false,
                    piece.sanitized(),
                    None,
                )
                .width();
                Segment {
                    text: ClientText::from_parts(&text.str()[a..b], false),
                    marks,
                    width,
                }
            })
            .collect()
    }

    /// Rasterises `line` at `scale` in `color` (RGBA, straight alpha) to a premultiplied
    /// ARGB8888 image of the line's measured size. Colour glyphs (emoji) keep their
    /// own colours.
    pub fn draw(&mut self, line: &Line, scale: f32, color: [u8; 4]) -> Image {
        raster::draw(
            &mut self.fonts,
            &mut self.scaler,
            &mut self.cache,
            line,
            scale,
            color,
        )
    }

    /// One character as it stands in a terminal's cell, for a caller that keeps and paints
    /// it itself: `cluster` is one user-perceived character (a letter with its accents, an
    /// emoji); of more only what falls on the first is drawn where it falls. Empty for a
    /// space and for what no font has a picture of.
    pub fn cell(&mut self, cluster: &str, style: Style, scale: f32) -> CellGlyph {
        let line = self.line(&ClientText::from(cluster), style, None);
        raster::cell(
            &mut self.fonts,
            &mut self.scaler,
            &mut self.cache,
            &line,
            scale,
        )
    }

    /// Bytes held by the glyph cache now.
    pub fn cache_bytes(&self) -> usize {
        self.cache.bytes()
    }

    /// Which fonts are available: (name, loaded). Fallback fonts are loaded on first
    /// need, so "false" can also mean "not needed yet".
    pub fn fonts(&self) -> Vec<(&'static str, bool)> {
        self.fonts.status()
    }
}

#[cfg(test)]
mod tests;
