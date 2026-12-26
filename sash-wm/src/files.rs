// SPDX-License-Identifier: Apache-2.0

//! Files' protocol, sash_files_v1 (owner, 2026-12-16; CLAUDE.md, "Files"): when Files is
//! the default app for folders, the shell opens a folder in it through sash-wm, as it
//! opens text files in the Text Editor and pictures in Gallery. sash-wm starts Files
//! (from the fixed list, with its own role) when it is not running, keeps the paths
//! until it binds, passes them on and brings its window forward. A path is the user's
//! own data: never opened, logged or recorded here, and passed on unchanged.

use std::collections::VecDeque;

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::{
    sash_protocols::files::sash_files_v1::{self, SashFilesV1},
    state::Sash,
    text_editor::{MAX_PATH, MAX_WAITING},
    trust::{App, MAX_INSTANCES, Role, role_of},
};

/// Files' bindings and the folders waiting for it.
#[derive(Default)]
pub struct Relay {
    /// Files' own bindings (a path goes to the copy focused most recently: `relay_target`).
    files: Vec<SashFilesV1>,
    /// Paths asked for before Files bound, oldest first.
    waiting: Vec<String>,
    /// Tabs that left their window, each for a Files of its own that is starting.
    windows: VecDeque<String>,
}

impl Relay {
    /// How many paths wait (tests).
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.waiting.len() + self.windows.len()
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashFilesV1, ()>(2, ());
}

/// The shell and the Terminal send; Files receives; nobody else sees the global.
fn may_bind(client: &Client) -> bool {
    matches!(
        crate::trust::role_of(client),
        Some(Role::Shell | Role::Files | Role::Terminal)
    )
}

/// The binding of `client`'s Files.
fn binding_of(live: &[SashFilesV1], client: &Client) -> Option<SashFilesV1> {
    let theirs = |f: &&SashFilesV1| f.client().is_some_and(|c| c.id() == client.id());
    live.iter().rev().find(theirs).cloned()
}

impl Sash {
    /// A folder to show: in the Files window on the workspace in use (brought forward),
    /// else in a Files that is starting, else in one started for it.
    fn open_in_files(&mut self, path: String) {
        self.files.files.retain(|f| f.is_alive());
        let live = self.files.files.clone();
        let here = self.recent_window_here(|c| role_of(c) == Some(Role::Files));
        if let Some((id, client)) = here
            && let Some(files) = binding_of(&live, &client)
        {
            self.bring_window_forward(id);
            files.open(path);
            return;
        }
        // Bound, its window not there yet: it takes the path when it opens.
        let opening = live.iter().rev().find(|f| {
            f.client()
                .is_some_and(|c| !self.windows.has_window_of(&c.id()))
        });
        if let Some(files) = opening {
            files.open(path);
            return;
        }
        let running = self.trust.instances(Role::Files);
        if running >= MAX_INSTANCES {
            if let Some(files) = self.relay_target(&live) {
                files.open(path);
            }
            return;
        }
        if self.files.waiting.len() >= MAX_WAITING {
            tracing::debug!("a folder for Files dropped: too many waiting");
            return;
        }
        // One is starting and has not bound yet.
        let starting = running > live.len() + self.files.windows.len();
        self.files.waiting.push(path);
        if !starting {
            self.start_app(App::Files, true);
        }
    }

    /// A tab leaves `from`'s window: into the Files window it was let go over, else
    /// into a Files of its own.
    fn open_files_window(&mut self, from: &Client, path: String, at_pointer: bool) {
        self.files.files.retain(|f| f.is_alive());
        let live = self.files.files.clone();
        if at_pointer
            && let Some(pointer) = self.seat.get_pointer()
            && let Some(id) = self.window_at(pointer.current_location())
            && let Some(client) = self.client_of_window(id)
            && client.id() != from.id()
            && let Some(files) = binding_of(&live, &client)
        {
            self.bring_window_forward(id);
            files.open(path);
            return;
        }
        if self.trust.instances(Role::Files) >= MAX_INSTANCES {
            if let Some(files) = self.relay_target(&live) {
                files.open(path);
            }
            return;
        }
        if self.files.windows.len() < MAX_WAITING {
            self.files.windows.push_back(path);
            self.start_app(App::Files, true);
        }
    }

    /// Files went away (or could not start) before it bound: what waited is dropped.
    pub fn files_gone(&mut self) {
        self.files.waiting.clear();
        self.files.windows.clear();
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
            let mut paths = std::mem::take(&mut state.files.waiting);
            if paths.is_empty() {
                paths.extend(state.files.windows.pop_front());
            }
            for path in paths {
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
        let role = role_of(client);
        let sender = matches!(role, Some(Role::Shell | Role::Terminal));
        match request {
            Request::Destroy => {}
            Request::OpenWindow { path, at_pointer }
                if !sender && path.starts_with('/') && path.len() <= MAX_PATH =>
            {
                state.open_files_window(client, path, at_pointer == 1)
            }
            Request::OpenWindow { .. } => tracing::debug!("a tab for Files refused"),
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
