// SPDX-License-Identifier: Apache-2.0

//! wl_output: the outputs sash-wm shows its windows on, one per monitor (monitors.rs).
//!
//! Its scale (Scale S1, owner 2026-12-17): 1, 1.25, 1.5, 1.75 or 2. It is the kept
//! `monitor.scale` setting (Scale S3, display_mode.rs), or in debug builds what
//! SASH_DEBUG_SCALE says when it is set (never compiled into release builds;
//! tools/check-release.sh proves it). A fractional scale is sent to
//! clients as wp_fractional_scale_v1's preferred scale; wl_output.scale and
//! wl_surface.preferred_buffer_scale carry its ceiling (Smithay's integer scale), so a
//! client that knows only integer scales draws at 2 and is scaled down. The layout's
//! logical output is round(physical / scale) on each axis, its outer edges pinned to
//! the physical ones (layout::gaps::Px).
//!
//! Its transform (Orientation, owner 2026-12-19): normal, 90, 180 or 270, the kept
//! `monitor.transform` setting (display_mode.rs). Clients are told through
//! wl_output.transform. Everything sash-wm lays out and draws is upright: the layout,
//! the render elements and every offscreen pass (blur, screenshots, screen capture) use
//! the upright size (`physical_size`: the mode's size, width and height swapped for 90
//! and 270); only the frame that reaches the display is turned, by Smithay's damage
//! tracker or DRM compositor, which render with the inverse of the output's transform.

use smithay::{
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::{Logical, Physical, Size, Transform},
    wayland::output::OutputHandler,
};

use crate::state::Sash;

/// Nominal refresh rate in mHz. The nested window has no real mode; this is what
/// clients are told.
const NOMINAL_REFRESH_MHZ: i32 = 60_000;

impl OutputHandler for Sash {}

// What `delegate_output!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_server::protocol::wl_output::WlOutput: smithay::wayland::output::WlOutputData => smithay::wayland::output::OutputManagerState);
crate::limits::counted_global!(smithay::reexports::wayland_protocols::xdg::xdg_output::zv1::server::zxdg_output_manager_v1::ZxdgOutputManagerV1: () => smithay::wayland::output::OutputManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_server::protocol::wl_output::WlOutput: smithay::wayland::output::OutputUserData] => smithay::wayland::output::OutputManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::xdg::xdg_output::zv1::server::zxdg_output_v1::ZxdgOutputV1: smithay::wayland::output::XdgOutputUserData] => smithay::wayland::output::OutputManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::xdg::xdg_output::zv1::server::zxdg_output_manager_v1::ZxdgOutputManagerV1: ()] => smithay::wayland::output::OutputManagerState);

/// The scales an output may have (docs/display-workspaces-investigation.md, "Scale").
pub const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

/// The scale SASH_DEBUG_SCALE asks for (debug builds only; `var` reads the
/// environment): one of SCALES, else 1 with a log line.
#[cfg(debug_assertions)]
pub fn debug_scale(var: impl Fn(&str) -> Option<String>) -> f64 {
    let Some(value) = var("SASH_DEBUG_SCALE") else {
        return 1.0;
    };
    match value.trim().parse::<f64>() {
        Ok(scale) if SCALES.contains(&scale) => {
            tracing::warn!(scale, "output scale from SASH_DEBUG_SCALE (debug build)");
            scale
        }
        _ => {
            tracing::warn!(
                "SASH_DEBUG_SCALE ignored: not one of 1, 1.25, 1.5, 1.75, 2 (debug build)"
            );
            1.0
        }
    }
}

/// The scale to use: `kept` (the Scale setting, S3), or in debug builds SASH_DEBUG_SCALE
/// when it is set.
pub fn chosen_scale(kept: f64) -> f64 {
    #[cfg(debug_assertions)]
    if std::env::var_os("SASH_DEBUG_SCALE").is_some() {
        return debug_scale(|name| std::env::var(name).ok());
    }
    kept
}

/// `scale` as Smithay's output scale: whole scales stay integers (scale 1 as before).
fn as_output_scale(scale: f64) -> Scale {
    if scale.fract() == 0.0 {
        Scale::Integer(scale as i32)
    } else {
        Scale::Fractional(scale)
    }
}

/// Sets the output's scale (one of SCALES; any other value sets 1). The caller sets
/// the layout area again (`logical_size`).
pub fn set_scale(output: &Output, scale: f64) {
    let scale = if SCALES.contains(&scale) { scale } else { 1.0 };
    output.change_current_state(None, None, Some(as_output_scale(scale)), None);
}

/// The output's scale as a number.
pub fn scale_of(output: &Output) -> f64 {
    output.current_scale().fractional_scale()
}

/// The transforms an output may have (`monitor.transform`): Landscape, Portrait (90),
/// Landscape flipped (180), Portrait flipped (270). No mirrored ones.
pub const TRANSFORMS: [Transform; 4] = [
    Transform::Normal,
    Transform::_90,
    Transform::_180,
    Transform::_270,
];

/// Sets the output's transform (one of TRANSFORMS; any other value sets normal). The
/// caller sets the layout area again (`logical_size`).
pub fn set_transform(output: &Output, transform: Transform) {
    let transform = if TRANSFORMS.contains(&transform) {
        transform
    } else {
        Transform::Normal
    };
    output.change_current_state(None, Some(transform), None, None);
}

/// The output's transform.
pub fn transform_of(output: &Output) -> Transform {
    output.current_transform()
}

/// The output's mode size in physical pixels, as the display scans it out (the panel's
/// own orientation), (0, 0) without a mode.
pub fn mode_size(output: &Output) -> Size<i32, Physical> {
    output
        .current_mode()
        .map_or_else(|| (0, 0).into(), |mode| mode.size)
}

/// The output's size in physical pixels, upright: the mode's size with width and
/// height swapped for 90 and 270. Everything sash-wm lays out and draws (and every
/// offscreen picture) uses this size.
pub fn physical_size(output: &Output) -> Size<i32, Physical> {
    output.current_transform().transform_size(mode_size(output))
}

/// A point on the panel as it is scanned out (`panel`, in the panel's own orientation,
/// of size `panel_size`) as a point of the upright picture: the inverse of what the
/// frame's transform does (Smithay draws the upright picture with the inverse of the
/// output's transform, so the output's transform maps the panel back; the GPU test
/// gpu_orientation_turns_only_the_frame checks the two agree).
pub fn panel_to_upright<N: smithay::utils::Coordinate, K>(
    transform: Transform,
    panel: smithay::utils::Point<N, K>,
    panel_size: Size<N, K>,
) -> smithay::utils::Point<N, K> {
    transform.transform_point_in(panel, &panel_size)
}

/// An absolute pointer position on the panel (logical pixels in the panel's own
/// orientation, from the device's 0..1 range) as a point of the layout's logical
/// output `area`, kept inside it as relative motion is.
pub fn absolute_to_logical(
    transform: Transform,
    area: crate::layout::Rect,
    on_panel: smithay::utils::Point<f64, Logical>,
) -> smithay::utils::Point<f64, Logical> {
    let panel = transform.transform_size(Size::<f64, Logical>::from((
        f64::from(area.w),
        f64::from(area.h),
    )));
    let upright = panel_to_upright(transform, on_panel, panel);
    let x = upright.x.clamp(0.0, (f64::from(area.w) - 1.0).max(0.0));
    let y = upright.y.clamp(0.0, (f64::from(area.h) - 1.0).max(0.0));
    (f64::from(area.x) + x, f64::from(area.y) + y).into()
}

/// The output's logical size: round(physical / scale) on each axis.
pub fn logical_size(output: &Output) -> Size<i32, smithay::utils::Logical> {
    let size = physical_size(output);
    let (w, h) = crate::layout::gaps::logical_output_size((size.w, size.h), scale_of(output));
    (w, h).into()
}

/// Creates the output, advertises it to clients and places it at the origin of the space.
pub fn create(state: &mut Sash, name: &str, size: Size<i32, Physical>) -> Output {
    let properties = PhysicalProperties {
        size: (0, 0).into(),
        subpixel: Subpixel::Unknown,
        make: "Sash".into(),
        model: name.into(),
    };
    let output = Output::new(name.into(), properties);
    let global = output.create_global::<Sash>(&state.display_handle);
    set_size(&output, size);
    add(state, &output, global, None);
    output
}

/// Adds `output` as a monitor (monitors.rs): the first output takes the monitor that
/// was there from the start; later ones go to their place in the arrangement (`order`:
/// the connector order on DRM, else to the right). It is mapped in the Space at its
/// origin and laid out on its logical size. A monitor coming back in the same session
/// takes back the workspaces it left (hotplug, M3).
fn add(
    state: &mut Sash,
    output: &Output,
    global: smithay::reexports::wayland_server::backend::GlobalId,
    order: Option<u32>,
) {
    let first = state.windows.monitors().len() == 1 && state.windows.monitor(0).output.is_none();
    let m = state.windows.add_monitor(output.clone(), order);
    state.windows.monitor_mut(m).global = Some(global);
    if first {
        let origin = state.windows.monitor(m).origin;
        state.space.map_output(output, origin);
        return;
    }
    state.map_outputs();
    state.set_monitor_area(m, logical_size(output));
    state.monitor_added(m);
}

/// Creates the output for a real display (DRM): its connector name, physical size in
/// millimetres and its one mode, at its place in the arrangement (`order`, the
/// connector's id).
pub fn create_physical(
    state: &mut Sash,
    name: &str,
    size_mm: (i32, i32),
    mode: Mode,
    order: u32,
) -> Output {
    let properties = PhysicalProperties {
        size: size_mm.into(),
        subpixel: Subpixel::Unknown,
        make: "Unknown".into(),
        model: name.into(),
    };
    let output = Output::new(name.into(), properties);
    let global = output.create_global::<Sash>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(Scale::Integer(1)),
        Some((0, 0).into()),
    );
    // The kept transform is applied with the settings (load_settings).
    output.set_preferred(mode);
    add(state, &output, global, Some(order));
    output
}

/// How long a removed output's global stays (disabled) before it is destroyed, so
/// clients that were binding it as it went do not hit an unknown global.
pub const GLOBAL_LINGER: std::time::Duration = std::time::Duration::from_secs(5);

/// Hotplug (multi-monitor M3): `output` went away. Its monitor is removed
/// (`Sash::remove_monitor`); its global is disabled now and destroyed after
/// GLOBAL_LINGER. The last monitor is never removed (returns false: the backend keeps
/// it, dark, as for a pulled cable before M3).
pub fn remove(state: &mut Sash, output: &Output) -> bool {
    let Some(m) = state.windows.monitor_of_output(output) else {
        return false;
    };
    let Some(global) = state.remove_monitor(m) else {
        return false;
    };
    let Some(global) = global else {
        return true;
    };
    state.display_handle.disable_global::<Sash>(global.clone());
    let display = state.display_handle.clone();
    let timer = smithay::reexports::calloop::timer::Timer::from_duration(GLOBAL_LINGER);
    let inserted = state.loop_handle.insert_source(timer, move |_, _, _| {
        display.remove_global::<Sash>(global.clone());
        smithay::reexports::calloop::timer::TimeoutAction::Drop
    });
    if inserted.is_err() {
        tracing::warn!("no timer: the removed output's global stays disabled");
    }
    true
}

/// Sets the output's only mode. Earlier modes are removed so clients see exactly one.
pub fn set_size(output: &Output, size: Size<i32, Physical>) {
    set_mode(
        output,
        Mode {
            size,
            refresh: NOMINAL_REFRESH_MHZ,
        },
    );
}

/// Sets the output's only mode (size and refresh); earlier modes are removed.
pub fn set_mode(output: &Output, mode: Mode) {
    for old in output.modes().into_iter().filter(|old| *old != mode) {
        output.delete_mode(old);
    }
    // The scale and the transform stay as they are (1 and normal when the output is
    // new).
    output.change_current_state(Some(mode), None, None, Some((0, 0).into()));
    output.set_preferred(mode);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_a_single_mode() {
        let output = Output::new(
            "test".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Sash".into(),
                model: "test".into(),
            },
        );
        set_size(&output, (800, 600).into());
        set_size(&output, (1024, 768).into());
        set_size(&output, (1024, 768).into());
        assert_eq!(output.modes().len(), 1);
        assert_eq!(
            output.current_mode().map(|m| m.size),
            Some((1024, 768).into())
        );
        assert_eq!(output.preferred_mode(), output.current_mode());
    }

    fn output() -> Output {
        Output::new(
            "test".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Sash".into(),
                model: "test".into(),
            },
        )
    }

    #[test]
    fn a_new_output_has_scale_one_and_a_mode_change_keeps_the_scale() {
        let o = output();
        set_size(&o, (5120, 1440).into());
        assert!(matches!(o.current_scale(), Scale::Integer(1)));
        assert_eq!(logical_size(&o), (5120, 1440).into());
        set_scale(&o, 1.75);
        set_size(&o, (3440, 1440).into());
        assert_eq!(scale_of(&o), 1.75);
        assert_eq!(logical_size(&o), (1966, 823).into());
        // Clients that know only integer scales are told the ceiling.
        assert_eq!(o.current_scale().integer_scale(), 2);
        set_scale(&o, 2.0);
        assert!(matches!(o.current_scale(), Scale::Integer(2)));
        set_scale(&o, 1.0);
        assert!(matches!(o.current_scale(), Scale::Integer(1)));
    }

    /// The transform turns the upright size, survives a mode change and a scale
    /// change, and only the four offered transforms are taken.
    #[test]
    fn the_transform_turns_the_upright_size_and_survives_mode_changes() {
        let o = output();
        set_size(&o, (5120, 1440).into());
        assert_eq!(transform_of(&o), Transform::Normal);
        set_transform(&o, Transform::_90);
        assert_eq!(mode_size(&o), (5120, 1440).into());
        assert_eq!(physical_size(&o), (1440, 5120).into());
        assert_eq!(logical_size(&o), (1440, 5120).into());
        set_size(&o, (3440, 1440).into());
        set_scale(&o, 1.75);
        assert_eq!(transform_of(&o), Transform::_90, "kept by a mode change");
        assert_eq!(logical_size(&o), (823, 1966).into());
        set_transform(&o, Transform::_180);
        assert_eq!(physical_size(&o), (3440, 1440).into());
        set_transform(&o, Transform::Flipped90);
        assert_eq!(transform_of(&o), Transform::Normal, "mirrored: not offered");
    }

    /// An absolute position on the panel lands in the upright logical output: the
    /// panel's corners go to the turned corners, kept inside.
    #[test]
    fn absolute_positions_are_turned_into_the_upright_output() {
        use crate::layout::Rect;
        let area = Rect::new(0, 0, 600, 800);
        let at = |t, x: f64, y: f64| {
            let p = absolute_to_logical(t, area, (x, y).into());
            (p.x, p.y)
        };
        // The 800 x 600 panel's top-left and bottom-right.
        assert_eq!(at(Transform::_90, 0.0, 0.0), (599.0, 0.0));
        assert_eq!(at(Transform::_90, 800.0, 600.0), (0.0, 799.0));
        assert_eq!(at(Transform::_270, 0.0, 0.0), (0.0, 799.0));
        assert_eq!(at(Transform::_270, 100.0, 50.0), (50.0, 700.0));
        let flat = Rect::new(0, 0, 800, 600);
        let at = |t, x: f64, y: f64| {
            let p = absolute_to_logical(t, flat, (x, y).into());
            (p.x, p.y)
        };
        assert_eq!(at(Transform::Normal, 100.0, 50.0), (100.0, 50.0));
        assert_eq!(at(Transform::_180, 100.0, 50.0), (700.0, 550.0));
        assert_eq!(at(Transform::Normal, 900.0, -5.0), (799.0, 0.0));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_debug_scale_takes_only_the_offered_scales() {
        let with = |v: &'static str| debug_scale(move |_| Some(v.to_string()));
        assert_eq!(debug_scale(|_| None), 1.0);
        for (v, want) in [
            ("1", 1.0),
            ("1.25", 1.25),
            (" 1.5 ", 1.5),
            ("1.75", 1.75),
            ("2", 2.0),
            ("2.0", 2.0),
            ("1.3", 1.0),
            ("3", 1.0),
            ("0", 1.0),
            ("-1.5", 1.0),
            ("NaN", 1.0),
            ("150%", 1.0),
            ("", 1.0),
        ] {
            assert_eq!(with(v), want, "{v:?}");
        }
    }
}
