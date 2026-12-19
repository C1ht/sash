// SPDX-License-Identifier: Apache-2.0

//! wl_output: the single output sash-wm shows its windows on.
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

use smithay::{
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::{Physical, Size, Transform},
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

/// The output's size in physical pixels (its mode), (0, 0) without one.
pub fn physical_size(output: &Output) -> Size<i32, Physical> {
    output
        .current_mode()
        .map_or_else(|| (0, 0).into(), |mode| mode.size)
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
    output.create_global::<Sash>(&state.display_handle);
    set_size(&output, size);
    state.space.map_output(&output, (0, 0));
    state.output = Some(output.clone());
    output
}

/// Creates the output for a real display (DRM): its connector name, physical size in
/// millimetres and its one mode.
pub fn create_physical(state: &mut Sash, name: &str, size_mm: (i32, i32), mode: Mode) -> Output {
    let properties = PhysicalProperties {
        size: size_mm.into(),
        subpixel: Subpixel::Unknown,
        make: "Unknown".into(),
        model: name.into(),
    };
    let output = Output::new(name.into(), properties);
    output.create_global::<Sash>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(Scale::Integer(1)),
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));
    state.output = Some(output.clone());
    output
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
    // The scale stays as it is (1 when the output is new).
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((0, 0).into()),
    );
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
