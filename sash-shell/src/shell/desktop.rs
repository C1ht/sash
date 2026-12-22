// SPDX-License-Identifier: Apache-2.0

//! The desktop's items on the wallpaper (owner, 2026-12-15; crate::desktop_items): the
//! setting `desktop.icons`, the folder's watch, opening, the menus, the clipboard and
//! drag and drop. Off, nothing is read or drawn and the watch is stopped; the wallpaper
//! never takes the keyboard.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use sash_files::uri;
use sash_ui::{
    Edges, Keyboard, Layer, PanelSpec,
    app::{Ctl, DropAction, Received, Transfer},
};

use super::Shell;
use crate::{
    apps,
    desktop_items::{self, Desktop, MenuAction, Open, Request, watch::Watch},
    menu::{Menu, Owner},
    recent_files,
};

/// The desktop's wake (its worker threads and the folder's watch) and its timer (the
/// watch's bursts merged into one reading of the folder).
pub(super) const DESKTOP_WAKE: u64 = 14;
pub(super) const DESKTOP_TIMER: u64 = 15;
/// The launcher gets out of the way this long after its drag took the pointer, if no
/// event of the drag came first (the motion's 144, as the folder's merging).
pub(super) const LAUNCHER_DRAG_TIMER: u64 = 23;
const LAUNCHER_DRAG_WAIT: Duration = Duration::from_millis(144);
/// Changes to the folder within this time are read as one (docs/design.md, "DESKTOP":
/// PROPOSAL).
const COALESCE: Duration = Duration::from_millis(144);

/// Where the desktop's items come from (main.rs; tests give temporary folders).
pub(super) struct DesktopConfig {
    pub folder: PathBuf,
    pub positions: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
}

/// The desktop while its items are shown.
pub(super) struct DesktopState {
    pub desktop: Desktop,
    watch: Option<Watch>,
    /// Opens waiting for their activation token: the app (by id: the list may be
    /// rescanned meanwhile) and the file.
    opens: HashMap<u64, (String, Option<String>)>,
    /// The reading of the folder is armed.
    armed: bool,
    /// A drag the desktop started is running.
    dragging: bool,
}

/// What the shell's surfaces take in a drop: files and the launcher's apps (the
/// desktop), and the tray's icons (the dock and the tray's popup).
pub(super) const DROPS: &[&str] = &[
    uri::URI_LIST,
    desktop_items::APP_MIME,
    super::tray::TRAY_MIME,
];

impl Shell {
    /// The desktop folder's items on the wallpaper: `folder`, the positions kept in
    /// `positions`, the Trash under `data_home` (main.rs; tests give temporary folders).
    /// Without it the shell shows no items.
    pub fn with_desktop(
        mut self,
        folder: PathBuf,
        positions: Option<PathBuf>,
        data_home: Option<PathBuf>,
    ) -> Self {
        self.desktop_config = Some(DesktopConfig {
            folder,
            positions,
            data_home,
        });
        self
    }

    /// The desktop's model (tests).
    pub fn desktop(&self) -> Option<&Desktop> {
        self.desktop.as_ref().map(|d| &d.desktop)
    }

    fn desktop_wanted(&self) -> bool {
        self.desktop_config.is_some()
            && self
                .settings
                .get("desktop.icons")
                .is_none_or(|v| v != "off")
    }

    /// Shows or hides the items as the setting says.
    pub(super) fn sync_desktop(&mut self, ctl: &mut Ctl) {
        let Some(wallpaper) = self.wallpaper_surface else {
            return;
        };
        // The setting first, when the compositor has one to send.
        if ctl.has_settings() && !self.settings_seen {
            return;
        }
        let wanted = self.desktop_wanted();
        if wanted == self.desktop.is_some() {
            let animated = self.animations();
            if let Some(d) = &mut self.desktop {
                d.desktop.set_theme(self.theme, false, &self.apps);
                d.desktop.animated = animated;
                let size = (self.wallpaper_size.0 as i32, self.wallpaper_size.1 as i32);
                if size.0 > 0 {
                    d.desktop.set_area(
                        size,
                        self.docks[0].dock.side,
                        self.docks[0].dock.zone(),
                        &self.apps,
                    );
                }
            }
            self.flush_desktop(ctl);
            return;
        }
        if !wanted {
            // Off: the threads and the watch end; nothing is drawn.
            self.desktop = None;
            if matches!(self.menu.as_ref().map(|m| &m.owner), Some(Owner::Desktop)) {
                self.close_menu(ctl);
            }
            ctl.set_keyboard(wallpaper, Keyboard::None);
            ctl.damage_all(wallpaper);
            return;
        }
        let Some(config) = &self.desktop_config else {
            return;
        };
        let mut desktop = Desktop::new(
            self.theme,
            self.loader.clone(),
            config.folder.clone(),
            config.positions.as_deref(),
            config.data_home.as_deref(),
        )
        .with_mime(sash_files::mime::Mime::system());
        desktop.animated = self.animations();
        let waker = ctl.waker();
        desktop.start_io(move || waker.wake(DESKTOP_WAKE));
        let waker = ctl.waker();
        let watch = Watch::start(&config.folder, move || waker.wake(DESKTOP_WAKE));
        self.desktop = Some(DesktopState {
            desktop,
            watch,
            opens: HashMap::new(),
            armed: false,
            dragging: false,
        });
        ctl.set_keyboard(wallpaper, Keyboard::OnDemand);
        // Files from other apps, and apps dragged out of the launcher.
        ctl.accept_drops(DROPS);
        let size = (self.wallpaper_size.0 as i32, self.wallpaper_size.1 as i32);
        if let Some(d) = &mut self.desktop
            && size.0 > 0
        {
            d.desktop.set_area(
                size,
                self.docks[0].dock.side,
                self.docks[0].dock.zone(),
                &self.apps,
            );
        }
        self.flush_desktop(ctl);
    }

    /// What the desktop drew again and asked for.
    pub(super) fn flush_desktop(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.wallpaper_surface else {
            return;
        };
        let Some(d) = &mut self.desktop else {
            return;
        };
        for rect in d.desktop.take_damage() {
            ctl.damage(surface, rect);
        }
        let requests = d.desktop.take_requests();
        if requests.is_empty() {
            return;
        }
        for request in requests {
            self.desktop_request(request, ctl);
        }
        self.flush_desktop(ctl);
    }

    fn desktop_request(&mut self, request: Request, ctl: &mut Ctl) {
        let Some(wallpaper) = self.wallpaper_surface else {
            return;
        };
        match request {
            Request::Open(open) => self.desktop_open(open, ctl),
            Request::Menu { at, items } => self.desktop_menu(at, items, ctl),
            Request::StartDrag { item, at } => {
                let Some(d) = &mut self.desktop else {
                    return;
                };
                let transfer = d.desktop.drag_transfer();
                if transfer.data.iter().all(|(_, bytes)| bytes.is_empty()) {
                    return;
                }
                let count = d.desktop.selected.len().max(1);
                let icon = d.desktop.drag_picture(item, at, count, &self.apps);
                ctl.start_drag(wallpaper, transfer, true, true, icon);
                d.desktop.drag_started(item, at);
                d.dragging = true;
            }
            Request::Clipboard(transfer) => ctl.set_clipboard(transfer),
            Request::Paste => ctl.paste(
                desktop_items::PASTE_TAG,
                &[uri::GNOME_COPIED, uri::URI_LIST],
            ),
            Request::ShowInFiles => {
                // Sash's Files at the desktop folder (owner, 2026-12-16), whatever the
                // default file manager is; an older compositor only brings Files forward.
                let folder = self
                    .desktop_config
                    .as_ref()
                    .and_then(|c| c.folder.to_str().map(str::to_owned));
                match folder {
                    Some(folder) if ctl.has_files() => ctl.open_in_files(&folder),
                    _ => self.open_files(ctl),
                }
            }
            // Settings cannot be asked for a page yet: it opens where it was.
            Request::Wallpaper => self.open_settings(ctl),
        }
    }

    /// Opens what the desktop asked for: folders and files with their default app,
    /// app shortcuts as their installed app, a `.desktop` file naming no installed app
    /// only ever as text.
    fn desktop_open(&mut self, open: Open, ctl: &mut Ctl) {
        let lists = recent_files::mimeapps_lists();
        let (app, path) = match open {
            Open::App(id) => {
                if let Some(index) = self.apps.by_id(&id) {
                    let surface = self.wallpaper_surface;
                    self.start_app_from(index, surface, ctl);
                }
                return;
            }
            Open::File {
                path,
                desktop_file: true,
                ..
            } => {
                // Never run, never handed to whatever opens .desktop files.
                if ctl.has_text_editor()
                    && let Some(p) = path.to_str()
                {
                    ctl.open_in_text_editor(p);
                }
                return;
            }
            Open::Folder(path) => (
                // The folder's default app; Files is pointed at it through sash-wm.
                recent_files::default_app(&self.apps, sash_files::mime::FOLDER, &lists),
                path,
            ),
            Open::File { path, mime, .. } => {
                (recent_files::default_app(&self.apps, &mime, &lists), path)
            }
            Open::With { path, app } => (self.apps.by_id(&app), path),
        };
        let Some(app) = app else {
            return;
        };
        // A path that is not UTF-8 cannot go through the Exec field codes (nor through
        // sash-wm to the Text Editor, Gallery or Files).
        let Some(path) = path.to_str().map(str::to_owned) else {
            return;
        };
        let through = Through {
            text_editor: ctl.has_text_editor(),
            gallery: ctl.has_gallery(),
            files: ctl.has_files(),
        };
        match route(&self.apps, app, through) {
            Route::TextEditor => return ctl.open_in_text_editor(&path),
            Route::Gallery => return ctl.open_in_gallery(&path),
            Route::Files => return ctl.open_in_files(&path),
            Route::BuiltIn => {
                // Built-ins started by sash-wm take no file: brought forward.
                self.start_app_from(app, self.wallpaper_surface, ctl);
                return;
            }
            Route::Launch => {}
        }
        let Some(id) = self.apps.entries.get(app).map(|e| e.id.clone()) else {
            return;
        };
        let Some(d) = &mut self.desktop else {
            return;
        };
        self.next_tag += 1;
        d.opens.insert(self.next_tag, (id, Some(path)));
        ctl.token(self.next_tag, self.wallpaper_surface);
    }

    /// The token for an open from the desktop arrived: true when it was one.
    pub(super) fn desktop_token(&mut self, tag: u64, token: &str) -> bool {
        let Some(d) = &mut self.desktop else {
            return false;
        };
        let Some((app, path)) = d.opens.remove(&tag) else {
            return false;
        };
        let Some(entry) = self.apps.by_id(&app).and_then(|i| self.apps.entries.get(i)) else {
            return true;
        };
        match path {
            Some(path) => {
                apps::launch_with(entry, &[path.as_str()], Some(token));
            }
            None => {
                apps::launch(entry, Some(token));
            }
        }
        true
    }

    /// The desktop's menu at `at` (logical): an overlay surface with the keyboard,
    /// closed by a press outside it (a background surface's popups would sit under
    /// the windows).
    fn desktop_menu(&mut self, at: (i32, i32), items: bool, ctl: &mut Ctl) {
        let Some(d) = &self.desktop else {
            return;
        };
        let rows = d.desktop.menu_rows(items, &self.apps, true);
        let mut menu = Menu::for_desktop(self.theme, &self.apps, rows);
        self.close_menu(ctl);
        let (w, h) = menu.size();
        let (sw, sh) = (self.wallpaper_size.0 as i32, self.wallpaper_size.1 as i32);
        let x = at.0.min(sw - w as i32).max(0);
        let y = at.1.min(sh - h as i32).max(0);
        let surface = ctl.create_layer(PanelSpec {
            layer: Layer::Overlay,
            anchor: Edges {
                top: true,
                bottom: false,
                left: true,
                right: false,
            },
            size: (w, h),
            exclusive_zone: -1,
            margin: 0,
            margins: Some([y, 0, 0, x]),
            namespace: "desktop-menu".into(),
            keyboard: Keyboard::Exclusive,
            output: None,
        });
        ctl.dismiss_grab(surface);
        self.menu = Some(menu);
        self.menu_surface = Some(surface);
    }

    /// A row of the desktop's menu.
    pub(super) fn desktop_menu_action(&mut self, action: MenuAction, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.menu_action(action, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    /// "Add to desktop" from an app's menu: a shortcut naming the app.
    pub(super) fn add_to_desktop(&mut self, index: usize, ctl: &mut Ctl) {
        let Some(config) = &self.desktop_config else {
            return;
        };
        let folder = config.folder.clone();
        if !folder.is_dir() && std::fs::create_dir_all(&folder).is_err() {
            return;
        }
        if let Err(e) = desktop_items::shortcut::add(&folder, &self.apps, index) {
            eprintln!("sash-shell: the shortcut was not added ({})", e.kind());
            return;
        }
        // The watch reads it; without one it is read now.
        self.desktop_changed(ctl);
    }

    /// An app tile dragged out of the launcher (owner, 2026-12-17): the compositor's
    /// drag from the launcher's surface, with the app's icon under the pointer and only
    /// the shell's own marker type (no other app takes it); the launcher closes so the
    /// desktop shows. A drop on the desktop adds the shortcut there; anywhere else, or
    /// Escape, ends it with nothing made.
    pub(super) fn drag_from_launcher(&mut self, index: usize, ctl: &mut Ctl) {
        let Some(surface) = self.launcher_surface else {
            return;
        };
        let Some(d) = &mut self.desktop else {
            return;
        };
        let Some(id) = self.apps.entries.get(index).map(|e| e.id.clone()) else {
            return;
        };
        let icon = d.desktop.app_drag_picture(index, &self.apps);
        d.desktop.set_app_drag(true, &self.apps);
        let transfer = Transfer {
            data: vec![(desktop_items::APP_MIME.to_owned(), id.clone().into_bytes())],
        };
        ctl.start_drag(surface, transfer, true, false, icon);
        self.launcher_drag = Some(id);
        // The launcher gets out of the way at the drag's first event
        // (`launcher_drag_seen`), not here, and is destroyed only when the drag ends.
        // Seen in sash-wm's tests: destroyed in this batch, the compositor's first
        // `enter` named a surface the shell no longer had and the connection broke;
        // destroyed after that `enter`, the drag ended at once (sash-wm's cancel and
        // drop paths did not run: the pointer grab went with the surface).
    }

    /// The drag the launcher started has been heard of (an event of the compositor's
    /// drag, or the pointer taken from the launcher a while ago): the launcher gets out
    /// of the way (1 x 1, nothing drawn, no blur, no input) so the desktop shows; it
    /// closes when the drag ends.
    pub(super) fn launcher_drag_seen(&mut self, ctl: &mut Ctl) {
        if self.launcher_drag.is_none() || !self.launcher_open || self.launcher_hidden {
            return;
        }
        let Some(surface) = self.launcher_surface else {
            return;
        };
        // Its menu goes first (a popup never outlives its parent's place).
        if matches!(
            self.menu.as_ref().map(|m| &m.owner),
            Some(Owner::LauncherApp(_) | Owner::LauncherPower | Owner::LauncherAccount)
        ) {
            self.close_menu(ctl);
        }
        self.launcher_hidden = true;
        self.blur(Some(surface), (0, 0), 0, ctl);
        ctl.resize(surface, (1, 1), 0);
        ctl.damage_all(surface);
        self.refresh_dock(ctl);
    }

    /// Input on the launcher while its drag starts: the compositor's drag takes the
    /// pointer from it (a leave), so a release reaching it means the drag was refused
    /// (nothing is dragged); a leave hides it after LAUNCHER_DRAG_WAIT unless the
    /// drag's first event hides it before (the drag went over another app's window).
    pub(super) fn launcher_drag_input(&mut self, input: &sash_ui::Input, ctl: &mut Ctl) {
        if self.launcher_drag.is_none() {
            return;
        }
        match input {
            sash_ui::Input::Pointer(sash_ui::Pointer::Release { .. }) => {
                self.launcher_drag = None;
                if let Some(d) = &mut self.desktop {
                    d.desktop.set_app_drag(false, &self.apps);
                }
                self.flush_desktop(ctl);
            }
            sash_ui::Input::Pointer(sash_ui::Pointer::Leave) => {
                ctl.timer(LAUNCHER_DRAG_TIMER, LAUNCHER_DRAG_WAIT);
            }
            _ => {}
        }
    }

    /// The launcher's app was dropped on one of the shell's surfaces.
    pub(super) fn launcher_dropped(
        &mut self,
        surface: sash_ui::app::SurfaceId,
        (x, y): (f64, f64),
        ctl: &mut Ctl,
    ) {
        let index = self
            .launcher_drag
            .as_deref()
            .and_then(|id| self.apps.by_id(id));
        if let Some(d) = &mut self.desktop
            && let Some(index) = index
            && Some(surface) == self.wallpaper_surface
        {
            d.desktop.app_dropped(x, y, index, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    /// A drag the shell started ended: the launcher's, if it was one.
    pub(super) fn launcher_drag_ended(&mut self, ctl: &mut Ctl) {
        if self.launcher_drag.take().is_some() {
            if let Some(d) = &mut self.desktop {
                d.desktop.set_app_drag(false, &self.apps);
            }
            self.flush_desktop(ctl);
        }
        if self.launcher_hidden {
            self.close_launcher(ctl);
        }
    }

    /// The folder changed (the watch, or an operation): read it again soon, merged.
    fn desktop_changed(&mut self, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop
            && !d.armed
        {
            d.armed = true;
            ctl.timer(DESKTOP_TIMER, COALESCE);
        }
    }

    pub(super) fn desktop_woken(&mut self, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.drain(&self.apps);
        }
        self.desktop_changed(ctl);
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_timer(&mut self, ctl: &mut Ctl) {
        let config_folder = self.desktop_config.as_ref().map(|c| c.folder.clone());
        if let Some(d) = &mut self.desktop {
            d.armed = false;
            d.desktop.reload(&self.apps);
            // The folder made since (by a paste, a drop or a shortcut): watched now.
            if d.watch.is_none()
                && let Some(folder) = config_folder
                && Path::new(&folder).is_dir()
            {
                let waker = ctl.waker();
                d.watch = Watch::start(&folder, move || waker.wake(DESKTOP_WAKE));
            }
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_input(&mut self, input: sash_ui::Input, now: Duration, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.input(input, now, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_keyboard(&mut self, focused: bool, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.keyboard(focused, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_pasted(&mut self, data: Option<Received>, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.pasted(data, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    /// A drag over one of the shell's surfaces: only the desktop takes drops.
    pub(super) fn desktop_drag_over(
        &mut self,
        surface: sash_ui::app::SurfaceId,
        x: f64,
        y: f64,
        ctl: &mut Ctl,
    ) {
        let action = match &mut self.desktop {
            Some(d) if Some(surface) == self.wallpaper_surface => {
                d.desktop.drag_over(x, y, &self.apps)
            }
            _ => None,
        };
        ctl.drop_action(action);
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_drag_left(&mut self, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.drag_left(&self.apps);
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_dropped(
        &mut self,
        surface: sash_ui::app::SurfaceId,
        (x, y): (f64, f64),
        action: DropAction,
        data: Option<Received>,
        ctl: &mut Ctl,
    ) {
        let now = ctl.now();
        if let Some(d) = &mut self.desktop
            && Some(surface) == self.wallpaper_surface
        {
            d.desktop.dropped(x, y, action, data, now, &self.apps);
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_drag_ended(&mut self, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop
            && std::mem::take(&mut d.dragging)
        {
            d.desktop.drag_ended(&self.apps);
        }
        self.flush_desktop(ctl);
    }

    pub(super) fn desktop_animating(&self) -> bool {
        self.desktop.as_ref().is_some_and(|d| d.desktop.animating())
    }

    pub(super) fn desktop_frame(&mut self, now: Duration, ctl: &mut Ctl) {
        if let Some(d) = &mut self.desktop {
            d.desktop.frame(now);
        }
        self.flush_desktop(ctl);
    }
}

/// What sash-wm offers the shell for opening a file in Sash's own apps.
#[derive(Clone, Copy)]
pub(crate) struct Through {
    pub text_editor: bool,
    pub gallery: bool,
    pub files: bool,
}

/// How a file the desktop opens with `app` gets there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Through sash-wm to the Text Editor, Gallery or Files.
    TextEditor,
    Gallery,
    Files,
    /// A built-in app that takes no file: brought forward.
    BuiltIn,
    /// Started with the file and an activation token.
    Launch,
}

pub(crate) fn route(apps: &apps::Apps, app: usize, through: Through) -> Route {
    if apps.text_editor == Some(app) && through.text_editor {
        Route::TextEditor
    } else if apps.gallery == Some(app) && through.gallery {
        Route::Gallery
    } else if apps.files_app == Some(app) && through.files {
        Route::Files
    } else if apps.is_built_in(app) {
        Route::BuiltIn
    } else {
        Route::Launch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video on the desktop opens in Gallery through sash-wm (owner, 2026-12-20):
    /// its type as the desktop reads it (a stand-in MIME database), the default app
    /// (Gallery: built in, and every video type falls back to it), then the route.
    #[test]
    fn a_video_on_the_desktop_opens_in_gallery() {
        let dir = std::env::temp_dir().join(format!("sash-desktop-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("globs2"),
            "50:video/mp4:*.mp4\n50:video/matroska:*.mkv\n50:video/mp2t:*.m2ts\n50:text/plain:*.txt\n",
        )
        .unwrap();
        let mime = sash_files::mime::Mime::load(&dir);
        let mut apps = apps::Apps::from_entries(Vec::new());
        apps.add_gallery();
        apps.add_text_editor();
        let through = Through {
            text_editor: true,
            gallery: true,
            files: true,
        };
        for name in ["Holiday.mp4", "Holiday.MKV", "camera.m2ts"] {
            let app = recent_files::default_app(&apps, mime.of_name(name), &[]);
            assert_eq!(app, apps.gallery, "{name}");
            assert_eq!(
                route(&apps, app.unwrap(), through),
                Route::Gallery,
                "{name}"
            );
        }
        let notes = recent_files::default_app(&apps, mime.of_name("notes.txt"), &[]).unwrap();
        assert_eq!(route(&apps, notes, through), Route::TextEditor);
        // An older compositor without Gallery's request: Gallery is only brought forward.
        let old = Through {
            gallery: false,
            ..through
        };
        assert_eq!(route(&apps, apps.gallery.unwrap(), old), Route::BuiltIn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
