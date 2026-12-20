// SPDX-License-Identifier: Apache-2.0

//! Icons everywhere (owner, 2026-12-20): the shared app and icon resolver. Folders read
//! again after a rescan; the user's own icon folders; absolute `Icon=` paths; the
//! matching rules for windows, programs and sound streams with their preference order;
//! the fallback chain; nothing about an app printed.

use std::{
    cell::RefCell,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};

use sash_text::ClientText;
use sash_ui::{
    IconLoader, IconName, IconRaster, Symbol,
    apps::{Apps, StreamIdentity},
    desktop,
    icon::{
        Owner,
        resolve::{Candidate, Chain, ChainIcon, GENERIC_APP, category_icon},
    },
};

fn scratch() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-icons-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    fs::write(path, bytes).expect("write");
}

fn svg(colour: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="{colour}"/></svg>"#
    )
}

/// A one-directory theme `name` under `root` (48 px, Threshold).
fn theme(root: &Path, name: &str) {
    write(
        &root.join(name).join("index.theme"),
        format!(
            "[Icon Theme]\nName={name}\nDirectories=48/apps\n\n[48/apps]\nSize=48\nType=Threshold\n"
        ),
    );
}

fn icon_file(root: &Path, theme: &str, name: &str) {
    write(
        &root.join(theme).join(format!("48/apps/{name}.svg")),
        svg("red"),
    );
}

fn name(s: &str) -> IconName {
    IconName::parse(s.as_bytes()).expect("a name")
}

fn drawn(l: &mut IconLoader, n: &str) -> bool {
    l.try_named(&name(n), 48, 1.0).is_some()
}

fn entry(id: &str, text: &str) -> desktop::DesktopEntry {
    desktop::parse(text.as_bytes(), id, "C", None).expect("an entry")
}

fn app(id: &str, extra: &str) -> desktop::DesktopEntry {
    let mut text = String::from("[Desktop Entry]\nType=Application\n");
    if !extra.contains("Name=") {
        text += &format!("Name={id}\n");
    }
    if !extra.contains("Exec=") {
        text += &format!("Exec=/usr/bin/{id}\n");
    }
    entry(id, &(text + extra))
}

// ---- 1. Folders read again ----

/// An icon installed after its folder was listed is found after `refresh` (and after a
/// theme change), never before: the app installed while the shell runs.
#[test]
fn an_icon_installed_later_is_found_after_a_refresh() {
    let root = scratch();
    theme(&root, "hicolor");
    icon_file(&root, "hicolor", "old");
    let mut l = IconLoader::new(vec![root.clone()], Vec::new(), "hicolor", false);
    assert!(drawn(&mut l, "old"));
    assert!(l.listings() > 0, "the folder was listed");
    icon_file(&root, "hicolor", "new");
    assert!(!drawn(&mut l, "new"), "the old listing does not hold it");
    l.refresh();
    assert_eq!(l.listings(), 0, "listings forgotten");
    assert!(drawn(&mut l, "new"), "found after the refresh");
    // A theme change reads the folders again too.
    icon_file(&root, "hicolor", "newer");
    assert!(!drawn(&mut l, "newer"));
    theme(&root, "Other");
    assert!(l.set_theme("Other"));
    assert!(
        drawn(&mut l, "newer"),
        "found after a theme change (hicolor at the end)"
    );
    let _ = fs::remove_dir_all(root);
}

// ---- 3. The user's icon folders ----

/// `~/.icons` and `$XDG_DATA_HOME/icons` are read (the user's own files), first; a
/// data directory that is not root's adds no icon root; the system's and Flatpak's
/// roots stay.
#[test]
fn the_users_icon_folders_are_read() {
    let home = scratch();
    let data_home = home.join(".local/share");
    let not_root = scratch();
    theme(&data_home.join("icons"), "hicolor");
    icon_file(&data_home.join("icons"), "hicolor", "user.app");
    theme(&home.join(".icons"), "hicolor");
    icon_file(&home.join(".icons"), "hicolor", "dot.icons.app");
    icon_file(&not_root.join("icons"), "hicolor", "not.root");
    // A link out of the data home is not read.
    let outside = scratch();
    write(&outside.join("secret.svg"), svg("black"));
    std::os::unix::fs::symlink(
        outside.join("secret.svg"),
        data_home.join("icons/hicolor/48/apps/out.svg"),
    )
    .expect("link");
    let mut l = IconLoader::session_with(
        Some(&home),
        Some(&data_home),
        std::slice::from_ref(&not_root),
    );
    let roots = l.roots();
    let at = |p: &Path| roots.iter().position(|r| r == p);
    assert_eq!(at(&home.join(".icons")), Some(0));
    assert_eq!(at(&data_home.join("icons")), Some(1));
    assert!(at(Path::new("/usr/share/icons")).is_some_and(|i| i > 1));
    assert!(at(&data_home.join("flatpak/exports/share/icons")).is_some());
    assert!(at(Path::new("/var/lib/flatpak/exports/share/icons")).is_some());
    assert!(at(&not_root.join("icons")).is_none(), "not root's: no root");
    assert!(drawn(&mut l, "user.app"), "in the data home");
    assert!(drawn(&mut l, "dot.icons.app"), "in ~/.icons");
    assert!(!drawn(&mut l, "not.root"));
    assert!(!drawn(&mut l, "out"), "a link out of the data home");
    for d in [home, not_root, outside] {
        let _ = fs::remove_dir_all(d);
    }
}

// ---- 6. Absolute Icon= paths ----

unsafe extern "C" {
    fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
}

#[test]
fn absolute_icon_paths_are_accepted_only_inside_trusted_folders() {
    let home = scratch();
    let data_home = home.join(".local/share");
    let ok = data_home.join("app/icon.svg");
    write(&ok, svg("red"));
    write(&data_home.join("app/icon.xpm"), "/* XPM */");
    let outside = scratch();
    write(&outside.join("other.svg"), svg("blue"));
    std::os::unix::fs::symlink(outside.join("other.svg"), data_home.join("app/link.svg"))
        .expect("link");
    let fifo = data_home.join("app/fifo.png");
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).expect("path");
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { mkfifo(c.as_ptr(), 0o600) }, 0, "mkfifo");
    let l = IconLoader::session_with(None, Some(&data_home), &[]);
    let check = |p: &str| l.entry_path(p.as_bytes());
    let s = |p: &Path| p.to_str().expect("utf-8").to_owned();
    let path = check(&s(&ok)).expect("the user's own file in the data home");
    let mut l2 = IconLoader::session_with(None, Some(&data_home), &[]);
    assert!(l2.try_path(&path, 48).is_some(), "drawn");
    assert!(
        check(&s(&data_home.join("app/../app/icon.svg"))).is_none(),
        ".."
    );
    assert!(
        check(&s(&data_home.join("app/link.svg"))).is_none(),
        "a link out"
    );
    assert!(check(&s(&fifo)).is_none(), "a FIFO");
    assert!(check(&s(&data_home.join("app/icon.xpm"))).is_none(), "xpm");
    assert!(check(&s(&outside.join("other.svg"))).is_none(), "outside");
    assert!(check("relative/icon.svg").is_none(), "relative");
    assert!(
        check(&s(&data_home.join("app/missing.svg"))).is_none(),
        "missing"
    );
    // The wrong owner: the same folder trusted only as root's.
    let roots_only = IconLoader::with_trusted(
        Vec::new(),
        Vec::new(),
        "hicolor",
        vec![(data_home.clone(), Owner::Root)],
    );
    assert!(
        roots_only.entry_path(s(&ok).as_bytes()).is_none(),
        "not root's"
    );
    // Another mount: a folder trusted from "/" whose file lies on another filesystem.
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    let on_other = [outside.join("other.svg"), PathBuf::from("/dev/shm")]
        .into_iter()
        .find(|p| dev(p).is_some() && dev(p) != dev(Path::new("/")));
    match on_other {
        Some(p) => {
            let file = if p.is_dir() {
                let f = p.join(format!("sash-icon-test-{}.svg", std::process::id()));
                fs::write(&f, svg("red")).expect("write");
                f
            } else {
                p
            };
            let everything = IconLoader::with_trusted(
                Vec::new(),
                Vec::new(),
                "hicolor",
                vec![(PathBuf::from("/"), Owner::Anyone)],
            );
            assert!(
                everything.entry_path(s(&file).as_bytes()).is_none(),
                "another mount"
            );
            if file.starts_with("/dev/shm") {
                let _ = fs::remove_file(file);
            }
        }
        None => println!("skipped: no second filesystem to test the mount rule on"),
    }
    for d in [home, outside] {
        let _ = fs::remove_dir_all(d);
    }
}

// ---- 2. Matching ----

#[test]
fn windows_match_by_the_rules_in_order() {
    let apps = Apps::from_entries(vec![
        app("org.example.Viewer", "Icon=viewer\n"),
        app("kitty", "Icon=kitty\n"),
        app("browser", "StartupWMClass=Big Browser\nIcon=browser\n"),
        app("shortname", "Icon=s\n"),
        app("tool", "Exec=/opt/tool/bin/realtool --x\nIcon=t\n"),
        entry(
            "wrapped.desktop",
            "[Desktop Entry]\nType=Application\nName=W\nExec=env FOO=1 wrapped\n",
        ),
    ]);
    let at = |id: &str| apps.by_id(id);
    assert_eq!(apps.for_app_id("KITTY"), at("kitty"), "1: the id, any case");
    assert_eq!(
        apps.for_app_id("big browser"),
        at("browser"),
        "2: StartupWMClass"
    );
    assert_eq!(
        apps.for_app_id("viewer"),
        at("org.example.Viewer"),
        "3: last dotted part"
    );
    assert_eq!(
        apps.for_app_id("com.vendor.ShortName"),
        at("shortname"),
        "4: reverse"
    );
    assert_eq!(apps.for_app_id("realtool"), at("tool"), "5: Exec's program");
    assert_eq!(apps.for_app_id("env"), None, "a launcher is no identity");
    assert_eq!(apps.for_app_id(""), None);
    assert_eq!(apps.for_app_id("nothing"), None);
}

/// Of the entries one rule finds, a shown one wins over a NoDisplay one, then one with
/// an icon; an earlier rule wins over a later one.
#[test]
fn matching_prefers_shown_entries_then_icons() {
    let apps = Apps::from_entries(vec![
        app("handler", "StartupWMClass=thing\nNoDisplay=true\nIcon=h\n"),
        app("noicon", "StartupWMClass=thing\n"),
        app("shown", "StartupWMClass=thing\nIcon=x\n"),
    ]);
    assert_eq!(apps.for_app_id("thing"), apps.by_id("shown"));
    let apps = Apps::from_entries(vec![
        app("first", "StartupWMClass=two\n"),
        app("second", "StartupWMClass=two\n"),
    ]);
    assert_eq!(
        apps.for_app_id("two"),
        apps.by_id("first"),
        "then scan order"
    );
    // The id rule beats a StartupWMClass match of a shown entry with an icon.
    let apps = Apps::from_entries(vec![
        app("other", "StartupWMClass=exact\nIcon=o\n"),
        app("exact", "NoDisplay=true\n"),
    ]);
    assert_eq!(apps.for_app_id("exact"), apps.by_id("exact"));
}

#[test]
fn programs_match_exec_tryexec_and_class() {
    let apps = Apps::from_entries(vec![
        app("one", "Exec=/usr/lib/one/one-bin %U\nTryExec=one-bin\n"),
        app("two", "StartupWMClass=TwoClass\n"),
    ]);
    assert_eq!(apps.for_program("/usr/lib/one/one-bin"), apps.by_id("one"));
    assert_eq!(apps.for_program("twoclass"), apps.by_id("two"));
    assert_eq!(apps.for_program("python3"), None);
    assert_eq!(apps.for_program(""), None);
}

/// A stream is matched by the portal's app id, its application id, its program, then
/// its shown name; a program that only says "pipewire" names nothing.
#[test]
fn streams_match_by_their_properties_in_order() {
    let apps = Apps::from_entries(vec![
        app("org.example.Flat", "Icon=flat\n"),
        app("player-rust", "Name=Player (Rust)\nIcon=player\n"),
        app("firefox", "Name=Firefox\nIcon=firefox\n"),
        app("music", "Name=Music Box\nIcon=music\n"),
    ]);
    let id = |portal: Option<&str>, app_id: Option<&str>, binary: Option<&str>| StreamIdentity {
        portal_app_id: portal.map(str::to_owned),
        app_id: app_id.map(str::to_owned),
        icon_name: None,
        binary: binary.map(str::to_owned),
    };
    let name = |s: &str| ClientText::from(s);
    let at = |s: &str| apps.by_id(s);
    assert_eq!(
        apps.for_stream(
            &id(Some("org.example.Flat"), Some("firefox"), None),
            &name("x")
        ),
        at("org.example.Flat"),
        "the portal's id first"
    );
    // The shown name ("Player") is not the entry's Name: the application id finds it.
    assert_eq!(
        apps.for_stream(
            &id(None, Some("player-rust"), Some("pipewire")),
            &name("Player")
        ),
        at("player-rust")
    );
    assert_eq!(
        apps.for_stream(&id(None, None, Some("firefox")), &name("Something")),
        at("firefox"),
        "the program"
    );
    assert_eq!(
        apps.for_stream(&id(None, None, Some("pipewire")), &name("music box")),
        at("music"),
        "the shown name, any case"
    );
    assert_eq!(
        apps.for_stream(&id(None, None, Some("pipewire")), &name("Player")),
        None
    );
}

// ---- 4 and 5. The chain ----

#[test]
fn the_chain_is_name_symbolic_stripped_category_generic() {
    let mut chain = Chain::new();
    chain
        .name("foo-bar-baz")
        .exact("applications-games")
        .generic();
    let want = [
        "foo-bar-baz",
        "foo-bar-baz-symbolic",
        "foo-bar",
        "foo",
        "applications-games",
        GENERIC_APP,
    ];
    let expected: Vec<Candidate> = want.iter().map(|n| Candidate::Name(name(n))).collect();
    assert_eq!(chain.candidates(), expected.as_slice());
    // A symbolic name gets no second "-symbolic"; repeats and bad names are dropped.
    let mut chain = Chain::new();
    chain
        .name("a-symbolic")
        .name("a-symbolic")
        .exact("../x")
        .exact("");
    let expected: Vec<Candidate> = ["a-symbolic", "a"]
        .iter()
        .map(|n| Candidate::Name(name(n)))
        .collect();
    assert_eq!(chain.candidates(), expected.as_slice());
    assert_eq!(category_icon(&["Game".into()]), Some("applications-games"));
    assert_eq!(
        category_icon(&["X-Custom".into(), "AudioVideo".into()]),
        Some("applications-multimedia")
    );
    assert_eq!(category_icon(&["X-Custom".into()]), None);
}

/// Each step of the chain is reached when the ones before it are missing; with nothing
/// at all, Sash's own glyph.
#[test]
fn the_chain_falls_through_to_the_first_icon_that_exists() {
    let root = scratch();
    theme(&root, "hicolor");
    let loader = Rc::new(RefCell::new(IconLoader::new(
        vec![root.clone()],
        Vec::new(),
        "hicolor",
        false,
    )));
    let chosen = |e: &desktop::DesktopEntry| {
        let mut chain = Chain::new();
        chain.entry(&loader.borrow(), e).generic();
        let icon = chain.source(&loader);
        ChainIcon::chosen_of(&icon, 48)
    };
    let e = app("x", "Icon=foo-bar\nCategories=Game;\n");
    assert_eq!(chosen(&e), None, "nothing installed");
    icon_file(&root, "hicolor", GENERIC_APP);
    loader.borrow_mut().refresh();
    assert_eq!(chosen(&e), Some(4), "the generic program icon");
    icon_file(&root, "hicolor", "applications-games");
    loader.borrow_mut().refresh();
    assert_eq!(chosen(&e), Some(3), "the category's");
    icon_file(&root, "hicolor", "foo");
    loader.borrow_mut().refresh();
    assert_eq!(chosen(&e), Some(2), "dash-stripped");
    icon_file(&root, "hicolor", "foo-bar-symbolic");
    loader.borrow_mut().refresh();
    assert_eq!(chosen(&e), Some(1), "symbolic");
    icon_file(&root, "hicolor", "foo-bar");
    loader.borrow_mut().refresh();
    assert_eq!(chosen(&e), Some(0), "its own");
    // The symbolic one is drawn as a mask (tinted), the others in colour.
    let only_symbolic = app("y", "Icon=solo\n");
    icon_file(&root, "hicolor", "solo-symbolic");
    loader.borrow_mut().refresh();
    let mut chain = Chain::new();
    chain.entry(&loader.borrow(), &only_symbolic);
    let raster = chain.source(&loader).raster(48, 1.0).expect("drawn");
    assert!(matches!(*raster, IconRaster::Mask(_)));
    // Nothing: Sash's own glyph.
    let mut chain = Chain::new();
    chain.name("absent");
    let raster = chain.source(&loader).raster(48, 1.0).expect("drawn");
    assert_eq!(raster, loader.borrow_mut().symbol(Symbol::App, 48));
    let _ = fs::remove_dir_all(root);
}

/// A window of no installed app tries its app id, then in lowercase, as icon names; an
/// absolute Icon= path is drawn, and its file name is tried as a name after it.
#[test]
fn windows_without_an_app_and_absolute_paths() {
    let home = scratch();
    let data_home = home.join(".local/share");
    theme(&data_home.join("icons"), "hicolor");
    icon_file(&data_home.join("icons"), "hicolor", "some.app");
    let loader = Rc::new(RefCell::new(IconLoader::session_with(
        None,
        Some(&data_home),
        &[],
    )));
    let apps = Apps::from_entries(Vec::new());
    let icon = sash_ui::icon::window_icon(&loader, &apps, "Some.App");
    // Some.App, Some.App-symbolic, then some.app.
    assert_eq!(
        ChainIcon::chosen_of(&icon, 48),
        Some(2),
        "the lowercase app id"
    );
    let file = data_home.join("opt/thing/thing.svg");
    write(&file, svg("green"));
    let e = app(
        "thing",
        &format!("Icon={}\n", file.to_str().expect("utf-8")),
    );
    let mut chain = Chain::new();
    chain.entry(&loader.borrow(), &e);
    assert!(matches!(chain.candidates()[0], Candidate::Path(_)));
    assert!(
        matches!(chain.candidates()[1], Candidate::Name(_)),
        "then its name"
    );
    let icon = chain.source(&loader);
    assert_eq!(ChainIcon::chosen_of(&icon, 48), Some(0));
    let _ = fs::remove_dir_all(home);
}

// ---- Nothing printed ----

/// What a stream says and what icon names are tried never show in a debug print (the
/// only way anything of it could reach a log).
#[test]
fn identities_and_candidates_never_print() {
    const MARKER: &str = "stream-prop-marker-5150";
    let identity = StreamIdentity {
        portal_app_id: Some(MARKER.into()),
        app_id: Some(MARKER.into()),
        icon_name: Some(MARKER.into()),
        binary: Some(MARKER.into()),
    };
    let mut chain = Chain::new();
    chain.name(MARKER);
    for text in [format!("{identity:?}"), format!("{chain:?}")] {
        assert!(!text.contains(MARKER), "{text}");
        assert!(!text.contains("marker"), "{text}");
    }
}
