// SPDX-License-Identifier: Apache-2.0

//! The virtual terminal the login screen and the session run on (ioctl_console(2),
//! ioctl_vt(2)). The device is opened anew for every step: a hang-up in between (logind
//! hangs up a terminal it gives back, a text login's getty does too) leaves every
//! descriptor from before it useless.
//!
//! It is nobody's controlling terminal: not this process's (O_NOCTTY), nor the session's
//! (system.rs, `spawn`).

use std::{
    fs::File,
    io::{self, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    time::Duration,
};

use nix::sys::termios::{self, FlushArg, LocalFlags, SetArg};

// linux/kd.h, linux/vt.h.
const KDSETMODE: libc::Ioctl = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KDSKBMODE: libc::Ioctl = 0x4B45;
const K_UNICODE: libc::c_int = 3;
const VT_SETMODE: libc::Ioctl = 0x5602;
const VT_GETSTATE: libc::Ioctl = 0x5603;
const VT_ACTIVATE: libc::Ioctl = 0x5606;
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

/// struct vt_stat.
#[repr(C)]
#[derive(Default)]
struct VtStat {
    active: libc::c_ushort,
    signal: libc::c_ushort,
    state: libc::c_ushort,
}

/// Clear the screen and its scrollback, and hide the cursor.
const BLANK: &[u8] = b"\x1b[H\x1b[2J\x1b[3J\x1b[?25l";
/// Reset the terminal.
const RESET: &[u8] = b"\x1bc";

pub fn path(vt: u8) -> String {
    format!("/dev/tty{vt}")
}

fn open(vt: u8) -> io::Result<File> {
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

/// The terminal in front.
fn front(file: &File) -> io::Result<u8> {
    let mut stat = VtStat::default();
    // SAFETY: VT_GETSTATE fills a struct vt_stat, which `stat` is.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), VT_GETSTATE, &raw mut stat) };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stat.active as u8)
}

/// Whether `vt` is in front. A terminal that cannot be asked counts as in front: starting
/// on it fails soon, and enough failures end sash-dm, while waiting would last for ever.
pub fn is_front(vt: u8) -> bool {
    open(vt).and_then(|f| front(&f)).map_or(true, |n| n == vt)
}

/// Brings `vt` to the front, waiting at most two seconds: what holds the other terminal
/// may refuse to let go (VT_WAITACTIVE would then wait for ever).
pub fn activate(vt: u8) -> io::Result<()> {
    let file = open(vt)?;
    if front(&file)? == vt {
        return Ok(());
    }
    number(&file, VT_ACTIVATE, vt.into())?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(20));
        if front(&file)? == vt {
            return Ok(());
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

/// Makes `vt` black with no cursor, showing nothing typed, and drops what was typed: a
/// password typed between two screens is neither shown nor left for the next reader.
pub fn blank(vt: u8) -> io::Result<()> {
    let mut file = open(vt)?;
    let mut t = termios::tcgetattr(&file)?;
    t.local_flags
        .remove(LocalFlags::ECHO | LocalFlags::ECHONL | LocalFlags::ICANON | LocalFlags::ISIG);
    termios::tcsetattr(&file, SetArg::TCSANOW, &t)?;
    termios::tcflush(&file, FlushArg::TCIFLUSH)?;
    file.write_all(BLANK)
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

    /// linux/vt.h: vt_mode is two chars and three shorts, vt_stat three unsigned shorts.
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
        assert_eq!(size_of::<VtStat>(), 6);
        assert_eq!(
            (
                offset_of!(VtStat, active),
                offset_of!(VtStat, signal),
                offset_of!(VtStat, state)
            ),
            (0, 2, 4)
        );
    }
}
