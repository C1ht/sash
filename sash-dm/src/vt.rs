// SPDX-License-Identifier: Apache-2.0

//! The virtual terminals the login screen and the sessions run on (ioctl_console(2),
//! ioctl_vt(2)). The login screen has one that nothing else ever runs on; each session gets
//! another ([`reserve`]).
//!
//! Nothing but [`hang_up`] takes a terminal away from the programs of its last user.
//! logind only sets it back to text and gives the device file back to root (`vt_restore`;
//! systemd 257 and 262): a program that has it open, or as its controlling terminal,
//! keeps it, and may then switch terminals, refuse a switch, draw, and read keys. So it
//! is hung up between any two users. That leaves every descriptor from before useless,
//! and the device is opened anew for every step. Against the owner of a session that
//! logind still has, it is not enough: logind hands them its terminal again when asked.
//! So no such terminal is used, and no session is ever on the login screen's.
//!
//! A terminal's owner can also make opening it wait (TIOCSETD holds the kernel's lock on
//! it for 5 s while someone reads). So a terminal is opened here only after its hang-up,
//! and the hang-up itself runs in a process of its own, with a limit. Which terminal is in
//! front, and switching, go without opening either of them.
//!
//! It is nobody's controlling terminal: not this process's (O_NOCTTY), nor the session's
//! (system.rs, `spawn`). A hang-up signals only the programs whose terminal it is.

use std::{
    fmt,
    fs::{self, File, Permissions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt, fchown},
    },
    path::Path,
    time::{Duration, Instant},
};

use nix::{
    sys::{
        prctl,
        signal::{self, Signal},
        termios::{self, FlowArg, FlushArg, InputFlags, LocalFlags, SetArg},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{self, ForkResult, Pid},
};

// linux/kd.h, linux/vt.h.
const KDSETMODE: libc::Ioctl = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KDGETMODE: libc::Ioctl = 0x4B3B;
const KDSKBMODE: libc::Ioctl = 0x4B45;
const K_UNICODE: libc::c_int = 3;
const VT_SETMODE: libc::Ioctl = 0x5602;
const VT_ACTIVATE: libc::Ioctl = 0x5606;
const VT_DISALLOCATE: libc::Ioctl = 0x5608;
// asm-generic/ioctls.h.
const TIOCVHANGUP: libc::Ioctl = 0x5437;
const VT_AUTO: libc::c_char = 0;

/// struct vt_mode.
#[repr(C)]
#[derive(Default)]
struct VtMode {
    mode: libc::c_char,
    waitv: libc::c_char,
    relsig: libc::c_short,
    acqsig: libc::c_short,
    frsig: libc::c_short,
}

/// Clear the screen and its scrollback, and hide the cursor.
const BLANK: &[u8] = b"\x1b[H\x1b[2J\x1b[3J\x1b[?25l";
/// Reset the terminal.
const RESET: &[u8] = b"\x1bc";

pub fn path(vt: u8) -> String {
    format!("/dev/tty{vt}")
}

pub fn open(vt: u8) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path(vt))
}

fn number(file: &File, request: libc::Ioctl, value: libc::c_int) -> io::Result<()> {
    // SAFETY: these requests take a plain number, no pointer.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), request, libc::c_ulong::from(value as u32)) };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// What was being done to a terminal when it failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Step {
    /// The process for the hang-up could not be started, or did not end in time.
    Apart,
    Free,
    Open,
    Owner,
    HangUp,
    Settings,
    Mode,
    Blank,
}

impl Step {
    const ALL: [Self; 8] = [
        Self::Apart,
        Self::Free,
        Self::Open,
        Self::Owner,
        Self::HangUp,
        Self::Settings,
        Self::Mode,
        Self::Blank,
    ];

    fn words(self) -> &'static str {
        match self {
            Self::Apart => "waiting for its hang-up",
            Self::Free => "asking whether it is free",
            Self::Open => "opening it",
            Self::Owner => "making it root's",
            Self::HangUp => "hanging it up",
            Self::Settings => "its settings",
            Self::Mode => "asking for its mode",
            Self::Blank => "making it black",
        }
    }

    /// For `map_err`.
    fn at(self) -> impl Fn(io::Error) -> Failed {
        move |error| Failed { step: self, error }
    }
}

/// A step that failed, and how.
#[derive(Debug)]
pub struct Failed {
    pub step: Step,
    pub error: io::Error,
}

impl From<Failed> for io::Error {
    fn from(failed: Failed) -> Self {
        failed.error
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.error.raw_os_error() {
            Some(errno) => write!(f, "{} (errno {errno})", self.step.words()),
            None => write!(f, "{} ({:?})", self.step.words(), self.error.kind()),
        }
    }
}

/// How long a hang-up may take: more than the 5 s its last user can hold it up (above).
pub const HANG_UP: Duration = Duration::from_secs(7);

/// Takes `vt` away from every program that has it, and from its last user: from here on
/// only root can open it. Then black out what is typed (`quiet`). Waits at most HANG_UP;
/// after an error it must not be used.
pub fn hang_up(vt: u8) -> Result<(), Failed> {
    apart(HANG_UP, || hang_up_here(vt))
}

fn hang_up_here(vt: u8) -> Result<(), Failed> {
    let file = open(vt).map_err(Step::Open.at())?;
    // First the file, so nobody opens it again meanwhile.
    fchown(&file, Some(0), None).map_err(Step::Owner.at())?;
    file.set_permissions(Permissions::from_mode(0o600))
        .map_err(Step::Owner.at())?;
    number(&file, TIOCVHANGUP, 0).map_err(Step::HangUp.at())?;
    // This descriptor is gone too, and the terminal's settings are the first ones.
    let file = open(vt).map_err(Step::Open.at())?;
    quiet(&file).map_err(Step::Settings.at())
}

/// Runs `f` in a process of its own, and leaves that behind after `at_most`: a call that
/// the kernel holds up cannot hold this process up. For a process with one thread, or an
/// `f` that takes no locks.
fn apart(at_most: Duration, f: impl FnOnce() -> Result<(), Failed>) -> Result<(), Failed> {
    let waiting = Step::Apart.at();
    let (mut told, mut tell) = io::pipe().map_err(&waiting)?;
    // SAFETY: the child only runs `f` (above) and ends without unwinding.
    let child = match unsafe { unistd::fork() }.map_err(|e| waiting(e.into()))? {
        ForkResult::Child => {
            let _ = prctl::set_pdeathsig(Signal::SIGKILL);
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            if let Ok(Err(e)) = &done {
                // The step and the errno (a small number), for the journal.
                let errno = e.error.raw_os_error().and_then(|n| u8::try_from(n).ok());
                let _ = tell.write_all(&[e.step as u8, errno.unwrap_or(0)]);
            }
            // SAFETY: ends the child at once: no exit handlers, nothing flushed twice.
            unsafe { libc::_exit(i32::from(!matches!(done, Ok(Ok(()))))) }
        }
        ForkResult::Parent { child } => child,
    };
    drop(tell);
    let end = Instant::now() + at_most;
    loop {
        match waitpid(child, Some(WaitPidFlag::WNOHANG)) {
            Ok(WaitStatus::StillAlive) => {}
            Ok(WaitStatus::Exited(_, 0)) => return Ok(()),
            // It is gone, so this does not wait.
            _ => {
                let mut why = [0; 2];
                return Err(match told.read_exact(&mut why) {
                    Ok(()) => failed_with(why),
                    Err(_) => waiting(io::ErrorKind::Other.into()),
                });
            }
        }
        if Instant::now() >= end {
            let _ = signal::kill(child, Signal::SIGKILL);
            leave_behind(child);
            return Err(waiting(io::ErrorKind::TimedOut.into()));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// What the process of `apart` said.
fn failed_with([step, errno]: [u8; 2]) -> Failed {
    let step = Step::ALL.get(usize::from(step)).copied();
    Failed {
        step: step.unwrap_or(Step::Apart),
        error: match errno {
            0 => io::ErrorKind::Other.into(),
            n => io::Error::from_raw_os_error(n.into()),
        },
    }
}

/// Waits for `child` whenever it ends, on a thread of its own. If there can be none, it
/// stays a zombie until this process ends, which hurts nobody.
fn leave_behind(child: Pid) {
    let wait = move || {
        let _ = waitpid(child, None);
    };
    let _ = std::thread::Builder::new().spawn(wait);
}

/// Shows nothing typed, keeps none of it, and lets output go on if it was stopped
/// (Ctrl+S, or tcflow by its last user).
fn quiet(file: &File) -> io::Result<()> {
    let mut t = termios::tcgetattr(file)?;
    t.local_flags
        .remove(LocalFlags::ECHO | LocalFlags::ECHONL | LocalFlags::ICANON | LocalFlags::ISIG);
    t.input_flags.remove(InputFlags::IXON);
    termios::tcsetattr(file, SetArg::TCSANOW, &t)?;
    let _ = termios::tcflow(file, FlowArg::TCOON);
    termios::tcflush(file, FlushArg::TCIFLUSH)?;
    Ok(())
}

/// The kernel's word for which terminal is in front. Reading it takes no lock and opens
/// no terminal (/dev/tty0 would open the one in front).
const ACTIVE: &str = "/sys/class/tty/tty0/active";

/// The terminal in front.
fn front() -> io::Result<u8> {
    parse_front(&fs::read_to_string(ACTIVE)?).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse_front(text: &str) -> Option<u8> {
    text.trim_end().strip_prefix("tty")?.parse().ok()
}

/// A terminal nobody uses, to ask for switches through: root's, and past every one that a
/// login gets.
const NOBODYS: u8 = 63;

/// How long `Switch::activate` waits.
pub const SWITCH: Duration = Duration::from_secs(2);
const LOOKS: u32 = 100;

/// What switches terminals: a descriptor that is neither the login screen's nor the
/// session's, so neither can hold up its opening or hang it up.
pub struct Switch(File);

impl Switch {
    pub fn new() -> io::Result<Self> {
        Ok(Self(open(NOBODYS)?))
    }

    /// Asks for `vt` to be in front, once, without waiting for it.
    pub fn ask(&self, vt: u8) -> io::Result<()> {
        number(&self.0, VT_ACTIVATE, vt.into())
    }

    /// Brings `vt` to the front, waiting at most SWITCH: what holds the other
    /// terminal may refuse to let go (VT_WAITACTIVE would then wait for ever).
    pub fn activate(&self, vt: u8) -> io::Result<()> {
        let pause = || std::thread::sleep(SWITCH / LOOKS);
        until_front(vt, front, || self.ask(vt), pause)
    }

    /// Whether nobody has `vt` open and it is not in front (`free`). A program that was
    /// hung up counts for as long as it keeps its descriptor.
    fn is_free(&self, vt: u8) -> io::Result<bool> {
        free(
            vt,
            number(&self.0, VT_DISALLOCATE, vt.into()),
            Path::new(MADE),
        )
    }
}

/// Where the kernel lists the terminals it has made (`vcs<n>`): each from its first use
/// until VT_DISALLOCATE frees it (vc_allocate and vc_deallocate, in Linux 6.12 and 7.3).
const MADE: &str = "/sys/class/vc";

/// Whether `vt` is free, by VT_DISALLOCATE's answer and, only then looked at, `made`
/// (MADE). VT_GETSTATE knows only the first 15.
///
/// The kernel frees the memory of a terminal that is not in use, and answers EBUSY for one
/// that somebody has open, that is in front, or that has the selection. But that last
/// question compares two pointers, and with no selection anywhere (as after every start of
/// the computer) both are null for a terminal that was never made: EBUSY for each of them.
/// One that is not made is used by nobody, so it is free. Looked at after the answer:
/// whoever made it meanwhile is seen.
fn free(vt: u8, answer: io::Result<()>, made: &Path) -> io::Result<bool> {
    let is_made = |n: u8| match fs::symlink_metadata(made.join(format!("vcs{n}"))) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    };
    match answer {
        Ok(()) => Ok(true),
        Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
            // `Switch` has NOBODYS open: a list without it says nothing about the others.
            if !is_made(NOBODYS)? {
                return Err(e);
            }
            Ok(!is_made(vt)?)
        }
        Err(e) => Err(e),
    }
}

/// Asks until `vt` is in front, every fifth of LOOKS looks: one request can get lost, when
/// logind sets the other terminal back to automatic just then (VT_SETMODE forgets it).
fn until_front(
    vt: u8,
    front: impl Fn() -> io::Result<u8>,
    mut ask: impl FnMut() -> io::Result<()>,
    pause: impl Fn(),
) -> io::Result<()> {
    for look in 0..LOOKS {
        if front()? == vt {
            return Ok(());
        }
        if look % 5 == 0 {
            ask()?;
        }
        pause();
    }
    Err(io::ErrorKind::TimedOut.into())
}

/// logind's file for each session.
const LOGINS: &str = "/run/systemd/sessions";

/// The terminals of logind's sessions (bit n), those that are closing too: a closing one
/// stays as long as something of it runs, and its user can have logind hand them its
/// terminal again (TakeControl). Read anew each time, so a restart of sash-dm forgets
/// nothing. An error when it cannot be told.
fn of_logins(dir: &Path) -> io::Result<u64> {
    let mut all = 0;
    for file in fs::read_dir(dir)? {
        let text = match read_login(&file?.path()) {
            // It ended just now.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            text => text?,
        };
        let Some(text) = text else {
            continue;
        };
        let vt = text.lines().find_map(|l| l.strip_prefix("VTNR="));
        if let Some(bit) = vt.and_then(|n| 1u64.checked_shl(n.parse().ok()?)) {
            all |= bit;
        }
    }
    Ok(all)
}

/// Whether logind has a session on `vt` (also one that is closing), if that can be told.
pub fn has_login(vt: u8) -> bool {
    of_logins(Path::new(LOGINS)).is_ok_and(|all| all & (1 << vt) != 0)
}

/// More than any of logind's files has (a few hundred bytes).
const MAX_LOGIN: u64 = 64 * 1024;

/// One of logind's files; None for what is no plain file. Up to systemd 257 there is a
/// pipe beside each session's file (`<id>.ref`), which every process of the session holds
/// open: reading it would wait until the session is gone. So such a thing is not even
/// opened, and nothing here ever waits.
fn read_login(path: &Path) -> io::Result<Option<String>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Ok(None);
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    // What was opened, whatever was there before.
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut text = String::new();
    if file.take(MAX_LOGIN + 1).read_to_string(&mut text)? as u64 > MAX_LOGIN {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(text))
}

/// The terminals a session may get, in this order: past the six on which logind starts text
/// logins by itself (NAutoVTs), so first those that Ctrl+Alt and a function key lead to.
const SESSIONS: std::ops::RangeInclusive<u8> = 7..=NOBODYS - 1;

/// Those of SESSIONS that are neither `own` nor in `logins` (bit n).
fn candidates(own: u8, logins: u64) -> impl Iterator<Item = u8> {
    SESSIONS.filter(move |n| *n != own && logins & (1 << n) == 0)
}

/// A terminal for a session that nobody uses and logind has no session for, never `own`
/// (the login screen's); hung up and made black. It stays taken as long as the file is
/// open. It stays a text console until logind makes it a graphical one for the desktop:
/// in graphics mode with nobody to answer for it, the kernel would let nobody leave it.
pub fn reserve(switch: &Switch, own: u8) -> Result<(u8, File), NoTerminal> {
    let logins = of_logins(Path::new(LOGINS)).map_err(NoTerminal::Logins)?;
    let end = Instant::now() + HANG_UP;
    pick(
        own,
        logins,
        |vt| switch.is_free(vt),
        take,
        || Instant::now() < end,
    )
}

/// The first of the candidates that `free` says nobody uses and that `take` gets. One that
/// fails does not keep everyone out; but many slow ones may not add up (`goes_on`).
fn pick<T>(
    own: u8,
    logins: u64,
    mut free: impl FnMut(u8) -> io::Result<bool>,
    mut take: impl FnMut(u8) -> Result<T, Failed>,
    goes_on: impl Fn() -> bool,
) -> Result<(u8, T), NoTerminal> {
    let (mut in_use, mut failed, mut last) = (0, 0, None);
    for vt in candidates(own, logins) {
        let got = match free(vt).map_err(Step::Free.at()) {
            Ok(false) => {
                in_use += 1;
                continue;
            }
            Ok(true) if !goes_on() => break,
            Ok(true) => take(vt),
            Err(e) => Err(e),
        };
        match got {
            Ok(got) => return Ok((vt, got)),
            Err(e) => {
                failed += 1;
                last = Some((vt, e));
            }
        }
    }
    Err(NoTerminal::Tried {
        in_use,
        failed,
        last,
    })
}

/// Why there is no terminal for a session. Its words are fixed, but for numbers.
#[derive(Debug)]
pub enum NoTerminal {
    /// logind's sessions could not be read.
    Logins(io::Error),
    /// How many are in use and how many failed (the rest are logind's), and the last
    /// failure.
    Tried {
        in_use: u32,
        failed: u32,
        last: Option<(u8, Failed)>,
    },
}

impl fmt::Display for NoTerminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Logins(e) => {
                write!(f, "logind's sessions could not be read (errno ")?;
                write!(f, "{})", e.raw_os_error().unwrap_or(0))
            }
            Self::Tried {
                in_use,
                failed,
                last,
            } => {
                write!(
                    f,
                    "looking for a terminal: {in_use} in use, {failed} failed"
                )?;
                match last {
                    Some((vt, why)) => write!(f, "; the last, {vt}, at {why}"),
                    None => Ok(()),
                }
            }
        }
    }
}

fn take(vt: u8) -> Result<File, Failed> {
    hang_up(vt)?;
    let file = open(vt).map_err(Step::Open.at())?;
    if mode_of(&file).map_err(Step::Mode.at())? != KD_TEXT {
        return Err(Step::Mode.at()(io::ErrorKind::ResourceBusy.into()));
    }
    blank(vt).map_err(Step::Blank.at())?;
    Ok(file)
}

fn mode_of(file: &File) -> io::Result<libc::c_int> {
    let mut mode: libc::c_int = -1;
    // SAFETY: KDGETMODE writes one int, which `mode` is.
    if unsafe { libc::ioctl(file.as_raw_fd(), KDGETMODE, &raw mut mode) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(mode)
}

/// How someone gets to `vt`.
pub fn way_to(vt: u8) -> String {
    match vt {
        1..=12 => format!("Ctrl+Alt+F{vt}"),
        _ => format!("log in on Ctrl+Alt+F3 and type: sudo chvt {vt}"),
    }
}

/// Whether `vt` is known to be in front.
pub fn is_surely_front(vt: u8) -> bool {
    front().is_ok_and(|n| n == vt)
}

/// Whether `vt` is in front. True when that cannot be told: starting on it fails soon, and
/// enough failures end sash-dm, while waiting would last for ever.
pub fn is_front(vt: u8) -> bool {
    front().map_or(true, |n| n == vt)
}

/// Makes `vt` black with no cursor, showing nothing typed, and drops what was typed: a
/// password typed between two screens is neither shown nor left for the next reader.
pub fn blank(vt: u8) -> io::Result<()> {
    let mut file = open(vt)?;
    quiet(&file)?;
    file.write_all(BLANK)
}

/// `hang_up` and then `release` for a session's terminal, both within HANG_UP: its user may
/// have got it back from logind in between, and could hold up its opening.
pub fn take_back(vt: u8, note: &str) -> Result<(), Failed> {
    apart(HANG_UP, || {
        let taken = hang_up_here(vt);
        release(vt, note).map_err(Step::Settings.at()).and(taken)
    })
}

/// Gives `vt` back as a text console, with `note` on it.
pub fn release(vt: u8, note: &str) -> io::Result<()> {
    let mut file = open(vt)?;
    // Each step matters on its own: a failure of one does not stop the others.
    let graphics = number(&file, KDSETMODE, KD_TEXT);
    let mode = VtMode {
        mode: VT_AUTO,
        ..VtMode::default()
    };
    // SAFETY: VT_SETMODE reads a struct vt_mode, which `mode` is.
    unsafe { libc::ioctl(file.as_raw_fd(), VT_SETMODE, &raw const mode) };
    let keys = number(&file, KDSKBMODE, K_UNICODE);
    if let Ok(mut t) = termios::tcgetattr(&file) {
        t.local_flags
            .insert(LocalFlags::ECHO | LocalFlags::ICANON | LocalFlags::ISIG);
        t.input_flags.insert(InputFlags::IXON);
        let _ = termios::tcsetattr(&file, SetArg::TCSANOW, &t);
    }
    let _ = termios::tcflush(&file, FlushArg::TCIFLUSH);
    file.write_all(RESET)?;
    file.write_all(note.as_bytes())?;
    graphics.and(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    /// Those with a key first, then the rest; never the login screen's own, one that logind
    /// has any session for, one it keeps for text logins, or the one switches go through.
    #[test]
    fn a_terminal_for_a_session() {
        let all = |own, logins| candidates(own, logins).collect::<Vec<u8>>();
        assert_eq!(all(1, 0), (7..=62).collect::<Vec<u8>>());
        for own in 1..=12 {
            assert!(!all(own, 0).contains(&own));
        }
        assert_eq!(all(8, 1 << 7)[0], 9);
        assert_eq!(all(1, 0b111_111 << 7)[0], 13);
        assert_eq!(all(1, !(1 << 62)), [62]);
        assert_eq!(all(1, !(0b111_1111 | 1 << 63)), [], "only those");
        assert_eq!(all(9, !(1 << 9)), [], "not its own even then");
        assert_eq!(way_to(7), "Ctrl+Alt+F7");
        assert!(way_to(13).ends_with("chvt 13"));
    }

    /// The kernel's side of VT_DISALLOCATE and of its list (vt_ioctl.c, `vt_busy`; vt.c).
    struct Kernel {
        dir: std::path::PathBuf,
        /// Those somebody has open.
        open: std::cell::RefCell<Vec<u8>>,
        front: u8,
        selection: Option<u8>,
    }

    impl Kernel {
        fn new(name: &str, made: &[u8]) -> Self {
            let dir = format!("sash-dm-vc-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(dir);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let kernel = Self {
                dir,
                open: vec![NOBODYS].into(),
                front: 1,
                selection: None,
            };
            made.iter().for_each(|n| kernel.make(*n));
            kernel
        }

        fn file(&self, vt: u8) -> std::path::PathBuf {
            self.dir.join(format!("vcs{vt}"))
        }

        fn make(&self, vt: u8) {
            fs::write(self.file(vt), "").unwrap();
        }

        fn disallocate(&self, vt: u8) -> io::Result<()> {
            let made = self.file(vt).exists().then_some(vt);
            // `vc == vc_sel.cons`: null is null.
            if self.open.borrow().contains(&vt) || self.front == vt || made == self.selection {
                return Err(io::Error::from_raw_os_error(libc::EBUSY));
            }
            let _ = fs::remove_file(self.file(vt));
            Ok(())
        }

        fn free(&self, vt: u8) -> bool {
            free(vt, self.disallocate(vt), &self.dir).unwrap()
        }

        /// A login as `reserve` finds its terminal; it stays open until `close`.
        fn login(&self, own: u8) -> Result<u8, NoTerminal> {
            let free = |vt| free(vt, self.disallocate(vt), &self.dir);
            let take = |vt| {
                self.make(vt);
                self.open.borrow_mut().push(vt);
                Ok(())
            };
            pick(own, 0, free, take, || true).map(|(vt, ())| vt)
        }

        fn close(&self, vt: u8) {
            self.open.borrow_mut().retain(|n| *n != vt);
        }
    }

    impl Drop for Kernel {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// The owner's computer at the failed logins (2026-12-24): only 1 to 6, the login
    /// screen's and 63 were ever made, and nothing was selected. Then the logins after it.
    #[test]
    fn a_terminal_that_was_never_made_is_free() {
        let mut k = Kernel::new("never", &[1, 2, 3, 4, 5, 6, 8, NOBODYS]);
        k.front = 8;
        k.open.borrow_mut().push(8);
        assert!(k.disallocate(7).is_err(), "what the kernel says of it");
        assert_eq!(k.login(8).unwrap(), 7);
        // Two people at once, then each of the first one's later logins.
        assert_eq!(k.login(8).unwrap(), 9);
        for _ in 0..3 {
            k.close(7);
            assert_eq!(k.login(8).unwrap(), 7);
        }
        // Its last program goes a moment later than the login screen comes: the next one.
        assert_eq!(k.login(8).unwrap(), 10);
    }

    /// EBUSY means what it says for one that is made, whatever is selected.
    #[test]
    fn a_terminal_in_use_is_not_free() {
        let mut k = Kernel::new("use", &[1, 7, 9, 10, NOBODYS]);
        k.open.borrow_mut().push(7);
        k.front = 9;
        assert!(!k.free(7) && !k.free(9), "open, in front");
        assert!(k.free(10) && k.free(10) && k.free(11), "freed, never made");
        k.make(12);
        k.selection = Some(12);
        assert!(!k.free(12), "selected");
        assert!(
            k.free(10) && k.free(11),
            "not made, and something is selected"
        );
        assert!(!k.free(7) && !k.free(9));
    }

    /// Not known is not free: no list, one without the terminal that is surely made, and
    /// any other refusal.
    #[test]
    fn a_list_that_says_nothing() {
        let k = Kernel::new("list", &[1]);
        let busy = || Err(io::Error::from_raw_os_error(libc::EBUSY));
        assert!(free(9, busy(), &k.dir).is_err());
        assert!(free(9, busy(), &k.dir.join("none")).is_err());
        k.make(NOBODYS);
        assert!(free(9, busy(), &k.dir).unwrap());
        let e = free(9, Err(io::Error::from_raw_os_error(libc::EPERM)), &k.dir);
        assert_eq!(e.unwrap_err().raw_os_error(), Some(libc::EPERM));
        assert!(
            free(9, Ok(()), &k.dir.join("none")).unwrap(),
            "freed just now"
        );
    }

    /// What the journal says when there is none: the counts, the step, the errno.
    #[test]
    fn why_there_is_no_terminal() {
        let refuse = |_| Err::<(), _>(Step::HangUp.at()(io::Error::from_raw_os_error(5)));
        let none = pick(1, !(0b111 << 9), |vt| Ok(vt != 9), refuse, || true).unwrap_err();
        assert_eq!(
            none.to_string(),
            "looking for a terminal: 1 in use, 2 failed; the last, 11, at hanging it up (errno 5)"
        );
        let eperm = |_| Err(io::Error::from_raw_os_error(1));
        let none = pick(1, !(1 << 9), eperm, |_| Ok(()), || true).unwrap_err();
        assert_eq!(
            none.to_string(),
            "looking for a terminal: 0 in use, 1 failed; the last, 9, at asking whether it is free (errno 1)"
        );
        let none = pick(1, 0, |_| Ok(false), |_| Ok(()), || true).unwrap_err();
        assert_eq!(
            none.to_string(),
            "looking for a terminal: 56 in use, 0 failed"
        );
        assert!(
            pick(1, 0, |_| Ok(true), |_| Ok(()), || false).is_err(),
            "too late"
        );
        // One that fails does not keep everyone out.
        let second = |vt| if vt == 7 { refuse(vt) } else { Ok(()) };
        assert_eq!(pick(1, 0, |_| Ok(true), second, || true).unwrap().0, 8);
        let none = NoTerminal::Logins(io::Error::from_raw_os_error(2));
        assert_eq!(
            none.to_string(),
            "logind's sessions could not be read (errno 2)"
        );
    }

    /// The real thing, for tools/check-terminals.sh: takes a terminal as three logins in a
    /// row would, and gives it back each time. As root, and only when asked for by name and
    /// by variable. Switches nothing and starts nothing.
    #[test]
    #[ignore = "real terminals, as root: tools/check-terminals.sh"]
    fn real_terminals() {
        if !unistd::geteuid().is_root()
            || std::env::var_os("SASH_DM_CHECK_TERMINALS").is_none_or(|v| v != "1")
        {
            println!("skipped: run tools/check-terminals.sh");
            return;
        }
        let made = |vt: u8| match Path::new(MADE).join(format!("vcs{vt}")).exists() {
            true => "made",
            false => "not made",
        };
        let before = front().expect("the terminal in front");
        println!("in front: {before}");
        let switch = Switch::new().expect("opening 63");
        println!("63 opened: {}", made(NOBODYS));
        let logins = of_logins(Path::new(LOGINS)).expect("logind's sessions");
        let theirs: Vec<u8> = (1..=NOBODYS).filter(|n| logins & 1 << n != 0).collect();
        println!("logind has sessions on: {theirs:?}");
        for round in 1..=3 {
            println!("round {round}");
            for vt in candidates(before, logins).take(6) {
                let was = made(vt);
                let answer = number(&switch.0, VT_DISALLOCATE, vt.into());
                let errno = answer.as_ref().err().and_then(io::Error::raw_os_error);
                let free = free(vt, answer, Path::new(MADE));
                println!("  {vt}: {was}; VT_DISALLOCATE errno {errno:?}; free: {free:?}");
            }
            let (vt, file) = match reserve(&switch, before) {
                Ok(got) => got,
                Err(why) => panic!("{why}"),
            };
            println!(
                "  reserved {vt}: free, hung up, opened, text mode, black; {}",
                made(vt)
            );
            assert!(vt != before && logins & 1 << vt == 0);
            assert!(!switch.is_free(vt).unwrap(), "it stays taken");
            println!("  taken while it is open");
            // As the login screen's own terminal is treated.
            hang_up(vt).unwrap_or_else(|e| panic!("{vt}: {e}"));
            println!("  hung up again");
            blank(vt).expect("black");
            println!("  black");
            assert_eq!(mode_of(&open(vt).unwrap()).unwrap(), KD_TEXT);
            drop(file);
            take_back(vt, "").unwrap_or_else(|e| panic!("{vt}: {e}"));
            println!("  given back as a text console");
            assert_eq!(front().unwrap(), before, "nothing was switched");
        }
        println!("in front: {before}, as before. All steps worked.");
    }

    /// A lost request is made again; one that is refused for ever ends.
    #[test]
    fn a_switch_is_asked_for_again() {
        use std::cell::Cell;
        let (asked, looks) = (Cell::new(0), Cell::new(0));
        let switch = |after: u32| {
            asked.set(0);
            looks.set(0);
            until_front(
                9,
                || Ok(if asked.get() >= after { 9 } else { 1 }),
                || {
                    asked.set(asked.get() + 1);
                    Ok(())
                },
                || looks.set(looks.get() + 1),
            )
        };
        assert!(switch(0).is_ok() && asked.get() == 0, "there already");
        assert!(switch(1).is_ok() && looks.get() == 1);
        assert!(switch(2).is_ok() && looks.get() == 6);
        let e = switch(u32::MAX).unwrap_err();
        assert_eq!((e.kind(), looks.get()), (io::ErrorKind::TimedOut, 100));
    }

    /// What a stuck kernel call does to this process: nothing, after the limit.
    #[test]
    fn a_step_apart_has_a_limit() {
        let from = Instant::now();
        assert!(apart(Duration::from_secs(20), || Ok(())).is_ok());
        // What failed gets across, and the errno; without one, or after a panic, that it did.
        let failing = |step: Step, e: io::Error| {
            let e = apart(Duration::from_secs(20), || Err(step.at()(e))).unwrap_err();
            (e.step, e.error.raw_os_error())
        };
        let eio = || io::Error::from_raw_os_error(libc::EIO);
        for step in Step::ALL {
            assert_eq!(failing(step, eio()), (step, Some(libc::EIO)));
        }
        let none = io::ErrorKind::Other.into();
        assert_eq!(failing(Step::Owner, none), (Step::Owner, None));
        let stuck = || {
            std::thread::sleep(Duration::from_secs(60));
            Ok(())
        };
        let e = apart(Duration::from_millis(50), stuck).unwrap_err();
        assert_eq!(
            (e.step, e.error.kind()),
            (Step::Apart, io::ErrorKind::TimedOut)
        );
        assert!(from.elapsed() < Duration::from_secs(20));
    }

    /// The hang-up's own ioctl, on a pseudo-terminal: without root the kernel refuses it,
    /// so what is seen here is that it is asked for and that a refusal is an error.
    #[test]
    fn a_refused_hang_up_is_an_error() {
        if unistd::geteuid().is_root() {
            eprintln!("skipped: not as root");
            return;
        }
        let ptmx = File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open("/dev/ptmx")
            .unwrap();
        let e = number(&ptmx, TIOCVHANGUP, 0).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EPERM));
        assert_eq!(TIOCVHANGUP, libc::TIOCVHANGUP);
    }

    #[test]
    fn the_front_terminal() {
        assert_eq!(parse_front("tty7\n"), Some(7));
        assert_eq!(parse_front("tty12"), Some(12));
        for no in ["", "tty", "ttyS0\n", "7\n", "tty999\n"] {
            assert_eq!(parse_front(no), None, "{no:?}");
        }
    }

    /// A session that is closing keeps its terminal for as long as logind keeps it.
    #[test]
    fn terminals_of_logins() {
        let dir = std::env::temp_dir().join(format!("sash-dm-logins-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(of_logins(&dir).is_err(), "not known is not free");
        fs::create_dir_all(&dir).unwrap();
        for (id, text) in [
            ("1", "UID=1000\nSTATE=active\nVTNR=2\n"),
            ("2", "UID=1000\nSTATE=closing\nVTNR=7\n"),
            ("3", "UID=1000\nREMOTE=1\n"),
            ("4", "VTNR=99999\n"),
            ("6", "UID=1000\nSTATE=closing\nVTNR=40\n"),
            ("5", "VTNR=x\n"),
        ] {
            fs::write(dir.join(id), text).unwrap();
        }
        let logins = of_logins(&dir).unwrap();
        assert_eq!(logins, 1 << 2 | 1 << 7 | 1 << 40);
        assert_eq!(candidates(1, logins).next(), Some(8));
        // logind let go of it: free again.
        fs::remove_file(dir.join("2")).unwrap();
        assert_eq!(candidates(1, of_logins(&dir).unwrap()).next(), Some(7));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// systemd 257 (Debian 13) has a pipe beside each session's file, held open by the
    /// whole session: looking at it never waits. Nor does anything else odd there.
    #[test]
    fn logins_with_a_pipe() {
        use nix::sys::stat::Mode;
        let dir = std::env::temp_dir().join(format!("sash-dm-pipes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("1"), "VTNR=7\n").unwrap();
        let pipe = dir.join("1.ref");
        unistd::mkfifo(&pipe, Mode::S_IRWXU).unwrap();
        // One end each, as logind and the session have them.
        let _held = File::options().read(true).write(true).open(&pipe).unwrap();
        std::os::unix::fs::symlink(&pipe, dir.join("2")).unwrap();
        std::os::unix::fs::symlink(dir.join("1"), dir.join("3")).unwrap();
        fs::create_dir(dir.join("4")).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let there = dir.clone();
        std::thread::spawn(move || tell.send(of_logins(&there)));
        let logins = told
            .recv_timeout(Duration::from_secs(20))
            .expect("it waits for the pipe");
        assert_eq!(logins.unwrap(), 1 << 7);
        assert_eq!(read_login(&pipe).unwrap(), None);
        // Too long to be logind's: not known is not free.
        fs::write(dir.join("5"), "VTNR=8\n".repeat(20_000)).unwrap();
        assert!(of_logins(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// linux/vt.h: vt_mode is two chars and three shorts.
    #[test]
    fn layouts() {
        assert_eq!(size_of::<VtMode>(), 8);
        assert_eq!(
            (
                offset_of!(VtMode, mode),
                offset_of!(VtMode, waitv),
                offset_of!(VtMode, relsig),
                offset_of!(VtMode, acqsig),
                offset_of!(VtMode, frsig)
            ),
            (0, 1, 2, 4, 6)
        );
    }
}
