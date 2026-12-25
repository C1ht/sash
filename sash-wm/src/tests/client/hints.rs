// SPDX-License-Identifier: Apache-2.0

//! The test client's side of the standard protocols added on 2026-12-16 (tests only):
//! pointer constraints, relative pointers, xdg-dialog, xdg-foreign, single-pixel
//! buffers, content type and fractional scale. Globals are bound on first use.

use std::collections::HashMap;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    backend::ObjectId,
    delegate_noop,
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, WlOutput},
        wl_region::WlRegion,
    },
};
use wayland_protocols::wp::{
    content_type::v1::client::{
        wp_content_type_manager_v1::WpContentTypeManagerV1,
        wp_content_type_v1::{self, WpContentTypeV1},
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::{
    dialog::v1::client::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
    foreign::zv2::client::{
        zxdg_exported_v2::{self, ZxdgExportedV2},
        zxdg_exporter_v2::ZxdgExporterV2,
        zxdg_imported_v2::{self, ZxdgImportedV2},
        zxdg_importer_v2::ZxdgImporterV2,
    },
};

use super::{Events, TestClient, TestWindow};

#[derive(Default)]
pub struct HintEvents {
    /// Per surface: the wl_output objects it is on now (enter minus leave).
    /// (By protocol id: wl_output objects.)
    pub surface_outputs: HashMap<ObjectId, Vec<u32>>,
    /// Per lock or confinement: whether it is active now (locked/confined minus
    /// unlocked/unconfined), and how many times it became active.
    pub constraint_active: HashMap<ObjectId, bool>,
    pub constraint_activations: HashMap<ObjectId, u32>,
    /// Every relative motion: (dx, dy, dx unaccelerated, dy unaccelerated).
    pub relative: Vec<(f64, f64, f64, f64)>,
    /// Per export: its handle.
    pub handles: HashMap<ObjectId, String>,
    /// Imports the compositor said were destroyed.
    pub imports_destroyed: Vec<ObjectId>,
    /// Per fractional-scale object: the last preferred scale (120ths).
    pub preferred_scale: HashMap<ObjectId, u32>,
    /// The last wl_output.scale (Scale S1).
    pub output_scale: Option<i32>,
}

impl TestClient {
    /// Binds the advertised global `interface` at version 1.
    pub fn bind_hint<I>(&mut self, interface: &str) -> I
    where
        I: Proxy + 'static,
        Events: Dispatch<I, ()>,
    {
        let name = self
            .events
            .globals
            .iter()
            .find(|(_, i)| i == interface)
            .map(|(n, _)| *n)
            .unwrap_or_else(|| panic!("{interface} is not advertised"));
        let qh = self.qh();
        self.events
            .registry
            .as_ref()
            .expect("registry")
            .bind(name, 1, &qh, ())
    }

    pub fn advertised(&self, interface: &str) -> bool {
        self.events.globals.iter().any(|(_, i)| i == interface)
    }

    fn region(&mut self, rect: Option<(i32, i32, i32, i32)>) -> Option<WlRegion> {
        let (x, y, w, h) = rect?;
        let qh = self.qh();
        let region = self
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_region(&qh, ());
        region.add(x, y, w, h);
        Some(region)
    }

    /// Locks the pointer over `window` (a region in surface coordinates, if given).
    pub fn lock_pointer(
        &mut self,
        window: &TestWindow,
        lifetime: Lifetime,
        region: Option<(i32, i32, i32, i32)>,
    ) -> ZwpLockedPointerV1 {
        let constraints: ZwpPointerConstraintsV1 = self.bind_hint("zwp_pointer_constraints_v1");
        let region = self.region(region);
        let qh = self.qh();
        let pointer = self.events.pointer.clone().expect("wl_pointer");
        let lock = constraints.lock_pointer(
            &window.surface,
            &pointer,
            region.as_ref(),
            lifetime,
            &qh,
            (),
        );
        self.roundtrip();
        lock
    }

    /// Confines the pointer to `window` (and the region, if given).
    pub fn confine_pointer(
        &mut self,
        window: &TestWindow,
        region: Option<(i32, i32, i32, i32)>,
    ) -> ZwpConfinedPointerV1 {
        let constraints: ZwpPointerConstraintsV1 = self.bind_hint("zwp_pointer_constraints_v1");
        let region = self.region(region);
        let qh = self.qh();
        let pointer = self.events.pointer.clone().expect("wl_pointer");
        let confine = constraints.confine_pointer(
            &window.surface,
            &pointer,
            region.as_ref(),
            Lifetime::Persistent,
            &qh,
            (),
        );
        self.roundtrip();
        confine
    }

    pub fn constraint_active(&self, constraint: &impl Proxy) -> bool {
        self.events
            .hints
            .constraint_active
            .get(&constraint.id())
            .copied()
            .unwrap_or(false)
    }

    pub fn constraint_activations(&self, constraint: &impl Proxy) -> u32 {
        self.events
            .hints
            .constraint_activations
            .get(&constraint.id())
            .copied()
            .unwrap_or(0)
    }

    /// A relative pointer for this client's wl_pointer.
    pub fn relative_pointer(&mut self) -> ZwpRelativePointerV1 {
        let manager: ZwpRelativePointerManagerV1 =
            self.bind_hint("zwp_relative_pointer_manager_v1");
        let qh = self.qh();
        let pointer = self.events.pointer.clone().expect("wl_pointer");
        let relative = manager.get_relative_pointer(&pointer, &qh, ());
        self.roundtrip();
        relative
    }

    /// Marks `window` modal (or not) through xdg_wm_dialog_v1.
    pub fn dialog(&mut self, window: &TestWindow) -> XdgDialogV1 {
        let manager: XdgWmDialogV1 = self.bind_hint("xdg_wm_dialog_v1");
        let qh = self.qh();
        manager.get_xdg_dialog(&window.toplevel, &qh, ())
    }

    /// Exports `window` and waits for its handle.
    pub fn export(&mut self, window: &TestWindow) -> (ZxdgExportedV2, String) {
        let exporter: ZxdgExporterV2 = self.bind_hint("zxdg_exporter_v2");
        let qh = self.qh();
        let exported = exporter.export_toplevel(&window.surface, &qh, ());
        let id = exported.id();
        self.dispatch_until("the export's handle", |e| e.hints.handles.contains_key(&id));
        let handle = self.events.hints.handles[&id].clone();
        (exported, handle)
    }

    pub fn import(&mut self, handle: &str) -> ZxdgImportedV2 {
        let importer: ZxdgImporterV2 = self.bind_hint("zxdg_importer_v2");
        let qh = self.qh();
        let imported = importer.import_toplevel(handle.to_string(), &qh, ());
        self.roundtrip();
        imported
    }

    /// A single-pixel buffer of this colour (32-bit channels, premultiplied).
    pub fn single_pixel_buffer(&mut self, rgba: [u32; 4]) -> WlBuffer {
        let manager: WpSinglePixelBufferManagerV1 =
            self.bind_hint("wp_single_pixel_buffer_manager_v1");
        let qh = self.qh();
        manager.create_u32_rgba_buffer(rgba[0], rgba[1], rgba[2], rgba[3], &qh, ())
    }

    /// Sets `window`'s content type (applied with its next commit).
    pub fn set_content_type(&mut self, window: &TestWindow, kind: wp_content_type_v1::Type) {
        let manager: WpContentTypeManagerV1 = self.bind_hint("wp_content_type_manager_v1");
        let qh = self.qh();
        let content = manager.get_surface_content_type(&window.surface, &qh, ());
        content.set_content_type(kind);
    }

    /// A fractional-scale object for `window`; its preferred scale arrives as an event.
    pub fn fractional_scale(&mut self, window: &TestWindow) -> WpFractionalScaleV1 {
        let manager: WpFractionalScaleManagerV1 = self.bind_hint("wp_fractional_scale_manager_v1");
        let qh = self.qh();
        let scale = manager.get_fractional_scale(&window.surface, &qh, ());
        self.roundtrip();
        scale
    }

    pub fn preferred_scale(&self, scale: &WpFractionalScaleV1) -> Option<u32> {
        self.events.hints.preferred_scale.get(&scale.id()).copied()
    }

    /// sash_blur_v1 at version 2: a glass panel's region (whole `size`, corners of 26) and
    /// whether its outer edge is drawn.
    pub fn glass_panel(
        &mut self,
        surface: &wayland_client::protocol::wl_surface::WlSurface,
        size: (i32, i32),
        shadow: bool,
    ) {
        let name = self
            .events
            .globals
            .iter()
            .find(|(_, i)| i == "sash_blur_v1")
            .map(|(n, _)| *n)
            .expect("sash_blur_v1");
        let qh = self.qh();
        let registry = self.events.registry.as_ref().expect("registry");
        let blur: crate::tests::sash_client::blur::sash_blur_v1::SashBlurV1 =
            registry.bind(name, 2, &qh, ());
        blur.set_region(surface, 0, 0, size.0, size.1, 26);
        blur.set_shadow(surface, u32::from(shadow));
        self.roundtrip();
    }

    /// Binds wl_output at version 2 (the first with the scale event) and waits for its
    /// events: what a client that knows only integer scales sees.
    pub fn bind_output_v2(&mut self) -> WlOutput {
        let name = self
            .events
            .globals
            .iter()
            .find(|(_, i)| i == "wl_output")
            .map(|(n, _)| *n)
            .expect("wl_output");
        let qh = self.qh();
        let output = self
            .events
            .registry
            .as_ref()
            .expect("registry")
            .bind(name, 2, &qh, ());
        self.roundtrip();
        output
    }

    /// A viewport for `surface` (wp_viewporter, bound on first use).
    #[cfg(debug_assertions)]
    pub fn viewport(
        &mut self,
        surface: &wayland_client::protocol::wl_surface::WlSurface,
    ) -> WpViewport {
        let viewporter: WpViewporter = self.bind_hint("wp_viewporter");
        let qh = self.qh();
        let viewport = viewporter.get_viewport(surface, &qh, ());
        self.roundtrip();
        viewport
    }
}

impl Dispatch<WlOutput, ()> for Events {
    fn event(
        events: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            events.hints.output_scale = Some(factor);
        }
    }
}

delegate_noop!(Events: WpViewporter);
delegate_noop!(Events: crate::tests::sash_client::blur::sash_blur_v1::SashBlurV1);
delegate_noop!(Events: WpViewport);

fn set_active(events: &mut Events, id: ObjectId, active: bool) {
    events.hints.constraint_active.insert(id.clone(), active);
    if active {
        *events.hints.constraint_activations.entry(id).or_default() += 1;
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for Events {
    fn event(
        events: &mut Self,
        lock: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => set_active(events, lock.id(), true),
            zwp_locked_pointer_v1::Event::Unlocked => set_active(events, lock.id(), false),
            _ => {}
        }
    }
}

impl Dispatch<ZwpConfinedPointerV1, ()> for Events {
    fn event(
        events: &mut Self,
        confine: &ZwpConfinedPointerV1,
        event: zwp_confined_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_confined_pointer_v1::Event::Confined => set_active(events, confine.id(), true),
            zwp_confined_pointer_v1::Event::Unconfined => set_active(events, confine.id(), false),
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            events.hints.relative.push((dx, dy, dx_unaccel, dy_unaccel));
        }
    }
}

impl Dispatch<ZxdgExportedV2, ()> for Events {
    fn event(
        events: &mut Self,
        exported: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            events.hints.handles.insert(exported.id(), handle);
        }
    }
}

impl Dispatch<ZxdgImportedV2, ()> for Events {
    fn event(
        events: &mut Self,
        imported: &ZxdgImportedV2,
        event: zxdg_imported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            events.hints.imports_destroyed.push(imported.id());
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for Events {
    fn event(
        events: &mut Self,
        scale: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale: value } = event {
            events.hints.preferred_scale.insert(scale.id(), value);
        }
    }
}

delegate_noop!(Events: ZwpPointerConstraintsV1);
delegate_noop!(Events: ZwpRelativePointerManagerV1);
delegate_noop!(Events: XdgWmDialogV1);
delegate_noop!(Events: XdgDialogV1);
delegate_noop!(Events: ZxdgExporterV2);
delegate_noop!(Events: ZxdgImporterV2);
delegate_noop!(Events: WpSinglePixelBufferManagerV1);
delegate_noop!(Events: WpContentTypeManagerV1);
delegate_noop!(Events: WpContentTypeV1);
delegate_noop!(Events: WpFractionalScaleManagerV1);
