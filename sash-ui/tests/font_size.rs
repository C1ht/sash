// SPDX-License-Identifier: Apache-2.0

//! The interface font size (the setting font.size) and the icon theme choice. The
//! font size is process-wide, so it is tested in its own test binary (its own process),
//! never beside goldens.

use sash_ui::{
    Node, Ui,
    icon::IconLoader,
    theme::{Surface, Theme},
    tree::{BASE_FONT_SIZE, TextStyle, font_size, set_font_size},
};

#[test]
fn the_font_size_scales_every_style_and_refuses_sizes_not_offered() {
    assert_eq!(font_size(), BASE_FONT_SIZE);
    let mut ui = Ui::new(Node::row().named("Test"), Theme::dark(), Surface::Page);
    let root = ui.root();
    ui.add(
        root,
        Node::label("Interface font").text_style(TextStyle::BODY),
    );
    let at_13 = ui.natural_size();
    assert_eq!(TextStyle::BODY.text().size, 17.0);

    set_font_size(15);
    ui.text_changed();
    assert_eq!(font_size(), 15);
    assert!((TextStyle::BODY.text().size - 17.0 * 15.0 / 13.0).abs() < 1e-4);
    assert!((TextStyle::SMALL.text().size - 15.0).abs() < 1e-4);
    let at_15 = ui.natural_size();
    assert!(
        at_15.0 > at_13.0 && at_15.1 >= at_13.1,
        "{at_13:?} -> {at_15:?}"
    );

    // Not offered: ignored.
    set_font_size(99);
    set_font_size(0);
    assert_eq!(font_size(), 15);
    set_font_size(13);
    ui.text_changed();
    assert_eq!(ui.natural_size(), at_13, "back to 13 lays out as before");
}

#[test]
fn the_icon_theme_is_a_name_never_a_path() {
    let mut loader = IconLoader::new(Vec::new(), Vec::new(), "Adwaita", false);
    assert!(loader.set_theme("Papirus"));
    assert_eq!(loader.theme(), "Papirus");
    // Empty is the system's.
    assert!(loader.set_theme(""));
    assert_eq!(loader.theme(), "Adwaita");
    for bad in ["../etc", "/usr/share/icons/x", "a/b", ".", ".."] {
        assert!(!loader.set_theme(bad), "{bad}");
        assert_eq!(loader.theme(), "Adwaita", "{bad} changed nothing");
    }
}
