// SPDX-License-Identifier: Apache-2.0

//! One worker process: one PAM transaction, from its first question to the end of the
//! session it opened. sash-dm starts it anew for every attempt and for every login
//! screen (`sash-dm --worker`), so what a PAM module does to its process ends with it.
//!
//! A login: check the user (PAM's questions relayed), say Ready, wait for the session to
//! start, open the PAM session, run the user's program, wait for its end, close the PAM
//! session. The login screen is the same without the questions.
//!
//! Everything that needs root, PAM or a terminal is behind [`System`] (system.rs; a fake
//! in the tests).

use std::{
    cell::RefCell,
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    rc::Rc,
    time::Duration,
};

use sash_dm::{FD_VARIABLE, Got, Kind, Secret, receive, send};

use crate::{
    accounts::{Account, GREETER},
    control::{Handed, MAX_CONTROL, Opening, Order, Place, Report},
    pam::{self, Talk},
    sessions::Session,
};

/// The PAM services (data/pam.d).
pub const LOGIN_SERVICE: &str = "sash-dm";
pub const GREETER_SERVICE: &str = "sash-dm-greeter";
/// The login screen's compositor.
const GREETER_ARGV: [&str; 4] = ["/usr/bin/sash-wm", "--greeter", "--backend", "drm"];
/// Tells the login screen's sash-wm to keep its last picture up once sash-greeter ended
/// well, until it is told to end (daemon.rs, `Overlap`).
const STAY_VARIABLE: &str = "SASH_DM_STAY";
/// The variable naming the pipe an overlapping session's program says with that it is
/// ready to show (one byte), and that it shows (another).
pub const NEWS_VARIABLE: &str = "SASH_DM_HANDOVER";
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// How long a program asked to end may take before it is killed.
pub const GRACE: Duration = Duration::from_secs(8);

/// How a worker ends (its exit code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum End {
    /// All done: refused and said so, or the program ran, ended with 0 and was closed.
    Done = 0,
    /// The program ended with an error.
    Unhappy = 1,
    /// The session could not be opened or started.
    NoSession = 2,
    /// sash-dm went away or spoke nonsense.
    Lost = 3,
}

/// What woke the wait for the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// It ended (true: with 0).
    Ended(bool),
    /// sash-dm wants it to end.
    Terminate,
    Timeout,
}

/// A program to start as `account`. No Debug.
pub struct Launch {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub account: Account,
    /// The one descriptor the program inherits besides its standard ones, and the variable
    /// its number is put in: the login screen's socket, or an overlapping session's pipe.
    pub keep: Option<(&'static str, OwnedFd)>,
}

/// What a worker needs of the machine. PAM's calls give PAM's codes.
pub trait System {
    /// The passwd entry of `name`.
    fn account(&mut self, name: &str) -> Option<Account>;
    /// Locale and keyboard variables sash-dm was started with.
    fn inherited(&self) -> Vec<(String, String)>;
    fn start(
        &mut self,
        service: &str,
        user: &str,
        tty: &str,
        talk: Rc<RefCell<dyn Talk>>,
    ) -> Result<(), i32>;
    fn authenticate(&mut self) -> i32;
    fn check_account(&mut self) -> i32;
    fn change_expired(&mut self) -> i32;
    /// PAM's user after the check.
    fn pam_user(&mut self) -> Option<String>;
    /// Another terminal than `start` was told.
    fn set_tty(&mut self, tty: &str) -> i32;
    fn put_env(&mut self, name: &str, value: &str) -> i32;
    fn pam_env(&mut self) -> Vec<(String, String)>;
    /// Leaves nothing of an earlier login screen: what its user still runs, and what that
    /// user could have left to run later. A failure is logged and no more: no login screen
    /// at all would be worse.
    fn clean(&mut self, account: &Account);
    /// Makes the process ready for a session: a request to end waits for `wait` from here
    /// on instead of ending the process, and the core-file limit is `core` again (before
    /// PAM opens the session: pam_limits may set another).
    fn prepare(&mut self, core: u64) -> io::Result<()>;
    /// Takes the account's supplementary groups.
    fn groups(&mut self, account: &Account) -> io::Result<()>;
    fn establish(&mut self) -> i32;
    fn open(&mut self) -> i32;
    fn close(&mut self) -> i32;
    fn delete(&mut self) -> i32;
    /// pam_end.
    fn end(&mut self);
    /// Whether `program` is there and only root's to write.
    fn trusted(&self, program: &str) -> bool;
    fn spawn(&mut self, launch: Launch) -> io::Result<()>;
    fn wait(&mut self, at_most: Option<Duration>) -> Wake;
    fn stop(&mut self, kill: bool);
    /// Kills whatever else still runs in this process's login session.
    fn sweep(&mut self);
}

/// The worker's end of the control socket, and what answers PAM.
struct Line {
    socket: UnixStream,
    /// Questions are relayed only while the user is being checked.
    relay: bool,
    /// PAM's last words since the last answer: why it refused, when it says so (an
    /// account locked by pam_faillock).
    words: Option<String>,
}

impl Line {
    fn report(&mut self, report: &Report) -> bool {
        send(&mut self.socket, &report.encode()).is_ok()
    }

    /// The next order, waited for. None: sash-dm closed its end, or spoke nonsense.
    fn order(&mut self) -> Option<Order> {
        match receive(&mut self.socket, MAX_CONTROL) {
            Ok(Got::Frame(f)) => Order::decode(f.bytes()).ok(),
            _ => None,
        }
    }
}

impl Talk for Line {
    fn ask(&mut self, kind: Kind, text: &str) -> Result<Option<Secret>, ()> {
        if !self.relay {
            // Session modules' words (the message of the day) have nobody to read them.
            return if kind.is_question() {
                Err(())
            } else {
                Ok(None)
            };
        }
        if !kind.is_question() {
            self.words = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        }
        if !self.report(&Report::Prompt(kind, text.to_owned())) {
            return Err(());
        }
        match self.order() {
            Some(Order::Answer(answer)) if answer.is_some() == kind.is_question() => {
                if answer.is_some() {
                    self.words = None;
                }
                Ok(answer)
            }
            _ => Err(()),
        }
    }
}

/// Runs one worker over `socket`; `handed` is what its program gets.
pub fn run(sys: &mut impl System, socket: UnixStream, handed: Option<Handed>) -> End {
    let line = Rc::new(RefCell::new(Line {
        socket,
        relay: false,
        words: None,
    }));
    let first = line.borrow_mut().order();
    let end = match (first, handed) {
        (Some(Order::Greet(place)), Some(Handed::Screen(fd))) => greet(sys, &line, place, fd),
        (Some(Order::Login(place, name)), None) => login(sys, &line, place, &name, None),
        (Some(Order::Login(place, name)), Some(Handed::News(fd))) => {
            login(sys, &line, place, &name, Some(fd))
        }
        _ => return End::Lost,
    };
    sys.end();
    end
}

fn greet(sys: &mut impl System, line: &Rc<RefCell<Line>>, place: Place, fd: OwnedFd) -> End {
    let Some(account) = sys.account(GREETER).filter(Account::may_greet) else {
        crate::log("the login screen's user sash-dm is missing (or not a system account)");
        return End::NoSession;
    };
    if !sys.trusted(GREETER_ARGV[0]) {
        crate::log("/usr/bin/sash-wm is missing, or not only root's to write");
        return End::NoSession;
    }
    sys.clean(&account);
    let tty = format!("tty{}", place.vt);
    if sys
        .start(GREETER_SERVICE, GREETER, &tty, line.clone())
        .is_err()
    {
        crate::log("PAM did not start (is the service sash-dm-greeter installed?)");
        return End::NoSession;
    }
    session(sys, line, &account, place, Program::Greeter(fd))
}

fn login(
    sys: &mut impl System,
    line: &Rc<RefCell<Line>>,
    mut place: Place,
    name: &str,
    mut news: Option<OwnedFd>,
) -> End {
    const NOT_NOW: &str = "Logging in is not possible right now.";
    let deny = |why: Option<&str>| {
        let report = Report::Denied(why.map(String::from));
        if line.borrow_mut().report(&report) {
            End::Done
        } else {
            End::Lost
        }
    };
    // Not a person's account: refused like a wrong password.
    let Some(account) = sys.account(name).filter(|a| a.may_log_in(name)) else {
        return deny(None);
    };
    let tty = format!("tty{}", place.vt);
    if sys.start(LOGIN_SERVICE, name, &tty, line.clone()).is_err() {
        crate::log("PAM did not start (is the service sash-dm installed?)");
        return deny(Some(NOT_NOW));
    }
    line.borrow_mut().relay = true;
    let mut code = sys.authenticate();
    if code == pam::SUCCESS {
        code = sys.check_account();
        if code == pam::NEW_AUTHTOK_REQD {
            // The password ran out: PAM asks for a new one, the same way.
            code = sys.change_expired();
        }
    }
    let words = {
        let mut line = line.borrow_mut();
        line.relay = false;
        line.words.take()
    };
    match code {
        pam::SUCCESS => {}
        pam::ACCT_EXPIRED => return deny(Some("This account has expired.")),
        pam::SYSTEM_ERR | pam::BUF_ERR => return deny(Some(words.as_deref().unwrap_or(NOT_NOW))),
        _ => return deny(words.as_deref()),
    }
    // A module may have made it someone else: only the account checked above goes on.
    if sys.pam_user().as_deref() != Some(name) {
        return deny(None);
    }
    if !line.borrow_mut().report(&Report::Ready) {
        return End::Lost;
    }
    loop {
        let order = line.borrow_mut().order();
        let Some(Order::Open(Opening {
            session: s,
            vt,
            overlap,
        })) = order
        else {
            // The attempt was dropped.
            return End::Done;
        };
        // Only an overlapping session gets the pipe; for any other it is closed here.
        let news = news.take().filter(|_| overlap);
        let told = vt == place.vt || sys.set_tty(&format!("tty{vt}")) == pam::SUCCESS;
        place.vt = vt;
        let end = if told {
            session(sys, line, &account, place, Program::User(s, news))
        } else {
            End::NoSession
        };
        // Nothing of the user's ran: sash-dm opens it the plain way. Not if logind made a
        // session before something failed: it stays as long as this process does, logind
        // makes no second one for the same process, and the program would start in the
        // first one, on the wrong terminal.
        let made = sys.pam_env().iter().any(|(k, _)| k == "XDG_SESSION_ID");
        if end != End::NoSession || !overlap || made || !line.borrow_mut().report(&Report::Unopened)
        {
            return end;
        }
    }
}

enum Program {
    /// The login screen, with its socket.
    Greeter(OwnedFd),
    /// The user's, with the pipe of an overlapping one.
    User(Session, Option<OwnedFd>),
}

/// Opens the PAM session, runs the program in it and closes it again, in order.
fn session(
    sys: &mut impl System,
    line: &Rc<RefCell<Line>>,
    account: &Account,
    place: Place,
    program: Program,
) -> End {
    let greeter = matches!(program, Program::Greeter(_));
    if sys.prepare(place.core).is_err() || sys.groups(account).is_err() {
        crate::log("the session could not be prepared (signals, groups)");
        return End::NoSession;
    }
    // What pam_systemd reads to make the logind session.
    let vtnr = place.vt.to_string();
    let class = if greeter { "greeter" } else { "user" };
    let mut wants = vec![
        ("XDG_SESSION_TYPE", "wayland"),
        ("XDG_SESSION_CLASS", class),
        ("XDG_SEAT", "seat0"),
        ("XDG_VTNR", &vtnr),
    ];
    if let Program::User(s, _) = &program
        && !s.desktops.is_empty()
    {
        wants.push(("XDG_CURRENT_DESKTOP", &s.desktops));
        let first = s.desktops.split(':').next().unwrap_or_default();
        wants.push(("XDG_SESSION_DESKTOP", first));
    }
    if wants
        .iter()
        .any(|(name, value)| sys.put_env(name, value) != pam::SUCCESS)
    {
        return End::NoSession;
    }
    if sys.establish() != pam::SUCCESS {
        crate::log("PAM refused the credentials");
        return End::NoSession;
    }
    if sys.open() != pam::SUCCESS {
        crate::log("PAM refused to open the session");
        sys.delete();
        return End::NoSession;
    }
    let env = environment(sys.pam_env(), sys.inherited(), account, greeter);
    let has = |name: &str| env.iter().any(|(k, _)| k == name);
    let end = if !has("XDG_SESSION_ID") || !has("XDG_RUNTIME_DIR") {
        crate::log("logind made no session (is pam_systemd installed?)");
        End::NoSession
    } else {
        let (argv, keep) = match program {
            Program::Greeter(fd) => {
                let argv = GREETER_ARGV.map(String::from).to_vec();
                (argv, Some((FD_VARIABLE, fd)))
            }
            Program::User(s, news) => {
                let argv = login_shell(account, s.argv);
                (argv, news.map(|fd| (NEWS_VARIABLE, fd)))
            }
        };
        // `launch` takes the descriptor along: this process keeps no copy.
        let launch = Launch {
            argv,
            env,
            account: account.clone(),
            keep,
        };
        if sys.spawn(launch).is_ok() {
            line.borrow_mut().report(&Report::Started);
            attend(sys, greeter)
        } else {
            crate::log("the session's program did not start");
            End::NoSession
        }
    };
    if greeter {
        // The next login screen runs as the same user: nothing of this one stays.
        sys.sweep();
    }
    sys.close();
    sys.delete();
    end
}

/// Waits for the program's end; asked to end it, asks it first and kills it after GRACE.
/// The login screen is killed when asked a second time: once the desktop shows, it gets
/// less time (daemon.rs, `end_greeter`).
fn attend(sys: &mut impl System, greeter: bool) -> End {
    let mut asked = false;
    let mut at_most = None;
    loop {
        match sys.wait(at_most) {
            Wake::Ended(true) => return End::Done,
            Wake::Ended(false) => return End::Unhappy,
            Wake::Terminate if !asked => {
                asked = true;
                at_most = Some(GRACE);
                sys.stop(false);
            }
            Wake::Terminate if greeter => {
                at_most = None;
                sys.stop(true);
            }
            Wake::Terminate => {}
            Wake::Timeout => {
                at_most = None;
                sys.stop(true);
            }
        }
    }
}

/// The program's whole environment: PAM's, the locale, and the account's own. Nothing
/// else sash-dm was started with goes on.
fn environment(
    pam: Vec<(String, String)>,
    inherited: Vec<(String, String)>,
    account: &Account,
    greeter: bool,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: &str, over: bool| match env.iter_mut().find(|(have, _)| have == k) {
        Some(at) if over => at.1 = v.to_owned(),
        Some(_) => {}
        None => env.push((k.to_owned(), v.to_owned())),
    };
    for (k, v) in &pam {
        set(k, v, true);
    }
    for (k, v) in &inherited {
        // The keyboard is the login screen's; the user's session has its own settings.
        if greeter || !k.starts_with("XKB_") {
            set(k, v, false);
        }
    }
    set("PATH", PATH, false);
    set("HOME", &account.home.to_string_lossy(), true);
    set("USER", &account.name, true);
    set("LOGNAME", &account.name, true);
    set("SHELL", &account.shell.to_string_lossy(), true);
    env.retain(|(k, _)| ![FD_VARIABLE, NEWS_VARIABLE, STAY_VARIABLE].contains(&k.as_str()));
    if greeter {
        env.push((STAY_VARIABLE.to_owned(), "1".to_owned()));
    }
    env
}

/// `argv` through the account's login shell, so its profile is read (PATH and the like).
/// The words are handed over as arguments, never pasted into the shell's text. A shell
/// that does not speak sh is started from a login /bin/sh (fish as a login shell too);
/// $SHELL is the account's own either way.
fn login_shell(account: &Account, argv: Vec<String>) -> Vec<String> {
    const RUN: &str = "exec \"$@\"";
    let shell = account.shell.to_string_lossy();
    let sh = ["-l", "-c", RUN, "login"];
    let mut head: Vec<&str> = Vec::new();
    match account.shell.file_name().and_then(|n| n.to_str()) {
        Some("bash" | "zsh" | "ksh" | "mksh" | "dash" | "sh") => {
            head.push(&shell);
            head.extend(sh);
        }
        Some("fish") => {
            head.push("/bin/sh");
            head.extend(sh);
            head.extend([&*shell, "-l", "-c", "exec $argv"]);
        }
        _ => {
            head.push("/bin/sh");
            head.extend(sh);
        }
    }
    head.into_iter().map(String::from).chain(argv).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::person;

    #[test]
    fn the_environment_is_built_from_nothing() {
        let p = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let alice = person("alice", 1000, "/usr/bin/fish");
        let pam = vec![
            p("XDG_RUNTIME_DIR", "/run/user/1000"),
            p("LANG", "da_DK.UTF-8"),
            p("HOME", "/elsewhere"),
            p("SASH_DM_FD", "5"),
            p("SASH_DM_HANDOVER", "6"),
            p("SASH_DM_STAY", "0"),
        ];
        let inherited = vec![
            p("LANG", "C"),
            p("LC_TIME", "x"),
            p("XKB_DEFAULT_LAYOUT", "dk"),
        ];
        let env = environment(pam.clone(), inherited.clone(), &alice, false);
        let get = |env: &[(String, String)], k: &str| {
            env.iter()
                .find(|(have, _)| have == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get(&env, "LANG").as_deref(), Some("da_DK.UTF-8"), "PAM's");
        assert_eq!(get(&env, "LC_TIME").as_deref(), Some("x"));
        assert_eq!(get(&env, "HOME").as_deref(), Some("/home/alice"));
        assert_eq!(get(&env, "SHELL").as_deref(), Some("/usr/bin/fish"));
        assert_eq!(get(&env, "PATH").as_deref(), Some(PATH));
        assert_eq!(get(&env, "XKB_DEFAULT_LAYOUT"), None);
        assert_eq!(get(&env, FD_VARIABLE), None);
        assert_eq!(get(&env, NEWS_VARIABLE), None);
        assert_eq!(get(&env, STAY_VARIABLE), None);
        let env = environment(pam, inherited, &alice, true);
        assert_eq!(get(&env, "XKB_DEFAULT_LAYOUT").as_deref(), Some("dk"));
        assert_eq!(get(&env, STAY_VARIABLE).as_deref(), Some("1"));
    }

    /// Run for real through the shells installed here (as the tests' own user; HOME is an
    /// empty folder, so no profile of theirs): the words come out as they went in.
    #[test]
    fn the_login_shell_keeps_the_words() {
        let home = std::env::temp_dir().join(format!("sash-dm-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let words = [
            "two words",
            "it's",
            "$HOME",
            "*",
            "a;b|c&d",
            "`x`",
            "",
            "\\n",
            "--x",
        ];
        for shell in [
            "/bin/sh",
            "/bin/bash",
            "/usr/bin/fish",
            "/bin/zsh",
            "/bin/odd",
        ] {
            if !std::path::Path::new(shell).exists() && shell != "/bin/odd" {
                eprintln!("skipped: {shell} is not installed");
                continue;
            }
            let mut argv = vec!["/usr/bin/printf".to_owned(), "%s|".into()];
            argv.extend(words.map(String::from));
            let argv = login_shell(&person("alice", 1000, shell), argv);
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", PATH)
                .output()
                .unwrap();
            let want: String = words.map(|w| format!("{w}|")).concat();
            assert!(
                String::from_utf8_lossy(&out.stdout).ends_with(&want),
                "{shell}: {out:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}
