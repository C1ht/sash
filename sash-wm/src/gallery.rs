// SPDX-License-Identifier: Apache-2.0

//! Gallery's protocol, sash_gallery_v1 (owner, 2026-12-15; CLAUDE.md, "Gallery"): the
//! shell and Files open a picture in Gallery through sash-wm, as they open text files in
//! the Text Editor. sash-wm starts Gallery (from the fixed list, with its own role) when
//! it is not running, keeps the paths until it binds, passes them on and brings its
//! window forward. A path is the user's own data: never opened, logged or recorded
//! here, and passed on unchanged.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::{
    sash_protocols::gallery::sash_gallery_v1::{self, SashGalleryV1},
    state::Sash,
    text_editor::{MAX_PATH, MAX_WAITING},
    trust::Role,
};

/// Gallery's bindings and the pictures waiting for it.
#[derive(Default)]
pub struct Relay {
    /// Gallery's own bindings (a path goes to the copy focused most recently: `relay_target`).
    galleries: Vec<SashGalleryV1>,
    /// Paths asked for before Gallery bound, oldest first.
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
    display.create_global::<Sash, SashGalleryV1, ()>(1, ());
}

/// The shell and Files send; Gallery receives; nobody else sees the global.
fn may_bind(client: &Client) -> bool {
    matches!(
        crate::trust::role_of(client),
        Some(Role::Shell | Role::Files | Role::Gallery)
    )
}

impl Sash {
    /// A picture to show: to the running Gallery (its window brought forward), or kept
    /// while Gallery is started.
    fn open_in_gallery(&mut self, path: String) {
        self.gallery.galleries.retain(|g| g.is_alive());
        let live = self.gallery.galleries.clone();
        if let Some(gallery) = self.relay_target(&live) {
            gallery.open(path);
            return;
        }
        if self.gallery.waiting.len() >= MAX_WAITING {
            tracing::debug!("a picture for Gallery dropped: too many waiting");
            return;
        }
        self.gallery.waiting.push(path);
        self.start_gallery();
    }

    /// Gallery went away (or could not start) before it bound: what waited is dropped.
    pub fn gallery_gone(&mut self) {
        self.gallery.waiting.clear();
        self.gallery.galleries.retain(|g| g.is_alive());
    }
}

impl GlobalDispatch<SashGalleryV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashGalleryV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        if crate::trust::role_of(client) == Some(Role::Gallery) {
            for path in std::mem::take(&mut state.gallery.waiting) {
                bound.open(path);
            }
            state.gallery.galleries.push(bound);
        }
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_bind(&client)
    }
}

impl Dispatch<SashGalleryV1, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &SashGalleryV1,
        request: sash_gallery_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_gallery_v1::Request;
        let sender = matches!(
            crate::trust::role_of(client),
            Some(Role::Shell | Role::Files)
        );
        match request {
            Request::Destroy => {}
            _ if !sender => tracing::debug!("a Gallery request from Gallery: ignored"),
            // An absolute path within the size cap; nothing else about it is looked at.
            Request::Open { path } if path.starts_with('/') && path.len() <= MAX_PATH => {
                state.open_in_gallery(path)
            }
            Request::Open { .. } => tracing::debug!("a path for Gallery refused"),
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: smithay::reexports::wayland_server::backend::ClientId,
        resource: &SashGalleryV1,
        _: &(),
    ) {
        state.gallery.galleries.retain(|g| g != resource);
    }
}
