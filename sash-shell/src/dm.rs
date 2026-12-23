// SPDX-License-Identifier: Apache-2.0

//! The login screen's side of its talk with sash-dm, Sash's display manager (owner,
//! 2026-12-23; docs/sash-dm.md). The format is sash-dm's own (its library): packets over
//! a socket that sash-dm gave sash-wm, and sash-wm to sash-greeter, by its number in
//! SASH_DM_FD.
//!
//! The socket outlives a sash-greeter that crashed, so each one first says hello with a
//! number of its own; sash-dm then drops whatever the last one had going, and replies
//! that carry another number are the last one's and are thrown away.
//!
//! The socket is used on a worker thread (a request is written and its reply read
//! there; the screen's loop is woken with it), as the lock screen's PAM check is.
//!
//! What passes here is never logged, printed or recorded: user names, the password
//! (a [`Secret`], and wiped copies of it) and PAM's messages (client text).

use std::{
    hash::{BuildHasher, Hasher},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::mpsc,
    time::Duration,
};

use nix::{
    fcntl::{FcntlArg, FdFlag, fcntl},
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::{
        prctl,
        resource::{Resource, setrlimit},
        stat::{SFlag, fstat},
    },
};
use sash_dm::{FD_VARIABLE, Got, Kind, MAX_ANSWER, MAX_FRAME};
use sash_text::ClientText;

use crate::polkit::Secret;

/// A reply that takes longer than this ends the connection (PAM's own delays after a
/// wrong password are a few seconds; fingerprint readers wait longer; sash-dm gives up
/// on PAM sooner than this).
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(120);
/// A login refused before anything was asked is not tried again sooner than this: the
/// greeter starts over by itself, and nothing would slow it down.
const RETRY: Duration = Duration::from_secs(3);

/// A request to sash-dm. No Debug: it can hold a user name or a password.
pub enum Request {
    /// Starts checking this user.
    CreateSession(String),
    /// The answer to a prompt (None for info and error messages).
    Answer(Option<Secret>),
    /// Starts the session of this file name in /usr/share/wayland-sessions.
    StartSession(String),
    Cancel,
}

/// What a prompt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Visible,
    Secret,
    Info,
    Error,
}

/// A reply from sash-dm.
#[derive(Clone)]
pub enum Reply {
    Success,
    /// Authentication failed (a wrong password); not fatal.
    AuthError,
    /// Refused, with the reason (client text).
    Error(ClientText),
    /// A prompt and its words: for a question, PAM's words without the colon, None
    /// when they only say "Password" (the field's own word); for info and error, the
    /// text (None when empty).
    Prompt(PromptKind, Option<ClientText>),
    /// To no request, and before any reply to one: the session started last did not start.
    NoSession,
    /// The socket closed or spoke something else: nothing more comes.
    Broken,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The texts are client text: never printed.
        match self {
            Reply::Success => f.write_str("Success"),
            Reply::AuthError => f.write_str("AuthError"),
            Reply::Error(_) => f.write_str("Error"),
            Reply::Prompt(kind, _) => write!(f, "Prompt({kind:?})"),
            Reply::NoSession => f.write_str("NoSession"),
            Reply::Broken => f.write_str("Broken"),
        }
    }
}

/// The frame of a request; None: sash-dm would not take it (an answer too long for PAM, a
/// name that is none).
fn frame(request: &Request) -> Option<sash_dm::Secret> {
    let request = match request {
        Request::CreateSession(user) => {
            sash_dm::name_ok(user).then(|| sash_dm::Request::Begin(user.clone()))
        }
        Request::Answer(None) => Some(sash_dm::Request::Answer(None)),
        Request::Answer(Some(a)) => (a.bytes().len() <= MAX_ANSWER)
            .then(|| sash_dm::Request::Answer(Some(sash_dm::Secret::new(a.bytes().to_vec())))),
        Request::StartSession(id) => {
            sash_dm::session_ok(id).then(|| sash_dm::Request::Start(id.clone()))
        }
        Request::Cancel => Some(sash_dm::Request::Cancel),
    };
    request.map(|r| r.encode())
}

/// A reply as the screen shows it.
fn shown(reply: sash_dm::Reply) -> Reply {
    let (kind, text) = match reply {
        sash_dm::Reply::Success => return Reply::Success,
        sash_dm::Reply::Denied => return Reply::AuthError,
        sash_dm::Reply::NoSession => return Reply::NoSession,
        sash_dm::Reply::Failed(why) => return Reply::Error(ClientText::from(why.as_str())),
        sash_dm::Reply::Prompt(kind, text) => (kind, text),
    };
    let kind = match kind {
        Kind::Visible => PromptKind::Visible,
        Kind::Secret => PromptKind::Secret,
        Kind::Info => PromptKind::Info,
        Kind::Error => PromptKind::Error,
    };
    let words = if matches!(kind, PromptKind::Secret | PromptKind::Visible) {
        let t = text.trim().trim_end_matches(':').trim();
        (!t.is_empty() && !t.eq_ignore_ascii_case("password")).then_some(t)
    } else {
        Some(text.trim()).filter(|t| !t.is_empty())
    };
    Reply::Prompt(kind, words.map(ClientText::from))
}

/// The next reply that carries `number`.
fn read_reply(socket: &mut UnixStream, number: u64) -> Reply {
    loop {
        match sash_dm::receive(socket, MAX_FRAME) {
            Ok(Got::Frame(f)) => match sash_dm::Reply::decode(f.bytes()) {
                Ok((n, reply)) if n == number => return shown(reply),
                // Meant for the sash-greeter before this one.
                Ok(_) => {}
                Err(_) => return Reply::Broken,
            },
            _ => return Reply::Broken,
        }
    }
}

/// The connection to sash-dm, used on a worker thread.
pub struct Dm {
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    /// A byte here per request wakes the worker, which also watches the socket.
    wake: UnixStream,
}

impl Dm {
    /// Talks over `socket`; `woken` is called after each reply. `Reply::Broken` also
    /// comes by itself when sash-dm goes away.
    pub fn over(socket: UnixStream, woken: impl Fn() + Send + 'static) -> io::Result<Self> {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(REPLY_TIMEOUT))?;
        let (requests, inbox) = mpsc::channel::<Request>();
        let (outbox, replies) = mpsc::channel::<Reply>();
        let (wake, woke) = UnixStream::pair()?;
        std::thread::Builder::new()
            .name("sash-dm".into())
            .spawn(move || {
                let worker = Worker {
                    socket,
                    woke,
                    inbox,
                    number: fresh_number(),
                };
                worker.run(|reply| {
                    let there = outbox.send(reply).is_ok();
                    woken();
                    there
                });
            })?;
        Ok(Self {
            requests,
            replies,
            wake,
        })
    }

    /// Sends a request (its reply comes through `take`). False: the worker is gone.
    pub fn send(&self, request: Request) -> bool {
        self.requests.send(request).is_ok() && (&self.wake).write_all(&[0]).is_ok()
    }

    /// The next reply, if one arrived.
    pub fn take(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }
}

/// A number no sash-greeter before this one used (std's random hash keys; it is no secret).
fn fresh_number() -> u64 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.finish()
}

struct Worker {
    socket: UnixStream,
    woke: UnixStream,
    inbox: mpsc::Receiver<Request>,
    number: u64,
}

impl Worker {
    /// Hello, then one request and its reply at a time, until either side is gone.
    fn run(mut self, tell: impl Fn(Reply) -> bool) {
        let hello = sash_dm::Request::Hello(self.number).encode();
        let welcome = match sash_dm::send(&mut self.socket, &hello) {
            Ok(()) => read_reply(&mut self.socket, self.number),
            Err(_) => Reply::Broken,
        };
        match welcome {
            Reply::Success => {}
            Reply::NoSession => {
                tell(Reply::NoSession);
            }
            _ => {
                tell(Reply::Broken);
                return;
            }
        }
        let mut refused = false;
        loop {
            match self.next() {
                Next::Request => {}
                Next::Over => return,
                Next::Broken => {
                    tell(Reply::Broken);
                    return;
                }
            }
            let Ok(request) = self.inbox.try_recv() else {
                return;
            };
            let begins = matches!(request, Request::CreateSession(_));
            if begins && std::mem::take(&mut refused) {
                std::thread::sleep(RETRY);
            }
            let frame = frame(&request);
            drop(request);
            let reply = match frame {
                None => Reply::AuthError,
                Some(f) => match sash_dm::send(&mut self.socket, &f) {
                    Ok(()) => read_reply(&mut self.socket, self.number),
                    Err(_) => Reply::Broken,
                },
            };
            refused |= begins && matches!(reply, Reply::AuthError | Reply::Error(_));
            let broken = matches!(reply, Reply::Broken);
            if !tell(reply) || broken {
                return;
            }
        }
    }

    /// Waits for a request, or for either end to go.
    fn next(&mut self) -> Next {
        loop {
            let gone = PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
            let mut fds = [
                PollFd::new(self.woke.as_fd(), PollFlags::POLLIN),
                // Nothing may come here now; only its end counts.
                PollFd::new(self.socket.as_fd(), PollFlags::empty()),
            ];
            match poll(&mut fds, PollTimeout::NONE) {
                Err(nix::errno::Errno::EINTR) => continue,
                Err(_) => return Next::Broken,
                Ok(_) => {}
            }
            if fds[1].revents().is_some_and(|r| r.intersects(gone)) {
                return Next::Broken;
            }
            return match self.woke.read(&mut [0]) {
                Ok(1) => Next::Request,
                _ => Next::Over,
            };
        }
    }
}

enum Next {
    Request,
    /// The screen let go of us.
    Over,
    /// sash-dm is gone.
    Broken,
}

/// The socket sash-wm passed on, by its number in SASH_DM_FD: a number above 2 that is an
/// open socket. Close-on-exec from here on. Called once, first thing in main.
pub fn take_socket() -> Option<UnixStream> {
    socket_named(&std::env::var(FD_VARIABLE).ok()?)
}

fn socket_named(value: &str) -> Option<UnixStream> {
    let plain = (1..=9).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit());
    let number: i32 = value.parse().ok().filter(|n| plain && *n > 2)?;
    // SAFETY: only borrowed for one fcntl call, which fails with EBADF on a number that
    // is not open and touches nothing.
    let flags = fcntl(unsafe { BorrowedFd::borrow_raw(number) }, FcntlArg::F_GETFD);
    flags.ok()?;
    // SAFETY: open (checked above), inherited for this purpose, and nothing else in the
    // process owns it (called once, before anything is opened).
    let fd = unsafe { OwnedFd::from_raw_fd(number) };
    let kind = SFlag::from_bits_truncate(fstat(&fd).ok()?.st_mode) & SFlag::S_IFMT;
    if kind != SFlag::S_IFSOCK {
        return None;
    }
    fcntl(&fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).ok()?;
    Some(fd.into())
}

/// No core files and no debugger for the process a password is typed into. From here on
/// /proc/self belongs to root: nothing may take its own uid from there.
pub fn harden() {
    let _ = setrlimit(Resource::RLIMIT_CORE, 0, 0);
    let _ = prctl::set_dumpable(false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::fd::{AsRawFd, IntoRawFd},
        time::Instant,
    };

    fn next(dm: &Dm) -> Reply {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(r) = dm.take() {
                return r;
            }
            assert!(Instant::now() < end, "no reply");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn request(socket: &mut UnixStream) -> sash_dm::Request {
        match sash_dm::receive(socket, MAX_FRAME).unwrap() {
            Got::Frame(f) => sash_dm::Request::decode(f.bytes()).unwrap_or_else(|_| panic!("bad")),
            _ => panic!("closed"),
        }
    }

    fn reply(socket: &mut UnixStream, number: u64, reply: sash_dm::Reply) {
        sash_dm::send(socket, &reply.encode(number)).unwrap();
    }

    fn hello(socket: &mut UnixStream) -> u64 {
        let sash_dm::Request::Hello(n) = request(socket) else {
            panic!("hello first");
        };
        n
    }

    /// Hello comes first; what was meant for an earlier greeter is thrown away.
    #[test]
    fn replies_to_an_earlier_greeter_are_dropped() {
        let (ours, mut theirs) = sash_dm::pair().unwrap();
        // Left over from the one before.
        reply(&mut theirs, 7, sash_dm::Reply::Success);
        let dm = Dm::over(ours, || {}).unwrap();
        assert!(dm.send(Request::CreateSession("alice".into())));
        let n = hello(&mut theirs);
        reply(&mut theirs, n, sash_dm::Reply::Success);
        assert!(matches!(request(&mut theirs), sash_dm::Request::Begin(u) if u == "alice"));
        reply(&mut theirs, n.wrapping_add(1), sash_dm::Reply::Denied);
        let asks = sash_dm::Reply::Prompt(Kind::Secret, "Password: ".into());
        reply(&mut theirs, n, asks);
        assert!(matches!(next(&dm), Reply::Prompt(PromptKind::Secret, None)));
        assert!(dm.take().is_none(), "one reply for one request");
    }

    /// The word that the last session did not start comes with the hello, before any reply.
    #[test]
    fn a_session_that_did_not_start_is_told_first() {
        let (ours, mut theirs) = sash_dm::pair().unwrap();
        let dm = Dm::over(ours, || {}).unwrap();
        assert!(dm.send(Request::CreateSession("alice".into())));
        let n = hello(&mut theirs);
        reply(&mut theirs, n, sash_dm::Reply::NoSession);
        assert!(matches!(next(&dm), Reply::NoSession));
        assert!(matches!(request(&mut theirs), sash_dm::Request::Begin(_)));
        reply(&mut theirs, n, sash_dm::Reply::Denied);
        assert!(matches!(next(&dm), Reply::AuthError));
    }

    /// sash-dm going away is told also while nothing is being asked.
    #[test]
    fn the_end_is_noticed() {
        let (ours, mut theirs) = sash_dm::pair().unwrap();
        let dm = Dm::over(ours, || {}).unwrap();
        let n = hello(&mut theirs);
        reply(&mut theirs, n, sash_dm::Reply::Success);
        std::thread::sleep(Duration::from_millis(20));
        assert!(dm.take().is_none());
        drop(theirs);
        assert!(matches!(next(&dm), Reply::Broken));
        // And letting go of the connection closes it.
        let (ours, mut theirs) = sash_dm::pair().unwrap();
        let dm = Dm::over(ours, || {}).unwrap();
        let n = hello(&mut theirs);
        reply(&mut theirs, n, sash_dm::Reply::Success);
        drop(dm);
        assert!(matches!(
            sash_dm::receive(&mut theirs, MAX_FRAME),
            Ok(Got::Closed)
        ));
    }

    #[test]
    fn what_sash_dm_would_not_take_is_not_sent() {
        assert!(frame(&Request::CreateSession("-x y".into())).is_none());
        assert!(frame(&Request::StartSession("../a.desktop".into())).is_none());
        let long = |n: usize| Request::Answer(Some(Secret::from(vec![b'a'; n])));
        assert!(frame(&long(MAX_ANSWER)).is_some());
        assert!(frame(&long(MAX_ANSWER + 1)).is_none());
    }

    #[test]
    fn words_of_a_prompt() {
        let words = |kind, m: &str| match shown(sash_dm::Reply::Prompt(kind, m.into())) {
            Reply::Prompt(_, w) => w,
            _ => panic!("a prompt"),
        };
        assert!(words(Kind::Secret, "Password: ").is_none());
        assert!(words(Kind::Secret, "").is_none());
        assert!(words(Kind::Visible, "Token code:") == Some(ClientText::from("Token code")));
        assert!(
            words(Kind::Info, "Touch the reader") == Some(ClientText::from("Touch the reader"))
        );
        assert!(words(Kind::Error, "  ").is_none());
    }

    #[test]
    fn only_an_open_socket_is_taken() {
        for no in ["", "0", "2", "-5", "+9", "x", "99999999999", "987654321"] {
            assert!(socket_named(no).is_none(), "{no}");
        }
        let file = std::fs::File::open("/dev/null").unwrap().into_raw_fd();
        // Taken (and closed), but no socket.
        assert!(socket_named(&file.to_string()).is_none());
        let (a, _b) = sash_dm::pair().unwrap();
        fcntl(&a, FcntlArg::F_SETFD(FdFlag::empty())).unwrap();
        let number = a.into_raw_fd();
        let taken = socket_named(&number.to_string()).expect("a socket");
        assert_eq!(taken.as_raw_fd(), number);
        assert_eq!(
            fcntl(&taken, FcntlArg::F_GETFD).unwrap(),
            FdFlag::FD_CLOEXEC.bits()
        );
    }
}
