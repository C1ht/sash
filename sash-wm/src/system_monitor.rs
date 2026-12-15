// SPDX-License-Identifier: Apache-2.0

//! The System monitor's protocol, sash_system_monitor_v1 (owner, 2026-12-15; CLAUDE.md,
//! "System monitor"): sash-wm tells the monitor which apps have windows that stopped
//! answering pings, by process id only.
//!
//! While at least one monitor binding is alive, a timer pings every client that has a
//! mapped toplevel every `PING_EVERY` (xdg_wm_base.ping); a client whose oldest
//! unanswered ping is `SILENT_AFTER` old is not responding. With no binding there is
//! no timer and nothing is pinged. A silent client is never disconnected (Smithay's
//! `ShellClient::unresponsive` would kill it; it is never called). Titles and app ids
//! are never looked at here; nothing per client is logged.

use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use smithay::{
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            backend::ClientId,
        },
    },
    utils::SERIAL_COUNTER,
    wayland::shell::xdg::ShellClient,
};

use crate::{
    clients::ClientState,
    sash_protocols::system_monitor::sash_system_monitor_v1::{self, SashSystemMonitorV1},
    state::Sash,
    trust::Role,
};

/// How often clients with windows are pinged while the monitor is bound.
pub const PING_EVERY: Duration = Duration::from_secs(2);
/// An unanswered ping this old makes its client "not responding".
pub const SILENT_AFTER: Duration = Duration::from_secs(5);

/// One client's ping state.
#[derive(Clone, Copy, Debug)]
struct Entry {
    pid: u32,
    /// When the ping still unanswered was sent.
    asked: Option<Instant>,
    /// Sent as not responding (and not yet as responding again).
    reported: bool,
}

/// The judging, with no Wayland types: keys are clients, time is passed in.
#[derive(Debug)]
pub struct Judge<K> {
    clients: HashMap<K, Entry>,
}

impl<K> Default for Judge<K> {
    fn default() -> Self {
        Self {
            clients: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> Judge<K> {
    /// A ping was sent to `key` at `now` (no ping of it was pending).
    pub fn pinged(&mut self, key: K, pid: u32, now: Instant) {
        let entry = self.clients.entry(key).or_insert(Entry {
            pid,
            asked: None,
            reported: false,
        });
        entry.pid = pid;
        if entry.asked.is_none() {
            entry.asked = Some(now);
        }
    }

    /// `key` answered: the pid to send as responding again, if it had been reported.
    pub fn ponged(&mut self, key: &K) -> Option<u32> {
        let entry = self.clients.get_mut(key)?;
        entry.asked = None;
        std::mem::take(&mut entry.reported).then_some(entry.pid)
    }

    /// Keeps only the clients in `present` (those with a mapped window): the pids of
    /// the reported ones that went, to send as responding.
    pub fn keep(&mut self, present: impl Fn(&K) -> bool) -> Vec<u32> {
        let mut gone = Vec::new();
        self.clients.retain(|k, e| {
            let keep = present(k);
            if !keep && e.reported {
                gone.push(e.pid);
            }
            keep
        });
        gone
    }

    /// The clients newly judged silent at `now` (pid and how long), now reported.
    pub fn judge(&mut self, now: Instant) -> Vec<(u32, Duration)> {
        let mut out = Vec::new();
        for e in self.clients.values_mut() {
            if let Some(asked) = e.asked {
                let silent = now.saturating_duration_since(asked);
                if silent >= SILENT_AFTER && !e.reported {
                    e.reported = true;
                    out.push((e.pid, silent));
                }
            }
        }
        out
    }

    /// Every client reported silent now, with how long (a new binding gets them).
    pub fn silent(&self, now: Instant) -> Vec<(u32, Duration)> {
        self.clients
            .values()
            .filter(|e| e.reported)
            .filter_map(|e| Some((e.pid, now.saturating_duration_since(e.asked?))))
            .collect()
    }

    /// Forgets everything (the last binding went).
    pub fn clear(&mut self) {
        self.clients.clear();
    }
}

/// The monitor's bindings and the ping state.
#[derive(Default)]
pub struct Monitor {
    bindings: Vec<SashSystemMonitorV1>,
    judge: Judge<ClientId>,
    /// The ping timer is in the event loop.
    armed: bool,
}

impl Monitor {
    fn live(&mut self) -> bool {
        self.bindings.retain(|b| b.is_alive());
        !self.bindings.is_empty()
    }

    /// Whether the ping timer runs (tests).
    #[cfg(test)]
    pub fn armed(&self) -> bool {
        self.armed
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashSystemMonitorV1, ()>(1, ());
}

fn ms(d: Duration) -> u32 {
    u32::try_from(d.as_millis()).unwrap_or(u32::MAX)
}

impl Sash {
    /// The process id of `client`: a privileged client's from its spawn (a socket
    /// pair's credentials would be sash-wm's own), else the socket's credentials.
    /// None when unknown, zero, or sash-wm itself.
    fn pid_of(&self, client: &Client) -> Option<u32> {
        let pid = match client
            .get_data::<ClientState>()
            .and_then(|s| s.privileged.as_ref())
        {
            Some(p) => p.pid,
            None => u32::try_from(client.get_credentials(&self.display_handle).ok()?.pid).ok()?,
        };
        // Tests run their clients in sash-wm's own process: there its pid is theirs.
        let own = !cfg!(test) && pid == std::process::id();
        (pid > 0 && !own).then_some(pid)
    }

    /// Pings every client with a mapped window and judges the silent ones (the timer;
    /// tests call it with a made-up `now`). Does nothing with no monitor bound.
    pub fn system_monitor_tick(&mut self, now: Instant) {
        if !self.system_monitor.live() {
            self.system_monitor.judge.clear();
            return;
        }
        let mut seen: Vec<(ClientId, Client, ShellClient)> = Vec::new();
        for m in self.windows.all() {
            if !m.mapped {
                continue;
            }
            let Some(toplevel) = m.window.toplevel() else {
                continue;
            };
            let Some(client) = toplevel.wl_surface().client() else {
                continue;
            };
            let id = client.id();
            if seen.iter().any(|(c, _, _)| *c == id) {
                continue;
            }
            seen.push((id, client, toplevel.client()));
        }
        for (id, client, shell) in &seen {
            let Some(pid) = self.pid_of(client) else {
                continue;
            };
            // Already pending: still silent, the first ping's time stands.
            if shell.send_ping(SERIAL_COUNTER.next_serial()).is_ok() {
                self.system_monitor.judge.pinged(id.clone(), pid, now);
            }
        }
        let gone = self
            .system_monitor
            .judge
            .keep(|k| seen.iter().any(|(c, _, _)| c == k));
        let silent = self.system_monitor.judge.judge(now);
        tracing::debug!(
            clients = seen.len(),
            silent = silent.len(),
            "system monitor ping"
        );
        for b in &self.system_monitor.bindings {
            for pid in &gone {
                b.responding(*pid);
            }
            for (pid, d) in &silent {
                b.not_responding(*pid, ms(*d));
            }
        }
    }

    /// A client answered its ping (xdg_wm_base.pong with the right serial).
    pub fn system_monitor_pong(&mut self, shell: &ShellClient) {
        let client = self.windows.all().find_map(|m| {
            let t = m.window.toplevel()?;
            (t.client() == *shell)
                .then(|| t.wl_surface().client())
                .flatten()
        });
        let Some(client) = client else {
            return;
        };
        if let Some(pid) = self.system_monitor.judge.ponged(&client.id()) {
            for b in &self.system_monitor.bindings {
                b.responding(pid);
            }
        }
    }

    /// Arms the ping timer (a monitor bound); it drops itself once no binding is left.
    fn arm_system_monitor(&mut self) {
        if self.system_monitor.armed {
            return;
        }
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(PING_EVERY), |_, _, server| {
                    let state = &mut server.state;
                    state.system_monitor_tick(Instant::now());
                    if state.system_monitor.live() {
                        TimeoutAction::ToDuration(PING_EVERY)
                    } else {
                        state.system_monitor.armed = false;
                        TimeoutAction::Drop
                    }
                });
        match inserted {
            Ok(_) => self.system_monitor.armed = true,
            Err(err) => tracing::warn!(%err, "no ping timer for the System monitor"),
        }
    }
}

impl GlobalDispatch<SashSystemMonitorV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashSystemMonitorV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        for (pid, d) in state.system_monitor.judge.silent(Instant::now()) {
            bound.not_responding(pid, ms(d));
        }
        state.system_monitor.bindings.push(bound);
        state.arm_system_monitor();
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::role_of(&client) == Some(Role::SystemMonitor)
    }
}

impl Dispatch<SashSystemMonitorV1, ()> for Sash {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &SashSystemMonitorV1,
        request: sash_system_monitor_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            sash_system_monitor_v1::Request::Destroy => {}
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &SashSystemMonitorV1, _: &()) {
        state.system_monitor.bindings.retain(|b| b != resource);
        if state.system_monitor.bindings.is_empty() {
            state.system_monitor.judge.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_silent_only_after_the_threshold_and_once() {
        let t0 = Instant::now();
        let mut j = Judge::<u8>::default();
        j.pinged(1, 42, t0);
        assert!(
            j.judge(t0 + SILENT_AFTER - Duration::from_millis(1))
                .is_empty()
        );
        // A second ping while one is pending keeps the first time.
        j.pinged(1, 42, t0 + Duration::from_secs(2));
        assert_eq!(j.judge(t0 + SILENT_AFTER), vec![(42, SILENT_AFTER)]);
        assert!(j.judge(t0 + Duration::from_secs(9)).is_empty(), "once");
        assert_eq!(j.silent(t0 + Duration::from_secs(9)).len(), 1);
        assert_eq!(j.ponged(&1), Some(42));
        assert_eq!(j.ponged(&1), None, "only once");
        assert!(j.silent(t0 + Duration::from_secs(9)).is_empty());
    }

    #[test]
    fn an_answering_client_is_never_reported_and_a_gone_one_responds() {
        let t0 = Instant::now();
        let mut j = Judge::<u8>::default();
        for s in 0..10 {
            let now = t0 + Duration::from_secs(s * 2);
            j.pinged(1, 7, now);
            j.pinged(2, 8, now);
            assert!(j.judge(now).iter().all(|(pid, _)| *pid == 8));
            assert_eq!(j.ponged(&1), None);
        }
        assert_eq!(j.keep(|k| *k == 1), vec![8], "the silent one went");
        assert!(
            j.keep(|_| false).is_empty(),
            "the answering one was never reported"
        );
    }
}
