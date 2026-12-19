// SPDX-License-Identifier: Apache-2.0

//! Your picture as AccountsService says, through a stand-in on a private bus (never the
//! owner's buses), with pictures in a scratch folder.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use zbus::{object_server::SignalEmitter, zvariant::OwnedObjectPath};

use super::*;
use crate::test_bus::PrivateBus;

const USER_PATH: &str = "/org/freedesktop/Accounts/User1000";

struct Manager;

#[zbus::interface(name = "org.freedesktop.Accounts")]
impl Manager {
    #[zbus(name = "FindUserById")]
    fn find_user_by_id(&self, id: i64) -> zbus::fdo::Result<OwnedObjectPath> {
        if id == 1000 {
            Ok(OwnedObjectPath::try_from(USER_PATH).unwrap())
        } else {
            Err(zbus::fdo::Error::Failed("no such user".into()))
        }
    }
}

/// One person (uid 1000, "alex"), AccountsService's way with pictures: a picture set
/// is copied to `<dir>/icons/alex` (always the same path), an empty name deletes the
/// copy; each change sends `Changed` (not PropertiesChanged).
struct UserObject {
    icons: PathBuf,
    icon: String,
    sent: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.freedesktop.Accounts.User")]
impl UserObject {
    #[zbus(name = "SetIconFile")]
    async fn set_icon_file(
        &mut self,
        filename: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        self.sent.lock().unwrap().push(filename.clone());
        let copy = self.icons.join("alex");
        if filename.is_empty() {
            let _ = std::fs::remove_file(&copy);
            self.icon = String::new();
        } else {
            std::fs::copy(&filename, &copy)
                .map_err(|_| zbus::fdo::Error::Failed("not copied".into()))?;
            self.icon = copy.to_string_lossy().into_owned();
        }
        Self::changed(&emitter)
            .await
            .map_err(|_| zbus::fdo::Error::Failed("not sent".into()))
    }

    #[zbus(property, name = "IconFile")]
    fn icon_file(&self) -> String {
        self.icon.clone()
    }

    #[zbus(property, name = "Uid")]
    fn uid(&self) -> u64 {
        1000
    }

    #[zbus(property, name = "UserName")]
    fn user_name(&self) -> String {
        "alex".into()
    }

    #[zbus(property, name = "RealName")]
    fn real_name(&self) -> String {
        "Alex Doe".into()
    }

    #[zbus(property, name = "AccountType")]
    fn account_type(&self) -> i32 {
        0
    }

    #[zbus(property, name = "SystemAccount")]
    fn system_account(&self) -> bool {
        false
    }

    #[zbus(signal, name = "Changed")]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// The stand-in service and its scratch folder (removed when dropped).
pub(crate) struct StandIn {
    pub dir: PathBuf,
    sent: Arc<Mutex<Vec<String>>>,
    _server: zbus::blocking::Connection,
}

impl StandIn {
    /// Serves the stand-in on `bus`, its pictures under a new scratch folder.
    pub(crate) fn serve(bus: &PrivateBus, tag: &str) -> Self {
        Self::serve_with(bus, scratch(tag), String::new())
    }

    fn serve_with(bus: &PrivateBus, dir: PathBuf, icon: String) -> Self {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let user = UserObject {
            icons: dir.join("icons"),
            icon,
            sent: sent.clone(),
        };
        let server = bus
            .builder()
            .name(ACCOUNTS)
            .unwrap()
            .serve_at(ACCOUNTS_PATH, Manager)
            .unwrap()
            .serve_at(USER_PATH, user)
            .unwrap()
            .build()
            .unwrap();
        Self {
            dir,
            sent,
            _server: server,
        }
    }

    /// Where the service keeps its copy of the picture.
    pub(crate) fn copy(&self) -> PathBuf {
        self.dir.join("icons/alex")
    }

    /// Every name SetIconFile got.
    pub(crate) fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sash-picture-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("icons")).unwrap();
    dir
}

/// A 16 px PNG of one colour in `dir`.
pub(crate) fn png(dir: &Path, name: &str, rgb: [u8; 3]) -> PathBuf {
    let pixels: Vec<u8> = (0..16 * 16)
        .flat_map(|_| [rgb[0], rgb[1], rgb[2], 255])
        .collect();
    let path = dir.join(name);
    std::fs::write(
        &path,
        sash_ui::wallpaper::encode_png(&pixels, (16, 16)).unwrap(),
    )
    .unwrap();
    path
}

/// The next picture the worker publishes (within 5 s).
fn next(picture: &AccountPicture) -> Option<Arc<Art>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(p) = picture.take() {
            return p;
        }
        assert!(Instant::now() < deadline, "a picture came");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The colour in the middle of a picture.
fn middle(art: &Art) -> [u8; 3] {
    let i = ((art.side / 2 * art.side + art.side / 2) * 4) as usize;
    [art.rgba[i], art.rgba[i + 1], art.rgba[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 8)
}

/// Set in Settings, the picture reaches the shell; set again (the same path, new
/// contents) the new one does; cleared, the default avatar comes back. The UI loop is
/// woken for each.
#[test]
fn your_picture_follows_accounts_service() {
    use crate::system::accounts::{Accounts, AccountsService, Changed};
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let stand_in = StandIn::serve(&bus, "follows");
    let picture = AccountPicture::serve(bus.builder(), 1000, stand_in.dir.join("icons"));
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = woken.clone();
    picture.set_wake(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    // No picture yet: nothing to say.
    std::thread::sleep(Duration::from_millis(200));
    assert!(picture.take().is_none(), "the default stays");
    let mut settings = AccountsService::with_connection(bus.connect());
    let red = png(&stand_in.dir, "red.png", [220, 20, 20]);
    assert_eq!(settings.set_picture(1000, &red), Changed::Done);
    let art = next(&picture).expect("a picture");
    assert!(near(middle(&art), [220, 20, 20]), "{:?}", middle(&art));
    let blue = png(&stand_in.dir, "blue.png", [20, 40, 220]);
    assert_eq!(settings.set_picture(1000, &blue), Changed::Done);
    let art = next(&picture).expect("the new picture");
    assert!(near(middle(&art), [20, 40, 220]), "{:?}", middle(&art));
    assert_eq!(settings.clear_picture(1000), Changed::Done);
    assert!(next(&picture).is_none(), "back to the default");
    assert!(woken.load(Ordering::Relaxed) >= 3, "woken for each");
}

/// A check (the launcher opens, the screen locks) finds a picture file that changed
/// with no signal; one that did not change is not published again.
#[test]
fn a_check_finds_a_changed_file() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let dir = scratch("check");
    let copy = dir.join("icons/alex");
    let green = png(&dir, "green.png", [20, 200, 60]);
    std::fs::copy(&green, &copy).unwrap();
    let stand_in = StandIn::serve_with(&bus, dir, copy.to_string_lossy().into_owned());
    let picture = AccountPicture::serve(bus.builder(), 1000, stand_in.dir.join("icons"));
    let art = next(&picture).expect("the picture at start");
    assert!(near(middle(&art), [20, 200, 60]));
    picture.check();
    std::thread::sleep(Duration::from_millis(200));
    assert!(picture.take().is_none(), "unchanged: nothing new");
    // Replaced behind the service's back (a new file), then a check.
    let yellow = png(&stand_in.dir, "yellow.png", [230, 210, 20]);
    std::fs::remove_file(&copy).unwrap();
    std::fs::copy(&yellow, &copy).unwrap();
    picture.check();
    let art = next(&picture).expect("the changed picture");
    assert!(near(middle(&art), [230, 210, 20]));
    // Gone: the default.
    std::fs::remove_file(&copy).unwrap();
    picture.check();
    assert!(next(&picture).is_none(), "a missing file is the default");
}

/// Pictures outside the service's folder, too large or not pictures are the default;
/// AccountsService arriving late on the bus is heard.
#[test]
fn only_the_services_own_pictures() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let dir = scratch("own");
    let outside = png(&dir, "outside.png", [200, 0, 200]);
    // No service yet: nothing, and the worker waits.
    let picture = AccountPicture::serve(bus.builder(), 1000, dir.join("icons"));
    std::thread::sleep(Duration::from_millis(200));
    assert!(picture.take().is_none());
    // The service comes, naming a picture outside its folder: still the default.
    let stand_in = StandIn::serve_with(&bus, dir, outside.to_string_lossy().into_owned());
    std::thread::sleep(Duration::from_millis(300));
    assert!(picture.take().is_none(), "outside the folder");
    let copy = stand_in.copy();
    std::fs::write(&copy, b"not a picture").unwrap();
    assert!(crate::greeter::data::picture_in(&copy, &stand_in.dir.join("icons")).is_none());
    std::fs::write(
        &copy,
        vec![0u8; crate::greeter::data::MAX_PICTURE as usize + 1],
    )
    .unwrap();
    assert!(
        crate::greeter::data::picture_bytes(&copy, &stand_in.dir.join("icons")).is_none(),
        "too large"
    );
    let link = stand_in.dir.join("icons/../outside.png");
    assert!(
        crate::greeter::data::picture_bytes(&link, &stand_in.dir.join("icons")).is_none(),
        "no .."
    );
}

/// With no bus, a feed plays the picture and counts the checks (the shell's tests).
#[test]
fn the_feed_for_tests() {
    let (picture, feed) = AccountPicture::for_tests();
    assert!(picture.take().is_none());
    feed.set(Some(Arc::new(Art {
        rgba: vec![255; 4],
        side: 1,
    })));
    assert!(matches!(picture.take(), Some(Some(_))));
    picture.check();
    picture.check();
    assert_eq!(feed.checks(), 2);
    feed.set(None);
    assert!(matches!(picture.take(), Some(None)));
}
