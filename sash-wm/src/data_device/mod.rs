// SPDX-License-Identifier: Apache-2.0

//! Clipboard and drag and drop: wl_data_device_manager (version 3) and its sources,
//! devices and offers, implemented here (Smithay 0.7's data device has no hook for the
//! limits in limits.rs). Rules: CLAUDE.md, "Clipboard and drag and drop (M10)".
//!
//! The selection is offered only to the client with keyboard focus, and only that
//! client can read it. Payloads go from the source client to the reading client
//! through the reader's pipe; sash-wm passes the fd on and never waits on it. The one
//! exception is the clipboard keeper (keeper.rs, owner 2026-12-20): it reads one text
//! (else one image) type of each selection without blocking and serves that copy once
//! the source has gone. Nothing here is recorded beyond the fact that a selection or
//! drag happened, and whether (with a reason word) a copy was kept.

mod drag;
pub mod keeper;
pub mod limits;

use std::{
    collections::HashMap,
    os::fd::AsFd,
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
    backend::{ClientId, GlobalId, ObjectId},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{self, DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
        wl_surface::WlSurface,
    },
};

pub use self::drag::Drag;
use self::{
    keeper::{Keeper, Kept, NotKept, Origin, RateKey},
    limits::{MAX_OFFERS_PER_CLIENT, MimeList, ReceiveRate},
};
use crate::{layout::WindowId, state::Sash};

/// The version advertised (CLAUDE.md: version 3).
const VERSION: u32 = 3;

/// Clipboard and drag-and-drop state of the (one) seat.
pub struct DataDevices {
    _global: GlobalId,
    devices: Vec<WlDataDevice>,
    /// The current selection's source.
    selection: Option<WlDataSource>,
    /// Or an X11 app's selection (xwayland_clipboard.rs): its MIME types and a number
    /// that tells its offers from those of earlier X11 selections.
    x11_selection: Option<(MimeList, u64)>,
    /// Or the kept copy of a selection whose source has gone (keeper.rs), with its
    /// number (like an X11 selection's).
    kept: Option<(Rc<Kept>, u64)>,
    /// Numbers of X11 selections and kept copies (one counter for both).
    generation: u64,
    /// The clipboard keeper.
    pub keeper: Keeper,
    /// The client with keyboard focus (the only one offered the selection).
    focus: Option<ClientId>,
    /// Live offers per client.
    offers: HashMap<ClientId, usize>,
    pub drag: Option<Drag>,
    /// Receive requests refused by the rate limit (counted, logged at debug).
    pub receives_refused: u64,
    /// The clock for the receive rate (tests move it by hand).
    epoch: Instant,
    #[cfg(test)]
    pub fake_now: Option<Duration>,
}

impl DataDevices {
    /// Whether some client holds the selection (tests).
    #[cfg(test)]
    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub fn new(display: &DisplayHandle) -> Self {
        Self {
            _global: display.create_global::<Sash, WlDataDeviceManager, ()>(VERSION, ()),
            devices: Vec::new(),
            selection: None,
            x11_selection: None,
            kept: None,
            generation: 0,
            keeper: Keeper::default(),
            focus: None,
            offers: HashMap::new(),
            drag: None,
            receives_refused: 0,
            epoch: Instant::now(),
            #[cfg(test)]
            fake_now: None,
        }
    }

    /// Whether the selection is the kept copy of a gone source (tests).
    #[cfg(test)]
    pub fn has_kept_selection(&self) -> bool {
        self.kept.is_some()
    }

    /// The kept copy serving as the selection, with its number.
    pub fn kept_selection(&self) -> Option<(&Rc<Kept>, u64)> {
        self.kept.as_ref().map(|(k, g)| (k, *g))
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn now(&self) -> Duration {
        #[cfg(test)]
        if let Some(now) = self.fake_now {
            return now;
        }
        self.epoch.elapsed()
    }

    /// The data devices of `client`.
    fn devices_of(&self, client: &ClientId) -> Vec<WlDataDevice> {
        self.devices
            .iter()
            .filter(|d| d.client().is_some_and(|c| c.id() == *client))
            .cloned()
            .collect()
    }

    /// Creates an offer of `source` for `device` and announces it with its MIME types,
    /// unless the device's client already holds MAX_OFFERS_PER_CLIENT offers.
    fn new_offer(
        &mut self,
        dh: &DisplayHandle,
        device: &WlDataDevice,
        source: Option<&WlDataSource>,
        kind: OfferKind,
    ) -> Option<WlDataOffer> {
        let client = device.client()?;
        let held = self.offers.entry(client.id()).or_default();
        if *held >= MAX_OFFERS_PER_CLIENT {
            tracing::debug!(held = *held, "offer limit: no new offer for this client");
            return None;
        }
        let data = OfferData {
            source: source.cloned(),
            kind,
            client: client.id(),
            state: Mutex::new(OfferState::default()),
            x11: None,
            kept: None,
        };
        let offer = client
            .create_resource::<WlDataOffer, OfferData, Sash>(dh, device.version(), data)
            .ok()?;
        *held += 1;
        device.data_offer(&offer);
        if let Some(source) = source {
            for name in source_data(source).mimes.lock().unwrap().names() {
                offer.offer(name.clone());
            }
            if kind == OfferKind::Drag && offer.version() >= 3 {
                offer.source_actions(source_data(source).actions());
            }
        }
        Some(offer)
    }

    /// An offer of the X11 selection or of the kept copy (`tag`) for `device`, with
    /// `names` (the offer limit holds).
    fn new_named_offer(
        &mut self,
        dh: &DisplayHandle,
        device: &WlDataDevice,
        names: Vec<String>,
        tag: Tag,
    ) -> Option<WlDataOffer> {
        let client = device.client()?;
        let held = self.offers.entry(client.id()).or_default();
        if *held >= MAX_OFFERS_PER_CLIENT {
            tracing::debug!(held = *held, "offer limit: no new offer for this client");
            return None;
        }
        let data = OfferData {
            source: None,
            kind: OfferKind::Selection,
            client: client.id(),
            state: Mutex::new(OfferState::default()),
            x11: match tag {
                Tag::X11(g) => Some(g),
                Tag::Kept(_) => None,
            },
            kept: match tag {
                Tag::Kept(g) => Some(g),
                Tag::X11(_) => None,
            },
        };
        let offer = client
            .create_resource::<WlDataOffer, OfferData, Sash>(dh, device.version(), data)
            .ok()?;
        *held += 1;
        device.data_offer(&offer);
        for name in names {
            offer.offer(name);
        }
        Some(offer)
    }

    /// The current Wayland selection's source, if it is one (the X11 bridge).
    pub fn wayland_selection(&self) -> Option<&WlDataSource> {
        self.selection.as_ref()
    }

    /// The current X11 selection's MIME types and number.
    pub fn x11_selection(&self) -> Option<&(MimeList, u64)> {
        self.x11_selection.as_ref()
    }

    /// Tells the focused client's devices about the current selection.
    fn offer_selection(&mut self, dh: &DisplayHandle) {
        let Some(client) = self.focus.clone() else {
            return;
        };
        let source = self.selection.clone();
        for device in self.devices_of(&client) {
            self.offer_selection_to(dh, &device, source.as_ref());
        }
    }

    fn offer_selection_to(
        &mut self,
        dh: &DisplayHandle,
        device: &WlDataDevice,
        source: Option<&WlDataSource>,
    ) {
        // Xwayland gets the clipboard through the X11 bridge, never its own offers.
        if device.client().is_some_and(|c| {
            c.get_data::<smithay::xwayland::XWaylandClientData>()
                .is_some()
        }) {
            return;
        }
        if source.is_none() {
            let named = match (&self.x11_selection, &self.kept) {
                (Some((mimes, g)), _) => Some((mimes.names().to_vec(), Tag::X11(*g))),
                (None, Some((kept, g))) => Some((kept.names().to_vec(), Tag::Kept(*g))),
                (None, None) => None,
            };
            if let Some((names, tag)) = named {
                if let Some(offer) = self.new_named_offer(dh, device, names, tag) {
                    device.selection(Some(&offer));
                }
                return;
            }
        }
        match source {
            Some(source) => {
                if let Some(offer) = self.new_offer(dh, device, Some(source), OfferKind::Selection)
                {
                    device.selection(Some(&offer));
                }
            }
            None => device.selection(None),
        }
    }
}

/// A selection offer with no wl_data_source behind it.
#[derive(Clone, Copy, Debug)]
enum Tag {
    /// The X11 selection with this number.
    X11(u64),
    /// The kept copy with this number.
    Kept(u64),
}

/// What an offer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferKind {
    Selection,
    Drag,
}

/// User data of a wl_data_source.
#[derive(Debug, Default)]
pub struct SourceData {
    mimes: Mutex<MimeList>,
    /// Set by set_actions (drag and drop only).
    actions: Mutex<Option<DndAction>>,
    /// Used in a set_selection or start_drag.
    used: Mutex<bool>,
}

impl SourceData {
    pub fn actions(&self) -> DndAction {
        self.actions.lock().unwrap().unwrap_or(DndAction::empty())
    }

    /// The MIME types offered (the X11 bridge announces them).
    pub fn mime_names(&self) -> Vec<String> {
        self.mimes.lock().unwrap().names().to_vec()
    }

    pub fn has_mime(&self, name: &str) -> bool {
        self.mimes.lock().unwrap().contains(name)
    }

    /// Marks the source used (set_actions is refused after that). A source used again
    /// is accepted: the protocol only says used_source "may" be sent, and Firefox sets
    /// the same source as the selection again.
    fn mark_used(&self) {
        *self.used.lock().unwrap() = true;
    }
}

pub fn source_data(source: &WlDataSource) -> &SourceData {
    source
        .data::<SourceData>()
        .expect("sources are created with SourceData")
}

/// User data of a wl_data_offer.
#[derive(Debug)]
pub struct OfferData {
    /// None: a drag without a source (within one client).
    pub source: Option<WlDataSource>,
    pub kind: OfferKind,
    client: ClientId,
    pub state: Mutex<OfferState>,
    /// An offer of the X11 selection with this number (xwayland_clipboard.rs).
    x11: Option<u64>,
    /// An offer of the kept copy with this number (keeper.rs).
    kept: Option<u64>,
}

#[derive(Debug)]
pub struct OfferState {
    receives: ReceiveRate,
    /// The MIME type the target accepted (drag and drop).
    pub accepted: Option<String>,
    /// The target's actions and preference, and the action chosen.
    pub target_actions: DndAction,
    pub preferred: DndAction,
    pub action: DndAction,
    /// Dropped on, waiting for finish; and finished.
    pub dropped: bool,
    pub finished: bool,
}

impl Default for OfferState {
    fn default() -> Self {
        Self {
            receives: ReceiveRate::default(),
            accepted: None,
            target_actions: DndAction::empty(),
            preferred: DndAction::empty(),
            action: DndAction::empty(),
            dropped: false,
            finished: false,
        }
    }
}

pub fn offer_data(offer: &WlDataOffer) -> &OfferData {
    offer
        .data::<OfferData>()
        .expect("offers are created with OfferData")
}

impl Sash {
    /// Keyboard focus moved to `client` (or none): from now on only that client is
    /// offered the selection; it gets the current one at once.
    pub fn data_focus_changed(&mut self, client: Option<ClientId>) {
        if self.clipboard.focus == client {
            return;
        }
        self.clipboard.focus = client;
        let dh = self.display_handle.clone();
        self.clipboard.offer_selection(&dh);
    }

    /// The window of a client (the first one), for the recorder.
    #[cfg_attr(not(feature = "debug-record"), expect(dead_code))]
    fn window_of_client(&self, client: &ClientId) -> Option<WindowId> {
        self.space.elements().find_map(|window| {
            let surface = crate::xwayland::surface_of(window)?;
            (surface.client()?.id() == *client)
                .then(|| self.windows.by_surface(&surface).map(|m| m.id))
                .flatten()
        })
    }

    /// set_selection from `client` (checked for keyboard focus by the caller).
    fn set_selection(&mut self, source: Option<WlDataSource>) {
        let mut same = false;
        if let Some(old) = self.clipboard.selection.take() {
            if Some(&old) != source.as_ref() {
                old.cancelled();
            } else {
                same = true;
            }
        }
        #[cfg(feature = "debug-record")]
        if self.recorder.is_some() {
            let window = source
                .as_ref()
                .and_then(|s| s.client())
                .and_then(|c| self.window_of_client(&c.id()));
            if source.is_some() {
                record!(self, "selection_set", "window" => window);
            } else {
                record!(self, "selection_cleared", "reason" => "cleared");
            }
        }
        self.clipboard.selection = source.clone();
        self.clipboard.x11_selection = None;
        // A new copy or a clear replaces the kept copy (dropped: zeroed).
        self.clipboard.kept = None;
        let dh = self.display_handle.clone();
        self.clipboard.offer_selection(&dh);
        self.x11_clipboard_focus_changed();
        // The same source set again keeps its read or its copy (Firefox does this).
        if !same {
            match source {
                Some(source) => self.keep_wayland_selection(&source),
                None => self.keeper_drop_live(NotKept::Replaced),
            }
        }
    }

    /// Starts keeping a Wayland selection: the source is asked for the kept type into
    /// the keeper's pipe.
    fn keep_wayland_selection(&mut self, source: &WlDataSource) {
        let Some(client) = source.client() else {
            self.keeper_drop_live(NotKept::Gone);
            return;
        };
        let offered = source_data(source).mime_names();
        if let Some((mime, fd)) = self.keeper_begin(
            Origin::Wayland(source.id()),
            &offered,
            RateKey::Client(client.id()),
        ) {
            source.send(mime, fd.as_fd());
            // sash-wm's copy of the write end closes here.
        }
    }

    /// An X11 app's selection (`Some`: its MIME types, within the limits) or its end
    /// (`None`): the bridge (xwayland_clipboard.rs) checked the focus rule.
    /// The end (`None`) is treated as the X11 owner going away: a complete kept copy
    /// takes its place (X11 cannot tell an owner that quit from one that cleared).
    pub fn set_x11_selection(&mut self, mimes: Option<MimeList>) {
        if let Some(old) = self.clipboard.selection.take() {
            old.cancelled();
        }
        let dh = self.display_handle.clone();
        let Some(mimes) = mimes else {
            let gone = self.clipboard.x11_selection.take();
            if let Some((_, generation)) = gone
                && let Some(kept) = self.keeper_take_over(&Origin::X11(generation))
            {
                let generation = self.clipboard.next_generation();
                self.clipboard.kept = Some((kept, generation));
                self.clipboard.offer_selection(&dh);
                self.x11_clipboard_focus_changed();
                return;
            }
            self.clipboard.kept = None;
            self.keeper_drop_live(NotKept::Replaced);
            record!(self, "selection_cleared", "reason" => "x11 cleared");
            self.clipboard.offer_selection(&dh);
            return;
        };
        let generation = self.clipboard.next_generation();
        let offered = mimes.names().to_vec();
        self.clipboard.x11_selection = Some((mimes, generation));
        self.clipboard.kept = None;
        record!(self, "selection_set", "x11" => true);
        self.clipboard.offer_selection(&dh);
        if let Some((mime, fd)) = self.keeper_begin(Origin::X11(generation), &offered, RateKey::X11)
        {
            self.x11_keep_selection(mime, fd);
        }
    }

    /// sash_shell_v1.set_screenshot_selection (owner, 2026-12-16): the shell's own
    /// source becomes the selection without the keyboard, the one exception to the
    /// focus rule, with set_text_selection (a picked emoji; owner, 2026-12-22). Only a
    /// source offering some of `allowed` and nothing else, never one set up for a drag
    /// (the caller checked it is the shell's).
    pub fn shell_set_selection(&mut self, source: WlDataSource, allowed: &[&str]) {
        let data = source_data(&source);
        let fits = {
            let mimes = data.mimes.lock().unwrap();
            let names = mimes.names();
            !names.is_empty() && names.iter().all(|n| allowed.contains(&n.as_str()))
        };
        if !fits || data.actions.lock().unwrap().is_some() {
            tracing::debug!("the shell's selection ignored: other types, or a drag's source");
            return;
        }
        data.mark_used();
        self.set_selection(Some(source));
    }

    /// The source `id` went away (destroyed, or its client disconnected): a selection
    /// it provided ends; a drag it provided is cancelled.
    fn source_gone(&mut self, id: &ObjectId) {
        if self
            .clipboard
            .selection
            .as_ref()
            .is_some_and(|s| s.id() == *id)
        {
            self.clipboard.selection = None;
            // In the same step: its complete kept copy becomes the selection.
            if let Some(kept) = self.keeper_take_over(&Origin::Wayland(id.clone())) {
                let generation = self.clipboard.next_generation();
                self.clipboard.kept = Some((kept, generation));
            } else {
                record!(self, "selection_cleared", "reason" => "source gone");
            }
            let dh = self.display_handle.clone();
            self.clipboard.offer_selection(&dh);
            self.x11_clipboard_focus_changed();
        }
        if self
            .clipboard
            .drag
            .as_ref()
            .is_some_and(|d| d.source.as_ref().is_some_and(|s| s.id() == *id))
        {
            self.cancel_drag("source gone");
        }
    }

    /// wl_data_offer.receive: passes `fd` to the source, or closes it.
    fn receive(&mut self, offer: &WlDataOffer, mime_type: String, fd: std::os::fd::OwnedFd) {
        let data = offer_data(offer);
        if let Some(generation) = data.kept {
            // The kept copy: only the focused client, only the current copy, a name it
            // is offered under, within the rate; served without blocking.
            let current = self
                .clipboard
                .kept
                .as_ref()
                .filter(|(kept, g)| *g == generation && kept.names().contains(&mime_type))
                .map(|(kept, _)| kept.clone());
            let Some(kept) =
                current.filter(|_| self.clipboard.focus.as_ref() == Some(&data.client))
            else {
                tracing::debug!("receive refused: not the focused client or not current");
                return;
            };
            let now = self.clipboard.now();
            if !data.state.lock().unwrap().receives.allow(now) {
                self.clipboard.receives_refused += 1;
                tracing::debug!("receive refused: rate limit");
                return;
            }
            self.keeper_serve(kept, fd);
            return;
        }
        if let Some(generation) = data.x11 {
            // The X11 selection: only the focused client, only the current one, a type
            // it offers, within the rate (the bridge moves the bytes).
            let current = self
                .clipboard
                .x11_selection
                .as_ref()
                .is_some_and(|(mimes, g)| *g == generation && mimes.contains(&mime_type));
            if !current || self.clipboard.focus.as_ref() != Some(&data.client) {
                tracing::debug!("receive refused: not the focused client or not current");
                return;
            }
            let now = self.clipboard.now();
            if !data.state.lock().unwrap().receives.allow(now) {
                self.clipboard.receives_refused += 1;
                tracing::debug!("receive refused: rate limit");
                return;
            }
            self.x11_send_selection(mime_type, fd);
            return;
        }
        let Some(source) = data.source.as_ref().filter(|s| s.is_alive()) else {
            return; // fd dropped: closed
        };
        let allowed = match data.kind {
            // Only the focused client reads the selection, and only the current one.
            OfferKind::Selection => {
                self.clipboard.focus.as_ref() == Some(&data.client)
                    && self.clipboard.selection.as_ref() == Some(source)
            }
            // The drag's target while it runs, or after the drop until finished.
            OfferKind::Drag => {
                let state = data.state.lock().unwrap();
                (state.dropped && !state.finished)
                    || self
                        .clipboard
                        .drag
                        .as_ref()
                        .is_some_and(|d| d.offers_include(offer))
            }
        };
        if !allowed {
            tracing::debug!("receive refused: not the focused client or not current");
            return;
        }
        if !source_data(source).has_mime(&mime_type) {
            tracing::debug!("receive refused: a MIME type the source does not offer");
            return;
        }
        let now = self.clipboard.now();
        if !data.state.lock().unwrap().receives.allow(now) {
            self.clipboard.receives_refused += 1;
            tracing::debug!(
                refused = self.clipboard.receives_refused,
                "receive refused: rate limit"
            );
            return;
        }
        source.send(mime_type, fd.as_fd());
        // sash-wm's copy of the fd is closed here, when `fd` is dropped.
    }
}

impl GlobalDispatch<WlDataDeviceManager, ()> for Sash {
    fn bind(
        _state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<WlDataDeviceManager>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }
}

impl Dispatch<WlDataDeviceManager, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _manager: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                data_init.init(id, SourceData::default());
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let device = data_init.init(id, ());
                state.clipboard.devices.push(device.clone());
                // A focused client asking for its device gets the selection at once.
                if state.clipboard.focus.as_ref() == Some(&client.id()) {
                    let source = state.clipboard.selection.clone();
                    state
                        .clipboard
                        .offer_selection_to(dh, &device, source.as_ref());
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, SourceData> for Sash {
    fn request(
        _state: &mut Self,
        _client: &Client,
        source: &WlDataSource,
        request: wl_data_source::Request,
        data: &SourceData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_source::Request::Offer { mime_type } => {
                if let Err(refusal) = data.mimes.lock().unwrap().add(mime_type) {
                    tracing::debug!(?refusal, "MIME type not added: limit");
                }
            }
            wl_data_source::Request::SetActions { dnd_actions } => {
                let WEnum::Value(actions) = dnd_actions else {
                    source.post_error(
                        wl_data_source::Error::InvalidActionMask,
                        "unknown bits in the action mask",
                    );
                    return;
                };
                if *data.used.lock().unwrap() {
                    source.post_error(
                        wl_data_source::Error::InvalidSource,
                        "set_actions after the source was used",
                    );
                    return;
                }
                let mut set = data.actions.lock().unwrap();
                if set.is_some() {
                    source.post_error(
                        wl_data_source::Error::InvalidSource,
                        "set_actions may be made once only",
                    );
                    return;
                }
                *set = Some(actions);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, source: &WlDataSource, _: &SourceData) {
        state.source_gone(&source.id());
    }
}

impl Dispatch<WlDataDevice, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        device: &WlDataDevice,
        request: wl_data_device::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::SetSelection { source, .. } => {
                if state.clipboard.focus.as_ref() != Some(&client.id()) {
                    tracing::debug!("set_selection from a client without keyboard focus ignored");
                    return;
                }
                if let Some(source) = &source {
                    let data = source_data(source);
                    if data.actions.lock().unwrap().is_some() {
                        source.post_error(
                            wl_data_source::Error::InvalidSource,
                            "a drag-and-drop source used for the selection",
                        );
                        return;
                    }
                    data.mark_used();
                }
                state.set_selection(source);
            }
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                serial,
            } => {
                state.start_drag(client, device, source, origin, icon, serial.into());
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, device: &WlDataDevice, _: &()) {
        state.clipboard.devices.retain(|d| d != device);
    }
}

impl Dispatch<WlDataOffer, OfferData> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        offer: &WlDataOffer,
        request: wl_data_offer::Request,
        data: &OfferData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        if data.state.lock().unwrap().finished
            && !matches!(request, wl_data_offer::Request::Destroy)
        {
            offer.post_error(
                wl_data_offer::Error::InvalidOffer,
                "only destroy is allowed after finish",
            );
            return;
        }
        match request {
            wl_data_offer::Request::Accept { mime_type, .. } => {
                if data.kind == OfferKind::Drag {
                    state.drag_accept(offer, mime_type);
                }
            }
            wl_data_offer::Request::Receive { mime_type, fd } => {
                state.receive(offer, mime_type, fd);
            }
            wl_data_offer::Request::Finish => {
                if data.kind != OfferKind::Drag {
                    offer.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "finish on a selection offer",
                    );
                    return;
                }
                let mut s = data.state.lock().unwrap();
                if !s.dropped || s.accepted.is_none() || s.action.is_empty() {
                    offer.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "finish before a drop, without an accepted type or an action",
                    );
                    return;
                }
                s.finished = true;
                drop(s);
                if let Some(source) = data.source.as_ref().filter(|s| s.is_alive())
                    && source.version() >= 3
                {
                    source.dnd_finished();
                }
            }
            wl_data_offer::Request::SetActions {
                dnd_actions,
                preferred_action,
            } => {
                if data.kind != OfferKind::Drag {
                    offer.post_error(
                        wl_data_offer::Error::InvalidOffer,
                        "set_actions on a selection offer",
                    );
                    return;
                }
                let (WEnum::Value(actions), WEnum::Value(preferred)) =
                    (dnd_actions, preferred_action)
                else {
                    offer.post_error(
                        wl_data_offer::Error::InvalidActionMask,
                        "unknown bits in the action mask",
                    );
                    return;
                };
                let source_actions = data
                    .source
                    .as_ref()
                    .map_or(DndAction::all(), |s| source_data(s).actions());
                if preferred.bits().count_ones() > 1
                    || (!preferred.is_empty() && !source_actions.contains(preferred))
                {
                    offer.post_error(
                        wl_data_offer::Error::InvalidAction,
                        "the preferred action is not one action the source offers",
                    );
                    return;
                }
                state.drag_target_actions(offer, actions, preferred);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, client: ClientId, offer: &WlDataOffer, data: &OfferData) {
        if let Some(held) = state.clipboard.offers.get_mut(&client) {
            *held = held.saturating_sub(1);
            if *held == 0 {
                state.clipboard.offers.remove(&client);
            }
        }
        // A dropped offer destroyed without finish: the drag did not complete.
        let s = data.state.lock().unwrap();
        if data.kind == OfferKind::Drag
            && s.dropped
            && !s.finished
            && let Some(source) = data.source.as_ref().filter(|s| s.is_alive())
        {
            source.cancelled();
        }
        drop(s);
        state.drag_offer_gone(offer);
    }
}

/// Keyboard focus: the client of the focused surface.
pub fn client_of(surface: Option<&WlSurface>) -> Option<ClientId> {
    surface.and_then(|s| s.client()).map(|c| c.id())
}
