// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the launcher (design 78): opening it at its size, what its
//! searches, sums, files and menus ask for, its own pinned apps, and removing an app.
//!
//! Looking for files, the store's catalogue, the saved rates and the list of recent
//! files are read and written on the finder's thread; the state files go through the
//! shell's writer thread; removing runs in Software's flatpak worker.

use std::{collections::HashSet, path::PathBuf};

use sash_software::flatpak::{self, Flatpak};
use sash_ui::{
    app::{Ctl, PopupSide, Transfer},
    geometry::Rect,
    panel::{Keyboard, Layer, PanelSpec},
};

use super::{Shell, edge};
use crate::{
    apps,
    desktop::DesktopEntry,
    dock,
    launcher::{
        self, FileRef, Request,
        arrangement::{self, Arrangement},
        find::{self, Answer, Finder, Places},
        usage::{self, Usage},
    },
    look,
    menu::{self, FileAction, Menu, Owner},
    pins,
    recent_files::{self, Defaults, RecentFile, default_app_in},
    recents,
};

/// The finder answered, or the flatpak worker did.
pub(super) const FIND_WAKE: u64 = 52;

/// Where "Search the web" goes, with what was typed after it (PROPOSAL: the design
/// names no search engine).
const WEB_SEARCH: &str = "https://duckduckgo.com/?q=";

/// Starts the worker that removes apps (tests: none, so nothing can be removed).
pub type StartFlatpak = fn(Box<dyn Fn() + Send + Sync>) -> Flatpak;

#[derive(Default)]
pub(super) struct LauncherSide {
    places: Option<Places>,
    finder: Option<Finder>,
    /// The newest search's number: older answers are dropped.
    number: u64,
    usage: Usage,
    start_flatpak: Option<StartFlatpak>,
    flatpak: Option<Flatpak>,
    /// The user's own Flatpak apps, by app id.
    removable: HashSet<String>,
    /// The desktop ids the mimeapps.list files name for web pages, the first wins.
    browsers: Vec<String>,
    /// What the mimeapps.list files say, read by the finder each time the launcher
    /// opens (None: not here yet), and what waits for it.
    defaults: Option<Defaults>,
    waits: Option<Waits>,
    /// The file a menu is open on, and beside what.
    file: Option<(FileRef, Rect)>,
    /// What Undo puts back in the list of recent files.
    taken_off: Option<String>,
}

/// What a press on a file waits for the default apps with (some milliseconds after the
/// launcher opened).
enum Waits {
    Menu(bool),
    Open(PathBuf, String),
}

/// `text` for a web address: everything but letters, digits and "-._~" escaped.
fn web_escaped(text: &str) -> String {
    use std::fmt::Write;
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

fn text_transfer(text: String) -> Transfer {
    Transfer {
        data: ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
            .map(|mime| (mime.to_owned(), text.clone().into_bytes()))
            .to_vec(),
    }
}

/// A menu of the launcher's.
pub(super) fn of_launcher(owner: &Owner) -> bool {
    matches!(
        owner,
        Owner::LauncherApp(_)
            | Owner::LauncherFile(_)
            | Owner::LauncherPower
            | Owner::LauncherAccount
    )
}

/// The app that opens web pages, of those `usable`: the first installed one `named` (the
/// mimeapps lists), else the first that says it can.
fn browser(
    apps: &apps::Apps,
    named: &[String],
    usable: impl Fn(&DesktopEntry) -> bool,
) -> Option<usize> {
    let web = |t: &String| t == find::WEB_PAGES;
    let mut entries = apps.entries.iter();
    let named = named.iter().find_map(|id| apps.by_id(id));
    named
        .or_else(|| entries.position(|e| usable(e) && e.mime_types.iter().any(web)))
        .filter(|&i| !apps.is_built_in(i) && usable(&apps.entries[i]))
}

impl Shell {
    /// Where the launcher's searches look (main.rs: the session's; tests: scratch
    /// folders). Without it it finds apps, settings and sums only.
    pub fn with_places(mut self, places: Places) -> Self {
        self.launch.places = Some(places);
        self
    }

    /// What removes the user's Flatpak apps; without it no app offers Remove.
    pub fn with_flatpak(mut self, start: StartFlatpak) -> Self {
        self.launch.start_flatpak = Some(start);
        self
    }

    /// A user who never had a pins file gets the first pins (owner, 2026-12-27): Files,
    /// the Terminal, Settings, Software and the default browser by the mimeapps `lists`,
    /// those installed. Saved at once, so that nothing joins them later by itself. A file
    /// that is there, also an empty one, is left alone. main.rs only.
    pub fn with_first_pins(mut self, lists: &[PathBuf]) -> Self {
        let file = self.state_dir.as_deref().map(|d| d.join(pins::FILE));
        if file.is_some_and(|f| pins::load(&f).is_some()) {
            return self;
        }
        let named = Defaults::read(lists).ids(find::WEB_PAGES);
        let mut ids = pins::FIRST.map(str::to_owned).to_vec();
        ids.extend(
            browser(&self.apps, &named, |e| !e.no_display)
                .map(|i| self.apps.entries[i].id.clone())
                .filter(|id| crate::recents::valid_id(id)),
        );
        self.apps.set_pinned_ids(&ids);
        self.save_pins();
        self
    }

    /// The launcher's own state files, read once as the shell starts.
    pub(super) fn load_launcher(&mut self) {
        if let Some(dir) = &self.state_dir {
            let list = self
                .saver
                .load(&dir.join(arrangement::FILE), arrangement::MAX_FILE);
            self.launcher
                .set_arrangement(list.as_deref().map(Arrangement::parse));
            let usage = self.saver.load(&dir.join(usage::FILE), usage::MAX_FILE);
            self.launch.usage = usage.as_deref().map(Usage::parse).unwrap_or_default();
        }
    }

    /// Before the dock's pins change from the launcher's menu: a launcher still showing
    /// them keeps what it shows as its own list.
    pub(super) fn keep_launchers_own(&mut self, owner: &Owner) {
        if matches!(owner, Owner::LauncherApp(_)) && self.launcher.arrangement().is_none() {
            self.launcher
                .set_arrangement(Some(Arrangement::of_pins(&self.apps.pinned_ids())));
            self.save_arrangement();
        }
    }

    fn save_arrangement(&mut self) {
        if let (Some(dir), Some(list)) = (&self.state_dir, self.launcher.arrangement()) {
            self.saver.save(dir.join(arrangement::FILE), list.text());
        }
    }

    /// Remembers that an app was started: Recent, and how often.
    pub(super) fn note_start(&mut self, id: &str) {
        recents::note(&mut self.recents, id, recents::now());
        self.launch.usage.started(id);
        self.save_recents();
        self.save_usage();
    }

    fn save_usage(&mut self) {
        if let Some(dir) = &self.state_dir {
            self.saver
                .save(dir.join(usage::FILE), self.launch.usage.text());
        }
    }

    /// The apps installed now: those not seen before are new for a day.
    fn note_installed(&mut self) {
        let listed = self.apps.listed();
        let ids = listed.iter().filter_map(|&i| self.apps.entries.get(i));
        let ids = ids.map(|e| e.id.as_str());
        if self.launch.usage.note(ids, recents::now()) {
            self.save_usage();
        }
        self.launcher.set_usage(
            self.recents.iter().map(|r| r.id.clone()).collect(),
            self.launch.usage.clone(),
        );
    }

    /// The app that opens web pages: the first installed one the lists name, else the
    /// first that says it can. Reads no file (the finder's thread read the lists).
    fn set_launcher_browser(&mut self) {
        let browser = browser(&self.apps, &self.launch.browsers, |_| true);
        self.launcher.set_browser(browser, &self.apps);
    }

    fn finder(&mut self, ctl: &mut Ctl) -> Option<&Finder> {
        if self.launch.finder.is_none()
            && let Some(places) = self.launch.places.clone()
        {
            let waker = ctl.waker();
            self.launch.finder = Finder::start(places, move || waker.wake(FIND_WAKE));
        }
        self.launch.finder.as_ref()
    }

    /// The recent files to show, each with the app that opens it; none read while
    /// `privacy.recent_files` is off (owner, 2026-12-16).
    fn recent_for_launcher(&self) -> Vec<(recent_files::RecentFile, Option<usize>)> {
        let files = self
            .recent_files
            .as_deref()
            .filter(|_| self.launcher.recent_shown())
            .map(recent_files::load)
            .unwrap_or_default();
        if files.is_empty() {
            return Vec::new();
        }
        let defaults = Defaults::read(&recent_files::mimeapps_lists());
        self.with_openers(files, &defaults)
    }

    fn with_openers(
        &self,
        files: Vec<RecentFile>,
        defaults: &Defaults,
    ) -> Vec<(RecentFile, Option<usize>)> {
        let opener = |f: &RecentFile| default_app_in(&self.apps, &f.mime, defaults);
        let files = files.into_iter();
        files
            .map(|f| (opener(&f), f))
            .map(|(o, f)| (f, o))
            .collect()
    }

    /// The default apps: as the finder read them; with no finder (tests) read here; None
    /// while they are on their way.
    fn default_apps(&mut self, ctl: &mut Ctl) -> Option<Defaults> {
        if self.launch.defaults.is_none() && self.finder(ctl).is_none() {
            return Some(Defaults::read(&recent_files::mimeapps_lists()));
        }
        self.launch.defaults.clone()
    }

    pub(super) fn open_launcher(&mut self, from: Option<usize>, ctl: &mut Ctl) {
        if self.launcher_open {
            return;
        }
        let k = from
            .unwrap_or_else(|| self.active_dock())
            .min(self.docks.len() - 1);
        self.launcher_dock = k;
        // From a dock tile, on that dock's monitor; by its key, sash-wm's choice (the
        // active monitor).
        let output = from.and_then(|k| self.docks.get(k)).and_then(|d| d.output);
        self.close_popover(ctl);
        self.close_menu(ctl);
        self.rescan_apps(ctl);
        // Your picture may have changed with no word from AccountsService.
        self.check_account_picture();
        self.check_people();
        let on = |settings: &std::collections::HashMap<String, String>, key: &str| {
            settings.get(key).is_none_or(|v| v != "off")
        };
        // The recent files and their default apps, read now (the list changes while
        // the launcher is closed).
        self.launcher
            .set_recent_shown(on(&self.settings, "privacy.recent_files"));
        let files = self.recent_for_launcher();
        self.note_installed();
        // The default apps and the file types come first: a file found or pressed needs
        // them.
        self.launch.defaults = None;
        let types = !self.launcher.has_mime();
        if let Some(finder) = self.finder(ctl) {
            finder.defaults(types);
        }
        // A currency sum needs the rates the Calculator saved.
        if !on(&self.settings, "calculator.online") {
            self.launcher.set_rates(None, &self.apps);
        } else if let Some(finder) = self.finder(ctl) {
            finder.rates();
        }
        if let Some(finder) = self.finder(ctl) {
            finder.flatpaks();
        }
        // The room beside the dock on that monitor.
        let (w, h) = self.docks[k]
            .output
            .and_then(|o| self.output_sizes.get(&o))
            .copied()
            .unwrap_or(self.wallpaper_size);
        let (w, h) = (w as i32, h as i32);
        let zone = self.docks[k].dock.zone();
        let bottom = self.docks[k].dock.side == dock::Side::Bottom;
        if h > 0 {
            let (w, room) = if bottom {
                (w, h - zone - launcher::MARGIN - look::EDGE_GAP)
            } else {
                (w - zone, h - 2 * look::EDGE_GAP)
            };
            self.launcher.set_output((w, h), room);
        }
        self.launcher.set_animations(self.animations());
        self.launcher.reset(&self.apps, files);
        // The browser as last known, until the lists are read again on the worker.
        self.set_launcher_browser();
        // Apps are dragged out only onto the desktop's items (none while they are off).
        self.launcher.set_drag_out(self.desktop.is_some());
        let size = self.launcher.size();
        // Beside the dock: above a bottom dock, next to a side one (vertically centred).
        let surface = ctl.create_layer(PanelSpec {
            layer: Layer::Overlay,
            anchor: edge(self.docks[k].dock.side),
            size,
            exclusive_zone: 0,
            // Beside the dock's zone (the usable area leaves it out, unless the dock
            // hides by itself).
            margin: launcher::MARGIN + self.dock_unreserved(k),
            margins: None,
            namespace: "launcher".into(),
            keyboard: Keyboard::Exclusive,
            output,
        });
        ctl.dismiss_grab(surface);
        self.launcher_surface = Some(surface);
        self.launcher_open = true;
        self.blur_launcher(ctl);
        self.refresh_dock(ctl);
    }

    /// The blur behind the launcher, at its size.
    pub(super) fn blur_launcher(&mut self, ctl: &mut Ctl) {
        if !self.launcher_hidden {
            let size = self.launcher.size();
            self.blur(self.launcher_surface, size, launcher::RADIUS as u32, ctl);
        }
    }

    pub(super) fn close_launcher(&mut self, ctl: &mut Ctl) {
        // Its menu goes first (a popup never outlives its parent).
        if self.menu.as_ref().is_some_and(|m| of_launcher(&m.owner)) {
            self.close_menu(ctl);
        }
        if let Some(surface) = self.launcher_surface.take() {
            self.blurred.remove(&surface);
            ctl.destroy(surface);
        }
        self.launcher_gone(ctl);
    }

    /// The launcher is gone, closed here or by the compositor (its menu, a popup of it,
    /// went first).
    pub(super) fn launcher_gone(&mut self, ctl: &mut Ctl) {
        if self.menu.as_ref().is_some_and(|m| of_launcher(&m.owner)) {
            self.close_menu(ctl);
        }
        if let Some(finder) = &self.launch.finder {
            finder.forget();
        }
        self.launch.file = None;
        self.launch.waits = None;
        self.launch.taken_off = None;
        self.launcher_open = false;
        self.launcher_hidden = false;
        self.refresh_dock(ctl);
    }

    /// The finder's and the flatpak worker's answers.
    pub(super) fn launcher_answers(&mut self, ctl: &mut Ctl) {
        let answers = self
            .launch
            .finder
            .as_ref()
            .map(Finder::answers)
            .unwrap_or_default();
        for answer in answers {
            match answer {
                Answer::Files {
                    number,
                    found,
                    done,
                } if number == self.launch.number && self.launcher_open => {
                    self.launcher.files_found(found, done, &self.apps);
                }
                Answer::Store { number, app }
                    if number == self.launch.number && self.launcher_open =>
                {
                    self.launcher.store_found(app, &self.apps);
                }
                Answer::Files { .. } | Answer::Store { .. } => {}
                Answer::Rates(rates) => {
                    let on = self
                        .settings
                        .get("calculator.online")
                        .is_none_or(|v| v != "off");
                    self.launcher.set_rates(rates.filter(|_| on), &self.apps);
                }
                Answer::Flatpaks(ids) => self.launch.removable = ids,
                Answer::Defaults(defaults, types) => {
                    if let Some(types) = types {
                        self.launcher.set_mime(*types);
                        self.launcher.rebuild(&self.apps);
                    }
                    self.launch.browsers = defaults.ids(find::WEB_PAGES);
                    self.launch.defaults = Some(defaults);
                    self.set_launcher_browser();
                    match self.launch.waits.take() {
                        Some(Waits::Menu(with)) => self.file_menu(with, ctl),
                        Some(Waits::Open(path, mime)) => self.open_found(path, &mime, ctl),
                        None => {}
                    }
                }
                Answer::TakenOff(path, entries) => {
                    let said = if let Some(entries) = entries {
                        self.launcher.drop_recent(&path, &self.apps);
                        self.launch.taken_off = Some(entries);
                        ("Taken off this list", true)
                    } else {
                        ("It could not be taken off this list", false)
                    };
                    self.launcher.note(said.0, said.1, &self.apps);
                    self.launcher.find_again();
                }
                Answer::PutBack(files) => {
                    let files = match &self.launch.defaults {
                        Some(defaults) if self.launcher.recent_shown() => {
                            self.with_openers(files, defaults)
                        }
                        // (Opened again in between.)
                        _ => self.recent_for_launcher(),
                    };
                    self.launcher.set_recent(files, &self.apps);
                    self.launcher.find_again();
                }
            }
        }
        let replies = self
            .launch
            .flatpak
            .as_ref()
            .map(Flatpak::replies)
            .unwrap_or_default();
        for reply in replies {
            let (said, gone) = match reply {
                flatpak::Reply::Done {
                    outcome: flatpak::Outcome::Ok,
                    ..
                } => ("Removed", true),
                flatpak::Reply::Done { .. } | flatpak::Reply::NoFlatpak => {
                    ("It could not be removed", false)
                }
                _ => continue,
            };
            if gone {
                self.rescan_apps(ctl);
                self.note_installed();
            }
            self.launcher.note(said, false, &self.apps);
            self.set_launcher_browser();
        }
        // What the search still wants (the store, once nothing was found here).
        let requests = self.launcher.handle(&self.apps);
        self.launcher_requests(requests, ctl);
    }

    /// The app id to remove app `index` with, when it is one of the user's Flatpak apps.
    fn removable(&self, index: usize) -> Option<String> {
        self.launch.start_flatpak?;
        let id = self.apps.entries.get(index)?.id.strip_suffix(".desktop")?;
        self.launch.removable.contains(id).then(|| id.to_owned())
    }

    /// What the launcher asked for.
    pub(super) fn launcher_requests(&mut self, requests: Vec<Request>, ctl: &mut Ctl) {
        for request in requests {
            match request {
                Request::Launch(index) => {
                    self.start_app(index, ctl);
                    self.close_launcher(ctl);
                }
                Request::OpenFile(path, app) => {
                    self.open_path(path, app, ctl);
                    self.close_launcher(ctl);
                }
                Request::OpenFound(path, mime) => self.open_found(path, &mime, ctl),
                Request::Power(power) => {
                    if power == launcher::Power::Suspend {
                        self.close_launcher(ctl);
                    }
                    self.power(power, ctl);
                }
                Request::AccountMenu(button) => self.open_account_menu(button, ctl),
                Request::PowerMenu(button) => {
                    if let Some(parent) = self.launcher_surface {
                        let menu = Menu::for_power(self.theme, &self.loader);
                        // Centred on an anchor as wide as the menu whose right edge is
                        // the button's: their right edges line up.
                        let anchor = Rect {
                            x: button.right() - menu::POWER_WIDTH,
                            w: menu::POWER_WIDTH,
                            ..button
                        };
                        self.open_menu(menu, parent, anchor, PopupSide::Above, ctl);
                        self.launcher.set_power_open(true, &self.apps);
                    }
                }
                Request::Close => self.close_launcher(ctl),
                Request::Drag(index) => self.drag_from_launcher(index, ctl),
                Request::Menu(index, anchor) => self.launcher_app_menu(index, anchor, ctl),
                Request::FileMenu(file, anchor) => {
                    self.launch.file = Some((file, anchor));
                    self.file_menu(false, ctl);
                }
                Request::FindFiles(query, wide) => {
                    self.launch.number = match self.finder(ctl) {
                        Some(finder) => finder.files(&query, wide),
                        None => {
                            self.launcher.files_found(Vec::new(), true, &self.apps);
                            0
                        }
                    };
                }
                Request::StopFinding => {
                    if let Some(finder) = &self.launch.finder {
                        finder.stop();
                    }
                    self.launch.number = 0;
                }
                // Only with Software to show it.
                Request::FindStore(query) => {
                    if self.apps.software.is_some()
                        && let Some(finder) = &self.launch.finder
                    {
                        finder.store(&query);
                    }
                }
                Request::Settings(page) => {
                    match self.apps.settings {
                        Some(i) => self.start_app(i, ctl),
                        None => self.open_settings(ctl),
                    }
                    self.close_launcher(ctl);
                    // sash-wm keeps it for Settings while that starts.
                    ctl.set_setting("settings.page", page);
                }
                Request::Store(id) => {
                    self.close_launcher(ctl);
                    // At this app's page; sash-wm starts Software when it is not running.
                    if ctl.has_software() {
                        ctl.open_software(&id);
                    } else {
                        self.open_software(ctl);
                    }
                }
                Request::Web(query) => match self
                    .launcher
                    .browser()
                    .and_then(|i| self.apps.entries.get(i))
                {
                    Some(browser) => {
                        let url = format!("{WEB_SEARCH}{}", web_escaped(&query));
                        apps::launch_with(browser, &[&url], None);
                        self.close_launcher(ctl);
                    }
                    None => self.launcher.note("No browser is set", false, &self.apps),
                },
                Request::Copy(text) => {
                    ctl.set_clipboard(text_transfer(text));
                    self.close_launcher(ctl);
                }
                Request::Calculator => {
                    self.close_launcher(ctl);
                    match self.apps.calculator {
                        Some(i) => self.start_app(i, ctl),
                        None => self.open_calculator(ctl),
                    }
                }
                Request::Arranged => self.save_arrangement(),
                Request::Remove(index) => {
                    let Some((id, start)) = self.removable(index).zip(self.launch.start_flatpak)
                    else {
                        continue;
                    };
                    let waker = ctl.waker();
                    self.launch
                        .flatpak
                        .get_or_insert_with(|| start(Box::new(move || waker.wake(FIND_WAKE))))
                        .send(flatpak::Request::Remove(id));
                    self.launcher.note("Removing\u{2026}", false, &self.apps);
                }
                Request::Undo => {
                    if let (Some(list), Some(entries)) =
                        (self.recent_files.clone(), self.launch.taken_off.take())
                        && let Some(finder) = self.finder(ctl)
                    {
                        finder.put_back(list, entries);
                    }
                }
            }
        }
        self.damage_launcher(ctl);
    }

    fn launcher_app_menu(&mut self, index: usize, anchor: Rect, ctl: &mut Ctl) {
        let Some(parent) = self.launcher_surface else {
            return;
        };
        let has_window = self
            .windows
            .values()
            .any(|w| self.apps.for_app_id(&w.app_id) == Some(index));
        let menu = Menu::for_launcher_app(
            self.theme,
            &self.loader,
            &self.apps,
            index,
            menu::LauncherRows {
                pinned: self.launcher.is_pinned(index, &self.apps),
                desktop: self.desktop.is_some(),
                has_window,
                removable: self.removable(index).is_some(),
            },
        );
        self.open_menu(menu, parent, anchor, PopupSide::Below, ctl);
    }

    /// The menu of the file kept in `launch.file`, or its "Open with" part.
    fn file_menu(&mut self, with: bool, ctl: &mut Ctl) {
        let (Some(parent), Some((file, anchor))) =
            (self.launcher_surface, self.launch.file.clone())
        else {
            return;
        };
        let Some(defaults) = self.default_apps(ctl) else {
            self.launch.waits = Some(Waits::Menu(with));
            return;
        };
        let first = default_app_in(&self.apps, &file.mime, &defaults);
        let names = recent_files::mime_names(&file.mime);
        let mut openers: Vec<usize> = first.into_iter().collect();
        openers.extend(self.apps.entries.iter().enumerate().filter_map(|(i, e)| {
            let opens = !e.no_display && e.mime_types.iter().any(|m| names.contains(m));
            (opens && Some(i) != first).then_some(i)
        }));
        let menu =
            Menu::for_launcher_file(self.theme, &self.loader, &self.apps, file, &openers, with);
        self.open_menu(menu, parent, anchor, PopupSide::Below, ctl);
    }

    /// A row of a file's menu.
    pub(super) fn file_action(&mut self, action: FileAction, file: FileRef, ctl: &mut Ctl) {
        match action {
            FileAction::Open => self.open_found(file.path, &file.mime, ctl),
            FileAction::With => self.file_menu(true, ctl),
            FileAction::Back => self.file_menu(false, ctl),
            FileAction::App(app) => {
                self.open_path(file.path, app, ctl);
                self.close_launcher(ctl);
            }
            FileAction::ShowInFiles => {
                let text = |p: Option<&std::path::Path>| Some(p?.to_str()?.to_owned());
                if let Some(folder) = text(file.path.parent()) {
                    let item = text(Some(&file.path));
                    self.show_one(
                        crate::file_manager::Show {
                            folder,
                            item,
                            token: None,
                        },
                        ctl,
                    );
                    self.close_launcher(ctl);
                }
            }
            FileAction::CopyPath => {
                if let Some(path) = file.path.to_str() {
                    ctl.set_clipboard(text_transfer(path.to_owned()));
                    self.launcher.note("Path copied", false, &self.apps);
                }
            }
            FileAction::TakeOff => {
                if let Some(list) = self.recent_files.clone()
                    && let Some(finder) = self.finder(ctl)
                {
                    finder.take_off(list, file.path);
                }
            }
        }
        self.damage_launcher(ctl);
    }

    /// Opens a file with its default app.
    fn open_found(&mut self, path: PathBuf, mime: &str, ctl: &mut Ctl) {
        let Some(defaults) = self.default_apps(ctl) else {
            self.launch.waits = Some(Waits::Open(path, mime.to_owned()));
            return;
        };
        match default_app_in(&self.apps, mime, &defaults) {
            Some(app) => {
                self.open_path(path, app, ctl);
                self.close_launcher(ctl);
            }
            None => {
                self.launcher
                    .note("No app opens this file", false, &self.apps);
                self.damage_launcher(ctl);
            }
        }
    }

    fn open_path(&mut self, path: PathBuf, app: usize, ctl: &mut Ctl) {
        // A path that is not UTF-8 cannot go through the Exec field codes (nor through
        // sash-wm to the Text Editor, Gallery or Files).
        let Some(path) = path.to_str() else {
            return;
        };
        if self.apps.text_editor == Some(app) && ctl.has_text_editor() {
            ctl.open_in_text_editor(path);
        } else if self.apps.gallery == Some(app) && ctl.has_gallery() {
            ctl.open_in_gallery(path);
        } else if self.apps.files_app == Some(app) && ctl.has_files() {
            // A folder whose default is Files.
            ctl.open_in_files(path);
        } else if let Some(entry) = self.apps.entries.get(app) {
            apps::launch_with(entry, &[path], None);
        }
    }

    /// An app's row in a menu of the launcher: its own list, its card, removing it.
    pub(super) fn launcher_row(&mut self, action: menu::Here, index: usize, ctl: &mut Ctl) {
        match action {
            menu::Here::Pin => self.launcher.set_pinned(index, true, &self.apps),
            menu::Here::Unpin => self.launcher.set_pinned(index, false, &self.apps),
            menu::Here::About => {
                let entry = self.apps.entries.get(index);
                let store = entry.is_some_and(|e| {
                    let id = e.id.trim_end_matches(".desktop");
                    self.launch.removable.contains(id)
                });
                self.launcher.about(index, store, &self.apps);
            }
            menu::Here::Remove => {
                if self.removable(index).is_some() {
                    self.launcher.ask_remove(index, &self.apps);
                }
            }
        }
        let requests = self.launcher.handle(&self.apps);
        self.launcher_requests(requests, ctl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first app installed of those the lists name, else one that opens web pages.
    #[test]
    fn the_browser_is_the_one_the_lists_name() {
        let entry = |id: &str, more: &str| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\n{more}");
            sash_ui::desktop::parse(text.as_bytes(), id, "", None).unwrap()
        };
        let web = "MimeType=text/html;x-scheme-handler/https;\n";
        let entries = vec![
            entry("notes.desktop", ""),
            entry("fox.desktop", web),
            entry("other.desktop", web),
        ];
        let mut shell = Shell::new(apps::Apps::from_entries(entries), None);
        shell.set_launcher_browser();
        assert_eq!(shell.launcher.browser(), Some(1), "nothing named");
        shell.launch.browsers = vec!["gone.desktop".into(), "other.desktop".into()];
        shell.set_launcher_browser();
        assert_eq!(shell.launcher.browser(), Some(2));
        shell.apps = apps::Apps::from_entries(Vec::new());
        shell.set_launcher_browser();
        assert_eq!(shell.launcher.browser(), None);
    }

    /// A new user's dock (owner, 2026-12-27), and everybody who is not one.
    #[test]
    fn a_new_user_gets_the_first_pins() {
        use sash_ui::apps::{FILES_ID, SETTINGS_ID, SOFTWARE_ID, TERMINAL_ID};
        let home = std::env::temp_dir().join(format!("sash-first-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let web = "MimeType=x-scheme-handler/https;\n";
        let hidden = "NoDisplay=true\nMimeType=x-scheme-handler/https;\n";
        let entry = |(id, more): (&str, &str)| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\n{more}");
            sash_ui::desktop::parse(text.as_bytes(), id, "", None).unwrap()
        };
        let list = home.join("mimeapps.list");
        let named = |id: &str| {
            let text = format!("[Default Applications]\nx-scheme-handler/https={id}\n");
            std::fs::write(&list, text).unwrap();
        };
        // The dock at a start in the state folder `state`, and the file after it.
        let start = |state: &str, installed: &[&str], others: &[(&str, &str)]| {
            let entries = installed.iter().map(|id| (*id, "")).chain(others.to_vec());
            let entries = entries.map(entry).collect();
            let dir = home.join(state);
            // Built without Shell::new's look at /usr/bin: only the made-up apps.
            let mut shell = Shell::new(apps::Apps::from_entries(Vec::new()), Some(dir.clone()));
            shell.apps = apps::Apps::from_entries(entries);
            if let Some(ids) = pins::load(&dir.join(pins::FILE)) {
                shell.apps.set_pinned_ids(&ids);
            }
            let shell = shell.with_first_pins(std::slice::from_ref(&list));
            let file = dir.join(pins::FILE);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while shell.saver.waiting(&file).is_some() {
                assert!(std::time::Instant::now() < end, "written");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(
                shell.launcher.arrangement().is_none(),
                "it follows the dock"
            );
            (
                shell.apps.pinned_ids(),
                std::fs::read_to_string(&file).unwrap(),
            )
        };
        let ours = [SOFTWARE_ID, SETTINGS_ID, FILES_ID, TERMINAL_ID];
        let four = [FILES_ID, TERMINAL_ID, SETTINGS_ID, SOFTWARE_ID];
        let browsers = [
            ("chooser.desktop", hidden),
            ("fox.desktop", web),
            ("other.desktop", web),
            ("foot.desktop", ""),
        ];

        named("other.desktop");
        let (pins, file) = start("named", &ours, &browsers);
        assert_eq!(pins, [&four[..], &["other.desktop"]].concat());
        assert_eq!(file, pins::text(&pins), "saved at once");
        // Another default later changes nothing.
        named("fox.desktop");
        assert_eq!(start("named", &ours, &browsers).0, pins);

        // No list names one: the first shown that opens web pages.
        named("gone.desktop");
        let (pins, _) = start("unnamed", &ours, &browsers);
        assert_eq!(pins, [&four[..], &["fox.desktop"]].concat());
        // A default that is never shown is no app to pin.
        named("chooser.desktop");
        assert_eq!(start("hidden", &ours, &browsers).0, four);

        // No browser: none, also once there is one.
        assert_eq!(start("none", &ours, &[]).0, four);
        named("fox.desktop");
        assert_eq!(start("none", &ours, &browsers).0, four, "not by surprise");

        // What is not installed is left out, also when that is everything.
        let (pins, _) = start("some", &[SETTINGS_ID, FILES_ID], &browsers[..1]);
        assert_eq!(pins, [FILES_ID, SETTINGS_ID]);
        let (pins, file) = start("nothing", &[], &browsers[3..]);
        assert!(pins.is_empty() && file.is_empty());

        // A file that is there stays, byte for byte.
        for (state, text, pinned) in [
            ("empty", "", &[][..]),
            ("kept", "foot.desktop\ngone.desktop\n", &["foot.desktop"]),
        ] {
            std::fs::create_dir_all(home.join(state)).unwrap();
            std::fs::write(home.join(state).join(pins::FILE), text).unwrap();
            let (pins, file) = start(state, &ours, &browsers);
            assert_eq!(pins, pinned, "{state}");
            assert_eq!(file, text, "{state}");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A state folder from before the launcher had a list of its own: it shows the dock's
    /// pins in their order, and keeps them when the dock's change from its menu.
    #[test]
    fn pins_from_before_survive() {
        let dir = std::env::temp_dir().join(format!("sash-launch-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = "mail.desktop\nfiles.desktop\nmaps.desktop\n";
        std::fs::write(dir.join(crate::pins::FILE), before).unwrap();
        let entries = || {
            ["files", "mail", "maps"].map(|id| {
                let text =
                    format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\n");
                let id = format!("{id}.desktop");
                sash_ui::desktop::parse(text.as_bytes(), &id, "", None).unwrap()
            })
        };
        let start = || {
            Shell::new(
                apps::Apps::from_entries(entries().into()),
                Some(dir.clone()),
            )
        };
        let read = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap_or_default();
        let mut shell = start();
        assert!(shell.launcher.arrangement().is_none());
        assert_eq!(
            shell.apps.pinned_ids(),
            ["mail.desktop", "files.desktop", "maps.desktop"]
        );
        let files = shell.apps.by_id("files.desktop").unwrap();
        let owner = Owner::LauncherApp(files);
        let mut ctl = Ctl::detached();
        shell.menu_actions(
            vec![menu::Action::Unpin(files)],
            owner,
            std::time::Duration::ZERO,
            &mut ctl,
        );
        assert_eq!(
            shell.apps.pinned_ids(),
            ["mail.desktop", "maps.desktop"],
            "the dock's"
        );
        let theirs = Arrangement::of_pins(&crate::pins::parse(before));
        assert!(
            shell.launcher.arrangement() == Some(&theirs),
            "its own stay"
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while read(arrangement::FILE) != theirs.text()
            || read(crate::pins::FILE) != "mail.desktop\nmaps.desktop\n"
        {
            assert!(std::time::Instant::now() < end, "written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let again = start();
        assert!(again.launcher.arrangement() == Some(&theirs));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Closed by the compositor or by the shell itself, the same is left behind: nothing.
    #[test]
    fn closing_is_the_same_from_either_side() {
        use crate::popover;
        use sash_ui::app::{App, Event};
        let dir = std::env::temp_dir().join(format!("sash-launch-closed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for outside in [false, true] {
            let mut ctl = Ctl::detached();
            let list = apps::Apps::from_entries(Vec::new());
            let mut shell = Shell::new(list, None).with_places(Places {
                home: Some(dir.clone()),
                ..Places::default()
            });
            shell.panels.calendars = Some(dir.clone());
            shell.toggle_popover(popover::Kind::Calendar, Rect::default(), &mut ctl);
            assert!(shell.panels.events.is_some());
            ctl.set_secure_input(true);
            let surface = shell.popover_surface.unwrap();
            if outside {
                shell.event(Event::Closed { surface }, &mut ctl);
            } else {
                shell.close_popover(&mut ctl);
            }
            assert!(shell.popover.is_none() && shell.popover_surface.is_none());
            assert!(shell.panels.events.is_none(), "the calendars are let go");
            assert_eq!(ctl.secure_input_asked(), Some(false));

            shell.open_launcher(None, &mut ctl);
            let surface = shell.launcher_surface.unwrap();
            let finder = shell.launch.finder.as_ref().unwrap();
            let number = finder.files("plan", true);
            shell.launch.taken_off = Some("entries".into());
            shell.menu = Some(Menu::for_power(shell.theme, &shell.loader));
            if outside {
                shell.event(Event::Closed { surface }, &mut ctl);
            } else {
                shell.close_launcher(&mut ctl);
            }
            assert!(!shell.launcher_open && shell.launcher_surface.is_none());
            assert!(shell.menu.is_none() && shell.launch.taken_off.is_none());
            let finder = shell.launch.finder.as_ref().unwrap();
            assert!(finder.newest() > number, "the search is stopped");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each worker's wake-up has its own number (the shell tells them apart by it).
    #[test]
    fn the_wake_ups_differ() {
        use crate::shell::{cast, desktop, dock_menus, drives, lights, notify, portal_ui};
        let tags = [
            super::FIND_WAKE,
            dock_menus::DOCK_WAKE,
            dock_menus::DOCK_MENU_TIMER,
            dock_menus::DOCK_KEYS_TIMER,
            crate::shell::FIRST_WALLPAPER_TIMER,
            crate::shell::STARTUP_APPS_TIMER,
            crate::keyring::KEYRING_WAKE,
            cast::CAST_WAKE,
            desktop::DESKTOP_WAKE,
            drives::DRIVES_WAKE,
            lights::LIGHTS_WAKE,
            notify::NOTIFY_WAKE,
            portal_ui::PORTAL_WAKE,
        ];
        let different: HashSet<u64> = tags.into_iter().collect();
        assert_eq!(different.len(), tags.len());
    }

    /// Undo (or "Take off this list") while files are looked for: the search goes on.
    #[test]
    fn a_search_goes_on_after_the_recent_list_changed() {
        let dir = std::env::temp_dir().join(format!("sash-launch-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plan.txt"), "").unwrap();
        let list = dir.join("recently-used.xbel");
        std::fs::write(&list, "<xbel>\n</xbel>\n").unwrap();
        let entry = "[Desktop Entry]\nType=Application\nName=A\nExec=/bin/true\n";
        let entry = sash_ui::desktop::parse(entry.as_bytes(), "a.desktop", "", None).unwrap();
        let apps = apps::Apps::from_entries(vec![entry]);
        let mut shell = Shell::new(apps, None).with_places(Places {
            home: Some(dir.clone()),
            ..Places::default()
        });
        let mut ctl = Ctl::detached();
        shell.open_launcher(None, &mut ctl);
        shell
            .launcher
            .ui
            .type_text("plan", std::time::Duration::ZERO);
        let requests = shell.launcher.handle(&shell.apps);
        assert!(requests.contains(&Request::FindFiles("plan".into(), false)));
        shell.launcher_requests(requests, &mut ctl);
        // The change stops what the worker looks for.
        let finder = shell.launch.finder.as_ref().unwrap();
        finder.put_back(list, String::new());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let file = |shell: &Shell| {
            let mut hits = shell.launcher.results().hits();
            hits.any(|h| matches!(h, launcher::search::Hit::File(_)))
        };
        while !file(&shell) {
            assert!(std::time::Instant::now() < end, "still looking");
            std::thread::sleep(std::time::Duration::from_millis(5));
            shell.launcher_answers(&mut ctl);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pointer gone before a dock menu that waits for its contents: it stays shut.
    #[test]
    fn a_dock_menu_waits_only_while_the_pointer_is_there() {
        use crate::dock::Spot;
        use sash_ui::Pointer;
        let mut ctl = Ctl::detached();
        let mut shell = Shell::new(apps::Apps::from_entries(Vec::new()), None);
        shell.dock_wait_for_tests(Spot::Status);
        let there = Pointer::Motion { x: 1.0, y: 1.0 };
        shell.peek_input(0, &there, &mut ctl);
        assert!(shell.dock_menu_waits(0));
        shell.peek_input(0, &Pointer::Leave, &mut ctl);
        assert!(!shell.dock_menu_waits(0));
    }

    /// A file pressed before the default apps are here is not lost, and not said to have
    /// no app: it opens when they come; closed before that, it does not.
    #[test]
    fn a_file_pressed_early_waits_for_the_default_apps() {
        let dir = std::env::temp_dir().join(format!("sash-launch-early-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("mimeapps.list");
        std::fs::write(&list, "[Default Applications]\ntext/x-made-up=b.desktop\n").unwrap();
        let entry = |id: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\n");
            sash_ui::desktop::parse(text.as_bytes(), &format!("{id}.desktop"), "", None).unwrap()
        };
        let list = apps::Apps::from_entries(vec![entry("a"), entry("b")]);
        let mut shell = Shell::new(list, None).with_places(Places {
            defaults: vec![dir.join("mimeapps.list")],
            ..Places::default()
        });
        let mut ctl = Ctl::detached();
        let file = FileRef {
            path: dir.join("notes"),
            mime: "text/x-made-up".into(),
            recent: false,
        };
        let come = |shell: &mut Shell, ctl: &mut Ctl| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while shell.launch.defaults.is_none() {
                assert!(std::time::Instant::now() < end, "they come");
                std::thread::sleep(std::time::Duration::from_millis(5));
                shell.launcher_answers(ctl);
            }
        };
        let request = || Request::FileMenu(file.clone(), Rect::default());
        // Nothing is taken from the thread before `come`, however fast it is.
        shell.open_launcher(None, &mut ctl);
        shell.launcher_requests(vec![request()], &mut ctl);
        assert!(shell.menu.is_none(), "not yet");
        come(&mut shell, &mut ctl);
        assert!(shell.launcher.has_mime());
        let menu = shell.menu.as_ref().expect("the menu");
        assert!(matches!(menu.owner, Owner::LauncherFile(_)));
        shell.close_launcher(&mut ctl);

        shell.open_launcher(None, &mut ctl);
        assert!(shell.launch.defaults.is_none(), "read again each time");
        shell.launcher_requests(vec![request()], &mut ctl);
        shell.close_launcher(&mut ctl);
        come(&mut shell, &mut ctl);
        assert!(shell.menu.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list that cannot be read as one is kept beside before a change writes a new one.
    #[test]
    fn a_broken_list_of_pins_is_kept() {
        let dir = std::env::temp_dir().join(format!("sash-launch-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for file in [arrangement::FILE, usage::FILE] {
            std::fs::write(dir.join(file), b"app\t\xff.desktop\n").unwrap();
        }
        let text = "[Desktop Entry]\nType=Application\nName=Maps\nExec=/bin/true\n";
        let maps = sash_ui::desktop::parse(text.as_bytes(), "maps.desktop", "", None).unwrap();
        let mut shell = Shell::new(apps::Apps::from_entries(vec![maps]), Some(dir.clone()));
        shell.launcher_row(menu::Here::Pin, 0, &mut Ctl::detached());
        shell.note_installed();
        for file in [arrangement::FILE, usage::FILE] {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while shell.saver.waiting(&dir.join(file)).is_some() {
                assert!(std::time::Instant::now() < end, "written");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let now = std::fs::read_to_string(dir.join(file)).unwrap();
            assert!(now.contains("maps.desktop"), "{file}");
            let old = std::fs::read(dir.join(format!("{file}.old"))).unwrap();
            assert_eq!(old, b"app\t\xff.desktop\n", "{file}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Apps come and go (Remove, Software, a package manager) with results shown, a menu
    /// open, files dragged over the dock and the pointer on it, the launcher open or
    /// not: everything follows its app, or goes with it.
    #[test]
    fn everything_follows_its_app_when_the_list_is_read_again() {
        use crate::dock::{Item, Spot};
        let dir = std::env::temp_dir().join(format!("sash-launch-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("applications");
        std::fs::create_dir_all(&folder).unwrap();
        let mut ctl = Ctl::detached();
        let put = |id: &str| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName=Map {id}\nExec=/bin/true\n");
            std::fs::write(folder.join(format!("{id}.desktop")), text).unwrap();
        };
        let mut hours = 0;
        // (A folder's time may be as coarse as a second.)
        let mut changed = || {
            hours += 1;
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(hours * 3600);
            let handle = std::fs::File::open(&folder).unwrap();
            handle.set_modified(later).unwrap();
        };
        ["a", "b", "c", "d"].iter().for_each(|id| put(id));
        let list = apps::Apps::scan_in(vec![dir.clone()], String::new(), None);
        let mut shell = Shell::new(list, None);
        let app = |shell: &Shell, id: &str| shell.apps.by_id(&format!("{id}.desktop"));
        let hits = |shell: &Shell| -> Vec<Option<String>> {
            let entry = |i: &usize| shell.apps.entries.get(*i).map(|e| e.id.clone());
            let hits = shell.launcher.results().hits();
            hits.filter_map(|h| match h {
                launcher::search::Hit::App(i) => Some(entry(i)),
                _ => None,
            })
            .collect()
        };
        for open in [true, false] {
            shell.launcher_open = open;
            shell.launcher.reset(&shell.apps, Vec::new());
            let now = std::time::Duration::ZERO;
            shell.launcher.ui.type_text("map", now);
            let _ = shell.launcher.handle(&shell.apps);
            assert_eq!(hits(&shell).len(), 4);
            let (b, c) = (app(&shell, "b").unwrap(), app(&shell, "c").unwrap());
            // (A menu that closes ends the wait for another.)
            shell.menu = open.then(|| {
                Menu::for_launcher_app(
                    shell.theme,
                    &shell.loader,
                    &shell.apps,
                    b,
                    menu::LauncherRows::default(),
                )
            });
            shell.dock_things_for_tests(c);
            for gone in ["a", "b"] {
                std::fs::remove_file(folder.join(format!("{gone}.desktop"))).unwrap();
            }
            put("0");
            changed();
            shell.rescan_apps(&mut ctl);
            assert!(shell.menu.is_none());
            let mut ids: Vec<_> = hits(&shell).into_iter().map(Option::unwrap).collect();
            ids.sort();
            assert_eq!(ids, ["0.desktop", "c.desktop", "d.desktop"]);
            let c = app(&shell, "c");
            let spot = c.map(|i| Spot::Item(Item::App(i)));
            let waits = spot.clone().filter(|_| !open);
            assert_eq!(shell.dock_things(), (spot, c, waits));
            // Drawn again, as after "Removed".
            shell.launcher.note("Removed", false, &shell.apps);
            // And gone.
            std::fs::remove_file(folder.join("c.desktop")).unwrap();
            std::fs::remove_file(folder.join("0.desktop")).unwrap();
            changed();
            shell.rescan_apps(&mut ctl);
            assert_eq!(shell.dock_things(), (None, None, None));
            assert_eq!(hits(&shell), [Some("d.desktop".to_owned())]);
            ["a", "b", "c"].iter().for_each(|id| put(id));
            changed();
            shell.rescan_apps(&mut ctl);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_typed_is_escaped_for_the_web() {
        assert_eq!(web_escaped("a b&c=ø/1"), "a%20b%26c%3D%C3%B8%2F1");
    }
}
