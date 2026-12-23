// SPDX-License-Identifier: Apache-2.0

//! The wire format between the login screen (sash-greeter) and the display manager
//! (sash-dm), and nothing else (docs/sash-dm.md, "The conversation").
//!
//! The socket is a SOCK_SEQPACKET pair ([`pair`]): one packet is one frame, so a frame is
//! never seen in part. A frame is a version byte, a kind byte and the kind's fields. The
//! greeter asks, sash-dm answers: exactly one [`Reply`] per [`Request`], never two
//! requests at once.
//!
//! sash-wm may start the greeter again on the same socket. Each greeter begins with
//! [`Request::Hello`] and a fresh number, allowed at any time: it drops whatever the one
//! before it had going, and every reply carries the number of the hello it belongs to, so
//! a reply meant for an earlier greeter is told apart and thrown away.
//!
//! Decoding is strict: an unknown kind, bytes left over, a name that is not one, or a
//! frame over its cap is [`Bad::Malformed`]. It never panics (property tests below).
//!
//! What passes here is never printed: names, passwords and PAM's words have no Debug.

use std::{
    io::{self, Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
};

/// The format's version; both ends must have the same.
pub const VERSION: u8 = 1;
/// The variable naming the greeter's inherited descriptor (a decimal number).
pub const FD_VARIABLE: &str = "SASH_DM_FD";
/// The longest frame either end of the greeter's socket accepts.
pub const MAX_FRAME: usize = 2048;
/// Caps on the fields. A password is at most PAM's own limit (PAM_MAX_RESP_SIZE).
pub const MAX_NAME: usize = 64;
pub const MAX_SESSION: usize = 255;
pub const MAX_ANSWER: usize = 511;
pub const MAX_TEXT: usize = 512;

/// Bytes overwritten when dropped (a password, or a frame holding one).
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Overwrites the whole allocation (also past the length) and empties it.
fn wipe(bytes: &mut Vec<u8>) {
    // Growing within the capacity never reallocates.
    bytes.resize(bytes.capacity(), 0);
    for b in bytes.iter_mut() {
        // SAFETY: `b` is a valid, exclusive reference; volatile so the write stays.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    bytes.clear();
}

/// Why bytes were refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Malformed,
    /// Another version of the format (one of the two programs was updated).
    Version,
}

/// What a prompt is (PAM's four message styles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A question whose answer may be shown while typed.
    Visible,
    /// A question whose answer is hidden.
    Secret,
    /// Words to show; answered with nothing.
    Info,
    /// The same, about a problem.
    Error,
}

impl Kind {
    pub fn is_question(self) -> bool {
        matches!(self, Kind::Visible | Kind::Secret)
    }

    pub fn to_byte(self) -> u8 {
        match self {
            Kind::Visible => 1,
            Kind::Secret => 2,
            Kind::Info => 3,
            Kind::Error => 4,
        }
    }

    pub fn from_byte(b: u8) -> Result<Self, Bad> {
        Ok(match b {
            1 => Kind::Visible,
            2 => Kind::Secret,
            3 => Kind::Info,
            4 => Kind::Error,
            _ => return Err(Bad::Malformed),
        })
    }
}

/// What the login screen asks. No Debug: it can hold a name or a password.
pub enum Request {
    /// A greeter starts: drops what an earlier one had going. Its number comes back in
    /// every reply until the next hello.
    Hello(u64),
    /// Start checking this user (ends the attempt before it).
    Begin(String),
    /// The answer to the prompt (None for words that asked nothing).
    Answer(Option<Secret>),
    /// Drop the attempt.
    Cancel,
    /// Start this session (a file name in /usr/share/wayland-sessions) for the user
    /// who was let in. The login screen exits after the reply.
    Start(String),
}

/// What sash-dm answers. No Debug: it can hold PAM's words.
pub enum Reply {
    /// Begin or Answer: the user is let in. Hello, Cancel, Start: done.
    Success,
    /// Not let in.
    Denied,
    /// Not possible, and why (shown).
    Failed(String),
    /// PAM says or asks this.
    Prompt(Kind, String),
    /// Hello: done, and the session started last did not start (or ended at once).
    NoSession,
}

/// Whether `name` may be a login name here: short, no spaces or control characters, no
/// '/' or ':', not starting with '-'.
pub fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('-')
        && !name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '/' || c == ':')
}

/// Whether `id` may name a session: a plain `*.desktop` file name, never a path.
pub fn session_ok(id: &str) -> bool {
    id.len() <= MAX_SESSION
        && id.strip_suffix(".desktop").is_some_and(|s| !s.is_empty())
        && !id.starts_with('.')
        && !id.chars().any(|c| c.is_control() || c == '/')
}

/// `text` cut to at most `max` bytes, at a character.
pub fn clip(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Builds one frame in a buffer of its final size, so no copy of a password is left in
/// a buffer it outgrew.
pub struct Frame(Secret);

impl Frame {
    /// A frame of `kind` whose fields take `size` bytes.
    pub fn new(kind: u8, size: usize) -> Self {
        let mut out = Vec::with_capacity(2 + size);
        out.push(VERSION);
        out.push(kind);
        Self(Secret(out))
    }

    pub fn put(mut self, bytes: &[u8]) -> Self {
        self.0.0.extend_from_slice(bytes);
        self
    }

    pub fn done(self) -> Secret {
        self.0
    }
}

/// The fields of a received frame, read in order.
pub struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    /// Checks the version and splits off the kind.
    pub fn open(frame: &'a [u8]) -> Result<(u8, Self), Bad> {
        match frame {
            [VERSION, kind, rest @ ..] => Ok((*kind, Self(rest))),
            [_, _, ..] => Err(Bad::Version),
            _ => Err(Bad::Malformed),
        }
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(Bad::Malformed)?;
        self.0 = rest;
        Ok(head)
    }

    pub fn byte(&mut self) -> Result<u8, Bad> {
        Ok(self.take(1)?[0])
    }

    pub fn number(&mut self) -> Result<u64, Bad> {
        let bytes = self.take(8)?.try_into().map_err(|_| Bad::Malformed)?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// Everything left, as UTF-8.
    pub fn text(&mut self) -> Result<&'a str, Bad> {
        let rest = std::mem::take(&mut self.0);
        std::str::from_utf8(rest).map_err(|_| Bad::Malformed)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    /// Nothing may be left over.
    pub fn end(self) -> Result<(), Bad> {
        self.0.is_empty().then_some(()).ok_or(Bad::Malformed)
    }
}

/// The fields of an answer: a flag byte, then the bytes.
pub fn answer_frame(kind: u8, answer: Option<&Secret>) -> Secret {
    match answer {
        None => Frame::new(kind, 1).put(&[0]).done(),
        Some(s) => Frame::new(kind, 1 + s.bytes().len())
            .put(&[1])
            .put(s.bytes())
            .done(),
    }
}

/// Reads what `answer_frame` wrote: capped, no NUL (PAM's answers are C strings).
pub fn read_answer(fields: &mut Fields) -> Result<Option<Secret>, Bad> {
    match fields.byte()? {
        0 => Ok(None),
        1 => {
            let bytes = fields.rest();
            if bytes.len() > MAX_ANSWER || bytes.contains(&0) {
                return Err(Bad::Malformed);
            }
            Ok(Some(Secret(bytes.to_vec())))
        }
        _ => Err(Bad::Malformed),
    }
}

impl Request {
    pub fn encode(&self) -> Secret {
        let text = |kind, t: &str| Frame::new(kind, t.len()).put(t.as_bytes()).done();
        match self {
            Request::Begin(user) => text(1, user),
            Request::Answer(answer) => answer_frame(2, answer.as_ref()),
            Request::Cancel => Frame::new(3, 0).done(),
            Request::Start(id) => text(4, id),
            Request::Hello(number) => Frame::new(5, 8).put(&number.to_le_bytes()).done(),
        }
    }

    pub fn decode(body: &[u8]) -> Result<Self, Bad> {
        let (kind, mut f) = Fields::open(body)?;
        let request = match kind {
            1 => Request::Begin(checked(f.text()?, name_ok)?),
            2 => Request::Answer(read_answer(&mut f)?),
            3 => Request::Cancel,
            4 => Request::Start(checked(f.text()?, session_ok)?),
            5 => Request::Hello(f.number()?),
            _ => return Err(Bad::Malformed),
        };
        f.end()?;
        Ok(request)
    }
}

fn checked(text: &str, ok: impl Fn(&str) -> bool) -> Result<String, Bad> {
    ok(text).then(|| text.to_owned()).ok_or(Bad::Malformed)
}

/// Adds the fields of a prompt: its kind, then its words (cut to MAX_TEXT).
pub fn prompt_frame(frame: u8, before: &[u8], kind: Kind, text: &str) -> Secret {
    let text = clip(text, MAX_TEXT);
    Frame::new(frame, before.len() + 1 + text.len())
        .put(before)
        .put(&[kind.to_byte()])
        .put(text.as_bytes())
        .done()
}

/// Reads what `prompt_frame` wrote.
pub fn read_prompt(fields: &mut Fields) -> Result<(Kind, String), Bad> {
    let kind = Kind::from_byte(fields.byte()?)?;
    Ok((kind, checked(fields.text()?, |t| t.len() <= MAX_TEXT)?))
}

impl Reply {
    /// The reply to a request of the greeter whose hello had `number`.
    pub fn encode(&self, number: u64) -> Secret {
        let number = number.to_le_bytes();
        match self {
            Reply::Success => Frame::new(1, 8).put(&number).done(),
            Reply::Denied => Frame::new(2, 8).put(&number).done(),
            Reply::Failed(why) => {
                let why = clip(why, MAX_TEXT);
                let frame = Frame::new(3, 8 + why.len()).put(&number);
                frame.put(why.as_bytes()).done()
            }
            Reply::Prompt(kind, text) => prompt_frame(4, &number, *kind, text),
            Reply::NoSession => Frame::new(5, 8).put(&number).done(),
        }
    }

    /// The reply, and the number of the hello it belongs to.
    pub fn decode(frame: &[u8]) -> Result<(u64, Self), Bad> {
        let (kind, mut f) = Fields::open(frame)?;
        let number = f.number()?;
        let reply = match kind {
            1 => Reply::Success,
            2 => Reply::Denied,
            3 => Reply::Failed(checked(f.text()?, |t| t.len() <= MAX_TEXT)?),
            4 => {
                let (kind, text) = read_prompt(&mut f)?;
                Reply::Prompt(kind, text)
            }
            5 => Reply::NoSession,
            _ => return Err(Bad::Malformed),
        };
        f.end()?;
        Ok((number, reply))
    }
}

/// A connected pair of SOCK_SEQPACKET sockets, both close-on-exec.
pub fn pair() -> io::Result<(UnixStream, UnixStream)> {
    let mut fds = [-1; 2];
    // SAFETY: `fds` is room for the two descriptors socketpair(2) writes.
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if made != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, open, and owned by nothing else.
    let [a, b] = fds.map(|fd| UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) }));
    Ok((a, b))
}

/// What receiving gave.
pub enum Got {
    Frame(Secret),
    /// Nothing for now (a non-blocking socket).
    Pending,
    /// The other end closed (or sent an empty packet, which is no frame).
    Closed,
}

/// Receives one frame of at most `max` bytes; a longer packet is `InvalidData`.
pub fn receive(socket: &mut UnixStream, max: usize) -> io::Result<Got> {
    // One byte more than allowed: the rest of a longer packet is dropped by the kernel.
    let mut buf = Secret(vec![0; max + 1]);
    loop {
        return match socket.read(&mut buf.0) {
            Ok(0) => Ok(Got::Closed),
            Ok(n) if n > max => Err(io::ErrorKind::InvalidData.into()),
            Ok(n) => Ok(Got::Frame(Secret(buf.0[..n].to_vec()))),
            Err(e) => match e.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => Ok(Got::Pending),
                // The other end closed with something of ours unread.
                io::ErrorKind::ConnectionReset => Ok(Got::Closed),
                _ => Err(e),
            },
        };
    }
}

/// Sends a frame, whole or not at all. On a non-blocking socket a full queue is an error:
/// the other end has not read what it was sent.
pub fn send(socket: &mut UnixStream, frame: &Secret) -> io::Result<()> {
    loop {
        match socket.write(frame.bytes()) {
            Ok(n) if n == frame.bytes().len() => return Ok(()),
            Ok(_) => return Err(io::ErrorKind::WriteZero.into()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn requests_and_replies_round_trip() {
        let back = |r: Request| Request::decode(r.encode().bytes()).ok().unwrap();
        assert!(matches!(back(Request::Begin("alice".into())), Request::Begin(u) if u == "alice"));
        assert!(matches!(back(Request::Cancel), Request::Cancel));
        assert!(matches!(
            back(Request::Hello(u64::MAX)),
            Request::Hello(u64::MAX)
        ));
        assert!(matches!(back(Request::Answer(None)), Request::Answer(None)));
        assert!(matches!(
            back(Request::Answer(Some(Secret::new(b"p\xffw ".to_vec())))),
            Request::Answer(Some(s)) if s.bytes() == b"p\xffw "
        ));
        assert!(matches!(
            back(Request::Answer(Some(Secret::new(Vec::new())))),
            Request::Answer(Some(s)) if s.bytes().is_empty()
        ));
        assert!(
            matches!(back(Request::Start("sash.desktop".into())), Request::Start(s) if s == "sash.desktop")
        );
        let back = |r: Reply| {
            let (number, reply) = Reply::decode(r.encode(7).bytes()).ok().unwrap();
            assert_eq!(number, 7);
            reply
        };
        assert!(matches!(back(Reply::Success), Reply::Success));
        assert!(matches!(back(Reply::Denied), Reply::Denied));
        assert!(matches!(back(Reply::NoSession), Reply::NoSession));
        assert!(matches!(back(Reply::Failed("why".into())), Reply::Failed(t) if t == "why"));
        for kind in [Kind::Visible, Kind::Secret, Kind::Info, Kind::Error] {
            assert!(matches!(back(Reply::Prompt(kind, "Code:".into())),
                Reply::Prompt(k, t) if k == kind && t == "Code:"));
        }
        // Long words are cut at a character, never refused.
        let long = "\u{e6}".repeat(MAX_TEXT);
        assert!(matches!(back(Reply::Failed(long)), Reply::Failed(t) if t.len() == MAX_TEXT));
    }

    #[test]
    fn what_is_refused() {
        let bad = |bytes: &[u8]| Request::decode(bytes).err();
        assert_eq!(bad(&[]), Some(Bad::Malformed));
        assert_eq!(bad(&[VERSION]), Some(Bad::Malformed));
        assert_eq!(bad(&[VERSION + 1, 3]), Some(Bad::Version));
        assert_eq!(bad(&[VERSION, 9]), Some(Bad::Malformed));
        assert_eq!(bad(&[VERSION, 3, 0]), Some(Bad::Malformed), "left over");
        assert_eq!(
            bad(&[VERSION, 5, 1, 2]),
            Some(Bad::Malformed),
            "half a number"
        );
        assert_eq!(bad(&[VERSION, 2]), Some(Bad::Malformed), "no flag");
        assert_eq!(bad(&[VERSION, 2, 0, 1]), Some(Bad::Malformed));
        assert_eq!(bad(&[VERSION, 2, 1, b'a', 0]), Some(Bad::Malformed), "NUL");
        assert_eq!(bad(&[VERSION, 1, 0xff]), Some(Bad::Malformed), "not UTF-8");
        let mut long = vec![VERSION, 2, 1];
        long.extend([b'a'; MAX_ANSWER + 1]);
        assert_eq!(bad(&long), Some(Bad::Malformed));
        for name in ["", "-rf", "a b", "a/b", "a:b", "a\nb", &"x".repeat(65)] {
            assert!(!name_ok(name), "{name:?}");
        }
        for id in [
            "",
            ".desktop",
            "..desktop",
            "../sash.desktop",
            "/etc/x.desktop",
            "a/b.desktop",
            "sash",
            "sash.desktop\n",
            "a\0.desktop",
        ] {
            assert!(!session_ok(id), "{id:?}");
        }
        assert!(session_ok("hyprland-uwsm.desktop"));
    }

    /// One packet is one frame; a packet too long, or an end, is told apart.
    #[test]
    fn packets() {
        let (mut a, mut b) = pair().unwrap();
        send(&mut a, &Request::Begin("alice".into()).encode()).unwrap();
        send(&mut a, &Request::Cancel.encode()).unwrap();
        send(&mut a, &Secret(vec![1; 65])).unwrap();
        send(&mut a, &Secret(vec![1; 64])).unwrap();
        for want in [7, 2] {
            assert!(matches!(receive(&mut b, 64), Ok(Got::Frame(f)) if f.bytes().len() == want));
        }
        assert!(receive(&mut b, 64).is_err(), "too long");
        assert!(matches!(receive(&mut b, 64), Ok(Got::Frame(f)) if f.bytes().len() == 64));
        b.set_nonblocking(true).unwrap();
        assert!(matches!(receive(&mut b, 64), Ok(Got::Pending)));
        drop(a);
        assert!(matches!(receive(&mut b, 64), Ok(Got::Closed)));
        // Closed with something unread is an end too, and nothing can be sent any more.
        let (mut a, mut b) = pair().unwrap();
        send(&mut a, &Request::Cancel.encode()).unwrap();
        send(&mut b, &Request::Cancel.encode()).unwrap();
        drop(b);
        // The kernel may tell of the end before what is still queued.
        assert!(matches!(receive(&mut a, 64), Ok(Got::Closed)));
        assert!(send(&mut a, &Request::Cancel.encode()).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(20_000))]

        /// Any bytes decode or are refused, never a panic; what decodes encodes back to
        /// the same bytes (one form for each message).
        #[test]
        fn any_bytes(mut bytes in prop::collection::vec(any::<u8>(), 0..700), v in any::<bool>(), k in 0u8..6) {
            if v && bytes.len() >= 2 {
                bytes[0] = VERSION;
                bytes[1] = k;
            }
            if let Ok(r) = Request::decode(&bytes) {
                let again = r.encode();
                prop_assert_eq!(again.bytes(), &bytes[..]);
            }
            if let Ok((n, r)) = Reply::decode(&bytes) {
                let again = r.encode(n);
                prop_assert_eq!(again.bytes(), &bytes[..]);
            }
        }

        /// Session ids that pass name a file directly in the folder.
        #[test]
        fn session_ids(id in "[./a-z\\x00-\\x1f]{0,12}(\\.desktop)?") {
            if session_ok(&id) {
                let path = std::path::Path::new("/s").join(&id);
                prop_assert_eq!(path.parent(), Some(std::path::Path::new("/s")));
                prop_assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(&id[..]));
            }
        }
    }
}
