// SPDX-License-Identifier: Apache-2.0

//! Unit tests that need the crate's insides: the glyph cache and the drawn bounds.

use std::rc::Rc;

use proptest::prelude::*;

use crate::{
    CellGlyph, ClientText, Family, Style, TextStack,
    cache::{GlyphCache, GlyphImage, Key},
    fonts::{self, Fonts},
    raster::{image_size, sanitize_scale},
};

fn key(id: u16) -> Key {
    Key {
        font: 0,
        id,
        size: 13 * 64,
        weight: 400,
        optical: 13 * 4,
        slant: false,
    }
}

fn image(bytes: usize) -> GlyphImage {
    GlyphImage {
        width: bytes as u32,
        height: 1,
        data: vec![255; bytes],
        ..Default::default()
    }
}

#[test]
fn the_embedded_dm_sans_parses_with_weight_and_optical_size_axes() {
    let font = swash::FontRef::from_index(crate::fonts::DM_SANS, 0).expect("DM Sans parses");
    let axis = |tag: &[u8; 4]| {
        let v = font
            .variations()
            .find(|v| v.tag() == swash::tag_from_bytes(tag))
            .expect("the axis");
        (v.min_value(), v.max_value())
    };
    assert_eq!(axis(b"wght"), (100.0, 1000.0));
    assert_eq!(axis(b"opsz"), (9.0, 40.0));
}

/// The default typeface is DM Sans, its optical size follows the text size (a 40 px line is
/// not a 9 px line scaled up), and letter spacing moves every cluster.
#[test]
fn dm_sans_lines_use_their_optical_size_and_tracking() {
    let mut stack = TextStack::new();
    let text = ClientText::from("Thursday 14");
    let dm = |size: f32| Style::new(size, 600);
    let line = stack.line(&text, dm(40.0), None);
    assert_eq!(line.fonts_used(), ["DM Sans"]);
    // The same glyphs drawn at 40 px: from the 9 px design scaled (scale 40 / 9) and
    // from the 40 px design differ.
    let big = stack.draw(&line, 1.0, [0, 0, 0, 255]);
    let nine = stack.line(&text, dm(9.0), None);
    let small = stack.draw(&nine, 40.0 / 9.0, [0, 0, 0, 255]);
    assert_ne!(big.pixels, small.pixels, "the optical size did nothing");
    let tight = stack.line(
        &text,
        Style {
            tracking: -2.0,
            ..dm(40.0)
        },
        None,
    );
    let clusters = text.as_str().chars().count() as f32;
    assert!((line.width() - tight.width() - 2.0 * clusters).abs() < 0.01);
}

#[test]
fn the_cache_evicts_least_recently_used_down_to_its_cap() {
    let mut cache = GlyphCache::new(10_000);
    for id in 0..30 {
        cache.begin_draw();
        cache.get(key(id), || image(1000));
        cache.end_draw();
        assert!(cache.bytes() <= 10_000, "{} bytes", cache.bytes());
    }
    // The newest are kept, the oldest gone.
    assert!(cache.contains(&key(29)) && !cache.contains(&key(0)));
    // Using an old one makes it recent.
    cache.begin_draw();
    cache.get(key(25), || image(1000));
    cache.end_draw();
    for id in 30..35 {
        cache.begin_draw();
        cache.get(key(id), || image(1000));
        cache.end_draw();
    }
    assert!(cache.contains(&key(25)), "recently used is kept");
}

/// A glyph a caller holds survives its eviction; glyphs of the draw in progress are
/// never evicted, even when that draw alone is larger than the cap.
#[test]
fn eviction_never_frees_a_glyph_in_use() {
    let mut cache = GlyphCache::new(5_000);
    cache.begin_draw();
    let held: Rc<GlyphImage> = cache.get(key(1), || image(1000));
    cache.end_draw();
    // One draw using 20 glyphs of 1000 bytes: all pinned until it ends.
    cache.begin_draw();
    let mut in_draw = Vec::new();
    for id in 100..120 {
        in_draw.push(cache.get(key(id), || image(1000)));
        for earlier in 100..=id {
            assert!(
                cache.contains(&key(earlier)),
                "glyph {earlier} evicted mid-draw"
            );
        }
    }
    cache.end_draw();
    assert!(
        cache.bytes() <= 5_000,
        "back within the cap once the draw ended"
    );
    assert!(!cache.contains(&key(1)), "evicted from the cache");
    assert_eq!(held.data.len(), 1000, "but still alive for its holder");
    assert!(held.data.iter().all(|b| *b == 255));
}

/// Drawing through a cache far smaller than the line gives the same pixels as through
/// a large one.
#[test]
fn a_line_larger_than_the_cache_draws_the_same() {
    let mut big = TextStack::new();
    let mut tiny = TextStack::new();
    tiny.cache = GlyphCache::new(1);
    let text = ClientText::from("The quick brown fox jumps over the lazy dog, æøå ÆØÅ");
    let line = big.line(&text, Style::default(), None);
    let a = big.draw(&line, 2.0, [0, 0, 0, 255]);
    let line = tiny.line(&text, Style::default(), None);
    let b = tiny.draw(&line, 2.0, [0, 0, 0, 255]);
    assert_eq!(a, b);
}

/// Every glyph's ink lies within the drawn image, and the image covers the measured
/// advance box: measurement against drawn bounds.
fn check_bounds(text: &str, size: f32, weight: u16, scale: f32) {
    let mut fonts = Fonts::with_fallback(&[]);
    let mut stack = TextStack::with_fonts(Fonts::with_fallback(&[]));
    let line = stack.line(&ClientText::from(text), Style::new(size, weight), None);
    let image = stack.draw(&line, scale, [0, 0, 0, 255]);
    let scale = sanitize_scale(scale);
    let (w, h) = image_size(&line, scale);
    let (ox, oy) = (image.origin.0 as i32, image.origin.1 as i32);
    assert!(
        ox as u32 + w <= image.width && oy as u32 + h <= image.height,
        "the box is inside"
    );
    let px = line.style.size * scale;
    let baseline = (line.ascent() * scale).round() as i32;
    let mut ctx = swash::scale::ScaleContext::new();
    for g in &line.glyphs {
        let font = fonts
            .get(usize::from(g.font))
            .expect("a font used is loaded");
        let variations = font.variations(line.style.size, line.style.weight);
        let mut scaler = ctx
            .builder(font.font())
            .size(px)
            .hint(true)
            .variations(variations.iter().copied())
            .build();
        let Some(img) = swash::scale::Render::new(&[swash::scale::Source::Outline])
            .format(swash::zeno::Format::Alpha)
            .render(&mut scaler, g.id)
        else {
            continue;
        };
        let p = img.placement;
        if p.width == 0 || p.height == 0 {
            continue;
        }
        let x = ox + (g.x * scale).round() as i32 + p.left;
        let y = oy + baseline + (g.y * scale).round() as i32 - p.top;
        assert!(
            x >= 0
                && y >= 0
                && x + p.width as i32 <= image.width as i32
                && y + p.height as i32 <= image.height as i32,
            "{text:?} at {size} px x{scale}: glyph ink {x},{y} {}x{} outside {}x{}",
            p.width,
            p.height,
            image.width,
            image.height
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// Measurement against drawn bounds: Latin, Danish and accented text at any size,
    /// weight and scale: no ink is clipped, and the image covers the advance box.
    #[test]
    fn ink_stays_inside_the_drawn_image(
        text in "[a-zA-Z0-9æøåÆØÅéèüñçł .,;:!?()&@#/_-]{0,40}",
        size in 6.0f32..48.0,
        weight in 200u16..=800,
        scale in prop_oneof![Just(1.0f32), Just(1.25), Just(1.5), Just(2.0), 0.5f32..4.0],
    ) {
        check_bounds(&text, size, weight, scale);
    }
}

/// A panic inside the swash call is caught: the line becomes an ellipsis and the next
/// line shapes normally. Part of the release run (`cargo test --release`): the release
/// profile's panic strategy is unwind (Cargo's default).
#[test]
fn a_panic_inside_swash_becomes_an_ellipsis() {
    let mut stack = TextStack::new();
    let text = ClientText::from("Settings");
    let normal = stack.line(&text, Style::default(), None);
    crate::shape::FORCE_PANIC.with(|f| f.set(true));
    let broken = stack.line(&text, Style::default(), None);
    crate::shape::FORCE_PANIC.with(|f| f.set(false));
    assert!(broken.truncated(), "marked as cut");
    let ellipsis = stack.line(&ClientText::from("…"), Style::default(), None);
    assert_eq!(
        broken.glyph_count(),
        ellipsis.glyph_count(),
        "only the ellipsis"
    );
    assert!(broken.width() > 0.0 && (broken.width() - ellipsis.width()).abs() < 0.01);
    assert_eq!(
        stack.line(&text, Style::default(), None),
        normal,
        "recovered"
    );
    assert!(
        stack
            .draw(&broken, 1.0, [0, 0, 0, 255])
            .pixels
            .iter()
            .any(|b| *b != 0)
    );
}

fn words(lines: &[ClientText]) -> Vec<String> {
    lines
        .iter()
        .flat_map(|l| l.as_str().split(' ').filter(|w| !w.is_empty()))
        .map(str::to_owned)
        .collect()
}

/// A notification's body: two lines at most, every line but the last within the
/// width, no word lost or split, the "was cut" mark on the last line only.
#[test]
fn wrap_breaks_at_spaces_into_at_most_the_lines_asked() {
    let mut stack = TextStack::with_fonts(Fonts::with_fallback(&[]));
    let style = Style::default();
    let short = ClientText::from("Back at five");
    let one = stack.wrap(&short, style, 300.0, 2);
    assert_eq!(one.len(), 1);
    assert!(one[0] == short);

    let text = "The build finished and every test passed on the first try, so the \
                release can go out today as planned";
    let long = ClientText::from(text);
    let two = stack.wrap(&long, style, 200.0, 2);
    assert_eq!(two.len(), 2);
    assert!(stack.line(&two[0], style, None).width() <= 200.0);
    assert!(stack.line(&two[1], style, None).width() > 200.0, "the rest");
    assert_eq!(words(&two), text.split(' ').collect::<Vec<_>>());

    // A word wider than the line stands alone.
    let wide = ClientText::from("Supercalifragilisticexpialidocious yes");
    let lines = stack.wrap(&wide, style, 40.0, 2);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].as_str(), "Supercalifragilisticexpialidocious");

    // Blank, zero lines, odd widths.
    assert!(
        stack
            .wrap(&ClientText::from("   "), style, 100.0, 2)
            .is_empty()
    );
    assert!(stack.wrap(&long, style, 100.0, 0).is_empty());
    for width in [0.0, -5.0, f32::NAN, f32::INFINITY] {
        let lines = stack.wrap(&long, style, width, 2);
        assert_eq!(lines.len(), 1, "{width}");
    }

    // The cut mark stays on the last line.
    let huge = ClientText::new("word ".repeat(400).as_bytes());
    assert!(huge.was_cut());
    let lines = stack.wrap(&huge, style, 200.0, 2);
    assert_eq!(lines.len(), 2);
    assert!(!lines[0].was_cut() && lines[1].was_cut());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Any text, any width, any line count: never a panic, never more lines than
    /// asked, every word kept in order.
    #[test]
    fn wrap_never_loses_words(text in "[a-zæøå \\u{4e00}-\\u{4e10}]{0,120}", width in -10.0f32..400.0, max in 0usize..4) {
        let mut stack = TextStack::with_fonts(Fonts::with_fallback(&[]));
        let input = ClientText::from(text.as_str());
        let lines = stack.wrap(&input, Style::default(), width, max);
        prop_assert!(lines.len() <= max);
        if max > 0 {
            prop_assert_eq!(words(&lines), text.split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>());
        }
        for line in &lines {
            prop_assert!(!line.as_str().starts_with(' ') && !line.as_str().ends_with(' '));
            prop_assert!(!line.is_empty());
        }
    }
}

/// JetBrains Mono (the Text Editor, owner 2026-12-14) parses with its weight axis, a
/// line is set in it, and it is monospaced: every printable ASCII character, bold or
/// regular, has the same advance, so the editor can place the caret by column.
#[test]
fn jetbrains_mono_is_embedded_and_monospaced() {
    let font =
        swash::FontRef::from_index(crate::fonts::JETBRAINS_MONO, 0).expect("JetBrains Mono parses");
    let wght = font
        .variations()
        .find(|v| v.tag() == swash::tag_from_bytes(b"wght"))
        .expect("a weight axis");
    assert_eq!((wght.min_value(), wght.max_value()), (100.0, 800.0));
    let mut stack = TextStack::new();
    let mono = |weight: u16| Style {
        family: crate::Family::JetBrainsMono,
        ..Style::new(14.0, weight)
    };
    let one = stack.line(&ClientText::from("m"), mono(400), None).width();
    assert!(one > 7.0 && one < 10.0, "a 14 px cell is {one}");
    for weight in [400, 700] {
        let ascii: String = (0x21u8..0x7f).map(char::from).collect();
        let line = stack.line(&ClientText::from(ascii.as_str()), mono(weight), None);
        assert_eq!(line.fonts_used(), ["JetBrains Mono"]);
        let expected = one * ascii.len() as f32;
        assert!(
            (line.width() - expected).abs() < 0.01,
            "weight {weight}: {} for {} cells of {one}",
            line.width(),
            ascii.len()
        );
    }
}

/// Grapheme clusters for the editor's caret: a letter with a combining accent, a
/// family emoji (joined by ZWJ), a flag and Hangul syllables are one each; ASCII is one
/// per byte.
#[test]
fn clusters_group_what_the_reader_sees_as_one_character() {
    assert!(crate::cluster_ends("").is_empty());
    assert_eq!(crate::cluster_ends("abc"), vec![1, 2, 3]);
    let accent = "e\u{301}x";
    assert_eq!(crate::cluster_ends(accent), vec![3, 4]);
    let family = "👨\u{200d}👩\u{200d}👧";
    assert_eq!(crate::cluster_ends(family), vec![family.len()]);
    let flag = "🇩🇰";
    assert_eq!(crate::cluster_ends(flag), vec![flag.len()]);
    assert_eq!(crate::cluster_ends("한국"), vec![3, 6]);
    let mixed = "a😀b";
    assert_eq!(crate::cluster_ends(mixed), vec![1, 5, 6]);
    // Every result ends on a character boundary, also for text with every script.
    let all = "Ωmega שלום مرحبا नमस्ते 日本 e\u{301}";
    let ends = crate::cluster_ends(all);
    assert_eq!(ends.last(), Some(&all.len()));
    assert!(ends.windows(2).all(|w| w[0] < w[1]));
    assert!(ends.iter().all(|e| all.is_char_boundary(*e)));
}

/// The lock screen thumbnails in Settings draw at 89 / 720 (0.124) and at twice that
/// at scale 2: text keeps that scale, so it fits the place laid out for it.
#[test]
fn thumbnail_scales_are_kept() {
    for scale in [0.124f32, 0.185, 0.247] {
        assert_eq!(sanitize_scale(scale), scale);
    }
    assert_eq!(sanitize_scale(0.01), crate::MIN_SCALE);
}

/// A slanted line (a notification's `<i>`, owner 2026-12-20) measures as the upright
/// one and draws sheared: its ink differs, and the glyph cache keeps both.
#[test]
fn a_slanted_line_measures_as_upright_and_draws_sheared() {
    let mut stack = TextStack::new();
    let text = ClientText::from("Harbour walk");
    let upright = Style::new(13.0, 400);
    let slanted = Style {
        slant: true,
        ..upright
    };
    let a = stack.line(&text, upright, None);
    let b = stack.line(&text, slanted, None);
    assert_eq!(a.width(), b.width());
    let ia = stack.draw(&a, 2.0, [0, 0, 0, 255]);
    let ib = stack.draw(&b, 2.0, [0, 0, 0, 255]);
    assert_ne!(ia.pixels, ib.pixels, "the slant did nothing");
    // Drawn again: the same pixels (deterministic, cached per slant).
    assert_eq!(stack.draw(&b, 2.0, [0, 0, 0, 255]).pixels, ib.pixels);
    assert_eq!(stack.draw(&a, 2.0, [0, 0, 0, 255]).pixels, ia.pixels);
}

/// A styled body (owner, 2026-12-20): lines break like the plain text, each line in
/// pieces of one style; the last line stops after the piece that overflows and keeps
/// the cut mark.
#[test]
fn styled_text_wraps_into_pieces() {
    let mut stack = TextStack::new();
    let text = crate::StyledText::from_markup(
        "The <b>harbour walk</b> starts at <i>noon</i> by the old <u>crane</u>, \
         bring a coat because the wind off the water is cold this time of year",
    );
    let style = Style {
        family: crate::Family::DmSans,
        ..Style::new(13.0, 400)
    };
    let lines = stack.wrap_styled(&text, style, 600, 200.0, 3);
    assert_eq!(lines.len(), 3);
    for line in &lines[..2] {
        let w: f32 = line.iter().map(|p| p.width).sum();
        assert!(w <= 200.0, "a full line is {w}");
    }
    assert!(lines[0].iter().any(|p| p.marks.bold));
    let flat: Vec<_> = lines.iter().flatten().collect();
    assert!(flat.iter().any(|p| p.marks.italic));
    // The rest overflows the last line: its final piece is drawn cut to the width.
    let rest: f32 = lines[2].iter().map(|p| p.width).sum();
    assert!(rest > 200.0, "the rest is {rest}");
    let before: f32 = lines[2][..lines[2].len() - 1].iter().map(|p| p.width).sum();
    assert!(before <= 200.0, "only the final piece overflows");
    // Plain text wraps where `wrap` does.
    let plain = crate::StyledText::plain(ClientText::from("one two three four five six"));
    let a = stack.wrap_styled(&plain, style, 600, 60.0, 9);
    let b = stack.wrap(plain.text(), style, 60.0, 9);
    assert_eq!(a.len(), b.len());
    // Nothing, and zero lines.
    assert!(
        stack
            .wrap_styled(&crate::StyledText::default(), style, 600, 60.0, 3)
            .is_empty()
    );
    assert!(stack.wrap_styled(&plain, style, 600, 60.0, 0).is_empty());
}

/// The characters of `text` DM Sans itself has a glyph for.
fn in_dm_sans(text: &str) -> bool {
    let font = swash::FontRef::from_index(fonts::DM_SANS, 0).expect("DM Sans parses");
    text.chars().all(|c| font.charmap().map(c) != 0)
}

/// What DM Sans covers itself (Danish and the accents of western and central Europe) and
/// what it leaves to Noto Sans (Greek, Cyrillic, Vietnamese; Manrope had these).
#[test]
fn dm_sans_covers_danish_and_leaves_greek_and_cyrillic_to_noto_sans() {
    assert!(in_dm_sans(
        "æøåÆØÅ éèüñçöäßłŁőŻžŠčřğİışÞðœ –—…“”‘’«»•·€£$°×÷±←→↑↓"
    ));
    let others = ["Αθήνα", "Київ", "Tiếng Việt"];
    for text in others {
        assert!(!in_dm_sans(text), "{text}");
    }
    if Fonts::system().get(1).is_none() {
        eprintln!("skipped: font not installed: Noto Sans");
        return;
    }
    let mut stack = TextStack::new();
    for text in others {
        let line = stack.line(&ClientText::from(text), Style::default(), None);
        assert!(line.fonts_used().contains(&"Noto Sans"), "{text}");
        assert!(
            line.glyphs.iter().all(|g| g.id != 0),
            "{text}: an empty box"
        );
    }
}

/// Each second place to look for a fallback font is for the font at the same position.
#[test]
fn the_other_places_of_the_fallback_fonts_match_the_list() {
    for ((_, path, _), other) in fonts::FALLBACK.iter().zip(fonts::ELSEWHERE) {
        let name = |p: &str| p.rsplit('/').next().unwrap().to_owned();
        assert_eq!(name(path), name(other));
        assert!(other.starts_with("/usr/share/fonts/"));
    }
}

/// A cell's picture is what the line draws, for a letter, an accent put on one, a space.
#[test]
fn a_cells_picture_is_the_lines() {
    let mut t = TextStack::new();
    let style = Style {
        family: Family::JetBrainsMono,
        ..Style::new(13.0, 400)
    };
    for scale in [1.0, 1.5, 2.0] {
        for text in ["g", "W", "e\u{301}", "\u{2502}"] {
            let line = t.line(&ClientText::from(text), style, None);
            let image = t.draw(&line, scale, [255; 4]);
            let cell = t.cell(text, style, scale);
            assert!(!cell.color && cell.width > 0, "{text}");
            assert_eq!(cell.data.len(), (cell.width * cell.height) as usize);
            let base = (line.ascent() * scale).round() as i32 + image.origin.1 as i32;
            for y in 0..cell.height {
                for x in 0..cell.width {
                    let (px, py) = (
                        x as i32 + cell.left + image.origin.0 as i32,
                        y as i32 + cell.top + base,
                    );
                    let a = image.argb(px as u32, py as u32).0;
                    let c = cell.data[(y * cell.width + x) as usize];
                    // Overlapping masks: the line blends them, a cell takes the most.
                    assert!(a >= c, "{text} at {scale}: {a} {c}");
                }
            }
        }
        assert_eq!(t.cell(" ", style, scale), CellGlyph::default());
        assert_eq!(t.cell("", style, scale), CellGlyph::default());
    }
}
