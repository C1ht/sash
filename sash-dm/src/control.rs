// SPDX-License-Identifier: Apache-2.0

//! What sash-dm and its worker processes tell each other, over a socket pair only they
//! hold, in the login screen's frame format (the library).

use std::os::fd::OwnedFd;

use sash_dm::{
    Bad, Fields, Frame, Kind, Secret, answer_frame, name_ok, prompt_frame, read_answer, read_prompt,
};

use crate::sessions::Session;

/// The longest control frame.
pub const MAX_CONTROL: usize = 16 * 1024;

/// What every worker is told first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub vt: u8,
    /// The soft core-file limit sash-dm was started with (it lowers its own).
    pub core: u64,
}

/// The descriptor a worker is started with besides its control socket.
pub enum Handed {
    /// The login screen's end of its socket.
    Screen(OwnedFd),
    /// A login's: the end of a pipe that a session's program may write two bytes to
    /// (daemon.rs, `Overlap`). Only an overlapping one gets it.
    News(OwnedFd),
}

/// What to open. No Debug.
#[derive(Clone, PartialEq, Eq)]
pub struct Opening {
    pub session: Session,
    /// The terminal it is on: never the login screen's.
    pub vt: u8,
    /// The login screen still shows: the program gets the pipe, and a
    /// failure before it starts is reported (`Report::Unopened`) instead of ending the
    /// worker, so the session can be opened the plain way.
    pub overlap: bool,
}

/// From sash-dm to a worker. No Debug: names and passwords.
pub enum Order {
    /// Run the login screen.
    Greet(Place),
    /// Check this user.
    Login(Place, String),
    Answer(Option<Secret>),
    /// The user was let in and sash-greeter is gone: start this session.
    Open(Opening),
}

/// From a worker to sash-dm. No Debug: PAM's words.
pub enum Report {
    Prompt(Kind, String),
    /// PAM let the user in.
    Ready,
    /// It did not; the words to show, if there is more to say than "wrong password".
    Denied(Option<String>),
    /// The session's program runs.
    Started,
    /// An overlapping session could not be opened, and nothing of the user's ran; another
    /// Open may come.
    Unopened,
}

fn place(kind: u8, p: &Place, name: &str) -> Secret {
    Frame::new(kind, 9 + name.len())
        .put(&[p.vt])
        .put(&p.core.to_le_bytes())
        .put(name.as_bytes())
        .done()
}

fn read_place(f: &mut Fields) -> Result<Place, Bad> {
    let vt = f.byte()?;
    let core = f.number()?;
    Ok(Place { vt, core })
}

impl Order {
    pub fn encode(&self) -> Secret {
        match self {
            Order::Greet(p) => place(1, p, ""),
            Order::Login(p, name) => place(2, p, name),
            Order::Answer(a) => answer_frame(3, a.as_ref()),
            Order::Open(Opening {
                session: s,
                vt,
                overlap,
            }) => {
                // Each string ends with a NUL (none holds one: `sessions` and `Fields`).
                let mut all = s.desktops.clone() + "\0";
                for word in &s.argv {
                    all.push_str(word);
                    all.push('\0');
                }
                Frame::new(4, 2 + all.len())
                    .put(&[*vt, u8::from(*overlap)])
                    .put(all.as_bytes())
                    .done()
            }
        }
    }

    pub fn decode(body: &[u8]) -> Result<Self, Bad> {
        let (kind, mut f) = Fields::open(body)?;
        let order = match kind {
            1 => Order::Greet(read_place(&mut f)?),
            2 => {
                let place = read_place(&mut f)?;
                let name = f.text()?;
                if !name_ok(name) {
                    return Err(Bad::Malformed);
                }
                Order::Login(place, name.to_owned())
            }
            3 => Order::Answer(read_answer(&mut f)?),
            4 => {
                let vt = f.byte()?;
                let overlap = match f.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(Bad::Malformed),
                };
                let text = f.text()?.strip_suffix('\0').ok_or(Bad::Malformed)?;
                let mut parts = text.split('\0').map(String::from);
                let desktops = parts.next().ok_or(Bad::Malformed)?;
                let argv: Vec<String> = parts.collect();
                if argv.is_empty() {
                    return Err(Bad::Malformed);
                }
                Order::Open(Opening {
                    session: Session { argv, desktops },
                    vt,
                    overlap,
                })
            }
            _ => return Err(Bad::Malformed),
        };
        f.end()?;
        Ok(order)
    }
}

impl Report {
    pub fn encode(&self) -> Secret {
        match self {
            Report::Prompt(kind, text) => prompt_frame(1, &[], *kind, text),
            Report::Ready => Frame::new(2, 0).done(),
            Report::Denied(None) => Frame::new(3, 0).done(),
            Report::Denied(Some(why)) => prompt_frame(4, &[], Kind::Error, why),
            Report::Started => Frame::new(5, 0).done(),
            Report::Unopened => Frame::new(6, 0).done(),
        }
    }

    pub fn decode(body: &[u8]) -> Result<Self, Bad> {
        let (kind, mut f) = Fields::open(body)?;
        let report = match kind {
            1 => {
                let (kind, text) = read_prompt(&mut f)?;
                Report::Prompt(kind, text)
            }
            2 => Report::Ready,
            3 => Report::Denied(None),
            4 => Report::Denied(Some(read_prompt(&mut f)?.1)),
            5 => Report::Started,
            6 => Report::Unopened,
            _ => return Err(Bad::Malformed),
        };
        f.end()?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn orders_round_trip() {
        let back = |o: Order| Order::decode(o.encode().bytes()).ok().unwrap();
        let p = Place {
            vt: 8,
            core: u64::MAX,
        };
        assert!(matches!(back(Order::Greet(p)), Order::Greet(q) if q == p));
        assert!(
            matches!(back(Order::Login(p, "bob".into())), Order::Login(q, n) if q == p && n == "bob")
        );
        for argv in [
            vec!["/usr/bin/x".into()],
            vec!["x".into(), String::new(), "b c".into()],
        ] {
            for desktops in ["", "Sash:X"] {
                let s = Opening {
                    session: Session {
                        argv: argv.clone(),
                        desktops: desktops.into(),
                    },
                    vt: 7,
                    overlap: desktops.is_empty(),
                };
                assert!(matches!(back(Order::Open(s.clone())), Order::Open(t) if t == s));
            }
        }
        let back = |r: Report| Report::decode(r.encode().bytes()).ok().unwrap();
        assert!(
            matches!(back(Report::Denied(Some("x".into()))), Report::Denied(Some(t)) if t == "x")
        );
        assert!(matches!(back(Report::Denied(None)), Report::Denied(None)));
        assert!(matches!(back(Report::Started), Report::Started));
        assert!(matches!(back(Report::Unopened), Report::Unopened));
    }

    proptest! {
        #[test]
        fn any_bytes(mut bytes in prop::collection::vec(any::<u8>(), 2..300), k in 0u8..7) {
            bytes[0] = sash_dm::VERSION;
            bytes[1] = k;
            if let Ok(o) = Order::decode(&bytes) {
                let again = o.encode();
                prop_assert_eq!(again.bytes(), &bytes[..]);
            }
            let _ = Report::decode(&bytes);
        }
    }
}
