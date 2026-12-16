// SPDX-License-Identifier: Apache-2.0

//! greetd's socket, the client side (the login screen; owner, 2026-12-16;
//! docs/display-manager-investigation.md, part 1).
//!
//! greetd-ipc(7), checked against greetd's master branch (docs/login-screen.md says
//! what could not be checked against a 0.10 release): each message, both ways, is a
//! 32-bit length in native byte order and that many bytes of UTF-8 JSON. Requests:
//! `create_session` (username), `post_auth_message_response` (response, a string or
//! null), `start_session` (cmd and env, arrays of strings) and `cancel_session`.
//! Replies: `success`; `error` (error_type `auth_error` or `error`, description);
//! `auth_message` (auth_message_type `visible`, `secret`, `info` or `error`,
//! auth_message). One reply per request.
//!
//! The socket is used on a worker thread (a request is written and its reply read
//! there; the screen's loop is woken with it), as the lock screen's PAM check is.
//!
//! What passes here is never logged, printed or recorded: user names, the password
//! (a [`Secret`], written straight into a buffer that is wiped too), PAM's messages and
//! greetd's descriptions (client text). JSON errors are never formatted (serde_json
//! quotes the value it choked on).

use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    sync::mpsc,
    time::Duration,
};

use sash_text::ClientText;
use serde_json::{Value, json};

use crate::polkit::Secret;

/// The variable greetd names its socket in.
pub const SOCKET_VARIABLE: &str = "GREETD_SOCK";
/// A reply longer than this is refused (the connection is dropped).
pub const MAX_MESSAGE: usize = 64 * 1024;
/// A reply that takes longer than this ends the connection (PAM's own delays after a
/// wrong password are a few seconds; fingerprint readers wait longer).
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// A request to greetd. No Debug: it can hold a user name or a password.
pub enum Request {
    CreateSession(String),
    /// The answer to a prompt (None for info and error messages).
    Answer(Option<Secret>),
    /// Starts the session: its argv and extra environment (`KEY=value`).
    StartSession {
        cmd: Vec<String>,
        env: Vec<String>,
    },
    Cancel,
}

/// What greetd's prompt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Visible,
    Secret,
    Info,
    Error,
}

/// A reply from greetd.
#[derive(Clone)]
pub enum Reply {
    Success,
    /// Authentication failed (a wrong password); not fatal.
    AuthError,
    /// Another error, with greetd's description (client text).
    Error(ClientText),
    /// A prompt and its words: for a question, PAM's words without the colon, None
    /// when they only say "Password" (the field's own word); for info and error, the
    /// text (None when empty).
    Prompt(PromptKind, Option<ClientText>),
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
            Reply::Broken => f.write_str("Broken"),
        }
    }
}

/// The JSON of a request, in a buffer wiped when dropped (it may hold a password).
pub fn encode(request: &Request) -> Secret {
    match request {
        Request::Answer(Some(secret)) => {
            // Escaped straight into a buffer large enough that it never moves (every
            // byte escapes to at most 6), so no copy of the password is left behind.
            let head = br#"{"type":"post_auth_message_response","response":"#;
            let mut out = Vec::with_capacity(head.len() + secret.bytes().len() * 6 + 4);
            out.extend_from_slice(head);
            let text = String::from_utf8_lossy(secret.bytes());
            let fits = serde_json::to_writer(&mut out, text.as_ref()).is_ok();
            // A lossy copy is only made for invalid UTF-8, which a text field never
            // gives; it is wiped as it goes.
            if let std::borrow::Cow::Owned(copy) = text {
                drop(Secret::from(copy));
            }
            if !fits {
                out.truncate(head.len());
                out.extend_from_slice(b"null");
            }
            out.push(b'}');
            Secret::from(out)
        }
        Request::Answer(None) => {
            Secret::from(br#"{"type":"post_auth_message_response","response":null}"#.to_vec())
        }
        Request::CreateSession(user) => plain(json!({"type": "create_session", "username": user})),
        Request::StartSession { cmd, env } => {
            plain(json!({"type": "start_session", "cmd": cmd, "env": env}))
        }
        Request::Cancel => plain(json!({"type": "cancel_session"})),
    }
}

fn plain(value: Value) -> Secret {
    Secret::from(serde_json::to_vec(&value).unwrap_or_default())
}

/// A reply's JSON, read.
pub fn decode(payload: &[u8]) -> Reply {
    let Ok(value) = serde_json::from_slice::<Value>(payload) else {
        return Reply::Broken;
    };
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(ClientText::from)
            .unwrap_or_else(|| ClientText::from(""))
    };
    match value.get("type").and_then(Value::as_str) {
        Some("success") => Reply::Success,
        Some("error") => match value.get("error_type").and_then(Value::as_str) {
            Some("auth_error") => Reply::AuthError,
            _ => Reply::Error(text("description")),
        },
        Some("auth_message") => {
            let kind = match value.get("auth_message_type").and_then(Value::as_str) {
                Some("visible") => PromptKind::Visible,
                Some("secret") => PromptKind::Secret,
                Some("info") => PromptKind::Info,
                Some("error") => PromptKind::Error,
                _ => return Reply::Broken,
            };
            let raw = value
                .get("auth_message")
                .and_then(Value::as_str)
                .unwrap_or("");
            let words = if matches!(kind, PromptKind::Secret | PromptKind::Visible) {
                let t = raw.trim().trim_end_matches(':').trim();
                (!t.is_empty() && !t.eq_ignore_ascii_case("password")).then_some(t)
            } else {
                Some(raw.trim()).filter(|t| !t.is_empty())
            };
            Reply::Prompt(kind, words.map(ClientText::from))
        }
        _ => Reply::Broken,
    }
}

/// Writes one message (length, then payload).
pub fn write_message(stream: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&len.to_ne_bytes());
    framed.extend_from_slice(payload);
    let written = stream.write_all(&framed);
    // The frame held the payload too (a password): wiped.
    drop(Secret::from(framed));
    written
}

/// Reads one message's payload (None: closed, too long or broken).
pub fn read_message(stream: &mut impl Read) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).ok()?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return None;
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).ok()?;
    Some(payload)
}

/// A connection to greetd, used on a worker thread.
pub struct Greetd {
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
}

impl Greetd {
    /// Connects to the socket at `path`; `woken` is called after each reply.
    pub fn connect(path: &Path, woken: impl Fn() + Send + 'static) -> io::Result<Self> {
        let stream = UnixStream::connect(path)?;
        Self::over(stream, woken)
    }

    /// Talks over `stream` (tests: a fake greetd).
    pub fn over(stream: UnixStream, woken: impl Fn() + Send + 'static) -> io::Result<Self> {
        stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
        let (requests, inbox) = mpsc::channel::<Request>();
        let (outbox, replies) = mpsc::channel::<Reply>();
        std::thread::Builder::new()
            .name("greetd".into())
            .spawn(move || {
                let mut stream = stream;
                while let Ok(request) = inbox.recv() {
                    let payload = encode(&request);
                    drop(request);
                    let reply = match write_message(&mut stream, payload.bytes()) {
                        Ok(()) => read_message(&mut stream).map_or(Reply::Broken, |p| decode(&p)),
                        Err(_) => Reply::Broken,
                    };
                    drop(payload);
                    let broken = matches!(reply, Reply::Broken);
                    if outbox.send(reply).is_err() {
                        return;
                    }
                    woken();
                    if broken {
                        return;
                    }
                }
            })?;
        Ok(Self { requests, replies })
    }

    /// Sends a request (its reply comes through `take`). False: the worker is gone.
    pub fn send(&self, request: Request) -> bool {
        self.requests.send(request).is_ok()
    }

    /// The next reply, if one arrived.
    pub fn take(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }
}

/// The session's argv as greetd needs it. greetd (session/worker.rs, master,
/// 2026-12-16) joins `cmd` with spaces and runs `/bin/sh -c "exec <joined>"`, so each
/// argument is single-quoted here (a `'` inside becomes `'\''`) and the shell gives back
/// exactly the argv split from the Exec line: no word splitting, globbing or expansion.
pub fn shell_words(argv: &[String]) -> Vec<String> {
    argv.iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_as_greetd_reads_them() {
        let v = |r: Request| -> Value { serde_json::from_slice(encode(&r).bytes()).unwrap() };
        assert_eq!(
            v(Request::CreateSession("alice".into())),
            json!({"type": "create_session", "username": "alice"})
        );
        assert_eq!(
            v(Request::Answer(Some(Secret::from(
                "pa\"ss\\w\u{e6}rd".to_string()
            )))),
            json!({"type": "post_auth_message_response", "response": "pa\"ss\\w\u{e6}rd"})
        );
        assert_eq!(
            v(Request::Answer(None)),
            json!({"type": "post_auth_message_response", "response": null})
        );
        assert_eq!(
            v(Request::StartSession {
                cmd: vec!["/usr/bin/sash-wm".into()],
                env: vec!["XDG_SESSION_TYPE=wayland".into()],
            }),
            json!({"type": "start_session", "cmd": ["/usr/bin/sash-wm"], "env": ["XDG_SESSION_TYPE=wayland"]})
        );
        assert_eq!(v(Request::Cancel), json!({"type": "cancel_session"}));
    }

    /// Control characters escape to six bytes each: the buffer was large enough.
    #[test]
    fn a_password_of_control_characters_escapes_in_place() {
        let password: String = "\u{1}".repeat(50);
        let e = encode(&Request::Answer(Some(Secret::from(password.clone()))));
        let v: Value = serde_json::from_slice(e.bytes()).unwrap();
        assert_eq!(v["response"], Value::from(password));
    }

    #[test]
    fn replies() {
        let d = |s: &str| decode(s.as_bytes());
        assert!(matches!(d(r#"{"type":"success"}"#), Reply::Success));
        assert!(matches!(
            d(r#"{"type":"error","error_type":"auth_error","description":"x"}"#),
            Reply::AuthError
        ));
        assert!(matches!(
            d(r#"{"type":"error","error_type":"error","description":"x"}"#),
            Reply::Error(_)
        ));
        for (t, k) in [
            ("visible", PromptKind::Visible),
            ("secret", PromptKind::Secret),
            ("info", PromptKind::Info),
            ("error", PromptKind::Error),
        ] {
            let r = d(&format!(
                r#"{{"type":"auth_message","auth_message_type":"{t}","auth_message":"Password:"}}"#
            ));
            assert!(matches!(r, Reply::Prompt(kind, _) if kind == k), "{t}");
        }
        // "Password:" is the field's own word; other questions keep theirs.
        let words = |t: &str, m: &str| match d(&format!(
            r#"{{"type":"auth_message","auth_message_type":"{t}","auth_message":"{m}"}}"#
        )) {
            Reply::Prompt(_, w) => w,
            _ => panic!("a prompt"),
        };
        assert!(words("secret", "Password: ").is_none());
        assert!(words("secret", "").is_none());
        assert!(words("visible", "Token code:") == Some(ClientText::from("Token code")));
        assert!(words("info", "Touch the reader") == Some(ClientText::from("Touch the reader")));
        assert!(words("error", "  ").is_none());
        for broken in [
            "",
            "{",
            "[]",
            r#"{"type":"nonsense"}"#,
            r#"{"type":"auth_message","auth_message_type":"other","auth_message":""}"#,
        ] {
            assert!(matches!(d(broken), Reply::Broken), "{broken}");
        }
    }

    /// What greetd's `sh -c "exec ..."` makes of the quoted words is the argv itself
    /// (checked with the real /bin/sh, printing each argument on its own line).
    #[test]
    fn session_words_survive_greetds_shell() {
        let argv: Vec<String> = [
            "/usr/bin/printf",
            "%s\\n",
            "two words",
            "it's",
            "$HOME",
            "*",
            "a;b|c&d",
            "`x`",
            "",
        ]
        .map(String::from)
        .to_vec();
        let line = format!("exec {}", shell_words(&argv).join(" "));
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &line])
            .env_clear()
            .output()
            .unwrap();
        let got = String::from_utf8(out.stdout).unwrap();
        let want: String = argv[2..].iter().map(|a| format!("{a}\n")).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn framing_and_the_length_cap() {
        let mut buf = Vec::new();
        write_message(&mut buf, b"{}").unwrap();
        assert_eq!(&buf[..4], &2u32.to_ne_bytes());
        assert_eq!(read_message(&mut &buf[..]).as_deref(), Some(&b"{}"[..]));
        // Too long: refused before anything is allocated for it.
        let mut huge = (MAX_MESSAGE as u32 + 1).to_ne_bytes().to_vec();
        huge.extend_from_slice(b"{}");
        assert_eq!(read_message(&mut &huge[..]), None);
        // Cut short.
        assert_eq!(read_message(&mut &buf[..3]), None);
        assert_eq!(read_message(&mut &buf[..5]), None);
    }
}
