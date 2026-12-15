// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's protocol, sash_text_editor_v1 (owner, 2026-12-14; CLAUDE.md,
//! "Text Editor"): the shell and Files open a file in the editor through sash-wm. sash-wm
//! starts the editor (from the fixed list, with its own small role) when it is not
//! running, keeps the paths until it binds, passes them on, and brings its window
//! forward. A path is the user's own data: never opened, logged or recorded here, and
//! passed on unchanged.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::{
    sash_protocols::text_editor::sash_text_editor_v1::{self, SashTextEditorV1},
    state::Sash,
    trust::Role,
};

/// At most this many paths wait for the editor to bind (the protocol says 16).
pub const MAX_WAITING: usize = 16;
/// A path is at most this many bytes (the protocol says 4096: PATH_MAX).
pub const MAX_PATH: usize = 4096;

/// What waits for the editor, in the order it was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    New,
    Open(String),
}

/// The editor's bindings and what waits for it.
#[derive(Default)]
pub struct Relay {
    /// The Text Editor's own bindings (events go to the newest live one).
    editors: Vec<SashTextEditorV1>,
    /// Asked for before the editor bound.
    waiting: Vec<Ask>,
}

impl Relay {
    /// What waits (tests).
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashTextEditorV1, ()>(1, ());
}

/// Who may see the global: the shell and Files (they send) and the editor (it gets).
fn may_bind(client: &Client) -> bool {
    matches!(
        crate::trust::role_of(client),
        Some(Role::Shell | Role::Files | Role::TextEditor)
    )
}

/// An absolute path within the size cap; nothing else about it is looked at.
fn valid(path: &str) -> bool {
    path.starts_with('/') && path.len() <= MAX_PATH
}

impl Sash {
    /// The shell or Files asked: pass it on to the editor (bringing its window forward),
    /// or start the editor and keep it until the editor binds.
    fn ask_editor(&mut self, ask: Ask) {
        self.text_editor.editors.retain(|e| e.is_alive());
        if let Some(editor) = self.text_editor.editors.last().cloned() {
            match &ask {
                Ask::New => editor.new_document(),
                Ask::Open(path) => editor.open(path.clone()),
            }
            self.bring_editor_forward();
            return;
        }
        if self.text_editor.waiting.len() >= MAX_WAITING {
            tracing::debug!("a file for the Text Editor dropped: too many waiting");
            return;
        }
        // The editor opens an empty window when it starts, so a New is never kept: kept,
        // it opened a second window as soon as the editor bound (owner, 2026-12-15).
        if ask != Ask::New {
            self.text_editor.waiting.push(ask);
        }
        self.start_text_editor();
    }

    /// Focuses the editor's most recently focused window (restored if minimized).
    fn bring_editor_forward(&mut self) {
        let theirs = |client: Option<Client>| {
            client.is_some_and(|c| crate::trust::role_of(&c) == Some(Role::TextEditor))
        };
        let window = self.windows.layout.recent_first().into_iter().find(|id| {
            self.windows.by_id(*id).is_some_and(|m| {
                m.mapped
                    && m.window
                        .toplevel()
                        .is_some_and(|t| theirs(t.wl_surface().client()))
            })
        });
        if let Some(id) = window {
            if self.windows.layout.is_minimized(id) {
                self.restore_minimized(id);
            }
            self.focus_window(id);
            self.arrange();
        }
    }

    /// The editor's connection closed before it bound: what waited is dropped.
    pub fn text_editor_gone(&mut self) {
        self.text_editor.waiting.clear();
        self.text_editor.editors.retain(|e| e.is_alive());
    }
}

impl GlobalDispatch<SashTextEditorV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashTextEditorV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        if crate::trust::role_of(client) == Some(Role::TextEditor) {
            for ask in std::mem::take(&mut state.text_editor.waiting) {
                match ask {
                    Ask::New => bound.new_document(),
                    Ask::Open(path) => bound.open(path),
                }
            }
            state.text_editor.editors.push(bound);
        }
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_bind(&client)
    }
}

impl Dispatch<SashTextEditorV1, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &SashTextEditorV1,
        request: sash_text_editor_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_text_editor_v1::Request;
        let sender = matches!(
            crate::trust::role_of(client),
            Some(Role::Shell | Role::Files)
        );
        match request {
            Request::Destroy => {}
            _ if !sender => tracing::debug!("a Text Editor request from the editor: ignored"),
            Request::Start => state.ask_editor(Ask::New),
            Request::Open { path } if valid(&path) => state.ask_editor(Ask::Open(path)),
            Request::Open { .. } => tracing::debug!("a path for the Text Editor refused"),
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: smithay::reexports::wayland_server::backend::ClientId,
        resource: &SashTextEditorV1,
        _: &(),
    ) {
        state.text_editor.editors.retain(|e| e != resource);
    }
}
