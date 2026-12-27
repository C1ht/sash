// SPDX-License-Identifier: Apache-2.0

//! RUSTSEC-2026-0724: a D-Bus message with a header field or a flag that zbus does not know
//! must not end the connection (third_party/README.md). The messages are written byte by byte
//! into socket pairs; nothing here reaches a bus.

use std::{
    io::{IoSlice, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

use nix::sys::socket::{ControlMessage, MsgFlags, sendmsg};
use sash_shell::notifications::server::{Incoming, Notifications};

const PATH: &str = "/org/sash/Test";
const NAME: &str = "org.sash.Test";

struct Service;

#[zbus::interface(name = "org.sash.Test")]
impl Service {
    fn flags(&self, #[zbus(header)] header: zbus::message::Header<'_>) -> u8 {
        header.primary().flags().bits()
    }

    fn descriptors(&self, #[zbus(header)] header: zbus::message::Header<'_>) -> u8 {
        header.unix_fds().unwrap_or(0) as u8
    }

    fn echo(&self, text: String) -> String {
        text
    }
}

/// Bytes of a message, in either byte order; alignment counts from the start.
struct Bytes {
    out: Vec<u8>,
    big: bool,
}

impl Bytes {
    fn pad(&mut self, n: usize) {
        self.out.resize(self.out.len().next_multiple_of(n), 0);
    }

    fn order(&self, v: u32) -> [u8; 4] {
        if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    }

    fn u32(&mut self, v: u32) {
        self.pad(4);
        let v = self.order(v);
        self.out.extend(v);
    }

    fn text(&mut self, v: &str) {
        self.u32(v.len() as u32);
        self.out.extend(v.as_bytes());
        self.out.push(0);
    }

    fn signature(&mut self, v: &str) {
        self.out.push(v.len() as u8);
        self.out.extend(v.as_bytes());
        self.out.push(0);
    }

    fn set_u32(&mut self, at: usize, v: u32) {
        let v = self.order(v);
        self.out[at..at + 4].copy_from_slice(&v);
    }
}

/// A header field: its code, its signature and what writes its value.
type Field = (u8, String, Box<dyn Fn(&mut Bytes)>);

fn field(code: u8, signature: &str, value: impl Fn(&mut Bytes) + 'static) -> Field {
    (code, signature.into(), Box::new(value))
}

fn text(code: u8, signature: &str, value: &str) -> Field {
    let value = value.to_owned();
    field(code, signature, move |b| b.text(&value))
}

fn raw(code: u8, signature: &str, value: &'static [u8]) -> Field {
    field(code, signature, move |b| b.out.extend(value))
}

/// `depth` variants in each other, then a byte (the field's own variant is not counted).
fn variants(depth: usize) -> Field {
    field(200, "v", move |b| {
        for _ in 1..depth {
            b.signature("v");
        }
        b.signature("y");
        b.out.push(7);
    })
}

/// `depth` arrays in each other, then a byte.
fn arrays(depth: u32) -> Field {
    field(200, &format!("{}y", "a".repeat(depth as usize)), move |b| {
        for inner in (0..depth).rev() {
            b.u32(4 * inner + 1);
        }
        b.out.push(1);
    })
}

fn structures(depth: usize) -> Field {
    let signature = format!("{}y{}", "(".repeat(depth), ")".repeat(depth));
    field(200, &signature, |b| {
        b.pad(8);
        b.out.push(1);
    })
}

struct Call {
    big: bool,
    flags: u8,
    path: &'static str,
    interface: &'static str,
    member: &'static str,
    /// Written before and after the known fields.
    before: Vec<Field>,
    after: Vec<Field>,
    signature: &'static str,
    body: Vec<u8>,
}

impl Call {
    fn to(member: &'static str) -> Self {
        Self {
            big: false,
            flags: 0,
            path: PATH,
            interface: NAME,
            member,
            before: Vec::new(),
            after: Vec::new(),
            signature: "",
            body: Vec::new(),
        }
    }

    fn echo(text: &str) -> Self {
        let mut b = Bytes {
            out: Vec::new(),
            big: false,
        };
        b.text(text);
        Self {
            signature: "s",
            body: b.out,
            ..Self::to("Echo")
        }
    }

    fn with(mut self, field: Field) -> Self {
        self.after.push(field);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = Bytes {
            out: vec![if self.big { b'B' } else { b'l' }, 1, self.flags, 1],
            big: self.big,
        };
        b.u32(self.body.len() as u32);
        b.u32(7);
        b.u32(0);
        let mut known = vec![
            text(1, "o", self.path),
            text(2, "s", self.interface),
            text(3, "s", self.member),
        ];
        if !self.signature.is_empty() {
            let signature = self.signature;
            known.push(field(8, "g", move |b| b.signature(signature)));
        }
        for (code, signature, value) in self.before.iter().chain(&known).chain(&self.after) {
            b.pad(8);
            b.out.push(*code);
            b.signature(signature);
            value(&mut b);
        }
        let len = b.out.len() as u32 - 16;
        b.set_u32(12, len);
        b.pad(8);
        b.out.extend(&self.body);
        b.out
    }
}

/// The far end of a connection, which writes raw bytes.
struct Peer(UnixStream);

impl Peer {
    /// Signs in, up to the last line, which is left to `begin` or `call_at_once`.
    fn sign_in(mut stream: UnixStream) -> Self {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let uid: String = nix::unistd::getuid()
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        write!(stream, "\0AUTH EXTERNAL {uid}\r\n").unwrap();
        let mut peer = Self(stream);
        assert!(peer.line().starts_with("OK "));
        peer.0.write_all(b"NEGOTIATE_UNIX_FD\r\n").unwrap();
        assert_eq!(peer.line(), "AGREE_UNIX_FD");
        peer
    }

    fn line(&mut self) -> String {
        let mut line = Vec::new();
        while !line.ends_with(b"\r\n") {
            let mut byte = [0];
            self.0.read_exact(&mut byte).unwrap();
            line.push(byte[0]);
        }
        String::from_utf8(line).unwrap().trim_end().to_owned()
    }

    fn send(&self, bytes: &[u8], fds: &[RawFd]) {
        let rights = [ControlMessage::ScmRights(fds)];
        let control = if fds.is_empty() { &[][..] } else { &rights[..] };
        let sent = sendmsg::<()>(
            self.0.as_raw_fd(),
            &[IoSlice::new(bytes)],
            control,
            MsgFlags::MSG_NOSIGNAL,
            None,
        )
        .unwrap();
        (&self.0).write_all(&bytes[sent..]).unwrap();
    }

    /// The body of the answer; `None` when none comes (zbus stops reading, and leaves the
    /// socket open).
    fn answer(&mut self) -> Option<Vec<u8>> {
        let mut head = [0; 16];
        self.0.read_exact(&mut head).ok()?;
        assert_eq!(head[1], 2, "a reply, not an error");
        // In the byte order of the call.
        let read = match head[0] {
            b'B' => u32::from_be_bytes,
            _ => u32::from_le_bytes,
        };
        let word = |at: usize| read(head[at..at + 4].try_into().unwrap()) as usize;
        let mut rest = vec![0; word(12).next_multiple_of(8) + word(4)];
        self.0.read_exact(&mut rest).unwrap();
        Some(rest.split_off(word(12).next_multiple_of(8)))
    }

    fn call(&mut self, call: &Call) -> Option<Vec<u8>> {
        self.send(&call.bytes(), &[]);
        self.answer()
    }

    /// An ordinary call is answered: the connection still works.
    fn works(&mut self) -> bool {
        let call = Call::echo("still here");
        self.call(&call) == Some(call.body)
    }
}

fn pair() -> (UnixStream, zbus::blocking::connection::Builder<'static>) {
    let (a, b) = UnixStream::pair().unwrap();
    let builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
        .server(zbus::Guid::generate())
        .unwrap()
        .p2p();
    (b, builder)
}

/// Runs `test` against a zbus service; `first` goes out with the last line of signing in.
fn against_zbus(first: &[u8], fds: &[RawFd], test: impl FnOnce(&mut Peer)) {
    let (stream, builder) = pair();
    let service =
        std::thread::spawn(move || builder.serve_at(PATH, Service).unwrap().build().unwrap());
    let mut peer = Peer::sign_in(stream);
    peer.send(&[b"BEGIN\r\n", first].concat(), fds);
    let _service = service.join().unwrap();
    test(&mut peer);
}

/// A call with these fields is answered, and so is the next one.
fn ignored(what: &str, call: Call) {
    against_zbus(&[], &[], |peer| {
        assert_eq!(peer.call(&call), Some(call.body.clone()), "{what}");
        assert!(peer.works(), "{what}: the connection works");
    });
}

/// A call with these fields is broken: zbus ends the connection, with no panic and no hang.
fn ends(what: &str, call: Call) {
    let (stream, builder) = pair();
    let service =
        std::thread::spawn(move || builder.serve_at(PATH, Service).unwrap().build().unwrap());
    let peer = Peer::sign_in(stream);
    peer.send(&[&b"BEGIN\r\n"[..], &call.bytes()].concat(), &[]);
    let service = service.join().unwrap();
    let (tx, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        service.closed();
        let _ = tx.send(());
    });
    assert!(
        ended.recv_timeout(Duration::from_secs(5)).is_ok(),
        "{what}: refused"
    );
}

fn refused(what: &str, field: Field) {
    ends(what, Call::echo("x").with(field));
}

#[test]
fn an_unknown_field_is_ignored() {
    ignored("a string", Call::echo("a").with(text(200, "s", "new")));
    ignored("the next code", Call::echo("a").with(text(10, "s", "new")));
    ignored("the last code", Call::echo("a").with(raw(255, "y", &[1])));
    let mut first = Call::echo("before the known ones");
    first.before.push(text(11, "o", "/new"));
    ignored("first", first);
}

#[test]
fn several_unknown_fields_are_ignored() {
    // Lengths of every kind before the next field's padding, around and between known ones.
    let mut call = Call::echo("several");
    for n in 0..20u8 {
        let value = "x".repeat(n as usize);
        call.before.push(text(100 + n, "s", &value));
        call.after.push(text(150 + n, "s", &value));
    }
    ignored("forty", call);
    ignored(
        "the same one twice",
        Call::echo("a")
            .with(raw(77, "y", &[1]))
            .with(raw(77, "y", &[2])),
    );
}

#[test]
fn unknown_fields_in_big_endian_are_ignored() {
    let mut call = Call::to("Flags").with(text(200, "s", "new"));
    call.big = true;
    call.after.push(field(201, "au", |b| {
        b.u32(8);
        b.u32(1);
        b.u32(2);
    }));
    against_zbus(&[], &[], |peer| {
        assert_eq!(peer.call(&call), Some(vec![0]));
        assert!(peer.works());
    });
}

/// Values that dbus-daemon 1.16 and dbus-broker 37 pass on, and that zvariant would refuse
/// inside a header.
#[test]
fn nested_values_are_ignored() {
    ignored("32 arrays", Call::echo("a").with(arrays(32)));
    ignored("32 structures", Call::echo("a").with(structures(32)));
    ignored("61 variants", Call::echo("a").with(variants(61)));
    ignored(
        "a dict",
        Call::echo("a").with(field(200, "a{sv}", |b| {
            b.u32(0);
            let at = b.out.len();
            b.pad(8);
            let start = b.out.len();
            for key in ["one", "three"] {
                b.pad(8);
                b.text(key);
                b.signature("(ybd)");
                b.pad(8);
                b.out.push(1);
                b.u32(1);
                b.pad(8);
                b.out.extend([0; 8]);
            }
            let len = (b.out.len() - start) as u32;
            b.set_u32(at - 4, len);
        })),
    );
    ignored(
        "an empty array of structures",
        Call::echo("a").with(field(200, "a(ts)", |b| {
            b.u32(0);
            b.pad(8);
        })),
    );
}

#[test]
fn a_large_unknown_value_is_ignored() {
    const LEN: u32 = 8 * 1024 * 1024;
    for (signature, alignment) in [("ay", 1), ("at", 8)] {
        ignored(
            signature,
            Call::echo("large").with(field(200, signature, move |b| {
                b.u32(LEN);
                b.pad(alignment);
                b.out.resize(b.out.len() + LEN as usize, 0xaa);
            })),
        );
    }
}

#[test]
fn a_malformed_unknown_value_ends_the_connection_only() {
    let past = |b: &mut Bytes| b.u32(5000);
    refused("a string past the header", field(200, "s", past));
    refused("an array past the header", field(200, "ay", past));
    refused("the longest length", field(200, "at", |b| b.u32(u32::MAX)));
    refused("no value", raw(200, "t", &[]));
    refused("no type", raw(200, "", &[]));
    refused("two types", raw(200, "yy", &[1, 1]));
    refused("two structures", raw(200, "(y)(y)", &[0; 24]));
    refused("no such type", raw(200, "!", &[1]));
    refused("a signature cut short", raw(200, "a", &[0; 8]));
    // Nothing in each element: a reader could go on for ever.
    refused(
        "an array of nothing",
        field(200, "a()", |b| {
            b.u32(8);
            b.pad(8);
            b.out.extend([0; 8]);
        }),
    );
    refused(
        "an element over the array's end",
        field(200, "au", |b| {
            b.u32(6);
            b.out.extend([0; 8]);
        }),
    );
    refused(
        "padding that is not zero",
        field(200, "u", |b| {
            while b.out.len() % 4 != 0 {
                b.out.push(1);
            }
            b.out.push(1);
            b.u32(1);
        }),
    );
    refused("100 variants", variants(100));
}

#[test]
fn code_0_is_still_an_error() {
    refused("alone", text(0, "s", "zero"));
    let call = Call::echo("x")
        .with(text(200, "s", "new"))
        .with(text(0, "s", "zero"));
    ends("after an unknown one", call);
}

#[test]
fn known_fields_are_checked_as_before() {
    refused("a sender that is a number", field(7, "u", |b| b.u32(1)));
    refused("a reply to message 0", field(5, "u", |b| b.u32(0)));
    let call = Call::echo("x")
        .with(text(200, "s", "new"))
        .with(field(5, "u", |b| b.u32(0)));
    ends("beside an unknown one", call);
}

#[test]
fn an_unknown_flag_is_ignored() {
    against_zbus(&[], &[], |peer| {
        for (sent, seen) in [(0x80, 0), (0xf8, 0), (0x44, 0x4)] {
            let mut call = Call::to("Flags");
            call.flags = sent;
            assert_eq!(peer.call(&call), Some(vec![seen]), "{sent:#x}");
        }
        assert!(peer.works());
    });
}

#[test]
fn a_handle_in_an_unknown_field_is_ignored() {
    let handle = |n: u32| field(200, "h", move |b| b.u32(n));
    // No descriptor came with it: dbus-broker passes that on.
    ignored("no such descriptor", Call::echo("a").with(handle(5)));

    let file = std::fs::File::open("/dev/null").unwrap();
    let mut call = Call::to("Descriptors").with(handle(0));
    call.before.push(field(9, "u", |b| b.u32(1)));
    against_zbus(&[], &[], |peer| {
        peer.send(&call.bytes(), &[file.as_raw_fd()]);
        assert_eq!(peer.answer(), Some(vec![1]));
        assert!(peer.works());
    });
    // Received with the end of signing in: zbus reads the header's fields once more there.
    against_zbus(&call.bytes(), &[file.as_raw_fd()], |peer| {
        assert_eq!(peer.answer(), Some(vec![1]));
        assert!(peer.works());
    });
}

/// The same through what the shell really serves.
#[test]
fn notifications_go_on_after_an_unknown_field() {
    let (stream, builder) = pair();
    let server = std::thread::spawn(move || Notifications::serve(builder, false));
    let mut peer = Peer::sign_in(stream);
    peer.send(b"BEGIN\r\n", &[]);
    let server = server.join().unwrap();

    let notify = |summary: &str| {
        let mut b = Bytes {
            out: Vec::new(),
            big: false,
        };
        b.text("Mail");
        b.u32(0);
        b.text("");
        b.text(summary);
        b.text("");
        b.u32(0);
        b.u32(0);
        b.pad(8);
        b.u32(-1i32 as u32);
        Call {
            path: "/org/freedesktop/Notifications",
            interface: "org.freedesktop.Notifications",
            signature: "susssasa{sv}i",
            body: b.out,
            ..Call::to("Notify")
        }
    };
    let mut odd = notify("first").with(text(200, "s", "new"));
    odd.flags = 0x80;
    assert_eq!(peer.call(&odd), Some(vec![1, 0, 0, 0]));
    assert_eq!(peer.call(&notify("second")), Some(vec![2, 0, 0, 0]));
    let shown = server.take();
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|i| matches!(i, Incoming::Notify(_))));
}
