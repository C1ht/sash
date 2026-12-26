// SPDX-License-Identifier: Apache-2.0

//! What a link or a path in the text opens in, and opening it. On a thread of its own: a
//! path can lead to a drive that does not answer, and the window must not wait for one.
//! Nothing is opened but by `open`, and nothing is ever run: a file opens in the app for
//! its type, never a program and never a .desktop file. No Debug: all of it is the user's.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use sash_files::mime::{self, Mime};
use sash_text::ClientText;
use sash_ui::{
    apps::{self, Apps},
    recent_files::{default_app, mimeapps_lists},
};

use crate::link::{Named, resolve};

/// The installed apps are read again when older than this (as Files does).
const FRESH: Duration = Duration::from_secs(5);

/// What is installed, and what opens what. Made on the thread that uses it.
pub struct Places {
    pub apps: Apps,
    pub lists: Vec<PathBuf>,
    pub mime: Mime,
    /// Tests start nothing: what would have been started, in order.
    pub started: Option<Started>,
}

/// An app's id and what it was given to open.
pub type Started = Arc<Mutex<Vec<(String, String)>>>;
pub type MakePlaces = Arc<dyn Fn() -> Places + Send + Sync>;

impl Places {
    /// This computer's.
    pub fn system() -> Self {
        let mut apps = Apps::scan();
        if apps::built_in_installed("sash-text-editor") {
            apps.add_text_editor();
        }
        if apps::built_in_installed("sash-gallery") {
            apps.add_gallery();
        }
        if apps::built_in_installed("sash-files") {
            apps.add_files();
        }
        Self {
            apps,
            lists: mimeapps_lists(),
            mime: Mime::system(),
            started: None,
        }
    }
}

/// How something is opened.
#[derive(Clone, PartialEq)]
pub enum With {
    /// Sash's Text Editor, through sash-wm where it can be.
    Editor,
    /// Sash's Files, the same way.
    Files,
    /// An app by its desktop file id.
    App,
}

/// Something that can be opened: it is there, and there is an app for it.
#[derive(Clone, PartialEq)]
pub struct Target {
    pub with: With,
    /// The app's desktop file id and its name.
    pub id: String,
    pub app: ClientText,
    /// The address, or the file's whole path.
    pub what: String,
    pub web: bool,
    /// From 1; 0: not said.
    pub line: u32,
    pub column: u32,
}

/// What a name is looked up with.
#[derive(Clone)]
pub struct Question {
    pub named: Named,
    pub folder: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

enum Job {
    Look(u64, Question),
    Open(Target, Option<String>),
}

type Answers = Arc<Mutex<Option<(u64, Option<Target>)>>>;

pub struct Opener {
    jobs: Sender<Job>,
    answer: Answers,
    asked: u64,
}

impl Opener {
    /// `wake` is called when an answer is there.
    pub fn start(places: MakePlaces, wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, todo) = channel();
        let answer = Answers::default();
        let to = answer.clone();
        // It ends with the window: nothing waits for it.
        let made = std::thread::Builder::new().name("sash-links".into());
        let _ = made.spawn(move || work(&todo, &places, &to, &wake));
        Self {
            jobs,
            answer,
            asked: 0,
        }
    }

    /// Asks what `question` opens in; only the last one asked is answered.
    pub fn look(&mut self, question: Question) {
        self.asked += 1;
        let _ = self.jobs.send(Job::Look(self.asked, question));
    }

    /// The answer to the last question, once.
    pub fn answer(&mut self) -> Option<Option<Target>> {
        let mut answer = self.answer.lock().unwrap_or_else(PoisonError::into_inner);
        let (n, target) = answer.take()?;
        (n == self.asked).then_some(target)
    }

    /// Starts the target's app with it.
    pub fn open(&self, target: Target, token: Option<String>) {
        let _ = self.jobs.send(Job::Open(target, token));
    }
}

fn work(todo: &Receiver<Job>, make: &MakePlaces, answer: &Answers, wake: &impl Fn()) {
    let mut places: Option<(Instant, Places)> = None;
    while let Ok(mut job) = todo.recv() {
        // Only the last question matters.
        while matches!(job, Job::Look(..)) {
            match todo.try_recv() {
                Ok(next) => job = next,
                Err(_) => break,
            }
        }
        if places.as_ref().is_none_or(|(t, _)| t.elapsed() > FRESH) {
            places = Some((Instant::now(), make()));
        }
        let Some((_, places)) = &places else {
            continue;
        };
        match job {
            Job::Look(n, question) => {
                let target = look(places, &question);
                *answer.lock().unwrap_or_else(PoisonError::into_inner) = Some((n, target));
                wake();
            }
            Job::Open(target, token) => open(places, &target, token.as_deref()),
        }
    }
}

fn open(places: &Places, target: &Target, token: Option<&str>) {
    let Some(at) = places.apps.by_id(&target.id) else {
        return;
    };
    match &places.started {
        Some(started) => {
            let mut started = started.lock().unwrap_or_else(PoisonError::into_inner);
            started.push((target.id.clone(), target.what.clone()));
        }
        None => {
            apps::launch_with(&places.apps.entries[at], &[&target.what], token);
        }
    }
}

/// Types whose usual app runs them (or installs them).
const RUN: [&str; 14] = [
    "application/x-desktop",
    "application/x-executable",
    "application/x-sharedlib",
    "application/x-pie-executable",
    "application/vnd.microsoft.portable-executable",
    "application/x-ms-dos-executable",
    "application/x-msdownload",
    "application/x-msi",
    "application/x-ms-shortcut",
    "application/x-bat",
    "application/java-archive",
    "application/x-java-archive",
    "application/vnd.appimage",
    "application/x-iso9660-appimage",
];

/// What `question` opens in, if it is there and something does.
pub fn look(places: &Places, question: &Question) -> Option<Target> {
    let apps = &places.apps;
    // An app that only starts another program (an interpreter) would run what it is given.
    let honest = |i: &usize| {
        let e = &apps.entries[*i];
        !e.no_display && apps::entry_programs(e).next().is_some()
    };
    let usual = |mime: &str| default_app(apps, mime, &places.lists).filter(honest);
    let target = |app: usize, what: String, web: bool, (line, column): (u32, u32)| Target {
        with: match Some(app) {
            a if a == apps.text_editor => With::Editor,
            a if a == apps.files_app => With::Files,
            _ => With::App,
        },
        id: apps.entries[app].id.clone(),
        app: apps.entries[app].name.clone(),
        what,
        web,
        line,
        column,
    };
    let spots = match &question.named {
        Named::Web(address) => {
            let app = usual("x-scheme-handler/https").or_else(|| usual("text/html"))?;
            return Some(target(app, address.clone(), true, (0, 0)));
        }
        Named::File(spots) => spots,
    };
    let (folder, home) = (question.folder.as_deref(), question.home.as_deref());
    spots.iter().find_map(|spot| {
        let path = resolve(&spot.path, folder, home)?;
        let kind = std::fs::metadata(&path).ok()?;
        let path = whole(&path)?;
        let what = path.to_str()?.to_owned();
        if kind.is_dir() {
            let app = usual(mime::FOLDER).or(apps.files_app)?;
            return Some(target(app, what, false, (0, 0)));
        }
        // Never a pipe or a device.
        if !kind.is_file() {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let mime = places.mime.of_name(name);
        if name.to_ascii_lowercase().ends_with(".desktop") || RUN.contains(&mime) {
            return None;
        }
        let app = usual(mime);
        // What has no type, or no app of its own, is text as often as not; the Text Editor
        // says so when it is not.
        let is_text = mime == mime::UNKNOWN || mime.starts_with("text/") || spot.line > 0;
        let app = app.or(apps.text_editor.filter(|_| is_text))?;
        Some(target(app, what, false, (spot.line, spot.column)))
    })
}

/// `path` without "." and "..", links followed only where ".." needs it.
fn whole(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let up = path.components().any(|c| c == Component::ParentDir);
    if up {
        return std::fs::canonicalize(path).ok();
    }
    Some(
        path.components()
            .filter(|c| *c != Component::CurDir)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Spot;

    /// Made-up apps in a scratch folder: nothing of this computer's is read or started.
    pub fn places(dir: &Path) -> Places {
        let apps = dir.join("share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        for (id, name, exec, mime) in [
            (
                "web",
                "Browser",
                "/usr/bin/web %u",
                "x-scheme-handler/https;text/html;",
            ),
            ("pics", "Pictures", "/usr/bin/pics %f", "image/png;"),
            ("runs", "Interpreter", "env python %f", "text/x-python;"),
        ] {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nMimeType={mime}\n"
            );
            std::fs::write(apps.join(format!("{id}.desktop")), text).unwrap();
        }
        let mut apps = Apps::scan_in(vec![dir.join("share")], "en".into(), None);
        apps.add_text_editor();
        apps.add_files();
        Places {
            apps,
            lists: Vec::new(),
            mime: Mime::system(),
            started: Some(Started::default()),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-term-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(dir: &Path, names: &[(&str, u32)]) -> Question {
        let spot = |(path, line): &(&str, u32)| Spot {
            path: (*path).into(),
            line: *line,
            column: 0,
        };
        Question {
            named: Named::File(names.iter().map(spot).collect()),
            folder: Some(dir.into()),
            home: None,
        }
    }

    #[test]
    fn only_what_is_there_opens_and_never_a_program() {
        let dir = scratch("opener");
        let places = places(&dir);
        for name in [
            "a.rs",
            "a.png",
            "x.desktop",
            "run.exe",
            "app.jar",
            "plain",
            "b:7",
        ] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        nix::unistd::mkfifo(&dir.join("pipe"), nix::sys::stat::Mode::S_IRWXU).unwrap();
        let of = |names: &[(&str, u32)]| look(&places, &file(&dir, names));
        let t = of(&[("a.rs", 57)]).unwrap();
        assert_eq!(
            (t.line, t.web, t.id.as_str()),
            (57, false, "sash-text-editor.desktop")
        );
        assert_eq!(t.what, dir.join("a.rs").to_str().unwrap());
        assert_eq!(of(&[("a.png", 0)]).unwrap().id, "pics.desktop");
        assert!(matches!(of(&[("plain", 0)]).unwrap().with, With::Editor));
        assert!(matches!(of(&[(".", 0)]).unwrap().with, With::Files));
        // The second way to read it.
        assert_eq!(of(&[("b", 7), ("b:7", 0)]).unwrap().line, 0);
        for no in [
            "gone",
            "x.desktop",
            "run.exe",
            "app.jar",
            "pipe",
            "/dev/null",
        ] {
            assert!(of(&[(no, 0)]).is_none(), "{no}");
        }
        let web = Question {
            named: Named::Web("https://a.dk".into()),
            folder: None,
            home: None,
        };
        let t = look(&places, &web).unwrap();
        assert_eq!((t.web, t.id.as_str()), (true, "web.desktop"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_last_question_is_answered_and_only_open_starts() {
        let dir = scratch("opener-thread");
        std::fs::write(dir.join("a.png"), "x").unwrap();
        let started = Started::default();
        let (all, at) = (started.clone(), dir.clone());
        let make: MakePlaces = Arc::new(move || Places {
            started: Some(all.clone()),
            ..places(&at)
        });
        let (tell, told) = channel();
        let mut o = Opener::start(make, move || {
            let _ = tell.send(());
        });
        o.look(file(&dir, &[("gone", 0)]));
        o.look(file(&dir, &[("a.png", 0)]));
        let target = loop {
            told.recv_timeout(Duration::from_secs(20)).unwrap();
            if let Some(answer) = o.answer() {
                break answer.expect("it is there");
            }
        };
        assert!(started.lock().unwrap().is_empty(), "looking opens nothing");
        o.open(target, None);
        let start = Instant::now();
        while started.lock().unwrap().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(started.lock().unwrap()[0].0, "pics.desktop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
