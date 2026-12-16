// SPDX-License-Identifier: Apache-2.0

//! The preset's form (old and new), the old row moved into the places, and the editor's
//! operations on the places.

use super::*;

fn placed(kind: Kind, place: Place, col: u8, row: u8, cols: u8, rows: u8) -> Placed {
    Placed {
        kind,
        place,
        col,
        row,
        cols,
        rows,
    }
}

#[test]
fn old_values_round_trip() {
    for value in [
        "widgets=music:2:2|desktop=on",
        "widgets=|desktop=off",
        "widgets=music:1:0,music:3:3|desktop=on|wallpaper=/a/b|c.png",
        "widgets=calendar:1:0,clock:3:1:Europe/London;Asia/Kolkata|desktop=off",
    ] {
        let p = Preset::parse(value).expect(value);
        assert_eq!(p.value(), value);
        assert_eq!(p.look(), Look::standard(), "{value}");
        assert_eq!(p.blur, 0);
    }
    let p = Preset::parse("widgets=music:1:0|wallpaper=/x.png").unwrap();
    assert_eq!(p.source, Source::Own);
    assert_eq!(p.picture_path(), "/x.png");
    assert_eq!(
        Preset::parse("desktop=off").unwrap().source,
        Source::Desktop
    );
    assert_eq!(Preset::parse(""), None);
    assert_eq!(Preset::parse("widgets=music:2:5"), None);
    assert_eq!(Preset::parse("widgets=music:2:0,music:1:1"), None);
    assert_eq!(Preset::parse("clock=bold"), None);
    assert_eq!(Preset::parse("widgets=music:1:0:Europe/London"), None);
    assert_eq!(Preset::parse("widgets=clock:1:0:../etc/x"), None);
    assert_eq!(Preset::parse("widgets=clock:1:0:a;b;c;d"), None);
}

#[test]
fn new_values_round_trip() {
    for value in [
        "places=music:centre:0:0:2:1|desktop=on",
        "places=|desktop=on|clock=middle|date=off",
        "places=calendar:left:1:0:2:2,music:centre:0:0:2:1,clock:right:0:1:1:1:Asia/Tokyo|desktop=off|blur=34|notifications=hidden",
        "places=|desktop=on|picture=colour:teal",
        "places=|desktop=on|picture=colour:dark|wallpaper=/kept.jpg",
        "places=|desktop=off|picture=folder|wallpaper=/home/a/Pictures/Lock",
        "widgets=music:2:2|desktop=on|blur=13|clock=bottom-left|wallpaper=/a.png",
    ] {
        let p = Preset::parse(value).expect(value);
        assert_eq!(p.value(), value);
    }
    let p = Preset::parse("places=|desktop=off|picture=folder|wallpaper=/home/a/Lock").unwrap();
    assert_eq!(p.source, Source::Folder);
    assert_eq!(p.folder, "/home/a/Lock");
    assert_eq!(p.wallpaper, "", "a folder is never the desktop's wallpaper");
    let p = Preset::parse("places=|picture=colour:plum").unwrap();
    assert_eq!(p.source, Source::Colour(Swatch::Plum));
    // The desktop's and its own follow the path (the old form, and Settings' current
    // editor, which sets only the path).
    let mut p = Preset::parse("widgets=music:2:2|desktop=on").unwrap();
    assert_eq!(p.picture(), Source::Desktop);
    p.wallpaper = "/own.png".into();
    assert_eq!(p.picture(), Source::Own);
    assert_eq!(p.value(), "widgets=music:2:2|desktop=on|wallpaper=/own.png");
    p.wallpaper.clear();
    assert_eq!(p.picture(), Source::Desktop);
    let p = Preset::parse("places=|clock=bottom-left|date=off|notifications=hidden").unwrap();
    assert_eq!(
        p.look(),
        Look {
            clock: ClockPlace::BottomLeft,
            date: false,
            notices: Notices::Hidden
        }
    );
}

#[test]
fn invalid_values_are_refused() {
    for bad in [
        // Both forms of widgets, or the wrong order.
        "widgets=music:2:2|places=music:centre:0:0:2:1",
        "desktop=on|places=",
        "blur=13|picture=colour:teal",
        "clock=top|clock=top",
        // Places.
        "places=music:middle:0:0:2:1",
        "places=music:centre:0:0:1:1",
        "places=music:centre:1:0:2:1",
        "places=music:left:2:0:2:1",
        "places=music:left:0:1:1:2",
        "places=music:left:0:0:3:2",
        "places=music:left:0:0:1:1,calendar:left:0:0:2:1",
        "places=music:left:0:0:1",
        "places=music:left:0:0:1:1:9",
        "places=clock:left:0:0:1:1:../x",
        "places=music:left:-1:0:1:1",
        // The rest.
        "picture=colour:red",
        "picture=colour",
        "picture=folder",
        "picture=own|wallpaper=/a.png",
        "picture=desktop",
        "picture=folder|wallpaper=relative",
        "blur=12",
        "blur=034",
        "blur=",
        "clock=bottom",
        "date=maybe",
        "notifications=full",
        "notifications=show",
        "places=|wallpaper=x.png",
        "places=\n",
    ] {
        assert_eq!(Preset::parse(bad), None, "{bad}");
    }
    // The largest preset stays under the cap: every field, three widgets with cities, a
    // long path.
    let mut p = Preset::empty();
    p.reset();
    p.add_at(Kind::Calendar, Place::Left, 0, 0, Span::new(2, 2))
        .unwrap();
    p.add_at(Kind::WorldClock, Place::Right, 0, 0, Span::new(3, 1))
        .unwrap();
    p.cities = vec![
        "America/Argentina/ComodRivadavia".into(),
        "America/Argentina/Buenos_Aires".into(),
        "America/Indiana/Indianapolis".into(),
    ];
    p.desktop = false;
    p.blur = 55;
    p.clock = ClockPlace::BottomLeft;
    p.date = false;
    p.notices = Notices::Hidden;
    p.source = Source::Folder;
    let fixed = p.value().len() + "|wallpaper=".len();
    p.folder = format!("/{}", "a".repeat(MAX_BYTES - fixed - 1));
    assert_eq!(p.value().len(), MAX_BYTES);
    assert_eq!(Preset::parse(&p.value()).as_ref(), Some(&p));
    p.folder.push('b');
    assert_eq!(Preset::parse(&p.value()), None, "over the cap");
}

#[test]
fn the_old_row_moves_into_the_places() {
    let w = |kind, size, cell| Widget { kind, size, cell };
    // Today's lock screen: the music card in the middle is the centre.
    assert_eq!(
        migrate(&[w(Kind::Music, 2, 2)]),
        [placed(Kind::Music, Place::Centre, 0, 0, 2, 1)]
    );
    // Left of the middle to the left place's lower row, nearest the centre; right of it
    // to the right place's.
    assert_eq!(
        migrate(&[
            w(Kind::Calendar, 1, 0),
            w(Kind::Music, 2, 2),
            w(Kind::WorldClock, 2, 4)
        ]),
        [
            placed(Kind::Calendar, Place::Left, 2, 1, 1, 1),
            placed(Kind::Music, Place::Centre, 0, 0, 2, 1),
            placed(Kind::WorldClock, Place::Right, 0, 1, 2, 1),
        ]
    );
    // The worst rows: every cell taken by wide widgets, all of it kept.
    let rows: [&[Widget]; 5] = [
        &[w(Kind::Music, 3, 0), w(Kind::Calendar, 3, 3)],
        &[
            w(Kind::Music, 1, 0),
            w(Kind::Calendar, 2, 1),
            w(Kind::WorldClock, 3, 3),
        ],
        &[
            w(Kind::Music, 2, 0),
            w(Kind::Calendar, 2, 2),
            w(Kind::WorldClock, 2, 4),
        ],
        &[
            w(Kind::Music, 1, 0),
            w(Kind::Music, 1, 1),
            w(Kind::Music, 1, 2),
            w(Kind::Music, 1, 3),
            w(Kind::Music, 1, 4),
            w(Kind::Music, 1, 5),
        ],
        &[w(Kind::Music, 3, 1), w(Kind::Calendar, 2, 4)],
    ];
    for row in rows {
        let moved = migrate(row);
        assert_eq!(moved.len(), row.len(), "{row:?}");
        assert_eq!(validate(&moved), Ok(()), "{row:?}");
        assert!(moved.iter().all(|p| p.rows == 1), "one row high");
        for (p, w) in moved.iter().zip(row) {
            assert_eq!((p.kind, p.cols), (w.kind, w.size));
        }
    }
    // Six 1-cell widgets: three a side, on the lower rows, nearest the centre first.
    let six = migrate(rows[3]);
    assert_eq!(
        six.iter()
            .map(|p| (p.place, p.col, p.row))
            .collect::<Vec<_>>(),
        [
            (Place::Left, 2, 1),
            (Place::Left, 1, 1),
            (Place::Left, 0, 1),
            (Place::Right, 0, 1),
            (Place::Right, 1, 1),
            (Place::Right, 2, 1),
        ]
    );
    // The same every time.
    assert_eq!(migrate(rows[1]), migrate(rows[1]));
    // An old preset shows its row moved, and is written as it was until edited.
    let p = Preset::parse("widgets=music:3:3|desktop=on").unwrap();
    assert_eq!(p.layout(), [placed(Kind::Music, Place::Right, 0, 1, 3, 1)]);
    assert_eq!(p.value(), "widgets=music:3:3|desktop=on");
}

#[test]
fn the_old_row_edits_as_before() {
    let mut p = Preset::empty();
    assert!(p.add(Kind::Music, 2));
    assert!(!p.add(Kind::Music, 1), "one music widget");
    assert!(!p.can_add(Kind::Music));
    p.widgets.push(Widget {
        kind: Kind::Music,
        size: 3,
        cell: 2,
    });
    p.widgets.push(Widget {
        kind: Kind::Music,
        size: 1,
        cell: 5,
    });
    assert!(p.fits());
    assert_eq!(p.room_for(1), None, "six cells taken");
    assert!(!p.shift(0, 1), "the next one is there");
    p.widgets.remove(1);
    assert!(p.shift(0, 1));
    assert!(p.shift(0, 1));
    assert!(!p.shift(0, -3));
    assert!(p.resize(0, 3));
    assert!(!p.resize(0, 4), "no 4 x 1");
    assert!(!p.resize(1, 2), "no such widget's room");
    assert!(p.fits());
    // An edit of the row drops places set before (the row is what Settings edited).
    let mut q = Preset::empty();
    q.reset();
    assert!(q.add(Kind::Calendar, 1));
    assert_eq!(q.placed, None);
    assert_eq!(q.value(), "widgets=calendar:1:0|desktop=on");
}

#[test]
fn widgets_are_added_on_a_free_spot() {
    let mut p = Preset::empty();
    assert_eq!(p.free_cells(Place::Left).len(), 6);
    assert_eq!(p.free_cells(Place::Centre), [(0, 0), (1, 0)]);
    // Music in the centre: the one size there.
    assert_eq!(
        p.sizes_at(Kind::Music, Place::Centre, 0, 0),
        [Span::new(2, 1)]
    );
    assert_eq!(p.sizes_at(Kind::Music, Place::Centre, 1, 0), []);
    assert_eq!(
        p.add_at(Kind::Music, Place::Centre, 0, 0, Span::new(2, 1)),
        Ok(0)
    );
    assert_eq!(
        p.add_at(Kind::Music, Place::Left, 0, 0, Span::new(1, 1)),
        Err(LayoutError::OnlyOne)
    );
    // The right place's top-right corner: only one cell wide fits there, 1 or 2 high.
    assert_eq!(
        p.sizes_at(Kind::Calendar, Place::Right, 2, 0),
        [Span::new(1, 1), Span::new(1, 2)]
    );
    assert_eq!(
        p.add_at(Kind::Calendar, Place::Right, 2, 0, Span::new(2, 1)),
        Err(LayoutError::OutsidePlace)
    );
    assert_eq!(
        p.add_at(Kind::Calendar, Place::Right, 1, 0, Span::new(2, 2)),
        Ok(1)
    );
    // Covered cells are not free; a clock over the calendar is refused.
    assert!(!p.is_free(Place::Right, 2, 1));
    assert_eq!(p.free_cells(Place::Right), [(0, 0), (0, 1)]);
    assert_eq!(
        p.add_at(Kind::WorldClock, Place::Right, 0, 0, Span::new(2, 1)),
        Err(LayoutError::Overlaps)
    );
    assert_eq!(
        p.sizes_at(Kind::WorldClock, Place::Right, 0, 0),
        [Span::new(1, 1), Span::new(1, 2)]
    );
    assert_eq!(
        p.add_at(Kind::WorldClock, Place::Right, 0, 1, Span::new(1, 1)),
        Ok(2)
    );
    assert_eq!(p.cities.len(), CITIES, "a new clock gets its cities");
    assert_eq!(
        p.value(),
        "places=music:centre:0:0:2:1,calendar:right:1:0:2:2,clock:right:0:1:1:1:Europe/London;America/New_York;Asia/Tokyo|desktop=on"
    );
    assert_eq!(Preset::parse(&p.value()).as_ref(), Some(&p));
    assert!(!p.can_place(Kind::Calendar));
}

#[test]
fn widgets_move_resize_and_go() {
    // From an old preset: the first edit writes the places.
    let mut p = Preset::parse("widgets=music:2:2,calendar:1:5|desktop=on").unwrap();
    assert_eq!(
        p.layout(),
        [
            placed(Kind::Music, Place::Centre, 0, 0, 2, 1),
            placed(Kind::Calendar, Place::Right, 0, 1, 1, 1),
        ]
    );
    // The calendar grows up a row by its top edge (5_4: the top handle).
    assert_eq!(p.resize_to(1, 0, 0, Span::new(1, 2)), Ok(()));
    assert!(p.widgets.is_empty());
    assert_eq!(
        p.layout()[1],
        placed(Kind::Calendar, Place::Right, 0, 0, 1, 2)
    );
    // Too wide, too high, or a size the place does not take: refused, nothing changes.
    let before = p.clone();
    assert_eq!(
        p.resize_to(1, 1, 0, Span::new(3, 1)),
        Err(LayoutError::OutsidePlace)
    );
    assert_eq!(
        p.resize_to(1, 0, 0, Span::new(3, 2)),
        Err(LayoutError::OutsidePlace),
        "no whole 2x3 place"
    );
    assert_eq!(p, before);
    // Moved to the left place, then into the centre: the centre's music is there.
    assert_eq!(p.move_to(1, Place::Left, 2, 0), Ok(()));
    assert_eq!(p.layout()[1].place, Place::Left);
    assert_eq!(
        p.move_to(1, Place::Left, 2, 1),
        Err(LayoutError::OutsidePlace)
    );
    assert_eq!(p.move_to(0, Place::Left, 1, 0), Err(LayoutError::Overlaps));
    assert_eq!(p.move_to(0, Place::Right, 0, 1), Ok(()));
    assert_eq!(
        p.move_to(5, Place::Right, 0, 0),
        Err(LayoutError::NoSuchWidget)
    );
    // The bin.
    assert_eq!(p.remove_at(0), Ok(()));
    assert_eq!(
        p.layout(),
        [placed(Kind::Calendar, Place::Left, 2, 0, 1, 2)]
    );
    assert_eq!(p.remove_at(3), Err(LayoutError::NoSuchWidget));
    // Start over: Music only.
    p.reset();
    assert_eq!(p.layout(), [placed(Kind::Music, Place::Centre, 0, 0, 2, 1)]);
    assert_eq!(p.value(), "places=music:centre:0:0:2:1|desktop=on");
}

#[test]
fn the_places_geometry() {
    use geometry::*;
    assert_eq!(SIDE, (572, 325));
    assert_eq!(CENTRE, (377, 156));
    assert_eq!(BAND, (1631, 325));
    // Mockup 47 at 5120 x 1440: the band from x 1744.5; the right place at 2803.5, the
    // centre at 2371.5, its widget level with the lower row (top 1043, rows at 874).
    assert_eq!(place(Place::Left).0, 0);
    assert_eq!(place(Place::Centre), (627, 169, 377, 156));
    assert_eq!(place(Place::Right).0, 1059);
    assert_eq!(cell(Place::Left, 1, 0), (195, 0, 182, 156));
    assert_eq!(cell(Place::Right, 2, 1), (1449, 169, 182, 156));
    assert_eq!(
        widget(&placed(Kind::Calendar, Place::Left, 1, 0, 2, 2)),
        (195, 0, 377, 325)
    );
    // Every cell's middle is that cell; gaps and outside are none.
    for p in Place::ALL {
        let (cols, rows) = p.grid();
        for r in 0..rows {
            for c in 0..cols {
                let (x, y, w, h) = cell(p, c, r);
                assert_eq!(cell_at(x + w / 2, y + h / 2), Some((p, c, r)));
                assert_eq!(cell_at(x, y), Some((p, c, r)));
                assert_eq!(cell_at(x + w - 1, y + h - 1), Some((p, c, r)));
            }
        }
    }
    assert_eq!(cell_at(182, 10), None, "the gap between cells");
    assert_eq!(cell_at(600, 200), None, "between the places");
    assert_eq!(cell_at(700, 10), None, "above the centre's widget");
    assert_eq!(cell_at(-1, 0), None);
    // Snapping to whole cells: a 1x1 dragged by its right edge past the next cell's
    // middle takes two cells; short of it, one; dragged up a little past the upper row's
    // middle, two rows.
    assert_eq!(
        snap(Place::Right, (1059, 169, 182, 156)),
        (0, 1, Span::new(1, 1))
    );
    assert_eq!(
        snap(Place::Right, (1059, 169, 300, 156)),
        (0, 1, Span::new(2, 1))
    );
    assert_eq!(
        snap(Place::Right, (1059, 169, 250, 156)),
        (0, 1, Span::new(1, 1))
    );
    assert_eq!(
        snap(Place::Right, (1059, 60, 182, 265)),
        (0, 0, Span::new(1, 2))
    );
    // Never outside the place, never empty.
    assert_eq!(
        snap(Place::Left, (-500, -500, 5000, 5000)),
        (0, 0, Span::new(3, 2))
    );
    assert_eq!(snap(Place::Left, (10, 10, 2, 2)), (0, 0, Span::new(1, 1)));
}
