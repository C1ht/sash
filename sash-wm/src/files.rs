// SPDX-License-Identifier: Apache-2.0

//! Files' protocol, sash_files_v1 (owner, 2026-12-16; CLAUDE.md, "Files"): when Files is
//! the default app for folders, the shell opens a folder in it through sash-wm, as it
//! opens text files in the Text Editor and pictures in Gallery. sash-wm starts Files
//! (from the fixed list, with its own role) when it is not running, keeps the paths
//! until it binds, passes them on and brings its window forward. A path is the user's
//! own data: never opened, logged or recorded here, and passed on unchanged.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::{
    sash_protocols::files::sash_files_v1::{self, SashFilesV1},
    state::Sash,
    text_editor::{MAX_PATH, MAX_WAITING},
    trust::Role,
};

/// Files' bindings and the folders waiting for it.
#[derive(Default)]
pub struct Relay {
    /// Files' own bindings (a path goes to the copy focused most recently: `relay_target`).
    files: Vec<SashFilesV1>,
    /// Paths asked for before Files bound, oldest first.
    waiting: Vec<String>,
}

impl Relay {
    /// How many paths wait (tests).
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashFilesV1, ()>(1, ());
}

/// The shell sends; Files receives; nobody else sees the global.
fn may_bind(client: &Client) -> bool {
    matches!(
        crate::trust::role_of(client),
        Some(Role::Shell | Role::Files)
    )
}

impl Sash {
    /// A folder to show: to the running Files (its window brought forward), or kept
    /// while Files is started.
    fn open_in_files(&mut self, path: String) {
        self.files.files.retain(|f| f.is_alive());
        let live = self.files.files.clone();
        if let Some(files) = self.relay_target(&live) {
            files.open(path);
            return;
        }
        if self.files.waiting.len() >= MAX_WAITING {
            tracing::debug!("a folder for Files dropped: too many waiting");
            return;
        }
        self.files.waiting.push(path);
        self.start_files();
    }

    /// Files went away (or could not start) before it bound: what waited is dropped.
    pub fn files_gone(&mut self) {
        self.files.waiting.clear();
        self.files.files.retain(|f| f.is_alive());
    }
}

impl GlobalDispatch<SashFilesV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashFilesV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        if crate::trust::role_of(client) == Some(Role::Files) {
            for path in std::mem::take(&mut state.files.waiting) {
                bound.open(path);
            }
            state.files.files.push(bound);
        }
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_bind(&client)
    }
}

impl Dispatch<SashFilesV1, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &SashFilesV1,
        request: sash_files_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_files_v1::Request;
        let sender = crate::trust::role_of(client) == Some(Role::Shell);
        match request {
            Request::Destroy => {}
            _ if !sender => tracing::debug!("a Files request from Files: ignored"),
            // An absolute path within the size cap; nothing else about it is looked at.
            Request::Open { path } if path.starts_with('/') && path.len() <= MAX_PATH => {
                state.open_in_files(path)
            }
            Request::Open { .. } => tracing::debug!("a path for Files refused"),
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: smithay::reexports::wayland_server::backend::ClientId,
        resource: &SashFilesV1,
        _: &(),
    ) {
        state.files.files.retain(|f| f != resource);
    }
}
