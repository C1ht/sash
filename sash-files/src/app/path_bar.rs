// SPDX-License-Identifier: Apache-2.0

//! The path bar as a text field (owner, 2026-12-16; docs/design.md, "FILES"): a click on
//! the path's empty part, Enter on it, or Ctrl+L turns the crumbs into the compact text
//! field holding the current folder's path, all selected ("~" for the home folder).
//! Enter goes there (`~`, `~/x` and absolute paths; a file opens its folder with it
//! selected); a path that is not there or not a readable folder says so in the message
//! row and the field stays; Escape, a click elsewhere or the focus leaving brings the
//! crumbs back. What is typed is the user's own text: never logged.

use std::path::{Path, PathBuf};

use sash_ui::tree::{Node, NodeId};

use super::{FilesApp, Place, Target, actions::Message};

/// The field holds a whole path (PATH_MAX bytes; a character is at least one byte).
pub(super) const PATH_CHARS: usize = 4096;
/// The field's placeholder and accessible name.
pub(super) const PATH_NAME: &str = "Type a path";
/// The messages (no path in them).
pub(super) const NOT_THERE: &str = "There is nothing at that path";
pub(super) const CANNOT_OPEN: &str = "This folder cannot be opened";
pub(super) const NOT_A_PATH: &str = "Type a path starting with / or ~";

impl FilesApp {
    /// Whether the path bar is the text field (tests).
    pub fn path_open(&self) -> bool {
        self.path_open
    }

    /// The path field's text (tests; the user's own text, never logged).
    pub fn path_text(&self) -> Option<String> {
        self.path_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned)
    }

    /// The current place as the field shows it: the home folder as "~".
    fn path_shown(&self) -> String {
        let Place::Folder(dir) = &self.place else {
            return String::new();
        };
        if let Some(home) = &self.home
            && let Ok(rest) = dir.strip_prefix(home)
        {
            return if rest.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", rest.to_string_lossy())
            };
        }
        dir.to_string_lossy().into_owned()
    }

    /// Turns the crumbs into the field (Ctrl+L, a click on the bar), the path selected.
    pub fn open_path_field(&mut self) {
        if self.renaming.is_some() {
            self.cancel_rename();
        }
        if self.search_open {
            self.search_open = false;
            self.search.clear();
            self.reshow();
        }
        self.path_open = true;
        self.path_typed = self.path_shown();
        self.path_all = true;
        self.focus_after = Some(Target::PathField);
        self.rebuild();
    }

    /// Back to the crumbs (Escape, a click elsewhere, the focus leaving, a new place).
    pub(super) fn close_path_field(&mut self) {
        if !self.path_open {
            return;
        }
        self.path_open = false;
        self.path_typed.clear();
        self.path_all = false;
        if self.path_error {
            self.path_error = false;
            if matches!(self.message, Message::Error { .. }) {
                self.message = Message::Idle;
            }
        }
        self.rebuild();
    }

    /// Escape in the field: the crumbs, the keyboard on the path bar.
    pub(super) fn cancel_path_field(&mut self) {
        self.close_path_field();
        self.focus_after = Some(Target::PathBar);
        self.rebuild();
    }

    /// Enter in the field: go where it says, or say why not and keep the field.
    pub(super) fn commit_path(&mut self) {
        let typed = self
            .path_field
            .and_then(|f| self.ui.field_text(f))
            .unwrap_or_default()
            .to_owned();
        if typed == self.path_shown() {
            // Where the window is already (also a path the field cannot show exactly).
            self.cancel_path_field();
            return;
        }
        let Some(path) = expand(&typed, self.home.as_deref()) else {
            self.path_failed(NOT_A_PATH);
            return;
        };
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_dir() && std::fs::read_dir(&path).is_err() => {
                self.path_failed(CANNOT_OPEN)
            }
            // A folder; a file opens its folder with it selected.
            Ok(_) => {
                self.close_path_field();
                self.focus_after = Some(Target::PathBar);
                self.show(&path);
                self.rebuild();
            }
            Err(_) => self.path_failed(NOT_THERE),
        }
    }

    fn path_failed(&mut self, text: &'static str) {
        self.message = Message::Error { text };
        self.path_error = true;
        self.focus_after = Some(Target::PathField);
        self.rebuild();
    }

    /// The field is about to be built again: keep what was typed and whether it is
    /// selected.
    pub(super) fn keep_path_field(&mut self) {
        if let Some(field) = self.path_field {
            self.path_typed = self.ui.field_text(field).unwrap_or_default().to_owned();
            self.path_all = self.ui.field_all_selected(field);
        }
    }

    /// The field in the toolbar, as the search field (the compact field), holding what
    /// was typed.
    pub(super) fn build_path_field(&mut self, bar: NodeId) {
        let field = self.ui.add(
            bar,
            Node::text_field(PATH_NAME, None).small().limit(PATH_CHARS),
        );
        if !self.path_typed.is_empty() {
            let text = self.path_typed.clone();
            self.ui.set_field_text(field, &text);
        }
        if self.path_all {
            self.ui.select_all_field(field);
        }
        self.path_field = Some(field);
        self.targets.push((field, Target::PathField));
    }

    /// What was typed changed: a message about the last path goes.
    pub(super) fn path_typed_changed(&mut self, field: NodeId) {
        let text = self.ui.field_text(field).unwrap_or_default();
        if text == self.path_typed {
            return;
        }
        self.path_typed = text.to_owned();
        if self.path_error {
            self.path_error = false;
            if matches!(self.message, Message::Error { .. }) {
                self.message = Message::Idle;
                self.focus_after = Some(Target::PathField);
                self.rebuild();
            }
        }
    }
}

/// A typed path as a folder: "~" and "~/x" from the home folder, an absolute path as
/// it is; anything else is not a path here.
pub fn expand(typed: &str, home: Option<&Path>) -> Option<PathBuf> {
    if typed == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = typed.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    typed.starts_with('/').then(|| PathBuf::from(typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_and_absolute_paths_expand_and_nothing_else_does() {
        let home = Path::new("/home/someone");
        assert_eq!(expand("~", Some(home)), Some(home.to_path_buf()));
        assert_eq!(
            expand("~/Documents/a", Some(home)),
            Some(home.join("Documents/a"))
        );
        assert_eq!(expand("/etc", Some(home)), Some(PathBuf::from("/etc")));
        assert_eq!(expand("Documents", Some(home)), None);
        assert_eq!(expand("", Some(home)), None);
        assert_eq!(expand("~someone", Some(home)), None);
        assert_eq!(expand("~", None), None);
    }
}
