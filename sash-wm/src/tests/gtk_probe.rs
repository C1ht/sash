// SPDX-License-Identifier: Apache-2.0

//! The GTK theme probe's compositor (docs/gtk-theme-investigation.md, step 1): the
//! headless harness serves real GTK windows started by tools/gtk-theme/run-probe.sh
//! (nothing on any display), until the script creates the stop file. Then it prints how
//! each window is decorated and writes every window's buffers as PNGs to
//! SASH_GTK_PROBE_OUT (look at each before keeping any).

use std::{path::PathBuf, time::Duration};

use super::{
    harness::Harness,
    real_clients::{pixels, write_png},
};
use crate::layout::{WindowId, gaps::Gaps};

#[test]
#[ignore = "run by tools/gtk-theme/run-probe.sh with real GTK clients"]
fn gtk_probe() {
    let out = PathBuf::from(std::env::var("SASH_GTK_PROBE_OUT").expect("SASH_GTK_PROBE_OUT"));
    let stop = out.join("stop");
    let mut h = Harness::new();
    h.server.state.windows.layout.set_gaps(Gaps::DEFAULT);
    h.server.state.windows.layout.set_radius(13);
    h.server.state.set_layout_area((1600, 900).into());
    h.timeout = Duration::from_secs(300);
    std::fs::write(
        out.join("socket"),
        h.server.socket_name.to_string_lossy().as_bytes(),
    )
    .unwrap();
    // A file "focus" holding a window id: that window takes the keyboard (to draw a
    // focused bar).
    let focus = out.join("focus");
    h.run_until("the stop file", |h| {
        if let Some(id) = std::fs::read_to_string(&focus)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            let _ = std::fs::remove_file(&focus);
            h.server.state.focus_window(WindowId(id));
        }
        stop.exists()
    });
    let ids: Vec<u64> = h
        .server
        .state
        .windows
        .all()
        .filter(|m| m.mapped)
        .map(|m| m.id.0)
        .collect();
    for id in ids {
        let managed = h.server.state.windows.by_id(WindowId(id)).unwrap();
        let layout = h
            .server
            .state
            .windows
            .layout
            .layout_of(WindowId(id))
            .unwrap();
        let decoration = layout.decoration(WindowId(id));
        println!(
            "window {id}: server_side {} integrated {} bar {} rounded {}",
            managed.server_side,
            managed.integrated,
            decoration.bar,
            layout.shape(WindowId(id), 1.0).is_some(),
        );
        for (i, w, hh, rgb) in pixels(&h, id) {
            let path = out.join(format!("window-{id}-surface-{i}.png"));
            write_png(&path, w, hh, &rgb);
            println!("window {id} surface {i}: {w}x{hh} -> {}", path.display());
        }
    }
}
