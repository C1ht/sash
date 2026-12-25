// SPDX-License-Identifier: Apache-2.0

//! Software's protocol, sash_software_v1 (owner, 2026-12-16; CLAUDE.md, "Software"):
//! Settings, and the shell (owner, 2026-12-23: the launcher's row for an app of the
//! store), open Software at its Updates or at one app's page through sash-wm, as the
//! shell opens folders in Files. sash-wm starts Software (from the fixed list, with its
//! own role) when it is not running, keeps the places until it binds, passes them on
//! and brings its window forward. A place may name an app the user has: never logged
//! or recorded here, and passed on unchanged.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::{
    sash_protocols::software::sash_software_v1::{self, SashSoftwareV1},
    state::Sash,
    text_editor::MAX_WAITING,
    trust::Role,
};

/// The place that is Software's Updates.
pub const UPDATES: &str = "updates";

/// Software's bindings and the places waiting for it.
#[derive(Default)]
pub struct Relay {
    software: Vec<SashSoftwareV1>,
    /// Places asked for before Software bound, oldest first.
    waiting: Vec<String>,
}

impl Relay {
    /// How many places wait (tests).
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashSoftwareV1, ()>(1, ());
}

/// Settings and the shell send; Software receives; nobody else sees the global.
fn may_bind(client: &Client) -> bool {
    matches!(
        crate::trust::role_of(client),
        Some(Role::Settings | Role::Shell | Role::Software)
    )
}

/// "updates", or an app id by Software's own rule (`valid_app_id`): 3 to 255 bytes of
/// `[A-Za-z0-9._-]`, a letter first, at least three non-empty parts.
pub fn valid_place(place: &str) -> bool {
    place == UPDATES || valid_app_id(place)
}

/// An app id by Software's own rule.
pub fn valid_app_id(id: &str) -> bool {
    (3..=255).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphabetic()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && id.split('.').count() >= 3
        && id.split('.').all(|part| !part.is_empty())
}

impl Sash {
    /// A place to show: to the running Software (its window brought forward), or kept
    /// while Software is started.
    fn open_in_software(&mut self, place: String) {
        self.software.software.retain(|s| s.is_alive());
        let live = self.software.software.clone();
        if let Some(software) = self.relay_target(&live) {
            software.open(place);
            return;
        }
        if self.software.waiting.len() >= MAX_WAITING {
            tracing::debug!("a place for Software dropped: too many waiting");
            return;
        }
        self.software.waiting.push(place);
        self.start_software();
    }

    /// Software went away (or could not start) before it bound: what waited is dropped.
    pub fn software_gone(&mut self) {
        self.software.waiting.clear();
        self.software.software.retain(|s| s.is_alive());
    }
}

impl GlobalDispatch<SashSoftwareV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashSoftwareV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        if crate::trust::role_of(client) == Some(Role::Software) {
            for place in std::mem::take(&mut state.software.waiting) {
                bound.open(place);
            }
            state.software.software.push(bound);
        }
    }

    fn can_view(client: Client, _: &()) -> bool {
        may_bind(&client)
    }
}

impl Dispatch<SashSoftwareV1, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &SashSoftwareV1,
        request: sash_software_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_software_v1::Request;
        let sender = matches!(
            crate::trust::role_of(client),
            Some(Role::Settings | Role::Shell)
        );
        match request {
            Request::Destroy => {}
            _ if !sender => tracing::debug!("a Software request from Software: ignored"),
            _ if state.session_lock.active() => {
                tracing::debug!("a place for Software refused: locked");
            }
            Request::Open { place } if valid_place(&place) => state.open_in_software(place),
            Request::Open { .. } => tracing::debug!("a place for Software refused"),
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: smithay::reexports::wayland_server::backend::ClientId,
        resource: &SashSoftwareV1,
        _: &(),
    ) {
        state.software.software.retain(|s| s != resource);
    }
}

#[cfg(test)]
mod tests {
    use super::valid_place;

    #[test]
    fn places() {
        assert!(valid_place("updates"));
        assert!(valid_place("org.gnome.Maps"));
        assert!(valid_place("com.discordapp.Discord"));
        assert!(valid_place("io.github.some_one.App-2"));
        for bad in [
            "",
            "Updates",
            "updates ",
            "org.gnome",
            "org..Maps",
            "1org.gnome.Maps",
            "org.gnome.Maps/../x",
            "org.gnome.Ma ps",
            "org.gnome.Mäps",
            ".org.gnome.Maps",
            "org.gnome.Maps.",
        ] {
            assert!(!valid_place(bad), "{bad:?}");
        }
        assert!(!valid_place(&format!("a.b.{}", "c".repeat(253))));
        assert!(valid_place(&format!("a.b.{}", "c".repeat(251))));
    }
}
