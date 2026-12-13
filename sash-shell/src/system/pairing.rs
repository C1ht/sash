// SPDX-License-Identifier: Apache-2.0

//! Pairing a new Bluetooth device (docs/settings-investigation.md, S1): the agent
//! BlueZ asks while a pairing runs (`org.bluez.Agent1`). It is registered by Settings
//! on the connection that calls `Device1.Pair`, so BlueZ asks it about that pairing
//! only; it answers only for the device being paired and refuses everything else (a
//! device nearby asking to pair, a service asking to be allowed).
//!
//! A question ("does the device show 123456?", "type the PIN") goes to the UI thread
//! through `Prompts::on_ask`; the agent's method waits for the answer without holding
//! a thread (a small future woken by `Prompts::answer`). Ending the pairing, BlueZ's
//! Cancel and a closed Settings all end the wait with a refusal.
//!
//! Codes are digits made by BlueZ or the device; a PIN typed by the user is never
//! logged, and `Answer` never prints it.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use zbus::zvariant::OwnedObjectPath;

/// Where the agent is served on the pairing connection.
pub const AGENT_PATH: &str = "/org/sash/bluetooth/agent";
/// A legacy PIN: 1 to 16 letters or digits (the Bluetooth core limit).
pub const PIN_MAX: usize = 16;
/// A passkey is at most six digits.
pub const PASSKEY_MAX: u32 = 999_999;

/// What the agent asks the user now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Nothing (the pairing ended or BlueZ cancelled the question).
    None,
    /// Does the device show this code? Yes or no.
    Confirm(u32),
    /// Type this code on the device (a keyboard), then Enter: nothing to answer here.
    Show(u32),
    /// The same for an old device that uses a PIN (digits from BlueZ).
    ShowPin(String),
    /// Type the PIN the device shows or its manual gives.
    Pin,
    /// Type the six-digit code the device shows.
    Passkey,
}

/// The user's answer.
#[derive(Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A PIN or a passkey as typed.
    Text(String),
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Answer::Yes => "Yes",
            Answer::No => "No",
            Answer::Text(_) => "Text(hidden)",
        })
    }
}

/// A typed PIN, if it is one (1 to PIN_MAX ASCII letters or digits).
pub fn valid_pin(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty() && t.len() <= PIN_MAX && t.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| t.to_owned())
}

/// A typed passkey, if it is one (1 to 6 digits).
pub fn valid_passkey(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.is_empty() || t.len() > 6 || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().filter(|&p| p <= PASSKEY_MAX)
}

#[derive(Default)]
struct State {
    /// The object path of the device being paired.
    device: Option<String>,
    asking: bool,
    answer: Option<Answer>,
    waker: Option<Waker>,
}

type Notify = Box<dyn Fn(Ask) + Send>;

/// The link between the agent and the UI: questions out, answers in.
#[derive(Clone, Default)]
pub struct Prompts {
    state: Arc<Mutex<State>>,
    notify: Arc<Mutex<Option<Notify>>>,
}

impl Prompts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where questions go (the system thread sends them to the UI and wakes it).
    pub fn on_ask(&self, notify: impl Fn(Ask) + Send + 'static) {
        *self.notify.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(notify));
    }

    fn tell(&self, ask: Ask) {
        if let Some(n) = self
            .notify
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            n(ask);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A pairing of the device at `path` begins: the agent answers for it only.
    pub fn begin(&self, path: &str) {
        let mut s = self.lock();
        s.device = Some(path.to_owned());
        s.asking = false;
        s.answer = None;
    }

    /// The pairing ended: a question still open is refused, the UI told.
    pub fn end(&self) {
        let was = {
            let mut s = self.lock();
            let was = s.device.take().is_some();
            self.stop(&mut s);
            was
        };
        if was {
            self.tell(Ask::None);
        }
    }

    fn stop(&self, s: &mut State) {
        s.asking = false;
        s.answer = None;
        if let Some(w) = s.waker.take() {
            w.wake();
        }
    }

    /// The user's answer to the open question (none open: ignored).
    pub fn answer(&self, answer: Answer) {
        let mut s = self.lock();
        if s.asking {
            s.answer = Some(answer);
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
    }

    fn pairing(&self, device: &OwnedObjectPath) -> bool {
        self.lock().device.as_deref() == Some(device.as_str())
    }

    /// Asks the UI about `device` (refused at once unless it is the one being paired).
    fn ask(&self, device: &OwnedObjectPath, ask: Ask) -> Option<Wait> {
        {
            let mut s = self.lock();
            if s.device.as_deref() != Some(device.as_str()) {
                return None;
            }
            s.asking = true;
            s.answer = None;
        }
        self.tell(ask);
        Some(Wait(self.state.clone()))
    }

    /// BlueZ withdrew the question.
    fn cancel(&self) {
        let open = {
            let mut s = self.lock();
            let open = s.asking;
            self.stop(&mut s);
            open
        };
        if open {
            self.tell(Ask::None);
        }
    }
}

/// Waits for the answer to the open question (None: withdrawn or the pairing ended).
struct Wait(Arc<Mutex<State>>);

impl Future for Wait {
    type Output = Option<Answer>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = s.answer.take() {
            s.asking = false;
            return Poll::Ready(Some(a));
        }
        if !s.asking {
            return Poll::Ready(None);
        }
        s.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// BlueZ's agent errors.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

fn rejected() -> AgentError {
    AgentError::Rejected("refused".into())
}

/// The `org.bluez.Agent1` object.
pub struct Agent {
    prompts: Prompts,
}

impl Agent {
    pub fn new(prompts: Prompts) -> Self {
        Self { prompts }
    }

    async fn wait(&self, device: &OwnedObjectPath, ask: Ask) -> Result<Answer, AgentError> {
        let wait = self.prompts.ask(device, ask).ok_or_else(rejected)?;
        let answer = wait.await;
        // The question is answered: the UI shows "Pairing…" again.
        self.prompts.tell(Ask::None);
        answer.ok_or_else(|| AgentError::Canceled("withdrawn".into()))
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {
        self.prompts.end();
    }

    async fn request_pin_code(&self, device: OwnedObjectPath) -> Result<String, AgentError> {
        match self.wait(&device, Ask::Pin).await? {
            Answer::Text(t) => valid_pin(&t).ok_or_else(rejected),
            _ => Err(rejected()),
        }
    }

    async fn request_passkey(&self, device: OwnedObjectPath) -> Result<u32, AgentError> {
        match self.wait(&device, Ask::Passkey).await? {
            Answer::Text(t) => valid_passkey(&t).ok_or_else(rejected),
            _ => Err(rejected()),
        }
    }

    fn display_passkey(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
        _entered: u16,
    ) -> Result<(), AgentError> {
        if !self.prompts.pairing(&device) || passkey > PASSKEY_MAX {
            return Err(rejected());
        }
        self.prompts.tell(Ask::Show(passkey));
        Ok(())
    }

    fn display_pin_code(&self, device: OwnedObjectPath, pincode: String) -> Result<(), AgentError> {
        let pin = valid_pin(&pincode).filter(|p| p.chars().all(|c| c.is_ascii_digit()));
        match pin {
            Some(p) if self.prompts.pairing(&device) => {
                self.prompts.tell(Ask::ShowPin(p));
                Ok(())
            }
            _ => Err(rejected()),
        }
    }

    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> Result<(), AgentError> {
        if passkey > PASSKEY_MAX {
            return Err(rejected());
        }
        match self.wait(&device, Ask::Confirm(passkey)).await? {
            Answer::Yes => Ok(()),
            _ => Err(rejected()),
        }
    }

    /// "Just works" pairing: the user already chose this device and pressed Pair.
    fn request_authorization(&self, device: OwnedObjectPath) -> Result<(), AgentError> {
        if self.prompts.pairing(&device) {
            Ok(())
        } else {
            Err(rejected())
        }
    }

    fn authorize_service(&self, device: OwnedObjectPath, _uuid: String) -> Result<(), AgentError> {
        self.request_authorization(device)
    }

    fn cancel(&self) {
        self.prompts.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_codes() {
        assert_eq!(valid_pin(" 0000 "), Some("0000".into()));
        assert_eq!(valid_pin("abc123"), Some("abc123".into()));
        assert_eq!(valid_pin(""), None);
        assert_eq!(valid_pin("12 34"), None);
        assert_eq!(valid_pin("æøå"), None);
        assert_eq!(valid_pin(&"1".repeat(17)), None);
        assert_eq!(valid_passkey("123456"), Some(123_456));
        assert_eq!(valid_passkey("042"), Some(42));
        assert_eq!(valid_passkey("1234567"), None);
        assert_eq!(valid_passkey("12a"), None);
        assert_eq!(format!("{:?}", Answer::Text("0000".into())), "Text(hidden)");
    }

    /// An answer with no open question is dropped; one given while asking ends the
    /// wait; ending the pairing ends a wait with None.
    #[test]
    fn answers_reach_only_an_open_question() {
        let p = Prompts::new();
        let device = OwnedObjectPath::try_from("/org/bluez/hci0/dev_00_00_00_00_00_09").unwrap();
        let other = OwnedObjectPath::try_from("/org/bluez/hci0/dev_00_00_00_00_00_08").unwrap();
        assert!(
            p.ask(&device, Ask::Pin).is_none(),
            "nothing is being paired"
        );
        p.begin(device.as_str());
        p.answer(Answer::Yes);
        assert!(p.ask(&other, Ask::Pin).is_none(), "another device");
        let wait = p.ask(&device, Ask::Confirm(1)).unwrap();
        p.answer(Answer::Yes);
        assert_eq!(block_on(wait), Some(Answer::Yes));
        let wait = p.ask(&device, Ask::Pin).unwrap();
        p.end();
        assert_eq!(block_on(wait), None);
    }

    /// Polls a future to its end on this thread (a test helper; the agent's futures
    /// are ready by the time it is called, or wake it from another thread).
    pub(crate) fn block_on<F: Future>(f: F) -> F::Output {
        struct Thread(std::thread::Thread);
        impl std::task::Wake for Thread {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Thread(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut f = std::pin::pin!(f);
        loop {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::park();
        }
    }
}
