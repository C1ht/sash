// SPDX-License-Identifier: Apache-2.0

//! What Files says while nobody looks at it (docs/design.md, "FILES"): work that goes on
//! when the window is closed or behind another one is a notification with its bar and
//! Cancel, which says when it is done. Through the session's notification server (zbus,
//! on threads of its own); the bus is reached only once there is something to say. Of
//! names only an archive's, what came out of it and its folder's are in it (docs/design.md,
//! "FILES", "Archives"): client text, never logged; zbus errors are never printed.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    time::Duration,
};

use zbus::{blocking::Connection, zvariant::Value};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The action the server draws as the bar's cross.
const CANCEL: &str = "cancel";
const SHOW: &str = "show";
const MANAGER: &str = "org.freedesktop.FileManager1";
const MANAGER_PATH: &str = "/org/freedesktop/FileManager1";
/// How long Files without a window waits for "Show in Files" to be pressed.
const BUTTON_FOR: Duration = Duration::from_secs(600);
/// Tells when that button is done with (`wait_for_button`).
static BUTTON: Mutex<Option<Receiver<()>>> = Mutex::new(None);
/// A server that does not answer is given up on.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long Files waits for its last word when it quits.
const LAST_WORD: Duration = Duration::from_secs(2);

/// Something to say; each replaces the one before.
#[derive(Clone, PartialEq, Eq)]
pub enum Say {
    /// "Copying 38 items", "16 of 38", how far (0 to 100).
    Work {
        text: String,
        count: String,
        percent: i32,
    },
    /// "Copied 38 items", or what went wrong; `made`: what "Show in Files" shows.
    Done { text: String, made: Option<PathBuf> },
    /// The window says it itself again.
    Nothing,
}

/// Its words may hold a name: Debug never shows them.
impl std::fmt::Debug for Say {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Say::Work { .. } => "Work",
            Say::Done { .. } => "Done",
            Say::Nothing => "Nothing",
        })
    }
}

/// The notification that shows now (0: none), and what its button shows.
#[derive(Clone, Default)]
struct Shown {
    id: u32,
    made: Option<PathBuf>,
}

/// Where it is said: the session's notifications, or a list in tests.
pub trait Board {
    fn say(&mut self, say: Say);
    /// Files quits: waits (not long) until the last word is out.
    fn finish(&mut self) {}
}

/// The session's notification server.
pub struct Bus {
    say: Option<Sender<Say>>,
    ended: Receiver<()>,
    /// The last word had a button, and when that is done with.
    button: bool,
    gone: Option<Receiver<()>>,
}

impl Bus {
    /// `cancel` is called (on another thread) when Cancel is pressed. None when no
    /// thread could be started.
    pub fn start(cancel: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let connect = || {
            zbus::blocking::connection::Builder::session()
                .and_then(|b| b.method_timeout(TIMEOUT).build())
                .ok()
        };
        Self::over(connect, Some(NAME), cancel)
    }

    /// Over the connection `connect` makes; `to` is None in a test's socket pair.
    fn over(
        connect: impl Fn() -> Option<Connection> + Send + 'static,
        to: Option<&'static str>,
        cancel: impl Fn() + Send + Sync + 'static,
    ) -> Option<Self> {
        let (say, said) = channel();
        let (end, ended) = channel();
        let (went, gone) = channel();
        std::thread::Builder::new()
            .name("files-notices".into())
            .spawn(move || {
                run(&said, connect, to, Arc::new(cancel), &went);
                let _ = end.send(());
            })
            .ok()?;
        Some(Self {
            say: Some(say),
            ended,
            button: false,
            gone: Some(gone),
        })
    }
}

impl Board for Bus {
    fn say(&mut self, say: Say) {
        self.button = matches!(say, Say::Done { made: Some(_), .. });
        if let Some(to) = &self.say {
            let _ = to.send(say);
        }
    }

    fn finish(&mut self) {
        if self.say.take().is_some() {
            let _ = self.ended.recv_timeout(LAST_WORD);
            if self.button
                && let Ok(mut button) = BUTTON.lock()
            {
                *button = self.gone.take();
            }
        }
    }
}

fn run(
    said: &Receiver<Say>,
    connect: impl Fn() -> Option<Connection>,
    to: Option<&'static str>,
    cancel: Arc<dyn Fn() + Send + Sync>,
    gone: &Sender<()>,
) {
    let mut bus: Option<Connection> = None;
    let now = Arc::new(Mutex::new(Shown::default()));
    // Of work (what is done stays, and is not replaced).
    let mut going = 0;
    while let Ok(mut say) = said.recv() {
        // Only the newest matters.
        while let Ok(newer) = said.try_recv() {
            say = newer;
        }
        if say == Say::Nothing && going == 0 {
            continue;
        }
        if bus.is_none() {
            bus = connect();
            if let Some(bus) = &bus {
                listen(bus, to, now.clone(), cancel.clone(), gone.clone());
            }
        }
        let Some(bus) = &bus else {
            continue;
        };
        match say {
            Say::Nothing => {
                let _ = bus.call_method(to, PATH, Some(NAME), "CloseNotification", &going);
                going = 0;
                *lock(&now) = Shown::default();
            }
            Say::Work {
                text,
                count,
                percent,
            } => {
                let hints = HashMap::from([
                    ("desktop-entry", Value::from("sash-files")),
                    ("value", Value::from(percent)),
                    ("suppress-sound", Value::from(true)),
                ]);
                let new = notify(bus, to, going, &text, &count, &[CANCEL, "Cancel"], hints);
                going = new.unwrap_or(0);
                *lock(&now) = Shown {
                    id: going,
                    made: None,
                };
            }
            Say::Done { text, made } => {
                let hints = HashMap::from([("desktop-entry", Value::from("sash-files"))]);
                let folder = made.as_deref().and_then(Path::parent);
                let body = match folder.and_then(Path::file_name) {
                    Some(f) => format!("In {}", plain(&f.to_string_lossy())),
                    None => String::new(),
                };
                let show = [SHOW, "Show in Files"];
                let actions = if made.is_some() { &show[..] } else { &[] };
                let new = notify(bus, to, going, &text, &body, actions, hints);
                going = 0;
                *lock(&now) = Shown {
                    id: new.unwrap_or(0),
                    made,
                };
            }
        }
    }
}

fn notify(
    bus: &Connection,
    to: Option<&'static str>,
    replaces: u32,
    summary: &str,
    body: &str,
    actions: &[&str],
    hints: HashMap<&str, Value<'_>>,
) -> Option<u32> {
    let body = (
        "Files",
        replaces,
        "sash-files",
        summary,
        body,
        actions,
        hints,
        -1i32,
    );
    bus.call_method(to, PATH, Some(NAME), "Notify", &body)
        .ok()?
        .body()
        .deserialize()
        .ok()
}

/// The notification that shows: Cancel calls `cancel`, "Show in Files" shows what was
/// made; another app's never are ours. `gone` hears when its button is done with.
fn listen(
    bus: &Connection,
    to: Option<&'static str>,
    shown: Arc<Mutex<Shown>>,
    cancel: Arc<dyn Fn() + Send + Sync>,
    gone: Sender<()>,
) {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NAME)
        .and_then(|r| match to {
            Some(to) => r.sender(to),
            None => Ok(r),
        });
    let Ok(rule) = rule.map(|r| r.build()) else {
        return;
    };
    let Ok(messages) = zbus::blocking::MessageIterator::for_match_rule(rule, bus, Some(8)) else {
        return;
    };
    let bus = bus.clone();
    let _ = std::thread::Builder::new()
        .name("files-cancel".into())
        .spawn(move || {
            // Comes just before the action: the right to bring a window forward.
            let mut token = String::new();
            for message in messages.flatten() {
                let header = message.header();
                let member = header.member().map(|m| m.as_str().to_owned());
                let body = message.body();
                let now = lock(&shown).clone();
                match member.as_deref() {
                    Some("ActivationToken") => {
                        if let Ok((id, t)) = body.deserialize::<(u32, String)>()
                            && id == now.id
                        {
                            token = t;
                        }
                    }
                    Some("ActionInvoked") => {
                        let Ok((id, key)) = body.deserialize::<(u32, String)>() else {
                            continue;
                        };
                        if id == 0 || id != now.id {
                            continue;
                        }
                        match (key.as_str(), &now.made) {
                            (CANCEL, None) => cancel(),
                            (SHOW, Some(made)) => {
                                show(&bus, to, made, &std::mem::take(&mut token));
                                let _ = gone.send(());
                            }
                            _ => {}
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, _)) = body.deserialize::<(u32, u32)>()
                            && id != 0
                            && id == now.id
                            && now.made.is_some()
                        {
                            let _ = gone.send(());
                        }
                    }
                    _ => {}
                }
            }
        });
}

/// Asks whoever shows folders in this session (Sash's shell: Files) to show `made`.
fn show(bus: &Connection, to: Option<&'static str>, made: &Path, token: &str) {
    let list = crate::uri::uri_list(&[made.to_path_buf()]);
    let uris = String::from_utf8_lossy(&list);
    let uris: Vec<&str> = uris.lines().map(str::trim).collect();
    let _ = bus.call_method(
        to.map(|_| MANAGER),
        MANAGER_PATH,
        Some(MANAGER),
        "ShowItems",
        &(uris, token),
    );
}

/// After the window is closed and the work is done: waits until "Show in Files" is
/// pressed or its notification goes (main.rs calls it last, with no window and no
/// connection to the compositor left). Returns at once when there is no such button.
pub fn wait_for_button() {
    let gone = BUTTON.lock().ok().and_then(|mut b| b.take());
    if let Some(gone) = gone {
        let _ = gone.recv_timeout(BUTTON_FOR);
    }
}

fn lock(shown: &Mutex<Shown>) -> std::sync::MutexGuard<'_, Shown> {
    shown.lock().unwrap_or_else(|e| e.into_inner())
}

/// A folder's name as a notification's body shows it (its markup is not ours).
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    /// A stand-in server: notes down what it is asked.
    struct Server(Log);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            app: String,
            replaces: u32,
            _icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, zbus::zvariant::OwnedValue>,
            _expire: i32,
        ) -> u32 {
            let value = hints.get("value").and_then(|v| i32::try_from(v).ok());
            let line = format!("{app} {replaces} {summary}|{body}|{actions:?}|{value:?}");
            self.0.lock().unwrap().push(line);
            7
        }

        fn close_notification(&self, id: u32) {
            self.0.lock().unwrap().push(format!("close {id}"));
        }
    }

    /// A stand-in for who shows folders.
    struct Manager(Log);

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl Manager {
        fn show_items(&self, uris: Vec<String>, id: String) {
            self.0.lock().unwrap().push(format!("show {uris:?} {id}"));
        }
    }

    /// The button on what came out of an archive: pressed after the window is closed, it
    /// shows it with the click's token, and Files stops waiting.
    #[test]
    fn what_was_made_is_shown_after_the_window_is_gone() {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let log = Log::default();
        let l = log.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(PATH, Server(l.clone()))
                .unwrap()
                .serve_at(MANAGER_PATH, Manager(l))
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build()
            .unwrap();
        let server = server.join().unwrap();
        let mut board = Bus::over(move || Some(client.clone()), None, || {}).unwrap();
        board.say(Say::Done {
            text: "Extracted a & b.zip".into(),
            made: Some("/home/alex/R&D <1>/a b".into()),
        });
        board.finish();
        let waiting = std::thread::spawn(wait_for_button);
        let emit = |member: &str, id: u32, word: &str| {
            let body = (id, word);
            server
                .emit_signal(None::<&str>, PATH, NAME, member, &body)
                .unwrap();
        };
        emit("ActivationToken", 3, "not ours");
        emit("ActionInvoked", 3, SHOW);
        emit("ActionInvoked", 7, "other");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        emit("ActivationToken", 7, "token-1");
        emit("ActionInvoked", 7, SHOW);
        waiting.join().unwrap();
        assert_eq!(
            log.lock().unwrap()[..],
            [
                r#"Files 0 Extracted a & b.zip|In R&amp;D &lt;1&gt;|["show", "Show in Files"]|None"#,
                r#"show ["file:///home/alex/R%26D%20%3C1%3E/a%20b"] token-1"#,
            ]
        );
        // With nothing to press it does not wait.
        wait_for_button();
    }

    #[test]
    fn work_is_said_replaced_cancelled_and_done() {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let log = Log::default();
        let l = log.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at(PATH, Server(l))
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build()
            .unwrap();
        let server = server.join().unwrap();
        let (pressed, cancelled) = channel();
        let mut board = Bus::over(
            move || Some(client.clone()),
            None,
            move || {
                let _ = pressed.send(());
            },
        )
        .unwrap();
        let wait = |n: usize| {
            for _ in 0..500 {
                if log.lock().unwrap().len() >= n {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the stand-in was not asked");
        };
        // Nothing shows: nothing to take away.
        board.say(Say::Nothing);
        let work = |percent| Say::Work {
            text: "Copying 38 items".into(),
            count: "16 of 38".into(),
            percent,
        };
        board.say(work(42));
        wait(1);
        board.say(work(50));
        wait(2);
        // Cancel on another notification is not ours; on this one it is.
        for (id, key) in [(3u32, CANCEL), (7, "other"), (7, CANCEL)] {
            server
                .emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key))
                .unwrap();
        }
        cancelled.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(cancelled.try_recv().is_err());
        board.say(Say::Done {
            text: "Copied 38 items".into(),
            made: None,
        });
        board.finish();
        let log = log.lock().unwrap();
        assert_eq!(
            *log,
            [
                r#"Files 0 Copying 38 items|16 of 38|["cancel", "Cancel"]|Some(42)"#,
                r#"Files 7 Copying 38 items|16 of 38|["cancel", "Cancel"]|Some(50)"#,
                "Files 7 Copied 38 items||[]|None",
            ]
        );
    }
}
