// SPDX-License-Identifier: Apache-2.0

//! "Update apps by themselves" (owner, 2026-12-23; the setting `software.auto_update`,
//! off at first): sash-shell starts `sash-software --update-closed` about once a day.
//! It has no window and no compositor: it asks flatpak which of the user's apps have an
//! update and which run, updates the ones that do not run, one at a time, and ends. An
//! app that was opened meanwhile is left for the next day. Nothing is said or logged.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    time::{Duration, Instant},
};

use crate::flatpak::{Flatpak, Reply, Request};

/// The argument the shell starts Software with.
pub const FLAG: &str = "--update-closed";
/// An app's update that takes longer than this ends the run (flatpak is stopped).
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// Updates the closed apps with the system's flatpak.
pub fn run() {
    let (tx, woken) = channel();
    let tx = std::sync::Mutex::new(tx);
    let flatpak = Flatpak::system(move || {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(());
        }
    });
    update_closed(&flatpak, &woken, LONGEST);
}

/// Updates every app with an update that is not running; how many were asked for.
pub(crate) fn update_closed(flatpak: &Flatpak, woken: &Receiver<()>, longest: Duration) -> usize {
    let mut asked = 0;
    let Some(updates) = ask(flatpak, woken, Request::Updates, longest, |r| match r {
        Reply::Updates(list) => Some(list),
        _ => None,
    }) else {
        return 0;
    };
    for update in updates {
        // Asked again before each one: an app may have been opened. No answer: no update.
        let running = ask(flatpak, woken, Request::Running, longest, |r| match r {
            Reply::Running(list) => Some(list),
            _ => None,
        });
        let Some(running) = running else { return asked };
        if running.contains(&update.id) {
            continue;
        }
        asked += 1;
        flatpak.send(Request::Update(Some(update.id)));
        if !wait(flatpak, woken, longest, |r| matches!(r, Reply::Done { .. })) {
            flatpak.send(Request::CancelAll);
            wait(flatpak, woken, Duration::from_secs(10), |r| {
                matches!(r, Reply::Done { .. })
            });
            return asked;
        }
    }
    asked
}

/// The answer to `request`; None when flatpak could not say. A query that fails sends
/// no reply, so a second request that always gets one marks its end.
fn ask<T>(
    flatpak: &Flatpak,
    woken: &Receiver<()>,
    request: Request,
    longest: Duration,
    mut take: impl FnMut(Reply) -> Option<T>,
) -> Option<T> {
    flatpak.send(request);
    // Not an app id: answered `PermissionsUnknown` at once, without asking flatpak.
    flatpak.send(Request::Permissions(String::new()));
    let mut found = None;
    wait(flatpak, woken, longest, |reply| {
        if matches!(&reply, Reply::PermissionsUnknown(id) if id.is_empty()) {
            return true;
        }
        if let Some(value) = take(reply) {
            found = Some(value);
        }
        false
    });
    found
}

/// Reads replies until `end` says so; false after `longest` or when the worker is gone.
fn wait(
    flatpak: &Flatpak,
    woken: &Receiver<()>,
    longest: Duration,
    mut end: impl FnMut(Reply) -> bool,
) -> bool {
    let until = Instant::now() + longest;
    loop {
        let mut ended = false;
        for reply in flatpak.replies() {
            ended |= end(reply);
        }
        if ended {
            return true;
        }
        let left = until.saturating_duration_since(Instant::now());
        match woken.recv_timeout(left) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return false,
        }
    }
}
