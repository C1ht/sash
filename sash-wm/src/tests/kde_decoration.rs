// SPDX-License-Identifier: Apache-2.0

//! KDE's server-decoration protocol end to end (owner, 2026-12-17): what GTK does with
//! it. A window asking for Server gets Sash's bar like a negotiated xdg-decoration; one
//! asking for Client (GTK with a header bar) keeps drawing its own, and gets sash-wm's
//! rounding and outline; the mode sent back is the one asked for.

use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, globals::GlobalListContents,
    protocol::wl_registry::WlRegistry,
};
use wayland_protocols_misc::server_decoration::client::{
    org_kde_kwin_server_decoration::{self, Mode, OrgKdeKwinServerDecoration},
    org_kde_kwin_server_decoration_manager::{self, OrgKdeKwinServerDecorationManager},
};

use super::{
    client::{TestClient, TestWindow},
    harness::{
        Harness,
        keys::{ALT, F},
    },
};
use crate::layout::{WindowId, decor::Decoration};

/// The KDE objects, on their own queue of the test client's connection.
#[derive(Default)]
struct Kde {
    default_mode: Option<u32>,
    modes: Vec<Mode>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Kde {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinServerDecorationManager, ()> for Kde {
    fn event(
        state: &mut Self,
        _: &OrgKdeKwinServerDecorationManager,
        event: org_kde_kwin_server_decoration_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let org_kde_kwin_server_decoration_manager::Event::DefaultMode { mode } = event {
            state.default_mode = Some(u32::from(mode));
        }
    }
}

impl Dispatch<OrgKdeKwinServerDecoration, ()> for Kde {
    fn event(
        state: &mut Self,
        _: &OrgKdeKwinServerDecoration,
        event: org_kde_kwin_server_decoration::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let org_kde_kwin_server_decoration::Event::Mode { mode } = event
            && let wayland_client::WEnum::Value(mode) = mode
        {
            state.modes.push(mode);
        }
    }
}

struct KdeClient {
    queue: EventQueue<Kde>,
    kde: Kde,
    manager: OrgKdeKwinServerDecorationManager,
}

impl KdeClient {
    fn bind(c: &TestClient) -> Self {
        let (globals, mut queue) =
            wayland_client::globals::registry_queue_init::<Kde>(&c.conn).expect("registry");
        let manager = globals
            .bind(&queue.handle(), 1..=1, ())
            .expect("org_kde_kwin_server_decoration_manager is offered to every client");
        let mut kde = Kde::default();
        queue.roundtrip(&mut kde).unwrap();
        Self {
            queue,
            kde,
            manager,
        }
    }

    fn create(&mut self, w: &TestWindow) -> OrgKdeKwinServerDecoration {
        self.manager.create(&w.surface, &self.queue.handle(), ())
    }

    fn roundtrip(&mut self) {
        self.queue.roundtrip(&mut self.kde).unwrap();
    }
}

/// Commits the window and maps it as `decorated` does for xdg-decoration.
fn map(c: &mut TestClient, w: &TestWindow) {
    w.surface.commit();
    let seen = c.events.configures;
    c.dispatch_until("initial configure", |e| e.configures > seen);
    c.ack_and_commit(w);
}

fn size(c: &TestClient, w: &TestWindow) -> (i32, i32) {
    c.config(w).expect("configured").size
}

#[test]
fn server_mode_gets_sashs_bar_and_client_mode_keeps_its_own() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut kde = KdeClient::bind(&c);
        assert_eq!(kde.kde.default_mode, Some(2), "the default mode is Server");
        // What GTK does for a window without a title bar of its own.
        let plain = c.create_window_without_commit();
        let decoration = kde.create(&plain);
        decoration.request_mode(Mode::Server);
        kde.roundtrip();
        map(&mut c, &plain);
        assert_eq!(kde.kde.modes, [Mode::Server, Mode::Server]);
        server.on_server(|h| h.chord(&[ALT, F]));
        c.roundtrip();
        assert_eq!(size(&c, &plain), (798, 564), "Sash's bar and border");
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            assert_eq!(layout.decoration(WindowId(1)), Decoration::FULL);
        });
        // Releasing the object: client-side again.
        decoration.release();
        kde.roundtrip();
        c.roundtrip();
        assert_eq!(size(&c, &plain), (798, 598), "the border only");
    });
}

#[test]
fn a_header_bar_window_asking_for_client_mode_keeps_it_and_is_rounded() {
    let mut harness = Harness::new();
    harness.server.state.windows.layout.set_radius(13);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut kde = KdeClient::bind(&c);
        // What GTK does for a window with a header bar.
        let w = c.create_window_without_commit();
        let decoration = kde.create(&w);
        decoration.request_mode(Mode::Client);
        kde.roundtrip();
        map(&mut c, &w);
        assert_eq!(
            kde.kde.modes,
            [Mode::Server, Mode::Client],
            "the default, then the mode asked for"
        );
        server.on_server(|h| h.chord(&[ALT, F]));
        c.roundtrip();
        assert_eq!(size(&c, &w), (798, 598), "no bar of ours");
        server.on_server(|h| {
            let id = WindowId(1);
            let layout = h.server.state.windows.layout_of(id).unwrap();
            assert_eq!(layout.decoration(id), Decoration::BORDER);
            let shape = layout.shape(id, 1.0).expect("rounded like Sash's windows");
            assert_eq!(shape.radii, [13.0; 4]);
            let managed = h.server.state.windows.by_id(id).unwrap();
            assert!(!managed.server_side);
        });
    });
}

/// The object can name a surface before it is a toplevel: the mode waits for it.
#[test]
fn a_mode_asked_before_the_toplevel_exists_is_kept_for_it() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut kde = KdeClient::bind(&c);
        let qh = kde.queue.handle();
        let surface = c
            .events
            .compositor
            .as_ref()
            .unwrap()
            .create_surface(&c.qh(), ());
        let decoration = kde.manager.create(&surface, &qh, ());
        decoration.request_mode(Mode::Server);
        kde.roundtrip();
        let xdg_surface = c
            .events
            .wm_base
            .as_ref()
            .unwrap()
            .get_xdg_surface(&surface, &c.qh(), ());
        let toplevel = xdg_surface.get_toplevel(&c.qh(), ());
        let w = TestWindow {
            surface,
            xdg_surface,
            toplevel,
            preferred: super::client::WINDOW_SIZE,
            color: 0,
        };
        map(&mut c, &w);
        server.on_server(|h| h.chord(&[ALT, F]));
        c.roundtrip();
        assert_eq!(size(&c, &w), (798, 564), "Sash's bar");
    });
}

/// A mode asked for a surface that is destroyed before it becomes a toplevel (without
/// Release) is forgotten with it (optimisation pass, 2026-12-20: it was kept for good).
#[test]
fn a_mode_for_a_surface_that_goes_away_is_forgotten() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut kde = KdeClient::bind(&c);
        let qh = kde.queue.handle();
        for _ in 0..20 {
            let surface = c
                .events
                .compositor
                .as_ref()
                .unwrap()
                .create_surface(&c.qh(), ());
            let decoration = kde.manager.create(&surface, &qh, ());
            decoration.request_mode(Mode::Server);
            kde.roundtrip();
            surface.destroy();
            c.roundtrip();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| tx.send(h.server.state.kde_pending_count()).unwrap());
        assert_eq!(rx.recv().unwrap(), 0, "nothing kept for gone surfaces");
    });
}
