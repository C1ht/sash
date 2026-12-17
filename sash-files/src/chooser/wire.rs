// SPDX-License-Identifier: Apache-2.0

//! What the shell and the file dialog say to each other over the socket sash-wm hands
//! the dialog (owner, 2026-12-17; docs/file-chooser-investigation.md, "The transport"):
//! one request in, one answer out, each a length-prefixed message of Sash's own with
//! caps on every part. sash-shell writes requests and reads answers with this module;
//! the dialog the other way round. The end of the socket either way ends the call.
//!
//! Everything in a request comes from the asking app (titles, labels, filters, names,
//! paths): client text or the user's data, never logged or recorded; the types here
//! have no Debug output of it. An answer is the user's choice: file:// URIs only.
//!
//! A message: a u32 length (little endian, at most `MAX_MESSAGE`), then the body: a
//! 4-byte tag (`REQUEST` or `ANSWER`) and the fields in a fixed order. A byte string is
//! a u32 length and the bytes; a list is a u32 count and its items. Any cap broken, a
//! string that must be UTF-8 and is not, bytes left over or missing: the message is
//! refused whole.

use std::io::{self, Read, Write};

/// A whole message at most (the investigation's 64 KiB).
pub const MAX_MESSAGE: usize = 64 * 1024;
/// A title, label, name or id at most (bytes; titles are cut to 256 glyphs on show).
pub const MAX_TEXT: usize = 1024;
/// Filters at most.
pub const MAX_FILTERS: usize = 34;
/// Patterns per filter at most.
pub const MAX_PATTERNS: usize = 89;
/// A glob or MIME pattern at most (bytes).
pub const MAX_PATTERN: usize = 256;
/// Choices at most.
pub const MAX_CHOICES: usize = 13;
/// Options per choice at most.
pub const MAX_OPTIONS: usize = 34;
/// A file name at most (bytes): `current_name` and SaveFiles' names.
pub const MAX_NAME: usize = 255;
/// A path at most (bytes).
pub const MAX_PATH: usize = 4096;
/// SaveFiles' names at most.
pub const MAX_FILES: usize = 1024;
/// URIs in an answer at most.
pub const MAX_URIS: usize = 1024;
/// A URI at most: a path of MAX_PATH bytes, each escaped, after "file://".
pub const MAX_URI: usize = 7 + 3 * MAX_PATH;
/// An xdg-foreign handle or an activation token at most (bytes).
pub const MAX_HANDLE: usize = 256;

const REQUEST: &[u8; 4] = b"SFC1";
const ANSWER: &[u8; 4] = b"SFA1";

/// Which call the dialog serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Call {
    #[default]
    Open,
    Save,
    SaveFiles,
}

/// One pattern of a filter: a glob (`*.txt`) or a MIME type (`image/png`).
#[derive(Clone, PartialEq, Eq)]
pub enum Pattern {
    Glob(String),
    Mime(String),
}

/// A named filter (`a(sa(us))` in the portal).
#[derive(Clone, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<Pattern>,
}

/// A choice (`(ssa(ss)s)`): id, label, options (id, label; none: a boolean), initial.
#[derive(Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub initial: String,
}

/// What the dialog is asked.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ask {
    pub call: Call,
    /// The window's title (the app's words).
    pub title: String,
    pub accept_label: Option<String>,
    pub modal: bool,
    pub multiple: bool,
    pub directory: bool,
    pub filters: Vec<Filter>,
    pub current_filter: Option<Filter>,
    pub choices: Vec<Choice>,
    pub current_name: Option<String>,
    /// Paths as bytes (the portal's `ay`, the trailing NUL removed).
    pub current_folder: Option<Vec<u8>>,
    pub current_file: Option<Vec<u8>>,
    /// SaveFiles' names.
    pub files: Vec<Vec<u8>>,
    /// The asking window's xdg-foreign handle (`wayland:` taken off).
    pub parent: Option<String>,
    /// An activation token from the shell (only when the asking window is focused).
    pub token: Option<String>,
}

impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Ask({:?}, {} filters, {} choices)",
            self.call,
            self.filters.len(),
            self.choices.len()
        )
    }
}

/// How the dialog ended.
#[derive(Clone, PartialEq, Eq)]
pub enum Answer {
    /// The user chose: file:// URIs, the chosen filter and the choices' values.
    Chosen {
        uris: Vec<String>,
        current_filter: Option<Filter>,
        choices: Vec<(String, String)>,
    },
    Cancelled,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Answer::Chosen { uris, .. } => write!(f, "Chosen({} uris)", uris.len()),
            Answer::Cancelled => write!(f, "Cancelled"),
        }
    }
}

/// Why a message was refused (no content in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    TooLong,
    TooMany,
    NotText,
    Malformed,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::TooLong => "a part is too long",
            Refused::TooMany => "too many parts",
            Refused::NotText => "a text part is not UTF-8",
            Refused::Malformed => "malformed",
        })
    }
}

impl From<Refused> for io::Error {
    fn from(r: Refused) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, r.to_string())
    }
}

// ---- Checks (the shell applies them to what the portal sends, too) ----------------

/// A text part within `cap` bytes.
pub fn text_ok(s: &str, cap: usize) -> Result<(), Refused> {
    if s.len() > cap {
        Err(Refused::TooLong)
    } else {
        Ok(())
    }
}

impl Ask {
    /// Every cap, as `encode` and `decode` check them.
    pub fn check(&self) -> Result<(), Refused> {
        text_ok(&self.title, MAX_TEXT)?;
        if let Some(l) = &self.accept_label {
            text_ok(l, MAX_TEXT)?;
        }
        if self.filters.len() > MAX_FILTERS {
            return Err(Refused::TooMany);
        }
        for f in self.filters.iter().chain(&self.current_filter) {
            f.check()?;
        }
        if self.choices.len() > MAX_CHOICES {
            return Err(Refused::TooMany);
        }
        for c in &self.choices {
            c.check()?;
        }
        if let Some(n) = &self.current_name {
            text_ok(n, MAX_NAME)?;
        }
        for p in self.current_folder.iter().chain(&self.current_file) {
            if p.len() > MAX_PATH {
                return Err(Refused::TooLong);
            }
        }
        if self.files.len() > MAX_FILES {
            return Err(Refused::TooMany);
        }
        if self.files.iter().any(|f| f.len() > MAX_NAME) {
            return Err(Refused::TooLong);
        }
        for h in self.parent.iter().chain(&self.token) {
            text_ok(h, MAX_HANDLE)?;
        }
        Ok(())
    }
}

impl Filter {
    pub fn check(&self) -> Result<(), Refused> {
        text_ok(&self.name, MAX_TEXT)?;
        if self.patterns.len() > MAX_PATTERNS {
            return Err(Refused::TooMany);
        }
        for p in &self.patterns {
            let (Pattern::Glob(s) | Pattern::Mime(s)) = p;
            text_ok(s, MAX_PATTERN)?;
        }
        Ok(())
    }
}

impl Choice {
    pub fn check(&self) -> Result<(), Refused> {
        text_ok(&self.id, MAX_TEXT)?;
        text_ok(&self.label, MAX_TEXT)?;
        text_ok(&self.initial, MAX_TEXT)?;
        if self.options.len() > MAX_OPTIONS {
            return Err(Refused::TooMany);
        }
        for (id, label) in &self.options {
            text_ok(id, MAX_TEXT)?;
            text_ok(label, MAX_TEXT)?;
        }
        Ok(())
    }
}

// ---- Encoding ----------------------------------------------------------------------

struct Out(Vec<u8>);

impl Out {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn bytes(&mut self, b: &[u8]) {
        self.len(b.len());
        self.0.extend_from_slice(b);
    }
    fn text(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn flag(&mut self, b: bool) {
        self.u32(b.into());
    }
    fn some_text(&mut self, s: &Option<String>) {
        self.flag(s.is_some());
        if let Some(s) = s {
            self.text(s);
        }
    }
    fn some_bytes(&mut self, b: &Option<Vec<u8>>) {
        self.flag(b.is_some());
        if let Some(b) = b {
            self.bytes(b);
        }
    }
    fn filter(&mut self, f: &Filter) {
        self.text(&f.name);
        self.len(f.patterns.len());
        for p in &f.patterns {
            match p {
                Pattern::Glob(s) => {
                    self.u32(0);
                    self.text(s);
                }
                Pattern::Mime(s) => {
                    self.u32(1);
                    self.text(s);
                }
            }
        }
    }
    fn some_filter(&mut self, f: &Option<Filter>) {
        self.flag(f.is_some());
        if let Some(f) = f {
            self.filter(f);
        }
    }
    /// The framed message.
    fn finish(self) -> Result<Vec<u8>, Refused> {
        if self.0.len() > MAX_MESSAGE {
            return Err(Refused::TooLong);
        }
        let mut out = Vec::with_capacity(4 + self.0.len());
        out.extend_from_slice(&(self.0.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.0);
        Ok(out)
    }
}

/// The framed request (refused when a cap is broken).
pub fn encode_ask(ask: &Ask) -> Result<Vec<u8>, Refused> {
    ask.check()?;
    let mut o = Out(Vec::new());
    o.0.extend_from_slice(REQUEST);
    o.u32(match ask.call {
        Call::Open => 0,
        Call::Save => 1,
        Call::SaveFiles => 2,
    });
    o.text(&ask.title);
    o.some_text(&ask.accept_label);
    o.flag(ask.modal);
    o.flag(ask.multiple);
    o.flag(ask.directory);
    o.len(ask.filters.len());
    for f in &ask.filters {
        o.filter(f);
    }
    o.some_filter(&ask.current_filter);
    o.len(ask.choices.len());
    for c in &ask.choices {
        o.text(&c.id);
        o.text(&c.label);
        o.len(c.options.len());
        for (id, label) in &c.options {
            o.text(id);
            o.text(label);
        }
        o.text(&c.initial);
    }
    o.some_text(&ask.current_name);
    o.some_bytes(&ask.current_folder);
    o.some_bytes(&ask.current_file);
    o.len(ask.files.len());
    for f in &ask.files {
        o.bytes(f);
    }
    o.some_text(&ask.parent);
    o.some_text(&ask.token);
    o.finish()
}

/// The framed answer (refused when a cap is broken or a URI is not file://).
pub fn encode_answer(answer: &Answer) -> Result<Vec<u8>, Refused> {
    let mut o = Out(Vec::new());
    o.0.extend_from_slice(ANSWER);
    match answer {
        Answer::Cancelled => o.u32(1),
        Answer::Chosen {
            uris,
            current_filter,
            choices,
        } => {
            check_answer(uris, current_filter, choices)?;
            o.u32(0);
            o.len(uris.len());
            for u in uris {
                o.text(u);
            }
            o.some_filter(current_filter);
            o.len(choices.len());
            for (id, value) in choices {
                o.text(id);
                o.text(value);
            }
        }
    }
    o.finish()
}

fn check_answer(
    uris: &[String],
    current_filter: &Option<Filter>,
    choices: &[(String, String)],
) -> Result<(), Refused> {
    if uris.len() > MAX_URIS || choices.len() > MAX_CHOICES {
        return Err(Refused::TooMany);
    }
    for u in uris {
        text_ok(u, MAX_URI)?;
        if crate::uri::from_uri(u).is_none() {
            return Err(Refused::Malformed);
        }
    }
    if let Some(f) = current_filter {
        f.check()?;
    }
    for (id, value) in choices {
        text_ok(id, MAX_TEXT)?;
        text_ok(value, MAX_TEXT)?;
    }
    Ok(())
}

// ---- Decoding ----------------------------------------------------------------------

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Refused> {
        if self.0.len() < n {
            return Err(Refused::Malformed);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u32(&mut self) -> Result<u32, Refused> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn count(&mut self, cap: usize) -> Result<usize, Refused> {
        let n = self.u32()? as usize;
        if n > cap {
            return Err(Refused::TooMany);
        }
        Ok(n)
    }
    fn bytes(&mut self, cap: usize) -> Result<Vec<u8>, Refused> {
        let n = self.u32()? as usize;
        if n > cap {
            return Err(Refused::TooLong);
        }
        Ok(self.take(n)?.to_vec())
    }
    fn text(&mut self, cap: usize) -> Result<String, Refused> {
        String::from_utf8(self.bytes(cap)?).map_err(|_| Refused::NotText)
    }
    fn flag(&mut self) -> Result<bool, Refused> {
        match self.u32()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refused::Malformed),
        }
    }
    fn some_text(&mut self, cap: usize) -> Result<Option<String>, Refused> {
        Ok(if self.flag()? {
            Some(self.text(cap)?)
        } else {
            None
        })
    }
    fn some_bytes(&mut self, cap: usize) -> Result<Option<Vec<u8>>, Refused> {
        Ok(if self.flag()? {
            Some(self.bytes(cap)?)
        } else {
            None
        })
    }
    fn filter(&mut self) -> Result<Filter, Refused> {
        let name = self.text(MAX_TEXT)?;
        let n = self.count(MAX_PATTERNS)?;
        let mut patterns = Vec::with_capacity(n);
        for _ in 0..n {
            let kind = self.u32()?;
            let s = self.text(MAX_PATTERN)?;
            patterns.push(match kind {
                0 => Pattern::Glob(s),
                1 => Pattern::Mime(s),
                _ => return Err(Refused::Malformed),
            });
        }
        Ok(Filter { name, patterns })
    }
    fn some_filter(&mut self) -> Result<Option<Filter>, Refused> {
        Ok(if self.flag()? {
            Some(self.filter()?)
        } else {
            None
        })
    }
    fn tag(&mut self, tag: &[u8; 4]) -> Result<(), Refused> {
        if self.take(4)? == tag {
            Ok(())
        } else {
            Err(Refused::Malformed)
        }
    }
    fn end(&self) -> Result<(), Refused> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Refused::Malformed)
        }
    }
}

/// A request's body (the frame's length already taken off).
pub fn decode_ask(body: &[u8]) -> Result<Ask, Refused> {
    let mut i = In(body);
    i.tag(REQUEST)?;
    let call = match i.u32()? {
        0 => Call::Open,
        1 => Call::Save,
        2 => Call::SaveFiles,
        _ => return Err(Refused::Malformed),
    };
    let title = i.text(MAX_TEXT)?;
    let accept_label = i.some_text(MAX_TEXT)?;
    let modal = i.flag()?;
    let multiple = i.flag()?;
    let directory = i.flag()?;
    let n = i.count(MAX_FILTERS)?;
    let mut filters = Vec::with_capacity(n);
    for _ in 0..n {
        filters.push(i.filter()?);
    }
    let current_filter = i.some_filter()?;
    let n = i.count(MAX_CHOICES)?;
    let mut choices = Vec::with_capacity(n);
    for _ in 0..n {
        let id = i.text(MAX_TEXT)?;
        let label = i.text(MAX_TEXT)?;
        let m = i.count(MAX_OPTIONS)?;
        let mut options = Vec::with_capacity(m);
        for _ in 0..m {
            options.push((i.text(MAX_TEXT)?, i.text(MAX_TEXT)?));
        }
        let initial = i.text(MAX_TEXT)?;
        choices.push(Choice {
            id,
            label,
            options,
            initial,
        });
    }
    let current_name = i.some_text(MAX_NAME)?;
    let current_folder = i.some_bytes(MAX_PATH)?;
    let current_file = i.some_bytes(MAX_PATH)?;
    let n = i.count(MAX_FILES)?;
    let mut files = Vec::with_capacity(n);
    for _ in 0..n {
        files.push(i.bytes(MAX_NAME)?);
    }
    let parent = i.some_text(MAX_HANDLE)?;
    let token = i.some_text(MAX_HANDLE)?;
    i.end()?;
    Ok(Ask {
        call,
        title,
        accept_label,
        modal,
        multiple,
        directory,
        filters,
        current_filter,
        choices,
        current_name,
        current_folder,
        current_file,
        files,
        parent,
        token,
    })
}

/// An answer's body (the frame's length already taken off).
pub fn decode_answer(body: &[u8]) -> Result<Answer, Refused> {
    let mut i = In(body);
    i.tag(ANSWER)?;
    let answer = match i.u32()? {
        1 => Answer::Cancelled,
        0 => {
            let n = i.count(MAX_URIS)?;
            let mut uris = Vec::with_capacity(n);
            for _ in 0..n {
                uris.push(i.text(MAX_URI)?);
            }
            let current_filter = i.some_filter()?;
            let n = i.count(MAX_CHOICES)?;
            let mut choices = Vec::with_capacity(n);
            for _ in 0..n {
                choices.push((i.text(MAX_TEXT)?, i.text(MAX_TEXT)?));
            }
            check_answer(&uris, &current_filter, &choices)?;
            Answer::Chosen {
                uris,
                current_filter,
                choices,
            }
        }
        _ => return Err(Refused::Malformed),
    };
    i.end()?;
    Ok(answer)
}

/// Reads one framed message's body (blocking). Ok(None): the other end closed before a
/// message began.
pub fn read_message(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match from.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(Refused::TooLong.into());
    }
    let mut body = vec![0; len];
    from.read_exact(&mut body)?;
    Ok(Some(body))
}

/// Writes a framed message (from `encode_*`).
pub fn write_message(to: &mut impl Write, framed: &[u8]) -> io::Result<()> {
    to.write_all(framed)?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Ask {
        Ask {
            call: Call::Open,
            title: "Open a picture".into(),
            accept_label: Some("Use".into()),
            modal: true,
            multiple: true,
            directory: false,
            filters: vec![
                Filter {
                    name: "Pictures".into(),
                    patterns: vec![
                        Pattern::Mime("image/*".into()),
                        Pattern::Glob("*.xcf".into()),
                    ],
                },
                Filter {
                    name: "All".into(),
                    patterns: vec![Pattern::Glob("*".into())],
                },
            ],
            current_filter: Some(Filter {
                name: "All".into(),
                patterns: vec![Pattern::Glob("*".into())],
            }),
            choices: vec![Choice {
                id: "enc".into(),
                label: "Encoding".into(),
                options: vec![("utf8".into(), "UTF-8".into())],
                initial: "utf8".into(),
            }],
            current_name: Some("x.png".into()),
            current_folder: Some(b"/tmp/\xff".to_vec()),
            current_file: None,
            files: vec![b"a".to_vec()],
            parent: Some("abc".into()),
            token: Some("tok".into()),
        }
    }

    fn body(framed: &[u8]) -> &[u8] {
        &framed[4..]
    }

    #[test]
    fn a_request_and_an_answer_round_trip() {
        let ask = full();
        let framed = encode_ask(&ask).unwrap();
        assert_eq!(decode_ask(body(&framed)).unwrap(), ask);
        let answer = Answer::Chosen {
            uris: vec!["file:///tmp/a%20b".into()],
            current_filter: ask.current_filter.clone(),
            choices: vec![("enc".into(), "utf8".into())],
        };
        let framed = encode_answer(&answer).unwrap();
        assert_eq!(decode_answer(body(&framed)).unwrap(), answer);
        let framed = encode_answer(&Answer::Cancelled).unwrap();
        assert_eq!(decode_answer(body(&framed)).unwrap(), Answer::Cancelled);
    }

    #[test]
    fn every_cap_is_refused() {
        let mut a = full();
        a.title = "x".repeat(MAX_TEXT + 1);
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
        let mut a = full();
        a.filters = vec![a.filters[0].clone(); MAX_FILTERS + 1];
        assert_eq!(encode_ask(&a), Err(Refused::TooMany));
        let mut a = full();
        a.filters[0].patterns = vec![Pattern::Glob("*".into()); MAX_PATTERNS + 1];
        assert_eq!(encode_ask(&a), Err(Refused::TooMany));
        let mut a = full();
        a.filters[0].patterns = vec![Pattern::Glob("*".repeat(MAX_PATTERN + 1))];
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
        let mut a = full();
        a.choices = vec![a.choices[0].clone(); MAX_CHOICES + 1];
        assert_eq!(encode_ask(&a), Err(Refused::TooMany));
        let mut a = full();
        a.choices[0].options = vec![("a".into(), "b".into()); MAX_OPTIONS + 1];
        assert_eq!(encode_ask(&a), Err(Refused::TooMany));
        let mut a = full();
        a.current_name = Some("n".repeat(MAX_NAME + 1));
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
        let mut a = full();
        a.current_folder = Some(vec![b'a'; MAX_PATH + 1]);
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
        let mut a = full();
        a.files = vec![b"a".to_vec(); MAX_FILES + 1];
        assert_eq!(encode_ask(&a), Err(Refused::TooMany));
        let mut a = full();
        a.parent = Some("h".repeat(MAX_HANDLE + 1));
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
        // Within every cap but over the whole message's.
        let mut a = full();
        a.filters = (0..MAX_FILTERS)
            .map(|_| Filter {
                name: "n".into(),
                patterns: vec![Pattern::Glob("g".repeat(MAX_PATTERN)); MAX_PATTERNS],
            })
            .collect();
        assert_eq!(encode_ask(&a), Err(Refused::TooLong));
    }

    #[test]
    fn an_answer_gives_only_local_file_uris() {
        for bad in [
            "https://example.org/a",
            "file://host/a",
            "file:///a/../b",
            "file:///a%00b",
            "relative",
        ] {
            let answer = Answer::Chosen {
                uris: vec![bad.into()],
                current_filter: None,
                choices: Vec::new(),
            };
            assert_eq!(encode_answer(&answer), Err(Refused::Malformed), "{bad}");
        }
        // Decoding checks the same (a dialog that wrote its own bytes).
        let mut o = Out(Vec::new());
        o.0.extend_from_slice(ANSWER);
        o.u32(0);
        o.len(1);
        o.text("https://example.org/a");
        o.flag(false);
        o.len(0);
        assert_eq!(decode_answer(&o.0), Err(Refused::Malformed));
    }

    #[test]
    fn hostile_bytes_never_panic_and_are_refused() {
        let framed = encode_ask(&full()).unwrap();
        let body = body(&framed);
        // Every truncation, and every single byte changed to 0xff.
        for n in 0..body.len() {
            assert!(decode_ask(&body[..n]).is_err(), "truncated at {n}");
        }
        for at in 0..body.len() {
            let mut b = body.to_vec();
            b[at] = 0xff;
            let _ = decode_ask(&b);
            let _ = decode_answer(&b);
        }
        // Trailing bytes.
        let mut b = body.to_vec();
        b.push(0);
        assert_eq!(decode_ask(&b), Err(Refused::Malformed));
        // A huge count is refused before anything is allocated for it.
        let mut o = Out(Vec::new());
        o.0.extend_from_slice(ANSWER);
        o.u32(0);
        o.u32(u32::MAX);
        assert_eq!(decode_answer(&o.0), Err(Refused::TooMany));
        // A frame longer than the cap is refused before it is read.
        let mut r: &[u8] = &((MAX_MESSAGE as u32 + 1).to_le_bytes());
        assert!(read_message(&mut r).is_err());
        let mut r: &[u8] = &[];
        assert!(read_message(&mut r).unwrap().is_none(), "EOF");
    }

    #[test]
    fn nothing_of_the_content_is_in_debug_output() {
        let a = full();
        let text = format!("{a:?}");
        for secret in ["Open a picture", "Pictures", "x.png", "abc", "tok", "Use"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let answer = Answer::Chosen {
            uris: vec!["file:///tmp/secret".into()],
            current_filter: None,
            choices: Vec::new(),
        };
        assert!(!format!("{answer:?}").contains("secret"));
    }
}
