// SPDX-License-Identifier: Apache-2.0

//! The work that touches the disk, off the window's thread (docs/design.md, "FILES":
//! a slow folder never blocks the window): reading a folder (with each entry's type
//! and, for folders, how many entries they hold), Recent, the drives' usage, and
//! thumbnails (a second thread, so pictures never hold up a listing). Replies wake the
//! window through sash-ui's waker. Names and paths are never logged.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
};

use crate::{
    listing::{self, Entry, Kind, Listing},
    mime::{self, Mime},
    places::{self, Usage},
};

/// Folders whose entries are counted per listing, at most (the first ones in the
/// folder's order); each count stops at COUNT_CAP.
pub const COUNTED_FOLDERS: usize = 1000;
pub const COUNT_CAP: usize = 9999;
/// Thumbnails are made only of files up to this size (docs/design.md, "FILES").
pub const THUMB_MAX_FILE: u64 = 32 * 1024 * 1024;
/// Recent lists this many files.
pub const RECENT: usize = 89;

/// Wake tags the window listens for.
pub const LIST_WAKE: u64 = 1;
pub const THUMB_WAKE: u64 = 2;

/// An entry with what the window shows about it.
#[derive(Clone)]
pub struct Item {
    pub entry: Entry,
    /// Where it is (the folder's path joined with the name; Recent's own paths).
    pub path: PathBuf,
    pub mime: String,
    /// A folder's entry count (None: not counted or not readable), capped.
    pub count: Option<usize>,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Item")
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

/// What the window asks for.
pub enum Request {
    /// List a folder; `generation` comes back with the reply (an older one is dropped).
    Folder {
        generation: u64,
        dir: PathBuf,
    },
    Recent {
        generation: u64,
    },
    Usage {
        path: PathBuf,
    },
}

pub enum Reply {
    Listed {
        generation: u64,
        items: Vec<Item>,
        truncated: bool,
        failed: bool,
    },
    Usage {
        path: PathBuf,
        usage: Option<Usage>,
    },
}

/// A thumbnail asked for: the file and the size in device pixels.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ThumbKey {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

pub struct Thumb {
    pub key: ThumbKey,
    /// Premultiplied RGBA (None: not a picture that could be read).
    pub pixels: Option<Vec<u8>>,
    /// The picture's own size, from its header (the details pane's Dimensions).
    pub dimensions: Option<(u32, u32)>,
}

pub struct Io {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    thumb_requests: Sender<ThumbKey>,
    thumbs: Receiver<Thumb>,
}

impl Io {
    /// Starts both threads; `wake(tag)` is called after each reply.
    pub fn start(wake: impl Fn(u64) + Send + Clone + 'static) -> Self {
        let (requests, worker_requests) = channel::<Request>();
        let (worker_replies, replies) = channel::<Reply>();
        let w = wake.clone();
        std::thread::Builder::new()
            .name("files-io".into())
            .spawn(move || {
                let mime = Mime::system();
                while let Ok(first) = worker_requests.recv() {
                    // Every usage request is served; of the listings only the newest.
                    let mut batch = vec![first];
                    batch.extend(worker_requests.try_iter());
                    let newest = batch
                        .iter()
                        .rposition(|r| !matches!(r, Request::Usage { .. }));
                    for (i, request) in batch.into_iter().enumerate() {
                        if (matches!(request, Request::Usage { .. }) || Some(i) == newest)
                            && worker_replies.send(serve(&mime, request)).is_err()
                        {
                            return;
                        }
                    }
                    w(LIST_WAKE);
                }
            })
            .expect("the files-io thread");
        let (thumb_requests, worker_thumbs) = channel::<ThumbKey>();
        let (worker_done, thumbs) = channel::<Thumb>();
        std::thread::Builder::new()
            .name("files-thumbs".into())
            .spawn(move || {
                while let Ok(key) = worker_thumbs.recv() {
                    let thumb = make_thumbnail(key);
                    if worker_done.send(thumb).is_err() {
                        return;
                    }
                    wake(THUMB_WAKE);
                }
            })
            .expect("the files-thumbs thread");
        Self {
            requests,
            replies,
            thumb_requests,
            thumbs,
        }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    pub fn thumb(&self, key: ThumbKey) {
        let _ = self.thumb_requests.send(key);
    }

    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }

    pub fn thumbs(&self) -> Vec<Thumb> {
        self.thumbs.try_iter().collect()
    }
}

/// Does one request (also called by tests, without the threads).
pub fn serve(mime: &Mime, request: Request) -> Reply {
    match request {
        Request::Folder { generation, dir } => {
            let l = listing::read(&dir, listing::MAX_ENTRIES);
            let Listing {
                entries,
                truncated,
                failed,
            } = l;
            let mut counted = 0;
            let items = entries
                .into_iter()
                .map(|entry| {
                    let path = listing::child(&dir, &entry.name);
                    item(mime, entry, path, &mut counted)
                })
                .collect();
            Reply::Listed {
                generation,
                items,
                truncated,
                failed,
            }
        }
        Request::Recent { generation } => {
            let files = sash_ui::recent_files::path()
                .map(|p| sash_ui::recent_files::load_newest(&p, RECENT))
                .unwrap_or_default();
            let mut counted = 0;
            let items = files
                .into_iter()
                .filter_map(|f| {
                    let name: OsString = f.path.file_name()?.to_owned();
                    let entry = listing::entry(&f.path, name);
                    Some(item(mime, entry, f.path, &mut counted))
                })
                .collect();
            Reply::Listed {
                generation,
                items,
                truncated: false,
                failed: false,
            }
        }
        Request::Usage { path } => Reply::Usage {
            usage: places::usage(&path),
            path,
        },
    }
}

fn item(mime: &Mime, entry: Entry, path: PathBuf, counted: &mut usize) -> Item {
    let (kind, count) = match entry.kind {
        Kind::Folder => {
            let count = (*counted < COUNTED_FOLDERS).then(|| count(&path)).flatten();
            *counted += 1;
            (mime::FOLDER.to_owned(), count)
        }
        Kind::File => (
            mime.of_name(&String::from_utf8_lossy(entry.name.as_bytes()))
                .to_owned(),
            None,
        ),
        Kind::Other => (mime::UNKNOWN.to_owned(), None),
    };
    Item {
        entry,
        path,
        mime: kind,
        count,
    }
}

/// How many entries a folder shows (hidden ones not counted), stopping at COUNT_CAP.
fn count(dir: &Path) -> Option<usize> {
    let iter = std::fs::read_dir(dir).ok()?;
    Some(
        iter.filter_map(Result::ok)
            .filter(|e| !listing::hidden(&e.file_name()))
            .take(COUNT_CAP + 1)
            .count(),
    )
}

/// Whether a type gets a thumbnail (the wallpaper loader's formats).
pub fn has_thumbnail(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/svg+xml")
}

/// Makes one thumbnail (the thumbnail thread; tests call it directly).
pub fn make_thumbnail(key: ThumbKey) -> Thumb {
    let small =
        std::fs::metadata(&key.path).is_ok_and(|m| m.is_file() && m.len() <= THUMB_MAX_FILE);
    let lower = key.path.to_string_lossy().to_ascii_lowercase();
    let picture = small && sash_ui::wallpaper::is_picture(&lower);
    let pixels = picture
        .then(|| sash_ui::wallpaper::load(&key.path, (key.width, key.height)).ok())
        .flatten();
    let dimensions = if small { dimensions(&key.path) } else { None };
    Thumb {
        key,
        pixels,
        dimensions,
    }
}

/// A PNG's or JPEG's size from its header (the first 256 KiB at most).
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    dimensions_of(&head)
}

pub fn dimensions_of(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() >= 24 && head.starts_with(b"\x89PNG\r\n\x1a\n") && &head[12..16] == b"IHDR" {
        let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if head.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 4 <= head.len() {
            if head[i] != 0xFF {
                return None;
            }
            let marker = head[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            let len = usize::from(u16::from_be_bytes([head[i + 2], head[i + 3]]));
            let sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
            if sof && i + 9 <= head.len() {
                let h = u32::from(u16::from_be_bytes([head[i + 5], head[i + 6]]));
                let w = u32::from(u16::from_be_bytes([head[i + 7], head[i + 8]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            if len < 2 {
                return None;
            }
            i += 2 + len;
        }
    }
    None
}

/// A thumbnail as a picture source for the toolkit (drawn at the size it was made).
pub struct ThumbPicture(pub Rc<Vec<u8>>, pub (u32, u32));

impl sash_ui::tree::PictureSource for ThumbPicture {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        ((width, height) == self.1).then(|| self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_jpeg_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&2480u32.to_be_bytes());
        png.extend_from_slice(&3508u32.to_be_bytes());
        assert_eq!(dimensions_of(&png), Some((2480, 3508)));
        // SOI, an APP0 segment, then SOF0 (height 600, width 800).
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02,
            0x58, 0x03, 0x20,
        ];
        assert_eq!(dimensions_of(&jpeg), Some((800, 600)));
        assert_eq!(dimensions_of(b""), None);
        assert_eq!(dimensions_of(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00]), None);
        assert_eq!(
            dimensions_of(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 1, 2]),
            None
        );
        assert_eq!(dimensions_of(&png[..20]), None);
    }

    #[test]
    fn a_folder_with_counts_and_types() {
        let dir = std::env::temp_dir().join(format!("sash-files-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        for i in 0..3 {
            std::fs::write(dir.join(format!("Sub/{i}.txt")), b"").unwrap();
        }
        std::fs::write(dir.join("Sub/.hidden"), b"").unwrap();
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        let reply = serve(
            &Mime::default(),
            Request::Folder {
                generation: 7,
                dir: dir.clone(),
            },
        );
        let Reply::Listed {
            generation, items, ..
        } = reply
        else {
            panic!("a listing");
        };
        assert_eq!(generation, 7);
        let sub = items.iter().find(|i| i.entry.kind == Kind::Folder).unwrap();
        assert_eq!(sub.count, Some(3));
        assert_eq!(sub.mime, mime::FOLDER);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
