// SPDX-License-Identifier: Apache-2.0

//! The drives the file dialog shows (owner, 2026-12-17: mounted drives only, no
//! UDisks2 in the dialog role): read from the kernel's mount table (/proc/self/mounts),
//! never mounted or ejected here.
//!
//! Shown (PROPOSAL, owner): mount points one level under /media, /media/<user>,
//! /run/media/<user> and /mnt (where udisks, the desktop and the user put removable
//! and extra drives); the system's own mounts (/, /boot, /proc, /run, ...) are not drives
//! ("System" is the root). The table is read with caps; mount points are the user's
//! data: never logged.

use std::{
    io::Read,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

/// The mount table read at most (bytes).
pub const MAX_TABLE: u64 = 256 * 1024;
/// Drives shown at most (as Files' sidebar).
pub const MAX_DRIVES: usize = crate::drives::DRIVES;
/// The kernel's table.
pub const TABLE: &str = "/proc/self/mounts";

/// A mounted drive: where it is (shown by the mount point's last part).
#[derive(Clone, PartialEq, Eq)]
pub struct Mounted {
    pub path: PathBuf,
}

impl std::fmt::Debug for Mounted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mounted")
    }
}

/// The drives in the table at `table` (none when it cannot be read or is too large).
pub fn read(table: &Path) -> Vec<Mounted> {
    let Ok(file) = std::fs::File::open(table) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file.take(MAX_TABLE + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_TABLE {
        return Vec::new();
    }
    parse(&bytes)
}

/// The drives in a mount table's text (`device mount-point type options 0 0` per line,
/// spaces and the like in the mount point as `\040` octal escapes).
pub fn parse(bytes: &[u8]) -> Vec<Mounted> {
    let mut out: Vec<Mounted> = Vec::new();
    for line in bytes.split(|&b| b == b'\n') {
        let mut fields = line.split(|&b| b == b' ');
        let (Some(_device), Some(point)) = (fields.next(), fields.next()) else {
            continue;
        };
        let Some(point) = unescape(point) else {
            continue;
        };
        if point.len() > crate::drives::MOUNT_POINT_BYTES {
            continue;
        }
        let path = PathBuf::from(std::ffi::OsString::from_vec(point));
        if !is_drive(&path) || out.iter().any(|m| m.path == path) {
            continue;
        }
        out.push(Mounted { path });
        if out.len() == MAX_DRIVES {
            break;
        }
    }
    out
}

/// `\ooo` escapes undone; a broken escape or a NUL: None.
fn unescape(field: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        if field[i] == b'\\' {
            let digits = field.get(i + 1..i + 4)?;
            if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
                return None;
            }
            let v = digits
                .iter()
                .fold(0u32, |acc, d| acc * 8 + u32::from(d - b'0'));
            out.push(u8::try_from(v).ok()?);
            i += 4;
        } else {
            out.push(field[i]);
            i += 1;
        }
    }
    (!out.contains(&0)).then_some(out)
}

/// Whether a mount point is a drive the dialog shows: one level under /mnt or /media, or
/// under /media/<user> or /run/media/<user>.
fn is_drive(path: &Path) -> bool {
    use std::path::Component;
    let parts: Vec<&std::ffi::OsStr> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            _ => None,
        })
        .collect();
    if !path.is_absolute() || parts.len() != path.components().count() - 1 {
        return false; // "." or ".." in it
    }
    let at = |i: usize| parts.get(i).map(|s| s.as_encoded_bytes());
    match (at(0), parts.len()) {
        (Some(b"mnt"), 2) => true,
        (Some(b"media"), 2 | 3) => true,
        (Some(b"run"), 4) => at(1) == Some(b"media"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_from_a_table() {
        let table = b"/dev/nvme0n1p2 / ext4 rw 0 0\n\
            proc /proc proc rw 0 0\n\
            /dev/nvme0n1p1 /boot vfat rw 0 0\n\
            /dev/sdb1 /run/media/someone/USB\\040stick vfat rw 0 0\n\
            /dev/sdc1 /media/someone/Backup ext4 rw 0 0\n\
            /dev/sdd1 /mnt/data xfs rw 0 0\n\
            /dev/sde1 /mnt/data/deeper xfs rw 0 0\n\
            tmpfs /run/user/1000 tmpfs rw 0 0\n\
            /dev/sdf1 /run/media/someone/odd\\000name vfat rw 0 0\n\
            /dev/sdg1 /run/media/someone/bad\\9 vfat rw 0 0\n\
            /dev/sdb1 /run/media/someone/USB\\040stick vfat rw 0 0\n\
            short\n";
        let got: Vec<PathBuf> = parse(table).into_iter().map(|m| m.path).collect();
        assert_eq!(
            got,
            vec![
                PathBuf::from("/run/media/someone/USB stick"),
                PathBuf::from("/media/someone/Backup"),
                PathBuf::from("/mnt/data"),
            ]
        );
    }

    #[test]
    fn capped_and_never_panics() {
        let mut table = Vec::new();
        for i in 0..100 {
            table.extend_from_slice(format!("/dev/x{i} /mnt/d{i} ext4 rw 0 0\n").as_bytes());
        }
        assert_eq!(parse(&table).len(), MAX_DRIVES);
        for junk in [
            &b"\\"[..],
            b"a \\",
            b"a \\77",
            b"a \\777",
            b"\xff\xfe /mnt/\xff x",
        ] {
            let _ = parse(junk);
        }
        assert!(read(Path::new("/nonexistent/sash/mounts")).is_empty());
    }
}
