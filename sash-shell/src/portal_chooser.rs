// SPDX-License-Identifier: Apache-2.0

//! The desktop portal's FileChooser backend (owner, 2026-12-17;
//! docs/file-chooser-investigation.md, step C1), served with the Access and Screenshot
//! backends (crate::portal_access) on the same name and path, with the same Request
//! and Close pattern.
//!
//! - OpenFile, SaveFile and SaveFiles (step C3, owner 2026-12-18): the options are read
//!   with the caps of the dialog's format (sash_files::chooser::wire); a call over a
//!   cap answers "other" at once. The shell asks sash-wm to start the dialog (Files in
//!   the file dialog role) and talks to it over a socket of its own: one request in,
//!   one answer out (shell/portal_ui.rs).
//! - Save and SaveFiles ignore `multiple` and `directory`; SaveFiles' names must each
//!   name a file in a folder (sash_files::chooser::save::check_name), or the call
//!   answers "other" (the frontend checks them too).
//! - The answer is checked again here: file:// URIs only; Open one unless `multiple`,
//!   Save exactly one, SaveFiles one per name, all in one folder; the filter one of
//!   those offered, the choices' values among their options. `writable` is never sent.
//! - In sash.portal and sash-portals.conf (`sash;gtk`) from C3.
//!
//! Titles, labels, filters, names, paths and the app id are client text or the user's
//! data: never logged or recorded (no Debug output of them).

use std::collections::HashMap;

use sash_files::chooser::wire::{self, Answer, Ask, Call, Choice, Filter, Pattern};
use zbus::{
    ObjectServer,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    polkit::oneshot,
    portal_access::{
        CANCELLED, Chosen, OTHER, Request, Requests, SUCCESS, Waiting, exported, from_the_portal,
        not_the_portal,
    },
};

pub const INTERFACE: &str = "org.freedesktop.impl.portal.FileChooser";

type Results = HashMap<String, OwnedValue>;
type Options = HashMap<String, OwnedValue>;

/// The dialog's parent from the portal's `parent_window` (doc/window-identifiers.rst):
/// `wayland:<handle>` (an xdg-foreign handle: printable ASCII, capped) or
/// `x11:<hex XID>`; anything else is no parent.
pub fn parent_of(parent_window: &str) -> (Option<String>, u32) {
    if let Some(handle) = parent_window.strip_prefix("wayland:") {
        let ok = !handle.is_empty()
            && handle.len() <= wire::MAX_HANDLE
            && handle.bytes().all(|b| b.is_ascii_graphic());
        return (ok.then(|| handle.to_owned()), 0);
    }
    if let Some(hex) = parent_window.strip_prefix("x11:") {
        let hex = hex.trim_start_matches("0x");
        if !hex.is_empty() && hex.len() <= 8 {
            return (None, u32::from_str_radix(hex, 16).unwrap_or(0));
        }
    }
    (None, 0)
}

fn get<T>(options: &Options, key: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    options
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| T::try_from(v).ok())
}

/// A filter from the portal's `(sa(us))`; None when malformed or over a cap.
fn filter((name, patterns): (String, Vec<(u32, String)>)) -> Option<Filter> {
    if patterns.len() > wire::MAX_PATTERNS {
        return None;
    }
    let patterns = patterns
        .into_iter()
        .map(|(kind, s)| match kind {
            0 => Some(Pattern::Glob(s)),
            1 => Some(Pattern::Mime(s)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let f = Filter { name, patterns };
    f.check().ok().map(|_| f)
}

/// A path from the portal's `ay` (its trailing NUL taken off).
fn path_bytes(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    (!bytes.is_empty() && !bytes.contains(&0)).then_some(bytes)
}

/// A choice as the portal sends it: id, label, options (id, label), initial.
type RawChoice = (String, String, Vec<(String, String)>, String);

/// The dialog's request from a call's arguments; None when any part breaks a cap or
/// is malformed (the call then answers "other").
pub fn ask_from(call: Call, title: &str, options: &Options, parent: Option<String>) -> Option<Ask> {
    let filters_raw: Vec<(String, Vec<(u32, String)>)> = match options.get("filters") {
        Some(_) => get(options, "filters")?,
        None => Vec::new(),
    };
    if filters_raw.len() > wire::MAX_FILTERS {
        return None;
    }
    let filters = filters_raw
        .into_iter()
        .map(filter)
        .collect::<Option<Vec<_>>>()?;
    let current_filter = match options.get("current_filter") {
        Some(_) => Some(filter(get(options, "current_filter")?)?),
        None => None,
    };
    let choices_raw: Vec<RawChoice> = match options.get("choices") {
        Some(_) => get(options, "choices")?,
        None => Vec::new(),
    };
    if choices_raw.len() > wire::MAX_CHOICES {
        return None;
    }
    let choices = choices_raw
        .into_iter()
        .map(|(id, label, options, initial)| Choice {
            id,
            label,
            options,
            initial,
        })
        .collect();
    // None: present but not bytes; Some(None): absent or empty.
    let bytes = |key: &str| -> Option<Option<Vec<u8>>> {
        match options.get(key) {
            Some(_) => Some(path_bytes(get::<Vec<u8>>(options, key)?)),
            None => Some(None),
        }
    };
    // SaveFiles' names: each must name a file in a folder (one dropped would shift the
    // answer's order); only SaveFiles reads them.
    let files_raw: Vec<Vec<u8>> = match options.get("files") {
        Some(_) if call == Call::SaveFiles => get(options, "files")?,
        _ => Vec::new(),
    };
    if files_raw.len() > wire::MAX_FILES {
        return None;
    }
    let files = files_raw
        .into_iter()
        .map(|mut name| {
            if name.last() == Some(&0) {
                name.pop();
            }
            sash_files::chooser::save::check_name(&name).ok()?;
            Some(name)
        })
        .collect::<Option<Vec<_>>>()?;
    if call == Call::SaveFiles && files.is_empty() {
        return None;
    }
    let open = call == Call::Open;
    // SaveFiles has no filters (the portal's spec).
    let (filters, current_filter) = if call == Call::SaveFiles {
        (Vec::new(), None)
    } else {
        (filters, current_filter)
    };
    let ask = Ask {
        call,
        title: title.to_owned(),
        accept_label: get(options, "accept_label"),
        modal: get(options, "modal").unwrap_or(true),
        multiple: open && get(options, "multiple").unwrap_or(false),
        directory: open && get(options, "directory").unwrap_or(false),
        filters,
        current_filter,
        choices,
        current_name: if call == Call::Save {
            get(options, "current_name")
        } else {
            None
        },
        current_folder: bytes("current_folder")?,
        current_file: if call == Call::Save {
            bytes("current_file")?
        } else {
            None
        },
        files,
        parent,
        token: None,
    };
    ask.check().ok()?;
    // The whole request must fit the socket's message (the token is added later,
    // within its own cap).
    let mut sized = ask.clone();
    sized.token = Some("t".repeat(wire::MAX_HANDLE));
    wire::encode_ask(&sized).ok()?;
    Some(ask)
}

/// What the shell's worker checks before an answer reaches the portal: a dialog that
/// wrote something the request did not allow is a failure.
#[derive(Clone)]
pub struct Vet {
    call: Call,
    files: usize,
    multiple: bool,
    filters: Vec<Filter>,
    current_filter: Option<Filter>,
    choices: Vec<Choice>,
}

impl Vet {
    pub fn of(ask: &Ask) -> Self {
        Self {
            call: ask.call,
            files: ask.files.len(),
            multiple: ask.multiple,
            filters: ask.filters.clone(),
            current_filter: ask.current_filter.clone(),
            choices: ask.choices.clone(),
        }
    }

    pub fn check(&self, answer: Answer) -> Chosen {
        let Answer::Chosen {
            uris,
            current_filter,
            choices,
        } = &answer
        else {
            return Chosen::Answer(answer);
        };
        let paths: Option<Vec<std::path::PathBuf>> =
            uris.iter().map(|u| sash_files::uri::from_uri(u)).collect();
        let local = paths.is_some();
        let count_ok = match self.call {
            Call::Open => !uris.is_empty() && (self.multiple || uris.len() == 1),
            Call::Save => uris.len() == 1,
            // One per name, every one in the same folder, no two the same.
            Call::SaveFiles => {
                uris.len() == self.files
                    && paths.as_ref().is_some_and(|p| {
                        let folder = p.first().and_then(|f| f.parent());
                        let distinct: std::collections::HashSet<_> = p.iter().collect();
                        distinct.len() == p.len() && p.iter().all(|f| f.parent() == folder)
                    })
            }
        };
        let filter_ok = current_filter
            .as_ref()
            .is_none_or(|f| self.filters.contains(f) || self.current_filter.as_ref() == Some(f));
        let choices_ok = choices.iter().all(|(id, value)| {
            self.choices.iter().any(|c| {
                &c.id == id
                    && if c.options.is_empty() {
                        value == "true" || value == "false"
                    } else {
                        c.options.iter().any(|(o, _)| o == value)
                    }
            })
        });
        if count_ok && local && filter_ok && choices_ok {
            Chosen::Answer(answer)
        } else {
            Chosen::Failed
        }
    }
}

fn filter_value(f: &Filter) -> (String, Vec<(u32, String)>) {
    (
        f.name.clone(),
        f.patterns
            .iter()
            .map(|p| match p {
                Pattern::Glob(s) => (0, s.clone()),
                Pattern::Mime(s) => (1, s.clone()),
            })
            .collect(),
    )
}

/// The portal's results for a dialog's end.
pub fn results(chosen: Option<Chosen>) -> (u32, Results) {
    let mut out = Results::new();
    match chosen {
        Some(Chosen::Answer(Answer::Chosen {
            uris,
            current_filter,
            choices,
        })) => {
            if let Ok(v) = Value::from(uris).try_into() {
                out.insert("uris".into(), v);
            }
            if !choices.is_empty()
                && let Ok(v) = Value::from(choices).try_into()
            {
                out.insert("choices".into(), v);
            }
            if let Some(f) = current_filter
                && let Ok(v) = Value::from(filter_value(&f)).try_into()
            {
                out.insert("current_filter".into(), v);
            }
            // `writable` is not returned (owner, 2026-12-17: the portal's default).
            (SUCCESS, out)
        }
        // Cancelled by the user, or closed by the portal (the sender was dropped).
        Some(Chosen::Answer(Answer::Cancelled)) | None => (CANCELLED, out),
        Some(Chosen::Failed) => (OTHER, out),
    }
}

/// Writes the request and reads the answer (blocking: the shell's worker). None: the
/// dialog ended without one, or what it wrote breaks the format.
pub fn talk_to_chooser(
    mut socket: std::os::unix::net::UnixStream,
    framed: &[u8],
) -> Option<Answer> {
    wire::write_message(&mut socket, framed).ok()?;
    let body = wire::read_message(&mut socket).ok()??;
    wire::decode_answer(&body).ok()
}

/// Whether the asking app (the portal's app id) has the focused window, given each
/// window's app id and whether it is focused: then the dialog gets an activation token.
/// A trailing ".desktop" is ignored on both sides; an empty app id (an app the portal
/// could not identify) never matches.
pub fn asks_from_focus<'a>(
    app_id: &str,
    windows: impl IntoIterator<Item = (&'a str, bool)>,
) -> bool {
    let app_id = app_id.trim_end_matches(".desktop");
    !app_id.is_empty()
        && windows
            .into_iter()
            .any(|(id, focused)| focused && id.trim_end_matches(".desktop") == app_id)
}

pub(crate) struct FileChooserInterface(pub Requests);

impl FileChooserInterface {
    async fn serve(
        &self,
        server: &ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        ask: Option<Ask>,
        x11: u32,
    ) -> (u32, Results) {
        let Some(ask) = ask else {
            eprintln!("sash-shell: a file dialog request broke a cap: refused");
            return (OTHER, Results::new());
        };
        let (tx, rx) = oneshot::channel();
        let Some(id) = self.0.ask(|id| {
            (
                Request::FileChooser {
                    id,
                    ask: Box::new(ask),
                    app_id,
                    x11,
                },
                Waiting::Chooser(tx),
            )
        }) else {
            return (OTHER, Results::new());
        };
        results(exported(server, &handle, id, &self.0, rx).await)
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserInterface {
    #[zbus(name = "OpenFile")]
    #[allow(clippy::too_many_arguments)]
    async fn open_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !from_the_portal(connection, &header).await {
            return Err(not_the_portal());
        }
        let (parent, x11) = parent_of(&parent_window);
        let ask = ask_from(Call::Open, &title, &options, parent);
        Ok(self.serve(server, handle, app_id, ask, x11).await)
    }

    #[zbus(name = "SaveFile")]
    #[allow(clippy::too_many_arguments)]
    async fn save_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !from_the_portal(connection, &header).await {
            return Err(not_the_portal());
        }
        let (parent, x11) = parent_of(&parent_window);
        let ask = ask_from(Call::Save, &title, &options, parent);
        Ok(self.serve(server, handle, app_id, ask, x11).await)
    }

    #[zbus(name = "SaveFiles")]
    #[allow(clippy::too_many_arguments)]
    async fn save_files(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        if !from_the_portal(connection, &header).await {
            return Err(not_the_portal());
        }
        let (parent, x11) = parent_of(&parent_window);
        let ask = ask_from(Call::SaveFiles, &title, &options, parent);
        Ok(self.serve(server, handle, app_id, ask, x11).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(pairs: Vec<(&str, Value<'_>)>) -> Options {
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_into().unwrap()))
            .collect()
    }

    #[test]
    fn parents_are_read_strictly() {
        assert_eq!(parent_of(""), (None, 0));
        assert_eq!(parent_of("wayland:abc-123"), (Some("abc-123".into()), 0));
        assert_eq!(parent_of("wayland:"), (None, 0));
        assert_eq!(parent_of("wayland:a b"), (None, 0));
        assert_eq!(
            parent_of(&format!("wayland:{}", "a".repeat(257))),
            (None, 0)
        );
        assert_eq!(parent_of("x11:1a00003"), (None, 0x1a0_0003));
        assert_eq!(parent_of("x11:0x1a00003"), (None, 0x1a0_0003));
        assert_eq!(parent_of("x11:zz"), (None, 0));
        assert_eq!(parent_of("x11:123456789"), (None, 0));
        assert_eq!(parent_of("other:1"), (None, 0));
    }

    #[test]
    fn options_are_read_with_their_caps() {
        let filters = vec![
            ("Text".to_owned(), vec![(0u32, "*.txt".to_owned())]),
            ("Pictures".to_owned(), vec![(1u32, "image/*".to_owned())]),
        ];
        let o = options(vec![
            ("accept_label", Value::from("Use")),
            ("multiple", Value::from(true)),
            ("filters", Value::from(filters.clone())),
            ("current_filter", Value::from(filters[1].clone())),
            ("current_folder", Value::from(b"/tmp\0".to_vec())),
        ]);
        let ask = ask_from(Call::Open, "Pick", &o, None).unwrap();
        assert!(ask.multiple && ask.modal, "modal by default");
        assert_eq!(ask.filters.len(), 2);
        assert_eq!(ask.current_folder.as_deref(), Some(&b"/tmp"[..]));
        assert_eq!(ask.accept_label.as_deref(), Some("Use"));
        // Over each cap, or of the wrong type: refused whole.
        let many = vec![filters[0].clone(); wire::MAX_FILTERS + 1];
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("filters", Value::from(many))]),
                None
            )
            .is_none()
        );
        let long = vec![(
            "n".to_owned(),
            vec![(0u32, "*".repeat(wire::MAX_PATTERN + 1))],
        )];
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("filters", Value::from(long))]),
                None
            )
            .is_none()
        );
        let kind = vec![("n".to_owned(), vec![(7u32, "*".to_owned())])];
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("filters", Value::from(kind))]),
                None
            )
            .is_none()
        );
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("filters", Value::from("nope"))]),
                None
            )
            .is_none()
        );
        assert!(
            ask_from(
                Call::Open,
                &"t".repeat(wire::MAX_TEXT + 1),
                &Options::new(),
                None
            )
            .is_none()
        );
        let folder = vec![b'a'; wire::MAX_PATH + 1];
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("current_folder", Value::from(folder))]),
                None
            )
            .is_none()
        );
        let choices = vec![(
            "c".to_owned(),
            "C".to_owned(),
            vec![("a".to_owned(), "A".to_owned()); wire::MAX_OPTIONS + 1],
            "a".to_owned(),
        )];
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("choices", Value::from(choices))]),
                None
            )
            .is_none()
        );
        // Within every cap but too large as a whole.
        let big: Vec<_> = (0..wire::MAX_FILTERS)
            .map(|_| {
                (
                    "n".to_owned(),
                    vec![(0u32, "g".repeat(wire::MAX_PATTERN)); wire::MAX_PATTERNS],
                )
            })
            .collect();
        assert!(
            ask_from(
                Call::Open,
                "",
                &options(vec![("filters", Value::from(big))]),
                None
            )
            .is_none()
        );
    }

    #[test]
    fn a_dialogs_answer_is_vetted() {
        let filter = Filter {
            name: "Text".into(),
            patterns: vec![Pattern::Glob("*.txt".into())],
        };
        let ask = Ask {
            filters: vec![filter.clone()],
            choices: vec![Choice {
                id: "ro".into(),
                label: "Read only".into(),
                options: Vec::new(),
                initial: "false".into(),
            }],
            ..Ask::default()
        };
        let vet = Vet::of(&ask);
        let ok = |a: Answer| matches!(vet.check(a), Chosen::Answer(_));
        let one = |uris: Vec<&str>| Answer::Chosen {
            uris: uris.into_iter().map(str::to_owned).collect(),
            current_filter: None,
            choices: Vec::new(),
        };
        assert!(ok(one(vec!["file:///tmp/a"])));
        assert!(ok(Answer::Cancelled));
        assert!(!ok(one(vec![])), "nothing chosen");
        assert!(
            !ok(one(vec!["file:///a", "file:///b"])),
            "two without multiple"
        );
        assert!(!ok(one(vec!["https://example.org/a"])));
        let with = |f: Option<Filter>, c: Vec<(&str, &str)>| Answer::Chosen {
            uris: vec!["file:///a".into()],
            current_filter: f,
            choices: c.into_iter().map(|(a, b)| (a.into(), b.into())).collect(),
        };
        assert!(ok(with(Some(filter), vec![("ro", "true")])));
        let other = Filter {
            name: "Other".into(),
            patterns: Vec::new(),
        };
        assert!(!ok(with(Some(other), vec![])), "a filter not offered");
        assert!(!ok(with(None, vec![("ro", "maybe")])));
        assert!(!ok(with(None, vec![("nope", "true")])));
    }

    #[test]
    fn results_follow_the_portals_codes() {
        let (code, r) = results(Some(Chosen::Answer(Answer::Chosen {
            uris: vec!["file:///tmp/a".into()],
            current_filter: None,
            choices: Vec::new(),
        })));
        assert_eq!(code, SUCCESS);
        let uris: Vec<String> = r["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris, vec!["file:///tmp/a".to_owned()]);
        assert!(!r.contains_key("writable"));
        assert_eq!(
            results(Some(Chosen::Answer(Answer::Cancelled))).0,
            CANCELLED
        );
        assert_eq!(results(None).0, CANCELLED, "closed by the portal");
        assert_eq!(results(Some(Chosen::Failed)).0, OTHER);
    }

    /// The shell's side as shell/portal_ui.rs does it, with a stand-in dialog in
    /// place of the one sash-wm would start: the stand-in gets the request and does
    /// `dialog` with its end of the socket.
    fn serve_with_stand_in(
        requests: Requests,
        dialog: impl FnOnce(std::os::unix::net::UnixStream) + Send + 'static,
    ) -> std::thread::JoinHandle<Option<u64>> {
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let (id, ask) = loop {
                if let Some(Request::FileChooser { id, ask, .. }) =
                    requests.take().into_iter().next()
                {
                    break (id, *ask);
                }
                if std::time::Instant::now() > deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let framed = wire::encode_ask(&ask).unwrap();
            let vet = Vet::of(&ask);
            let r = requests.clone();
            std::thread::spawn(move || {
                let chosen =
                    talk_to_chooser(ours, &framed).map_or(Chosen::Failed, |a| vet.check(a));
                r.chooser(id, chosen);
            });
            dialog(theirs);
            Some(id)
        })
    }

    fn call_open(
        client: &zbus::blocking::Connection,
        destination: Option<&str>,
        token: &str,
        parent: &str,
    ) -> zbus::Result<(u32, Results)> {
        let handle = format!("/org/freedesktop/portal/desktop/request/1_1/{token}");
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("current_folder", Value::from(b"/tmp\0".to_vec()));
        client
            .call_method(
                destination,
                crate::portal::PATH,
                Some(INTERFACE),
                "OpenFile",
                &(
                    zbus::zvariant::ObjectPath::try_from(handle.as_str()).unwrap(),
                    "org.example.App",
                    parent,
                    "Open a file",
                    options,
                ),
            )?
            .body()
            .deserialize::<(u32, Results)>()
    }

    /// On a private bus (never the session's): the caller owning the portal's name asks;
    /// the stand-in dialog reads the request (title, parent, folder as sent) and answers
    /// with a file; the call returns its URI. A caller without the name is refused.
    #[test]
    fn a_stand_in_dialog_answers_open_file_on_a_private_bus() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let portal = crate::portal::Portal::serve(bus.builder(), true);
        assert_eq!(portal.status(), crate::portal::Status::Serving);
        let stranger = bus.connect();
        let refused = call_open(&stranger, Some(crate::portal::NAME), "s", "");
        assert!(
            matches!(&refused, Err(zbus::Error::MethodError(name, _, _)) if name.as_str().ends_with("AccessDenied")),
            "only the portal may ask"
        );
        let frontend = bus.connect();
        frontend
            .request_name(crate::portal_access::PORTAL_NAME)
            .unwrap();
        let stand_in = serve_with_stand_in(portal.requests.clone(), |mut socket| {
            let body = wire::read_message(&mut socket).unwrap().unwrap();
            let ask = wire::decode_ask(&body).unwrap();
            assert_eq!(ask.title, "Open a file");
            assert_eq!(ask.parent.as_deref(), Some("handle-1"));
            assert_eq!(ask.current_folder.as_deref(), Some(&b"/tmp"[..]));
            assert!(ask.modal && ask.token.is_none());
            let answer = Answer::Chosen {
                uris: vec!["file:///tmp/a%20b.txt".into()],
                current_filter: None,
                choices: Vec::new(),
            };
            wire::write_message(&mut socket, &wire::encode_answer(&answer).unwrap()).unwrap();
        });
        let (code, results) = call_open(
            &frontend,
            Some(crate::portal::NAME),
            "t1",
            "wayland:handle-1",
        )
        .unwrap();
        assert!(
            stand_in.join().unwrap().is_some(),
            "the dialog was asked for"
        );
        assert_eq!(code, SUCCESS);
        let uris: Vec<String> = results["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris, vec!["file:///tmp/a%20b.txt".to_owned()]);
    }

    /// SaveFile and SaveFiles on a private bus (never the session's): only the caller
    /// owning the portal's name may ask (a stranger is refused, nothing reaches the
    /// shell); the frontend's SaveFiles gets one URI per name.
    #[test]
    fn save_calls_on_a_private_bus_only_from_the_portal() {
        let Some(bus) = crate::test_bus::PrivateBus::start() else {
            return;
        };
        let portal = crate::portal::Portal::serve(bus.builder(), true);
        assert_eq!(portal.status(), crate::portal::Status::Serving);
        let call = |client: &zbus::blocking::Connection, method: &str, token: &str| {
            let handle = format!("/org/freedesktop/portal/desktop/request/1_1/{token}");
            let mut options: HashMap<&str, Value<'_>> = HashMap::new();
            options.insert("current_name", Value::from("a.txt"));
            options.insert(
                "files",
                Value::from(vec![b"a.txt\0".to_vec(), b"b.txt\0".to_vec()]),
            );
            client
                .call_method(
                    Some(crate::portal::NAME),
                    crate::portal::PATH,
                    Some(INTERFACE),
                    method,
                    &(
                        zbus::zvariant::ObjectPath::try_from(handle.as_str()).unwrap(),
                        "org.example.App",
                        "",
                        "Save",
                        options,
                    ),
                )?
                .body()
                .deserialize::<(u32, Results)>()
        };
        let stranger = bus.connect();
        for method in ["SaveFile", "SaveFiles"] {
            let refused = call(&stranger, method, "s");
            assert!(
                matches!(&refused, Err(zbus::Error::MethodError(name, _, _)) if name.as_str().ends_with("AccessDenied")),
                "{method}: only the portal may ask"
            );
        }
        assert!(
            portal.requests.take().is_empty(),
            "nothing reached the shell"
        );
        let frontend = bus.connect();
        frontend
            .request_name(crate::portal_access::PORTAL_NAME)
            .unwrap();
        let stand_in = serve_with_stand_in(portal.requests.clone(), |mut socket| {
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let body = wire::read_message(&mut socket).unwrap().unwrap();
            let ask = wire::decode_ask(&body).unwrap();
            assert_eq!(ask.call, Call::SaveFiles);
            assert_eq!(ask.files, vec![b"a.txt".to_vec(), b"b.txt".to_vec()]);
            assert!(ask.current_name.is_none(), "SaveFiles takes no name");
            let a = Answer::Chosen {
                uris: vec!["file:///tmp/a.txt".into(), "file:///tmp/b.txt".into()],
                current_filter: None,
                choices: Vec::new(),
            };
            wire::write_message(&mut socket, &wire::encode_answer(&a).unwrap()).unwrap();
        });
        let (code, results) = call(&frontend, "SaveFiles", "f1").unwrap();
        assert!(
            stand_in.join().unwrap().is_some(),
            "the dialog was asked for"
        );
        assert_eq!(code, SUCCESS);
        let uris: Vec<String> = results["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris.len(), 2);
    }

    fn pair() -> (crate::portal::Portal, zbus::blocking::Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = std::thread::spawn(move || {
            let builder = zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p();
            crate::portal::Portal::serve(builder, false)
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        (server.join().unwrap(), client)
    }

    /// A dialog that ends without an answer (it crashed) and one that answers with a
    /// URI that is not a local file both end the call with "other".
    #[test]
    fn a_dialog_that_crashes_or_lies_ends_the_call_with_other() {
        let (portal, client) = pair();
        let stand_in = serve_with_stand_in(portal.requests.clone(), |mut socket| {
            let _ = wire::read_message(&mut socket);
            drop(socket);
        });
        assert_eq!(call_open(&client, None, "c1", "").unwrap().0, OTHER);
        stand_in.join().unwrap().unwrap();
        let stand_in = serve_with_stand_in(portal.requests.clone(), |mut socket| {
            let _ = wire::read_message(&mut socket);
            // Written by hand: the encoder would refuse it.
            let mut body = b"SFA1".to_vec();
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(&1u32.to_le_bytes());
            let uri = b"https://example.org/x";
            body.extend_from_slice(&(uri.len() as u32).to_le_bytes());
            body.extend_from_slice(uri);
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(&0u32.to_le_bytes());
            let mut framed = (body.len() as u32).to_le_bytes().to_vec();
            framed.extend_from_slice(&body);
            let _ = wire::write_message(&mut socket, &framed);
        });
        assert_eq!(call_open(&client, None, "c2", "").unwrap().0, OTHER);
        stand_in.join().unwrap().unwrap();
        // Over a cap: "other" at once, no dialog asked for.
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("accept_label", Value::from("x".repeat(wire::MAX_TEXT + 1)));
        let (code, _): (u32, Results) = client
            .call_method(
                None::<&str>,
                crate::portal::PATH,
                Some(INTERFACE),
                "OpenFile",
                &(
                    zbus::zvariant::ObjectPath::try_from(
                        "/org/freedesktop/portal/desktop/request/1_1/c3",
                    )
                    .unwrap(),
                    "",
                    "",
                    "",
                    options,
                ),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(code, OTHER);
        assert!(
            portal.requests.take().is_empty(),
            "nothing reached the shell"
        );
    }

    /// The portal's Close while the dialog is open: the call ends as cancelled, the shell
    /// is told (it shuts the socket: the dialog sees the end).
    #[test]
    fn close_mid_dialog_cancels_and_the_dialog_sees_the_end() {
        let (portal, client) = pair();
        let requests = portal.requests.clone();
        let caller = client.clone();
        let call = std::thread::spawn(move || call_open(&caller, None, "x1", ""));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let id = loop {
            if let Some(Request::FileChooser { id, .. }) = requests.take().into_iter().next() {
                break id;
            }
            assert!(std::time::Instant::now() < deadline, "asked for the dialog");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let (shell_end, mut dialog_end) = std::os::unix::net::UnixStream::pair().unwrap();
        // The request object is exported while the dialog is open.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let closed = client.call_method(
                None::<&str>,
                "/org/freedesktop/portal/desktop/request/1_1/x1",
                Some("org.freedesktop.impl.portal.Request"),
                "Close",
                &(),
            );
            if closed.is_ok() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "Close answered");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(call.join().unwrap().unwrap().0, CANCELLED);
        let closed = requests.take();
        assert!(
            matches!(closed.as_slice(), [Request::Closed { id: c }] if *c == id),
            "{closed:?}"
        );
        assert!(!requests.is_waiting(id));
        // What the shell does on Closed: the dialog's read ends.
        shell_end.shutdown(std::net::Shutdown::Both).unwrap();
        let mut byte = [0u8; 1];
        assert_eq!(std::io::Read::read(&mut dialog_end, &mut byte).unwrap(), 0);
    }

    /// The session locking while a dialog is open (shell/portal_ui.rs, chooser_lock):
    /// the shell answers "cancelled" first, then shuts the socket; the worker's later
    /// "ended without an answer" finds nothing waiting. The app hears "cancelled".
    #[test]
    fn a_lock_cancels_an_open_dialog() {
        let (portal, client) = pair();
        let requests = portal.requests.clone();
        let caller = client.clone();
        let call = std::thread::spawn(move || call_open(&caller, None, "l1", ""));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let id = loop {
            if let Some(Request::FileChooser { id, .. }) = requests.take().into_iter().next() {
                break id;
            }
            assert!(std::time::Instant::now() < deadline, "asked for the dialog");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        requests.chooser(id, Chosen::Answer(Answer::Cancelled));
        requests.chooser(id, Chosen::Failed);
        assert_eq!(call.join().unwrap().unwrap().0, CANCELLED);
        assert!(!requests.is_waiting(id), "forgotten at once");
    }

    /// Save and SaveFiles read only their own options: Save ignores `multiple` and
    /// `directory` and keeps the name and the current file; SaveFiles' names each name a
    /// file in a folder (else the whole call is refused), in order, the portal's trailing
    /// NUL taken off; it has no filters. Open reads no name and no names.
    #[test]
    fn save_options_are_read_per_call() {
        let filters = vec![("Text".to_owned(), vec![(0u32, "*.txt".to_owned())])];
        let o = options(vec![
            ("multiple", Value::from(true)),
            ("directory", Value::from(true)),
            ("current_name", Value::from("Report.odt")),
            ("current_file", Value::from(b"/tmp/Old.odt\0".to_vec())),
            ("filters", Value::from(filters.clone())),
            ("files", Value::from(vec![b"a.txt\0".to_vec()])),
        ]);
        let save = ask_from(Call::Save, "Save", &o, None).unwrap();
        assert!(!save.multiple && !save.directory);
        assert_eq!(save.current_name.as_deref(), Some("Report.odt"));
        assert_eq!(save.current_file.as_deref(), Some(&b"/tmp/Old.odt"[..]));
        assert_eq!(save.filters.len(), 1);
        assert!(save.files.is_empty(), "only SaveFiles reads names");
        let open = ask_from(Call::Open, "Open", &o, None).unwrap();
        assert!(open.current_name.is_none() && open.current_file.is_none());
        assert!(open.multiple && open.files.is_empty());
        let names = |n: Vec<&[u8]>| {
            options(vec![(
                "files",
                Value::from(n.into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>()),
            )])
        };
        let many = ask_from(
            Call::SaveFiles,
            "",
            &names(vec![b"b.txt\0", b"a.txt\0", b"b.txt"]),
            None,
        )
        .unwrap();
        assert_eq!(
            many.files,
            vec![b"b.txt".to_vec(), b"a.txt".to_vec(), b"b.txt".to_vec()],
            "in order, repeats kept (the dialog makes them unique)"
        );
        assert!(many.filters.is_empty() && many.current_name.is_none());
        for bad in [&b"a/b"[..], b"../x", b".", b"..\0", b"", b"\0", b"a\0b"] {
            assert!(
                ask_from(Call::SaveFiles, "", &names(vec![b"ok", bad]), None).is_none(),
                "{bad:?}"
            );
        }
        let long = vec![b'n'; wire::MAX_NAME + 1];
        assert!(ask_from(Call::SaveFiles, "", &names(vec![&long]), None).is_none());
        assert!(ask_from(Call::SaveFiles, "", &names(vec![]), None).is_none());
        assert!(ask_from(Call::SaveFiles, "", &Options::new(), None).is_none());
        let too_many = vec![&b"a"[..]; wire::MAX_FILES + 1];
        assert!(ask_from(Call::SaveFiles, "", &names(too_many), None).is_none());
    }

    /// Save answers exactly one file; SaveFiles one per name, all in one folder, no two
    /// the same.
    #[test]
    fn save_answers_are_vetted_per_call() {
        let chosen = |uris: Vec<&str>| Answer::Chosen {
            uris: uris.into_iter().map(str::to_owned).collect(),
            current_filter: None,
            choices: Vec::new(),
        };
        let ok = |vet: &Vet, a: Answer| matches!(vet.check(a), Chosen::Answer(_));
        let save = Vet::of(&Ask {
            call: Call::Save,
            multiple: true,
            ..Ask::default()
        });
        assert!(ok(&save, chosen(vec!["file:///tmp/a.txt"])));
        assert!(!ok(&save, chosen(vec![])));
        assert!(!ok(&save, chosen(vec!["file:///tmp/a", "file:///tmp/b"])));
        let files = Vet::of(&Ask {
            call: Call::SaveFiles,
            files: vec![b"a".to_vec(), b"b".to_vec()],
            ..Ask::default()
        });
        assert!(ok(
            &files,
            chosen(vec!["file:///tmp/a", "file:///tmp/b%20(2)"])
        ));
        assert!(!ok(&files, chosen(vec!["file:///tmp/a"])), "one short");
        assert!(
            !ok(&files, chosen(vec!["file:///tmp/a", "file:///var/b"])),
            "two folders"
        );
        assert!(
            !ok(&files, chosen(vec!["file:///tmp/a", "file:///tmp/a"])),
            "the same twice"
        );
        assert!(!ok(&files, chosen(vec!["file:///tmp/a", "https://x/b"])));
    }

    /// SaveFile and SaveFiles through the bus as OpenFile: the stand-in dialog reads the
    /// call and answers; the URIs come back. A SaveFiles answer with the wrong count is
    /// "other".
    #[test]
    fn save_calls_reach_the_dialog_and_answer() {
        let (portal, client) = pair();
        let call = |method: &str, token: &str, options: HashMap<&str, Value<'_>>| {
            let handle = format!("/org/freedesktop/portal/desktop/request/1_1/{token}");
            client
                .call_method(
                    None::<&str>,
                    crate::portal::PATH,
                    Some(INTERFACE),
                    method,
                    &(
                        zbus::zvariant::ObjectPath::try_from(handle.as_str()).unwrap(),
                        "org.example.App",
                        "",
                        "Save",
                        options,
                    ),
                )
                .unwrap()
                .body()
                .deserialize::<(u32, Results)>()
                .unwrap()
        };
        let answer = |uris: Vec<&'static str>| {
            move |mut socket: std::os::unix::net::UnixStream| {
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                    .unwrap();
                let body = wire::read_message(&mut socket).unwrap().unwrap();
                let _ = wire::decode_ask(&body).unwrap();
                let a = Answer::Chosen {
                    uris: uris.into_iter().map(str::to_owned).collect(),
                    current_filter: None,
                    choices: Vec::new(),
                };
                wire::write_message(&mut socket, &wire::encode_answer(&a).unwrap()).unwrap();
            }
        };
        // SaveFile: the request carries the name; one URI back.
        let stand_in = serve_with_stand_in(portal.requests.clone(), |mut socket| {
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let body = wire::read_message(&mut socket).unwrap().unwrap();
            let ask = wire::decode_ask(&body).unwrap();
            assert_eq!(ask.call, Call::Save);
            assert_eq!(ask.current_name.as_deref(), Some("Report.odt"));
            let a = Answer::Chosen {
                uris: vec!["file:///tmp/Report.odt".into()],
                current_filter: None,
                choices: Vec::new(),
            };
            wire::write_message(&mut socket, &wire::encode_answer(&a).unwrap()).unwrap();
        });
        let mut o: HashMap<&str, Value<'_>> = HashMap::new();
        o.insert("current_name", Value::from("Report.odt"));
        let (code, results) = call("SaveFile", "s1", o);
        stand_in.join().unwrap().unwrap();
        assert_eq!(code, SUCCESS);
        let uris: Vec<String> = results["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris, vec!["file:///tmp/Report.odt".to_owned()]);
        assert!(!results.contains_key("writable"));
        // SaveFiles: one per name.
        let names = || {
            let mut o: HashMap<&str, Value<'_>> = HashMap::new();
            o.insert(
                "files",
                Value::from(vec![b"a.txt\0".to_vec(), b"a.txt\0".to_vec()]),
            );
            o
        };
        let stand_in = serve_with_stand_in(
            portal.requests.clone(),
            answer(vec!["file:///tmp/a.txt", "file:///tmp/a%20(2).txt"]),
        );
        let (code, results) = call("SaveFiles", "s2", names());
        stand_in.join().unwrap().unwrap();
        assert_eq!(code, SUCCESS);
        let uris: Vec<String> = results["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris.len(), 2);
        // The wrong count: "other".
        let stand_in =
            serve_with_stand_in(portal.requests.clone(), answer(vec!["file:///tmp/a.txt"]));
        assert_eq!(call("SaveFiles", "s3", names()).0, OTHER);
        stand_in.join().unwrap().unwrap();
        // A name with "/": "other" at once, no dialog.
        let mut bad: HashMap<&str, Value<'_>> = HashMap::new();
        bad.insert("files", Value::from(vec![b"../x\0".to_vec()]));
        assert_eq!(call("SaveFiles", "s4", bad).0, OTHER);
        assert!(
            portal.requests.take().is_empty(),
            "nothing reached the shell"
        );
    }

    /// What the shell might print of a request (its Debug) holds no title, path, app id
    /// or handle.
    #[test]
    fn a_request_prints_no_content() {
        let ask = Ask {
            title: "SECRET-TITLE".into(),
            current_folder: Some(b"/home/someone/SECRET-FOLDER".to_vec()),
            parent: Some("SECRET-HANDLE".into()),
            ..Ask::default()
        };
        let request = Request::FileChooser {
            id: 7,
            ask: Box::new(ask.clone()),
            app_id: "org.example.SECRET".into(),
            x11: 0,
        };
        for shown in [format!("{request:?}"), format!("{ask:?}")] {
            assert!(!shown.contains("SECRET"), "{shown}");
        }
    }

    /// The token goes only to the app whose window is focused.
    #[test]
    fn the_token_needs_the_asking_apps_window_focused() {
        let windows = [("org.example.Editor", true), ("org.example.Mail", false)];
        assert!(asks_from_focus("org.example.Editor", windows));
        assert!(asks_from_focus("org.example.Editor.desktop", windows));
        assert!(!asks_from_focus("org.example.Mail", windows), "not focused");
        assert!(!asks_from_focus("org.example.Other", windows), "no window");
        assert!(!asks_from_focus("", [("", true)]), "an unknown app never");
        assert!(!asks_from_focus(".desktop", [("", true)]));
        assert!(!asks_from_focus("org.example.Editor", []));
    }
}
