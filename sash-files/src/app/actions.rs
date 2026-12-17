// SPDX-License-Identifier: Apache-2.0

//! File operations in the window (F2): the menus' actions, rename in place, the
//! clipboard inside Files, the message row (Undo, progress, the confirmation, errors)
//! and the undo stack. The disk work itself is `ops`, run on the operations thread
//! (`io::Job`); without that thread (tests) jobs run at once, on this thread.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use sash_ui::{
    Rect,
    app::{Ctl, DropAction, PopupSide, PopupSpec, Received, SurfaceId, Transfer},
};

use super::{FilesApp, Place, Target};
use crate::{
    bookmarks::Taken,
    io::{self, Finished, Job, OpReply},
    listing::Kind,
    ops::{Done, Roots},
    uri,
};

/// The tag of a paste's reply (opening files use small counting tags).
pub const PASTE_TAG: u64 = u64::MAX;
/// A press on a selected item becomes a drag after this much motion (docs/design.md,
/// "FILES": the snap edge trigger's 8).
pub const DRAG_START: f64 = 8.0;

/// Operations kept for Ctrl+Z (docs/design.md, "FILES": at most 34).
pub const UNDO_KEPT: usize = 34;

/// What the status bar shows instead of the folder's counts.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Message {
    #[default]
    Idle,
    /// An operation finished ("Moved 3 items to the Trash"), with Undo if it can be.
    Done {
        text: String,
        undo: bool,
    },
    /// An operation is running: bytes done of the total (0 of 0 before the first
    /// report).
    Busy {
        text: String,
        done: u64,
        total: u64,
    },
    /// Delete for good or Empty Trash, asked first (the only confirmations).
    Confirm {
        text: String,
        job: Job,
    },
    Error {
        text: &'static str,
    },
}

/// The selection copied or cut (Ctrl+C, Ctrl+X), kept by Files itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// Paths are client text: Debug shows how many, never which.
impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Clip({} paths, cut: {})", self.paths.len(), self.cut)
    }
}

/// Which menu: the toolbar's (the folder's actions and the sort), an item's, the
/// folder background's, or a favourite's (its place after Home).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Toolbar,
    Items,
    Background,
    Favourite(usize),
}

/// What Ctrl+Z undoes: a file operation, or a favourite removed (put back before the
/// favourite that followed it, None: after the last).
pub(super) enum Undo {
    Op(Done),
    Favourite {
        taken: Taken,
        before: Option<PathBuf>,
    },
}

fn same_device(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

fn items_text(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

impl FilesApp {
    /// The roots operations may use: the home Trash and the user id.
    pub(super) fn roots(&self) -> Option<Roots> {
        let trash = self.trash.as_ref()?.parent()?.to_path_buf();
        Some(Roots {
            home_trash: trash,
            uid: self.me,
        })
    }

    /// Whether the window shows the Trash (its `files/` folder).
    pub fn in_trash(&self) -> bool {
        matches!((&self.place, &self.trash), (Place::Folder(d), Some(t)) if d == t)
    }

    /// The folder operations act in (None in Recent).
    fn folder(&self) -> Option<PathBuf> {
        match &self.place {
            Place::Folder(d) => Some(d.clone()),
            Place::Recent => None,
        }
    }

    /// The selected items' paths in the folder's order (the cursor's when nothing is
    /// selected).
    pub(super) fn chosen(&self) -> Vec<PathBuf> {
        let mut indices: Vec<usize> = self.selected.iter().copied().collect();
        if indices.is_empty() {
            indices.extend(self.cursor);
        }
        indices
            .into_iter()
            .filter_map(|i| self.item(i).map(|it| it.path.clone()))
            .collect()
    }

    /// Starts a job: on the operations thread, or at once without it (tests).
    pub(super) fn run(&mut self, job: Job) {
        let Some(roots) = self.roots() else {
            self.message = Message::Error {
                text: crate::ops::Error::NoTrash.text(),
            };
            self.rebuild();
            return;
        };
        let (busy, _) = job.words();
        self.message = Message::Busy {
            text: busy,
            done: 0,
            total: 0,
        };
        match &self.io {
            Some(io) => {
                io.job(job, roots);
                self.busy = true;
                self.rebuild();
            }
            None => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                let cancel = AtomicBool::new(false);
                let finished = io::run_job(job, &roots, now, &cancel, |_, _| {});
                self.finished(finished);
            }
        }
    }

    /// The operations thread's replies.
    pub(super) fn op_reply(&mut self, reply: OpReply) {
        match reply {
            OpReply::Progress { done, total } => {
                if let Message::Busy { text, .. } = &self.message {
                    self.message = Message::Busy {
                        text: text.clone(),
                        done,
                        total,
                    };
                    self.rebuild();
                }
            }
            OpReply::Finished(f) => self.finished(f),
        }
    }

    /// A job finished: the message, the undo stack, the clipboard after a cut, and the
    /// folder read again with what was made selected.
    pub fn finished(&mut self, f: Finished) {
        self.busy = false;
        let undoing = matches!(f.job, Job::Undo(_));
        let (_, past) = f.job.words();
        self.message = match f.error {
            Some(e) => Message::Error { text: e.text() },
            None => Message::Done {
                text: past,
                undo: f.done.is_some() && !undoing,
            },
        };
        if let (Some(done), false) = (f.done, undoing) {
            self.undo.push(Undo::Op(done));
            if self.undo.len() > UNDO_KEPT {
                self.undo.remove(0);
            }
        }
        self.pending_select = f.made;
        self.reload();
    }

    /// Reads the place again (after an operation; no folder watching).
    pub fn reload(&mut self) {
        self.generation += 1;
        self.load();
    }

    // ---- The actions -------------------------------------------------------------

    pub fn new_folder(&mut self) {
        if let Some(dir) = self.folder().filter(|_| !self.in_trash()) {
            self.run(Job::NewFolder { dir });
        }
    }

    /// Ctrl+C and Ctrl+X: the selection to Files' clipboard (and to the session's,
    /// through sash-ui, when the window has one).
    pub fn copy_selection(&mut self, cut: bool) {
        let paths = self.chosen();
        if paths.is_empty() || self.in_trash() {
            return;
        }
        self.clip = Some(Clip { paths, cut });
        self.message = Message::Idle;
        self.clip_changed = true;
        self.rebuild();
    }

    /// Ctrl+V: asks the session's clipboard (files copied in Files or another file
    /// manager), which is then the only truth; without a window (tests) Files' own.
    pub fn paste(&mut self, ctl: Option<&mut Ctl>) {
        if self.folder().is_none() || self.in_trash() {
            return;
        }
        match ctl {
            Some(ctl) => ctl.paste(PASTE_TAG, &[uri::GNOME_COPIED, uri::URI_LIST]),
            None => {
                if let Some(clip) = self.clip.clone() {
                    self.paste_from(clip.paths, clip.cut);
                }
            }
        }
    }

    /// The clipboard's reply: its paths, copied or cut (nothing else is pasted).
    pub fn pasted(&mut self, data: Option<Received>) {
        let from_session = data.and_then(|d| match d.mime.as_str() {
            uri::GNOME_COPIED => uri::parse_gnome_copied(&d.bytes),
            uri::URI_LIST => Some((uri::parse_uri_list(&d.bytes), false)),
            _ => None,
        });
        if let Some((paths, cut)) = from_session {
            self.paste_from(paths, cut);
        }
    }

    /// Paths that may leave where they are: never what is inside the Trash (its
    /// .trashinfo would be left behind; Restore puts it back).
    fn movable(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        paths
            .into_iter()
            .filter(|p| !self.trash.as_ref().is_some_and(|t| p.starts_with(t)))
            .collect()
    }

    fn paste_from(&mut self, sources: Vec<PathBuf>, cut: bool) {
        let Some(dest) = self.folder().filter(|_| !self.in_trash()) else {
            return;
        };
        let sources = self.movable(sources);
        if sources.is_empty() {
            return;
        }
        if cut {
            // A cut is pasted once: it leaves Files' clipboard and the session's now.
            self.clip = None;
            self.clear_session = true;
            self.run(Job::Move { sources, dest });
        } else {
            self.run(Job::Copy { sources, dest });
        }
    }

    /// The clipboard's data for the session (both formats file managers read).
    fn clip_transfer(paths: &[PathBuf], cut: bool) -> Transfer {
        Transfer {
            data: vec![
                (uri::GNOME_COPIED.into(), uri::gnome_copied(paths, cut)),
                (uri::URI_LIST.into(), uri::uri_list(paths)),
            ],
        }
    }

    /// After a copy or cut: the selection goes to the session's clipboard too.
    pub(super) fn sync_clipboard(&mut self, ctl: &mut Ctl) {
        if std::mem::take(&mut self.clear_session) {
            ctl.clear_clipboard();
        }
        if std::mem::take(&mut self.clip_changed)
            && let Some(clip) = &self.clip
        {
            ctl.set_clipboard(Self::clip_transfer(&clip.paths, clip.cut));
        }
    }

    // ---- Drag and drop -----------------------------------------------------------

    /// A press on an item may start a drag.
    pub(super) fn note_press(&mut self, x: f64, y: f64, item: Option<usize>) {
        self.press = item.map(|i| (x, y, i));
        // A drag the compositor never started sends nothing back: it ends here.
        self.dragging = None;
    }

    /// The press ended without a drag: a plain press on one of several selected items
    /// selects only it now (kept until here so that a drag carries them all).
    pub(super) fn note_release(&mut self) {
        self.press = None;
        if let Some(i) = self.collapse.take() {
            self.selected = std::collections::BTreeSet::from([i]);
            self.anchor = Some(i);
            self.rebuild();
        }
    }

    /// Motion with the press held: past DRAG_START a drag of the selection starts.
    pub(super) fn maybe_drag(&mut self, x: f64, y: f64, surface: SurfaceId, ctl: &mut Ctl) {
        let Some((px, py, item)) = self.press else {
            return;
        };
        if (x - px).hypot(y - py) < DRAG_START || !self.selected.contains(&item) {
            return;
        }
        self.press = None;
        self.collapse = None;
        // Nothing is dragged out of the Trash (Restore puts things back).
        let paths = self.movable(self.chosen());
        if paths.is_empty() || self.in_trash() {
            return;
        }
        let icon = self.drag_picture(item, (px, py), paths.len());
        ctl.start_drag(
            surface,
            Self::clip_transfer(&paths, false),
            true,
            true,
            icon,
        );
        self.dragging = Some(paths);
    }

    /// Where a drop at (x, y) goes: a folder item, a sidebar place or crumb, else the
    /// folder shown (not in the Trash or Recent). The bool: it is the Trash.
    pub(super) fn drop_dest(&self, x: f64, y: f64) -> Option<(PathBuf, bool)> {
        let trash = self.trash.clone();
        let is_trash = |p: &PathBuf| Some(p) == trash.as_ref();
        let hit = self.ui.hit(x, y).and_then(|n| self.target(n));
        let dest = match hit {
            Some(Target::Item(i)) => {
                let item = self.item(i)?;
                if item.entry.kind == Kind::Folder && !self.in_trash() {
                    Some(item.path.clone())
                } else {
                    self.folder().filter(|_| !self.in_trash())
                }
            }
            Some(t @ (Target::Go(Place::Folder(_)) | Target::Crumb(_) | Target::Favourite(_))) => {
                self.target_folder(&t)
            }
            Some(_) => None,
            None => {
                let inside = self
                    .content_node
                    .and_then(|n| self.ui.tree().get(n))
                    .is_some_and(|n| {
                        let r = n.rect();
                        x >= f64::from(r.x)
                            && y >= f64::from(r.y)
                            && x < f64::from(r.x + r.w)
                            && y < f64::from(r.y + r.h)
                    });
                if inside && !self.in_trash() {
                    self.folder()
                } else {
                    None
                }
            }
        }?;
        let t = is_trash(&dest);
        // Never into the Trash's own folders (only onto the Trash itself: a trash).
        if !t && self.trash.as_ref().is_some_and(|tr| dest.starts_with(tr)) {
            return None;
        }
        Some((dest, t))
    }

    /// What a drop at (x, y) would do: into the Trash a move (a trash); Ctrl copies,
    /// Shift moves; else a drag from Files moves within one file system and copies
    /// across, and a drag from another app copies. None where nothing can go, or where
    /// a drag from Files would land in the folder it came from.
    pub(super) fn drop_choice(&self, x: f64, y: f64) -> Option<(PathBuf, bool, DropAction)> {
        let (dest, trash) = self.drop_dest(x, y)?;
        if let Some(from) = &self.dragging {
            if from.iter().any(|p| p == &dest || dest.starts_with(p)) {
                return None;
            }
            if !trash
                && from.iter().all(|p| p.parent() == Some(dest.as_path()))
                && !self.modifiers.ctrl
            {
                return None;
            }
        }
        let action = if trash || self.modifiers.shift {
            DropAction::Move
        } else if self.modifiers.ctrl {
            DropAction::Copy
        } else {
            match &self.dragging {
                Some(from) if from.first().is_some_and(|p| same_device(p, &dest)) => {
                    DropAction::Move
                }
                _ => DropAction::Copy,
            }
        };
        Some((dest, trash, action))
    }

    /// Where a drop at (x, y) would add folders to the Favourites (between two rows
    /// of them): a drag from Files only when it carries folders only, one at least not
    /// a favourite yet; another app's drag is looked at when it drops.
    pub(super) fn drop_insert(&self, x: f64, y: f64) -> Option<usize> {
        let at = self.fav_band(x, y)?;
        // Files' own drag: its folders are in the listing (no disk access per motion).
        let folder = |p: &PathBuf| {
            self.all
                .iter()
                .find(|it| &it.path == p)
                .is_some_and(|it| it.entry.kind == Kind::Folder)
        };
        if let Some(from) = &self.dragging
            && (from.is_empty()
                || !from.iter().all(folder)
                || from.iter().all(|p| self.is_favourite(p)))
        {
            return None;
        }
        Some(at)
    }

    /// A drag over the window: the answer, and the folder it would go to drawn chosen
    /// (between two favourites: the insertion marker, and a copy, so the source never
    /// takes its folders away).
    pub fn drag_over(&mut self, x: f64, y: f64, ctl: Option<&mut Ctl>) {
        let insert = self.drop_insert(x, y);
        if insert.is_some() {
            if let Some(ctl) = ctl {
                ctl.drop_action(Some(DropAction::Copy));
            }
            if insert != self.favs.insert || self.drop_target.is_some() {
                self.favs.insert = insert;
                self.drop_target = None;
                self.rebuild();
            }
            return;
        }
        if self.favs.insert.take().is_some() {
            self.rebuild();
        }
        let choice = self.drop_choice(x, y);
        if let Some(ctl) = ctl {
            ctl.drop_action(choice.as_ref().map(|c| c.2));
        }
        let target = choice.map(|c| c.0);
        if target != self.drop_target {
            self.drop_target = target;
            self.rebuild();
        }
    }

    pub fn drag_left(&mut self) {
        let marker = self.favs.insert.take().is_some();
        if self.drop_target.take().is_some() || marker {
            self.rebuild();
        }
    }

    /// Something dropped: its paths go to the folder under the drop (Trash: trashed).
    pub fn dropped(&mut self, x: f64, y: f64, action: DropAction, data: Option<Received>) {
        self.drop_target = None;
        self.favs.insert = None;
        let paths = data
            .filter(|d| d.mime == uri::URI_LIST)
            .map(|d| uri::parse_uri_list(&d.bytes))
            .unwrap_or_default();
        let paths = self.movable(paths);
        // Between two favourites: the folders are added there (nothing is moved).
        if let Some(at) = self.drop_insert(x, y) {
            self.add_favourites(paths, Some(at));
            self.rebuild();
            return;
        }
        let choice = self.drop_dest(x, y);
        let (Some((dest, trash)), false) = (choice, paths.is_empty()) else {
            self.rebuild();
            return;
        };
        // Onto the Trash only a move trashes (a source that offers copy only gets
        // nothing there).
        if trash && action != DropAction::Move {
            self.rebuild();
            return;
        }
        self.run(if trash {
            Job::Trash { paths }
        } else if action == DropAction::Move {
            Job::Move {
                sources: paths,
                dest,
            }
        } else {
            Job::Copy {
                sources: paths,
                dest,
            }
        });
    }

    /// A drag Files started ended (another app may have moved the files: read again).
    pub fn drag_ended(&mut self) {
        self.dragging = None;
        self.press = None;
        self.reload();
    }

    /// The folder drawn as the drop's target (tests).
    pub fn drop_target(&self) -> Option<&Path> {
        self.drop_target.as_deref()
    }

    /// Starts a drag from Files without a compositor (tests): as `maybe_drag` would.
    pub fn drag_for_tests(&mut self) {
        self.dragging = Some(self.chosen());
    }

    /// What a drop at (x, y) would do (tests).
    pub fn drop_action_at(&self, x: f64, y: f64) -> Option<DropAction> {
        self.drop_choice(x, y).map(|c| c.2)
    }

    /// Delete: to the Trash; in the Trash (or with Shift) asks to delete for good.
    pub fn trash_selection(&mut self, for_good: bool) {
        let paths = self.chosen();
        if paths.is_empty() {
            return;
        }
        if self.in_trash() {
            let n = paths.len();
            self.ask(
                format!("Delete {} for good? This cannot be undone.", items_text(n)),
                Job::DeleteForGood { entries: paths },
            );
        } else if for_good {
            self.ask(
                format!(
                    "Delete {} for good? This cannot be undone.",
                    items_text(paths.len())
                ),
                Job::Delete { paths },
            );
        } else {
            self.run(Job::Trash { paths });
        }
    }

    pub fn restore_selection(&mut self) {
        let entries = self.chosen();
        if !entries.is_empty() && self.in_trash() {
            self.run(Job::Restore { entries });
        }
    }

    pub fn empty_trash(&mut self) {
        let Some(trash) = self.roots().map(|r| r.home_trash) else {
            return;
        };
        if self.in_trash() && !self.shown.is_empty() {
            self.ask(
                "Empty the Trash? This cannot be undone.".into(),
                Job::EmptyTrash { trash },
            );
        }
    }

    fn ask(&mut self, text: String, job: Job) {
        self.message = Message::Confirm { text, job };
        self.focus_after = Some(Target::ConfirmNo);
        self.rebuild();
    }

    /// The confirmation's "Delete".
    pub fn confirm(&mut self) {
        let Message::Confirm { job, .. } = std::mem::take(&mut self.message) else {
            return;
        };
        self.run(job);
    }

    /// The confirmation's "Cancel" (and Escape).
    pub fn cancel_confirm(&mut self) {
        if matches!(self.message, Message::Confirm { .. }) {
            self.message = Message::Idle;
            self.rebuild();
        }
    }

    /// Cancels the running job (the message row's Cancel).
    pub fn cancel_job(&mut self) {
        if let Some(io) = &self.io {
            io.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Ctrl+Z and the message row's Undo.
    pub fn undo_last(&mut self) {
        if self.busy {
            return;
        }
        match self.undo.pop() {
            Some(Undo::Op(done)) => self.run(Job::Undo(done)),
            Some(Undo::Favourite { taken, before }) => self.put_back_favourite(taken, before),
            None => {}
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() && !self.busy
    }

    // ---- Rename ------------------------------------------------------------------

    /// F2: the item's name becomes a text field.
    pub fn start_rename(&mut self) {
        if self.in_trash() || !matches!(self.place, Place::Folder(_)) {
            return;
        }
        let Some(i) = self.cursor.or_else(|| self.selected.first().copied()) else {
            return;
        };
        self.renaming = Some(i);
        self.rename_text = self
            .item(i)
            .map(|it| it.entry.name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.focus_after = Some(Target::RenameField);
        self.rebuild();
    }

    /// Enter in the field: renames (nothing when the name did not change).
    pub fn commit_rename(&mut self) {
        let Some(i) = self.renaming.take() else {
            return;
        };
        let text = self
            .rename_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned)
            .unwrap_or_else(|| self.rename_text.clone());
        let Some(item) = self.item(i).cloned() else {
            self.rebuild();
            return;
        };
        self.focus_after = Some(Target::Item(i));
        if text == item.entry.name.to_string_lossy() {
            self.rebuild();
            return;
        }
        self.run(Job::Rename {
            path: item.path,
            name: OsString::from(text),
        });
    }

    /// Escape or a click elsewhere: the old name stays.
    pub fn cancel_rename(&mut self) {
        if let Some(i) = self.renaming.take() {
            self.focus_after = Some(Target::Item(i));
            self.rebuild();
        }
    }

    // ---- The menus ---------------------------------------------------------------

    /// The rows of a menu: label, action, enabled.
    pub(super) fn menu_rows(&self, kind: MenuKind) -> Vec<(&'static str, super::MenuAction, bool)> {
        use super::MenuAction as A;
        let any = !self.chosen().is_empty();
        let folder = matches!(self.place, Place::Folder(_));
        let paste = self.clip.is_some() && folder && !self.in_trash();
        if let MenuKind::Favourite(i) = kind {
            let n = self.favs.shown.len();
            let editable = !self.favs.unusable;
            return vec![
                ("Move up", A::FavouriteUp(i), editable && i > 0),
                ("Move down", A::FavouriteDown(i), editable && i + 1 < n),
                ("Remove from Favourites", A::RemoveFavourite(i), editable),
            ];
        }
        if self.in_trash() {
            return match kind {
                MenuKind::Items => vec![
                    ("Restore", A::Restore, any),
                    ("Delete for good", A::DeleteForGood, any),
                ],
                MenuKind::Background | MenuKind::Toolbar | MenuKind::Favourite(_) => {
                    vec![("Empty Trash", A::EmptyTrash, !self.shown.is_empty())]
                }
            };
        }
        match kind {
            MenuKind::Items => {
                let one_folder_or_file = self
                    .chosen()
                    .first()
                    .and_then(|p| self.all.iter().find(|it| &it.path == p))
                    .is_some_and(|it| it.entry.kind != Kind::Other);
                let one_folder = self.chosen().len() == 1
                    && self
                        .chosen()
                        .first()
                        .and_then(|p| self.all.iter().find(|it| &it.path == p))
                        .is_some_and(|it| it.entry.kind == Kind::Folder);
                vec![
                    ("Open", A::Open, one_folder_or_file),
                    (
                        "Open in new tab",
                        A::OpenInTab,
                        one_folder && self.tabs.len() < super::MAX_TABS,
                    ),
                    ("Cut", A::Cut, any && folder),
                    ("Copy", A::Copy, any),
                    ("Rename", A::Rename, any && folder),
                    ("Move to Trash", A::Trash, any && folder),
                    (
                        "Add to Favourites",
                        A::AddFavourite,
                        self.can_add_favourites(),
                    ),
                ]
            }
            MenuKind::Background | MenuKind::Toolbar | MenuKind::Favourite(_) => vec![
                ("New folder", A::NewFolder, folder),
                ("Paste", A::Paste, paste),
            ],
        }
    }

    /// Opens a menu at `anchor` (window coordinates).
    pub(super) fn open_menu_at(&mut self, kind: MenuKind, anchor: Rect, ctl: &mut Ctl) {
        self.close_menu(ctl);
        let Some(surface) = self.surface else {
            return;
        };
        let mut menu = self.build_menu(kind);
        let (w, h) = menu.ui.natural_size();
        let w = w.clamp(super::MENU_MIN, super::MENU_MAX);
        menu.ui
            .set_panel(sash_ui::ui::radius(Rect::new(0, 0, w, h), 1.0));
        let popup = ctl.create_popup(PopupSpec {
            parent: surface,
            anchor,
            side: PopupSide::Below,
            gap: super::GAP,
            size: (w as u32, h.max(1) as u32),
        });
        menu.surface = popup;
        self.menu = Some(menu);
    }

    /// Does a menu's action.
    pub(super) fn menu_action(&mut self, action: super::MenuAction, ctl: Option<&mut Ctl>) {
        use super::MenuAction as A;
        match action {
            A::Sort(by) => {
                self.remembered.sort = by;
                self.save_view();
                self.resort();
            }
            A::Ascending(up) => {
                self.remembered.ascending = up;
                self.save_view();
                self.resort();
            }
            A::Open => {
                if let Some(i) = self.cursor.or_else(|| self.selected.first().copied()) {
                    self.open(i, ctl);
                }
            }
            A::OpenInTab => {
                if let [path] = self.chosen().as_slice() {
                    self.new_tab(Some(Place::Folder(path.clone())));
                }
            }
            A::Cut => self.copy_selection(true),
            A::Copy => self.copy_selection(false),
            A::Paste => self.paste(ctl),
            A::Rename => self.start_rename(),
            A::Trash => self.trash_selection(false),
            A::NewFolder => self.new_folder(),
            A::Restore => self.restore_selection(),
            A::DeleteForGood => self.trash_selection(true),
            A::EmptyTrash => self.empty_trash(),
            A::AddFavourite => self.add_favourites(self.chosen(), None),
            A::FavouriteUp(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.favourite_up(i);
                }
            }
            A::FavouriteDown(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.favourite_down(i);
                }
            }
            A::RemoveFavourite(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.remove_favourite(i);
                }
            }
        }
    }

    /// Whether "Add to Favourites" can act: every chosen item is a folder and one at
    /// least is not a favourite yet (never in the Trash or Recent).
    fn can_add_favourites(&self) -> bool {
        if self.favs.unusable || self.in_trash() {
            return false;
        }
        let chosen = self.chosen();
        !chosen.is_empty()
            && chosen.iter().all(|p| {
                self.all
                    .iter()
                    .find(|it| &it.path == p)
                    .is_some_and(|it| it.entry.kind == Kind::Folder)
            })
            && chosen.iter().any(|p| !self.is_favourite(p))
    }

    /// The rows of a menu as it would open now: label and enabled (tests).
    pub fn menu_labels(&self, kind: MenuKind) -> Vec<(&'static str, bool)> {
        self.menu_rows(kind)
            .into_iter()
            .map(|(l, _, on)| (l, on))
            .collect()
    }

    /// Does the action of the menu row `label` of a menu of `kind` (tests).
    pub fn menu_choose(&mut self, kind: MenuKind, label: &str) {
        if let Some((_, action, true)) =
            self.menu_rows(kind).into_iter().find(|(l, ..)| *l == label)
        {
            self.menu_action(action, None);
        }
    }

    /// The paths Files holds on its clipboard, and whether they were cut (tests).
    pub fn clipboard(&self) -> Option<&Clip> {
        self.clip.as_ref()
    }

    /// The message row (tests).
    /// The accessibility issues of a menu of this kind as it would open now (tests:
    /// every row named).
    pub fn menu_issues(&self, kind: MenuKind) -> String {
        let menu = self.build_menu(kind);
        let issues = menu.ui.issues();
        if issues.is_empty() {
            String::new()
        } else {
            format!("{issues:?}")
        }
    }

    pub fn message(&self) -> &Message {
        &self.message
    }

    /// Whether the folder at `path` is the one shown (tests).
    pub fn shows(&self, path: &Path) -> bool {
        matches!(&self.place, Place::Folder(d) if d == path)
    }
}
