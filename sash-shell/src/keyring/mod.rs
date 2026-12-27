// SPDX-License-Identifier: Apache-2.0

//! The keyring's dialog, the bus side (owner, 2026-12-22;
//! docs/secret-service-investigation.md, option a, step K1). The Secret Service that is
//! installed (oo7, gnome-keyring) keeps the passwords; when it needs one typed (to
//! open a keyring, or for a new one) it asks the desktop through
//! `org.gnome.keyring.SystemPrompter`, which Sash serves here.
//!
//! How it goes: the service calls BeginPrompting with the path of its callback; Sash
//! calls the callback's PromptReady when it is that callback's turn; the service calls
//! PerformPrompt with the words to show; Sash calls PromptReady with the answer, as
//! often as the service asks again (a wrong password); StopPrompting ends it, and Sash
//! calls PromptDone.
//!
//! - Only the connection that owns `org.freedesktop.secrets` may ask: any other caller
//!   gets AccessDenied, so no other program can show a password dialog that looks like
//!   Sash's. (pinentry-gnome3 and gcr's ssh-agent use the same name: refused, a known
//!   limit.)
//! - One question at a time, the others wait in order; at most [`MAX_SESSIONS`].
//! - The password goes out encrypted (exchange.rs) and is overwritten after.
//! - For the login keyring the words are Sash's own, plainer than the service's: one to choose
//!   a password when there is certainly no keyring yet (look.rs), one to open it. For any
//!   other question they are the service's.
//! - Everything shown is client text (a keyring's name comes from an app): never
//!   logged or recorded, no Debug output.
//! - The name is asked for without replacing another owner; held by another program,
//!   Sash waits in the bus's queue. Only sash-shell's main connects to the session bus
//!   ([`Keyring::session`]); tests use a private bus.

pub mod dialog;
pub mod exchange;
pub mod login;
pub mod look;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use sash_text::ClientText;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::polkit::Secret;
use exchange::{Exchange, Shared as SharedKey};

/// The shell's wake reason for this service.
pub const KEYRING_WAKE: u64 = 49;
pub const NAME: &str = "org.gnome.keyring.SystemPrompter";
pub const PATH: &str = "/org/gnome/keyring/Prompter";
pub const INTERFACE: &str = "org.gnome.keyring.internal.Prompter";
pub const CALLBACK: &str = "org.gnome.keyring.internal.Prompter.Callback";
/// Who may ask: the owner of this name.
pub const SERVICE: &str = "org.freedesktop.secrets";
/// Callbacks begun and not stopped, the shown one included.
pub const MAX_SESSIONS: usize = 8;
/// Properties read from one PerformPrompt.
const MAX_PROPERTIES: usize = 32;
/// How long the service may take over an answer (opening a keyring is slow on
/// purpose): the bus's usual limit.
const TIMEOUT: Duration = Duration::from_secs(25);

/// How long the service may take to say what its login keyring is like, before it is asked
/// for its question.
const LOOK_WAIT: Duration = Duration::from_secs(1);

/// What the login's opening of the keyring (login.rs) and the dialog tell each other.
#[derive(Default)]
pub struct Opening {
    locked: AtomicBool,
    asking: AtomicBool,
}

impl Opening {
    /// Whether the session is locked, as the shell last said.
    pub fn session_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    fn ask(&self, on: bool) {
        self.asking.store(on, Ordering::Relaxed);
    }

    /// Whether Sash itself has asked for the login keyring now.
    fn asking(&self) -> bool {
        self.asking.load(Ordering::Relaxed)
    }
}

/// What a question for a password is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum About {
    /// The login keyring, which is not made yet.
    Unmade,
    /// The login keyring.
    Login,
    /// Something else, or not known.
    #[default]
    Other,
}

/// What is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A password that exists.
    Password,
    /// A new password (typed twice).
    NewPassword,
    /// Yes or no.
    Confirm,
}

/// One question, in the service's words. No Debug output.
#[derive(Clone)]
pub struct Ask {
    /// A new number for every question.
    pub id: u64,
    pub kind: Kind,
    pub title: ClientText,
    pub message: ClientText,
    pub description: ClientText,
    /// What went wrong the last time.
    pub warning: ClientText,
    /// An extra choice (its words, and whether it is on).
    pub choice: Option<(ClientText, bool)>,
    pub go: Option<ClientText>,
    pub cancel: Option<ClientText>,
}

/// The user's answer.
pub enum Answer {
    Password { secret: Secret, choice: bool },
    Yes { choice: bool },
    No,
}

/// The question on the screen.
#[derive(Clone)]
pub struct Shown {
    pub ask: Ask,
    /// Answered; the service has not said what comes next.
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Serving,
    /// Another program holds the name; Sash takes it when that program lets it go.
    Queued,
    NoBus,
}

/// A callback: who called, and its object.
type Key = (String, OwnedObjectPath);

struct Session {
    key: Key,
    exchange: Option<Arc<Exchange>>,
    shared: Option<Arc<SharedKey>>,
    /// The service's words so far: a PerformPrompt sends only what changed.
    words: HashMap<String, Word>,
    /// PerformPrompt may be called.
    ready: bool,
    about: About,
    shown: Option<Shown>,
}

#[derive(Clone)]
enum Word {
    Text(ClientText),
    Flag(bool),
}

#[derive(Default)]
struct State {
    /// The first is the one whose turn it is.
    sessions: Vec<Session>,
    last_id: u64,
}

impl State {
    fn find(&mut self, key: &Key) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.key == *key)
    }
}

/// Work for the thread that calls the service back.
enum Job {
    /// It is this callback's turn.
    Start(Key),
    Answer(Key, Answer),
    Done(Key),
}

type Wake = Box<dyn Fn() + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    jobs: Sender<Job>,
    wake: Mutex<Option<Wake>>,
    opening: Arc<Opening>,
}

impl Shared {
    fn new() -> (Arc<Self>, Receiver<Job>) {
        let (jobs, rx) = mpsc::channel();
        let shared = Arc::new(Self {
            state: Mutex::default(),
            jobs,
            wake: Mutex::default(),
            opening: Arc::default(),
        });
        (shared, rx)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake(&self) {
        if let Some(wake) = &*self.wake.lock().unwrap_or_else(|e| e.into_inner()) {
            wake();
        }
    }

    fn begin(&self, key: Key) -> zbus::fdo::Result<()> {
        let mut state = self.state();
        if state.find(&key).is_some() {
            return Err(zbus::fdo::Error::Failed("already begun".into()));
        }
        if state.sessions.len() >= MAX_SESSIONS {
            return Err(zbus::fdo::Error::LimitsExceeded("too many waiting".into()));
        }
        state.sessions.push(Session {
            key: key.clone(),
            exchange: None,
            shared: None,
            words: HashMap::new(),
            ready: false,
            about: About::Other,
            shown: None,
        });
        if state.sessions.len() == 1 {
            let _ = self.jobs.send(Job::Start(key));
        }
        Ok(())
    }

    fn perform(
        &self,
        key: &Key,
        kind: &str,
        properties: HashMap<String, OwnedValue>,
        text: &str,
    ) -> zbus::fdo::Result<()> {
        let exchange = {
            let mut state = self.state();
            match state.find(key) {
                Some(s) if s.ready => s.exchange.clone(),
                _ => None,
            }
        }
        .ok_or_else(|| zbus::fdo::Error::Failed("not ready for this callback".into()))?;
        let confirm = match kind {
            "password" => false,
            "confirm" => true,
            _ => return Err(zbus::fdo::Error::InvalidArgs("unknown type".into())),
        };
        // Some milliseconds of arithmetic, so not while the UI thread could wait.
        let shared = exchange
            .receive(text)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("invalid exchange".into()))?;
        let mut state = self.state();
        let id = state.last_id + 1;
        let session = state
            .find(key)
            .filter(|s| s.ready)
            .ok_or_else(|| zbus::fdo::Error::Failed("not ready for this callback".into()))?;
        for (name, value) in properties.into_iter().take(MAX_PROPERTIES) {
            if let Some(word) = word(&value) {
                session.words.insert(name, word);
            }
        }
        session.shared = Some(Arc::new(shared));
        session.ready = false;
        session.shown = Some(Shown {
            ask: ask(id, confirm, &session.words, session.about),
            busy: false,
        });
        state.last_id = id;
        drop(state);
        self.wake();
        Ok(())
    }

    /// Forgets a callback; the next one gets its turn.
    fn remove(&self, key: &Key, tell: bool) {
        let mut state = self.state();
        let Some(at) = state.sessions.iter().position(|s| s.key == *key) else {
            return;
        };
        state.sessions.remove(at);
        if tell {
            let _ = self.jobs.send(Job::Done(key.clone()));
        }
        if at == 0
            && let Some(next) = state.sessions.first()
        {
            let _ = self.jobs.send(Job::Start(next.key.clone()));
        }
        drop(state);
        self.wake();
    }

    /// The Secret Service has a new owner (or none): the old one's questions go.
    fn owner_changed(&self, owner: &str) {
        let gone: Vec<Key> = self
            .state()
            .sessions
            .iter()
            .filter(|s| s.key.0 != owner)
            .map(|s| s.key.clone())
            .collect();
        for key in gone {
            self.remove(&key, false);
        }
    }

    fn answer(&self, id: u64, answer: Answer) {
        let mut state = self.state();
        let Some(session) = state.sessions.first_mut() else {
            return;
        };
        let Some(shown) = session.shown.as_mut().filter(|s| s.ask.id == id) else {
            return;
        };
        let key = session.key.clone();
        if shown.busy {
            // Only Cancel, when the service does not come back: it is let go.
            if matches!(answer, Answer::No) {
                drop(state);
                self.remove(&key, true);
            }
            return;
        }
        if matches!(answer, Answer::No) {
            session.shown = None;
        } else {
            shown.busy = true;
        }
        let _ = self.jobs.send(Job::Answer(key, answer));
    }
}

/// A property's value, through the extra variants both services wrap it in.
fn word(value: &OwnedValue) -> Option<Word> {
    let mut value: &Value<'_> = value;
    for _ in 0..3 {
        match value {
            Value::Value(inner) => value = inner,
            _ => break,
        }
    }
    match value {
        Value::Str(s) => Some(Word::Text(ClientText::from(s.as_str()))),
        Value::Bool(b) => Some(Word::Flag(*b)),
        _ => None,
    }
}

fn ask(id: u64, confirm: bool, words: &HashMap<String, Word>, about: About) -> Ask {
    let text = |name: &str| match words.get(name) {
        Some(Word::Text(t)) => t.clone(),
        _ => ClientText::default(),
    };
    let flag = |name: &str| matches!(words.get(name), Some(Word::Flag(true)));
    let some = |name: &str| Some(text(name)).filter(|t| !t.is_empty());
    let ask = Ask {
        id,
        kind: match (confirm, flag("password-new")) {
            (true, _) => Kind::Confirm,
            (false, true) => Kind::NewPassword,
            (false, false) => Kind::Password,
        },
        title: text("title"),
        message: text("message"),
        description: text("description"),
        warning: text("warning"),
        choice: some("choice-label").map(|t| (t, flag("choice-chosen"))),
        go: some("continue-label"),
        cancel: some("cancel-label"),
    };
    match about {
        About::Unmade => in_own_words(ask, true),
        About::Login => in_own_words(ask, false),
        About::Other => ask,
    }
}

/// A question for the login keyring's password in words of Sash's own (PROPOSAL).
pub fn in_own_words(mut ask: Ask, unmade: bool) -> Ask {
    if ask.kind != Kind::Password {
        return ask;
    }
    // A password the service did not take belongs to a keyring that is there after all.
    let (title, message, description, go) = if unmade && ask.warning.is_empty() {
        ask.kind = Kind::NewPassword;
        (
            "Choose a password for your keyring",
            "Your keyring keeps the passwords your apps save. This password protects them.",
            "You may be asked for it when you log in. Pick one you will remember: without it, \
             what is saved cannot be opened.",
            "Create",
        )
    } else {
        (
            "Unlock your keyring",
            "Type its password, so your apps can use the passwords they have saved.",
            "If you never chose one, try the password you log in with.",
            "Unlock",
        )
    };
    ask.title = title.into();
    ask.message = message.into();
    ask.description = description.into();
    ask.go = Some(go.into());
    ask.cancel = None;
    ask
}

/// What a question from `service` is about, asked on a thread of its own, so a service that
/// does not answer holds nothing up for long.
fn about(
    connection: &zbus::blocking::Connection,
    service: &str,
    homes: &[PathBuf],
    opening: &Opening,
) -> About {
    let (tx, found) = mpsc::channel();
    let (bus, name, homes) = (connection.clone(), service.to_owned(), homes.to_vec());
    let _ = std::thread::Builder::new()
        .name("sash-keyring-look".into())
        .spawn(move || tx.send(look::look(&bus, &name, &homes)));
    match found.recv_timeout(LOOK_WAIT) {
        Ok(Some(found)) if found.unmade => About::Unmade,
        // gnome-keyring also asks for its certificates' passwords.
        Ok(Some(found)) if found.locked && found.alone && (found.oo7 || opening.asking()) => {
            About::Login
        }
        _ => About::Other,
    }
}

struct Interface(Arc<Shared>);

/// The caller's callback, when the caller is the Secret Service.
async fn allowed(
    header: &zbus::message::Header<'_>,
    connection: &zbus::Connection,
    callback: OwnedObjectPath,
) -> zbus::fdo::Result<Key> {
    let denied = || zbus::fdo::Error::AccessDenied("only the Secret Service may ask".into());
    let sender = header.sender().ok_or_else(denied)?.to_string();
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &SERVICE,
        )
        .await
        .map_err(|_| denied())?;
    let owner: String = reply.body().deserialize().map_err(|_| denied())?;
    if owner == sender {
        Ok((sender, callback))
    } else {
        Err(denied())
    }
}

#[zbus::interface(name = "org.gnome.keyring.internal.Prompter")]
impl Interface {
    async fn begin_prompting(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        callback: OwnedObjectPath,
    ) -> zbus::fdo::Result<()> {
        self.0.begin(allowed(&header, connection, callback).await?)
    }

    async fn perform_prompt(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        callback: OwnedObjectPath,
        r#type: String,
        properties: HashMap<String, OwnedValue>,
        exchange: String,
    ) -> zbus::fdo::Result<()> {
        let key = allowed(&header, connection, callback).await?;
        self.0.perform(&key, &r#type, properties, &exchange)
    }

    async fn stop_prompting(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        callback: OwnedObjectPath,
    ) -> zbus::fdo::Result<()> {
        let key = allowed(&header, connection, callback).await?;
        self.0.remove(&key, true);
        Ok(())
    }
}

/// Calls the service back, one call after the other, until the shell ends.
fn work(
    shared: &Shared,
    jobs: &Receiver<Job>,
    connection: &zbus::blocking::Connection,
    homes: &[PathBuf],
) {
    let ready = |key: &Key, reply: &str, choice: Option<bool>, new: bool, text: &str| {
        let mut properties: HashMap<&str, Value<'_>> = HashMap::new();
        if let Some(on) = choice {
            // Wrapped twice, as gcr sends it.
            properties.insert("choice-chosen", Value::Value(Box::new(Value::Bool(on))));
        }
        if new {
            // Not empty (the dialog sends no empty one). Without this gnome-keyring takes it
            // for empty and asks whether to keep the passwords unprotected.
            properties.insert("password-strength", Value::Value(Box::new(Value::I32(1))));
        }
        let sent = connection.call_method(
            Some(key.0.as_str()),
            &key.1,
            Some(CALLBACK),
            "PromptReady",
            &(reply, properties, text),
        );
        if sent.is_err() {
            // Gone, or it did not answer: its question goes too.
            shared.remove(key, false);
        }
    };
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Start(key) => {
                let Some(exchange) = Exchange::new().map(Arc::new) else {
                    eprintln!("sash-shell: keyring dialog: no random numbers");
                    shared.remove(&key, true);
                    continue;
                };
                let begin = exchange.begin();
                let about = about(connection, &key.0, homes, &shared.opening);
                match shared.state().find(&key) {
                    Some(s) => {
                        s.exchange = Some(exchange);
                        s.about = about;
                        // Before the call: the service may ask before it answers it.
                        s.ready = true;
                    }
                    None => continue,
                }
                ready(&key, "", None, false, &begin);
            }
            Job::Answer(key, answer) => {
                let parts = shared.state().find(&key).and_then(|s| {
                    Some((
                        s.exchange.clone()?,
                        s.shared.clone()?,
                        s.words.contains_key("choice-label"),
                        matches!(s.words.get("password-new"), Some(Word::Flag(true))),
                    ))
                });
                let Some((exchange, with, has_choice, new)) = parts else {
                    continue;
                };
                let new = new && matches!(answer, Answer::Password { .. });
                let (reply, choice, text) = match answer {
                    Answer::Password { secret, choice } => {
                        let Some(text) = exchange.send(&with, secret.bytes()) else {
                            shared.remove(&key, true);
                            continue;
                        };
                        ("yes", Some(choice), text)
                    }
                    Answer::Yes { choice } => ("yes", Some(choice), exchange.begin()),
                    Answer::No => ("no", None, exchange.begin()),
                };
                if let Some(s) = shared.state().find(&key) {
                    s.ready = true;
                }
                ready(&key, reply, choice.filter(|_| has_choice), new, &text);
            }
            Job::Done(key) => {
                let _ = connection.call_method(
                    Some(key.0.as_str()),
                    &key.1,
                    Some(CALLBACK),
                    "PromptDone",
                    &(),
                );
            }
        }
    }
}

/// The dialog's service, for the shell.
pub struct Keyring {
    shared: Arc<Shared>,
    status: Arc<Mutex<Status>>,
}

impl Keyring {
    /// The real session bus (sash-shell's main only).
    pub fn session() -> Self {
        Self::start(
            zbus::blocking::connection::Builder::session,
            look::data_homes(),
        )
    }

    /// On the connection `builder` makes, keyrings kept in `homes` (tests: a private bus).
    pub fn serve(
        builder: zbus::blocking::connection::Builder<'static>,
        homes: Vec<PathBuf>,
    ) -> Self {
        Self::start(move || Ok(builder), homes)
    }

    /// A question with no bus behind it, for tests of the shell: ask with
    /// [`KeyringFeed::ask`]; the answer comes out of the feed.
    pub fn for_tests() -> (Self, KeyringFeed) {
        let (shared, jobs) = Shared::new();
        let keyring = Self {
            shared: shared.clone(),
            status: Arc::new(Mutex::new(Status::Serving)),
        };
        (keyring, KeyringFeed { shared, jobs })
    }

    fn start(
        builder: impl FnOnce() -> zbus::Result<zbus::blocking::connection::Builder<'static>>
        + Send
        + 'static,
        homes: Vec<PathBuf>,
    ) -> Self {
        let (shared, jobs) = Shared::new();
        let status = Arc::new(Mutex::new(Status::Starting));
        let (serve, set) = (shared.clone(), status.clone());
        let spawned = std::thread::Builder::new()
            .name("sash-keyring".into())
            .spawn(move || {
                let connection = builder().and_then(|b| {
                    b.method_timeout(TIMEOUT)
                        .serve_at(PATH, Interface(serve.clone()))?
                        .build()
                });
                let now = match &connection {
                    Ok(c) => {
                        watch(c, serve.clone());
                        claim(c)
                    }
                    Err(_) => Status::NoBus,
                };
                *set.lock().unwrap() = now;
                if let Ok(c) = connection
                    && now != Status::NoBus
                {
                    work(&serve, &jobs, &c, &homes);
                }
            });
        if spawned.is_err() {
            *status.lock().unwrap() = Status::NoBus;
        }
        Self { shared, status }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// For the login's opening of the keyring (login.rs).
    pub fn opening(&self) -> Arc<Opening> {
        self.shared.opening.clone()
    }

    /// The shell says whether the session is locked.
    pub fn session_locked(&self, locked: bool) {
        self.shared.opening.locked.store(locked, Ordering::Relaxed);
    }

    /// Called when the question on the screen may have changed (the shell's waker).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock().unwrap() = Some(Box::new(wake));
        self.shared.wake();
    }

    /// The question to show now.
    pub fn shown(&self) -> Option<Shown> {
        self.shared.state().sessions.first()?.shown.clone()
    }

    /// Answers question `id`; one that is no longer asked is ignored.
    pub fn answer(&self, id: u64, answer: Answer) {
        self.shared.answer(id, answer);
    }
}

/// The other end of [`Keyring::for_tests`].
pub struct KeyringFeed {
    shared: Arc<Shared>,
    jobs: Receiver<Job>,
}

impl KeyringFeed {
    fn key() -> Key {
        (
            ":1.1".into(),
            OwnedObjectPath::try_from("/test/callback").expect("a path"),
        )
    }

    /// Shows `ask` (its id is chosen here and returned).
    pub fn ask(&self, mut ask: Ask) -> u64 {
        let _ = self.shared.begin(Self::key());
        let mut state = self.shared.state();
        state.last_id += 1;
        ask.id = state.last_id;
        let id = ask.id;
        state.sessions[0].shown = Some(Shown { ask, busy: false });
        drop(state);
        self.shared.wake();
        id
    }

    /// The service is content.
    pub fn stop(&self) {
        self.shared.remove(&Self::key(), false);
    }

    /// The answers given so far: the password for one, None for Cancel.
    pub fn answers(&self) -> Vec<Option<Vec<u8>>> {
        self.jobs
            .try_iter()
            .filter_map(|job| match job {
                Job::Answer(_, Answer::Password { secret, .. }) => {
                    Some(Some(secret.bytes().to_vec()))
                }
                Job::Answer(_, Answer::Yes { .. }) => Some(Some(Vec::new())),
                Job::Answer(_, Answer::No) | Job::Done(_) => Some(None),
                Job::Start(_) => None,
            })
            .collect()
    }
}

/// Follows who owns the Secret Service's name, on its own thread.
fn watch(connection: &zbus::blocking::Connection, shared: Arc<Shared>) {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.interface("org.freedesktop.DBus"))
        .and_then(|b| b.member("NameOwnerChanged"))
        .and_then(|b| b.arg(0, SERVICE))
        .map(|b| b.build());
    let Ok(changes) =
        rule.and_then(|r| zbus::blocking::MessageIterator::for_match_rule(r, connection, Some(16)))
    else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("sash-keyring-own".into())
        .spawn(move || {
            for message in changes.flatten() {
                if let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>()
                    && name == SERVICE
                {
                    shared.owner_changed(&new);
                }
            }
        });
}

/// Asks for the name as file_manager.rs does: never replacing another owner, waiting in
/// the queue behind one.
fn claim(connection: &zbus::blocking::Connection) -> Status {
    use zbus::fdo::RequestNameFlags::{AllowReplacement, DoNotQueue, ReplaceExisting};
    let mut none = AllowReplacement | DoNotQueue | ReplaceExisting;
    none.remove(AllowReplacement | DoNotQueue | ReplaceExisting);
    match connection.request_name_with_flags(NAME, none) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
        | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => Status::Serving,
        Ok(zbus::fdo::RequestNameReply::InQueue) => Status::Queued,
        _ => Status::NoBus,
    }
}
