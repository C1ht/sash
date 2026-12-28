// SPDX-License-Identifier: Apache-2.0

//! A look chosen while the shell runs is drawn at once and whole: the dock (its status
//! button, the tray, the workspaces' numbers), the launcher, quick settings and the clock
//! panel end up as in a shell that started with it, pixel for pixel, with no turn of the
//! clock in between. For the appearance both ways, the accent, the icon theme and the
//! font's size.
//!
//! One test, its parts in turn: the font's size is the process's, and this file is a process of its own.

use sash_shell::{
    apps::Apps,
    clock,
    dock::TrayTile,
    popover::Kind,
    shell::Shell,
    status::{Network, Power, Status, Volume},
};
use sash_ui::{
    Canvas, IconName, Input, Pointer, Rect, Symbol,
    app::{App, Ctl, Event, ShellEvent, SurfaceId},
    icon::{IconLoader, SymbolIcon, ThemedIcon},
};
use std::{cell::RefCell, rc::Rc};

const SCREEN: (u32, u32) = (1280, 800);

/// Everything a look may be made of.
type Look = [(&'static str, &'static str); 5];
const DARK: Look = [
    ("appearance", "dark"),
    ("accent", "teal"),
    ("icon_theme", "Adwaita"),
    ("font.size", "13"),
    ("clock.24_hour", "on"),
];

fn with(key: &str, value: &'static str) -> Look {
    let mut look = DARK;
    look.iter_mut().find(|(k, _)| *k == key).unwrap().1 = value;
    look
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Open {
    Nothing,
    Popover(Kind),
    Launcher,
}

fn apps() -> Apps {
    let entry = |id: &str, icon: &str| {
        let text =
            format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\nIcon={icon}\n");
        sash_shell::desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("a.desktop", "folder"),
        entry("b.desktop", "sash-no-such-icon"),
    ])
}

fn choose(shell: &mut Shell, look: &Look, ctl: &mut Ctl) {
    for (key, value) in look {
        let (key, value) = (key.to_string(), value.to_string());
        shell.event(Event::Setting { key, value }, ctl);
    }
    shell.event(Event::SettingsDone, ctl);
}

fn started(look: &Look, open: Open) -> (Shell, Ctl) {
    let mut ctl = Ctl::detached();
    let mut shell = Shell::new(apps(), None);
    choose(&mut shell, look, &mut ctl);
    shell.start(&mut ctl);
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let named = IconName::parse(b"audio-volume-high-symbolic").expect("a name");
    let dock = shell.dock_mut();
    dock.set_status(Status {
        network: Network::Wired,
        volume: Some(Volume {
            percent: 70,
            muted: false,
        }),
        power: Power::Battery {
            percent: 9,
            charging: false,
        },
    });
    let tile = |key, icon| TrayTile {
        key,
        icon,
        name: "Tray".into(),
    };
    let tray = vec![
        tile(1, SymbolIcon::new(loader.clone(), Symbol::App)),
        tile(2, ThemedIcon::new(loader, named)),
    ];
    dock.set_tray(tray, true, None);
    let numbers = ShellEvent::Workspaces {
        count: 4,
        active: 1,
    };
    shell.event(Event::Shell(numbers), &mut ctl);
    match open {
        Open::Nothing => {}
        Open::Popover(kind) => {
            shell.toggle_popover(kind, Rect::new(600, 13, 55, 55), &mut ctl);
        }
        Open::Launcher => shell.toggle_launcher(&mut ctl),
    }
    (shell, ctl)
}

fn paint(shell: &mut Shell, surface: SurfaceId, (w, h): (u32, u32)) -> Vec<u8> {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let area = Rect::new(0, 0, w as i32, h as i32);
    shell.draw(surface, &mut Canvas::new(&mut pixels, w, h, area).unwrap());
    pixels
}

/// Everything shown, laid out at its size and drawn at rest.
fn drawn(shell: &mut Shell, ctl: &mut Ctl) -> Vec<(&'static str, (u32, u32), Vec<u8>)> {
    let panels = shell.panels_for_tests();
    panels
        .into_iter()
        .map(|(what, surface, size)| {
            let size = if size == (0, 0) { SCREEN } else { size };
            shell.event(Event::Configured { surface, size }, ctl);
            let rest = ctl.now() + std::time::Duration::from_secs(5);
            shell.frame(surface, rest, ctl);
            (what, size, paint(shell, surface, size))
        })
        .collect()
}

/// `SASH_LOOK_OUT=<dir>` also writes what differs, to look at.
fn save(name: &str, (w, h): (u32, u32), pixels: &[u8]) {
    if let Some(dir) = std::env::var_os("SASH_LOOK_OUT") {
        let png = sash_ui::wallpaper::encode_png(pixels, (w, h)).expect("encodes");
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), png).unwrap();
    }
}

#[test]
fn a_look_chosen_live() {
    it_is_drawn_as_at_a_start();
    an_open_menu_does_not_keep_the_old_one();
}

fn it_is_drawn_as_at_a_start() {
    let light = with("appearance", "light");
    let changes = [
        ("dark to light", DARK, light),
        ("light to dark", light, DARK),
        ("accent", DARK, with("accent", "pink")),
        ("icon theme", DARK, with("icon_theme", "breeze")),
        ("larger text", DARK, with("font.size", "15")),
        ("smaller text", with("font.size", "15"), DARK),
    ];
    let opens = [
        Open::Nothing,
        Open::Popover(Kind::QuickSettings),
        Open::Popover(Kind::Calendar),
        Open::Launcher,
    ];
    let mut wrong = Vec::new();
    for (name, from, to) in changes {
        for open in opens {
            // Again only if the minute turned between the two.
            loop {
                let minute = clock::now().map(|t| t.time());
                let (mut live, mut ctl) = started(&from, open);
                let before = drawn(&mut live, &mut ctl);
                choose(&mut live, &to, &mut ctl);
                let live = drawn(&mut live, &mut ctl);
                let (mut fresh, mut ctl) = started(&to, open);
                let fresh = drawn(&mut fresh, &mut ctl);
                if clock::now().map(|t| t.time()) != minute {
                    continue;
                }
                assert_eq!(live.len(), fresh.len(), "{name}, {open:?}");
                if name != "accent" && name != "icon theme" {
                    assert!(before[0].2 != fresh[0].2, "{name}: it changes the dock");
                }
                for ((what, size, a), (_, want, b)) in live.iter().zip(&fresh) {
                    let off = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b);
                    let off = if size == want {
                        off.count()
                    } else {
                        usize::MAX
                    };
                    if off > 0 {
                        let file = format!("{name}-{open:?}-{what}").replace(' ', "-");
                        save(&format!("{file}-live"), *size, a);
                        save(&format!("{file}-fresh"), *want, b);
                        wrong.push(format!("{name}, {open:?}: {what} {size:?} {want:?} {off}"));
                    }
                }
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "not as at a start:\n{}", wrong.join("\n"));
}

/// A menu open from before has the old look: it closes, as the volume indicator does.
fn an_open_menu_does_not_keep_the_old_one() {
    let (mut shell, mut ctl) = started(&DARK, Open::Nothing);
    drawn(&mut shell, &mut ctl);
    let (_, surface, _) = shell.panels_for_tests()[0];
    let now = ctl.now();
    let input = Input::Pointer(Pointer::Menu { x: 40.0, y: 40.0 });
    shell.event(
        Event::Input {
            surface,
            input,
            now,
        },
        &mut ctl,
    );
    assert!(shell.menu_surface().is_some(), "a menu opened");
    choose(&mut shell, &DARK, &mut ctl);
    assert!(shell.menu_surface().is_some(), "nothing changed");
    choose(&mut shell, &with("appearance", "light"), &mut ctl);
    assert!(shell.menu_surface().is_none());
}
