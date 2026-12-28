// SPDX-License-Identifier: Apache-2.0

//! What the launcher's search finds in Settings (design 78): Settings' pages and what is
//! on them, by name. A list of its own: sash-settings depends on this crate, so its pages
//! cannot be read from here; a test in sash-settings keeps the two the same.

use sash_ui::icon::Symbol;

/// A page of Settings: its name for `settings.page`, its title, its glyph, and the
/// words (besides the title) it is found by.
pub struct Page {
    pub key: &'static str,
    pub title: &'static str,
    pub glyph: Symbol,
    pub words: &'static str,
    /// What is on it: its name there, and the words it is found by.
    pub options: &'static [(&'static str, &'static str)],
}

const fn page(
    key: &'static str,
    title: &'static str,
    glyph: Symbol,
    words: &'static str,
    options: &'static [(&'static str, &'static str)],
) -> Page {
    Page {
        key,
        title,
        glyph,
        words,
        options,
    }
}

pub const PAGES: &[Page] = &[
    page(
        "network",
        "Network",
        Symbol::Wifi,
        "wifi wireless internet password wired ethernet cable vpn",
        &[
            ("Wi-Fi", "wireless internet network password join"),
            ("Join a hidden network", "wifi ssid name"),
            ("Ethernet", "wired cable lan"),
            ("Add a VPN", "wireguard openvpn tunnel import"),
            ("Hotspot", "share tether access point"),
            ("Proxy", "http socks"),
        ],
    ),
    page(
        "bluetooth",
        "Bluetooth",
        Symbol::Bluetooth,
        "devices headphones mouse keyboard phone pair battery",
        &[
            ("Bluetooth", "devices on off"),
            ("My devices", "paired headphones mouse keyboard battery"),
            (
                "Search for devices",
                "pair add nearby headphones mouse keyboard",
            ),
            ("Receive files from paired devices", "obex send transfer"),
        ],
    ),
    page(
        "displays",
        "Displays",
        Symbol::Desktop,
        "monitors resolution refresh rate hz scale screen night light warm blue identify brightness",
        &[
            ("Resolution", "size monitor screen"),
            ("Refresh rate", "hz monitor screen"),
            ("Scale", "zoom dpi hidpi bigger"),
            ("Orientation", "rotate portrait landscape"),
            ("Brightness", "dim bright backlight monitor ddc"),
            ("Variable refresh rate", "vrr freesync gsync adaptive"),
            ("Night light", "warm blue evening"),
            ("Warmth", "night light warm"),
        ],
    ),
    page(
        "power",
        "Power",
        Symbol::Power,
        "screen off blank idle lock sleep suspend timeout minutes",
        &[
            ("Turn the screen off after", "blank idle display"),
            ("Lock after", "idle password"),
            ("Sleep after", "suspend idle"),
        ],
    ),
    page(
        "sound",
        "Sound",
        Symbol::Volume,
        "volume microphone speakers headphones apps",
        &[
            ("Play sound through", "output device speakers headphones"),
            ("Volume", "output speakers headphones loud"),
            ("Record with", "input device microphone"),
            ("Input volume", "microphone loud"),
            ("Mute", "silent quiet"),
            ("Apps", "app volume per-app"),
        ],
    ),
    page(
        "appearance",
        "Appearance",
        Symbol::Palette,
        "theme dark light accent colour glass blur icon font wallpaper",
        &[
            ("Theme", "dark light automatic appearance"),
            ("Accent colour", "color highlight"),
            ("Glass effect", "blur transparent frosted"),
            ("Blur strength", "glass frosted"),
            ("Transparency", "glass see-through"),
            ("Icon theme", "icons"),
            ("Interface font", "text size type"),
            ("Wallpaper", "background picture choose add"),
        ],
    ),
    page(
        "lock-screen",
        "Lock screen",
        Symbol::Lock,
        "lock screen widgets music preset wallpaper",
        &[
            ("Use", "lock picture wallpaper colour folder"),
            ("Position", "lock clock place"),
            ("Show the date", "lock date"),
            ("Notifications", "lock count hide"),
            ("Widgets", "lock music calendar world clock"),
        ],
    ),
    page(
        "desktop",
        "Desktop and dock",
        Symbol::DockGlyph,
        "dock windows tiling floating focus dim animations launcher workspaces desktop",
        &[
            ("Dock position", "bottom left right"),
            ("Icon size", "dock big small medium large"),
            (
                "Hide the dock until the pointer reaches the edge",
                "autohide auto-hide",
            ),
            ("Show the tray", "status icons background"),
            (
                "Default layout",
                "tiled floating tiling new windows workspaces",
            ),
            ("Focus follows the pointer", "mouse sloppy"),
            ("Dim inactive windows", "shade"),
            ("Animations", "motion effects"),
            ("Open the launcher with", "key super shortcut"),
            ("Workspaces", "virtual desktops"),
            ("Icons on the desktop", "desktop items files folders"),
        ],
    ),
    page(
        "notifications",
        "Notifications",
        Symbol::Notifications,
        "do not disturb banners toasts",
        &[
            ("Do not disturb", "quiet silence banners toasts"),
            ("On the lock screen", "notifications locked count"),
            ("Where they appear", "toasts banners position"),
            ("How long they stay", "toasts banners time"),
            ("Apps", "notifications per app rule"),
        ],
    ),
    page(
        "apps",
        "Apps",
        Symbol::AppsPage,
        "default browser email startup autostart login installed uninstall flatpak",
        &[
            ("Web links", "browser default"),
            ("Mail", "email default"),
            ("Installed", "uninstall remove flatpak size"),
            ("Apps that start by themselves", "startup autostart login"),
        ],
    ),
    page(
        "users",
        "Users",
        Symbol::Users,
        "account people person picture avatar name login",
        &[
            ("Full name", "real name account"),
            ("Change picture", "avatar photo account"),
            ("Reset picture", "avatar photo default initials remove"),
            ("Other people", "users accounts add remove"),
        ],
    ),
    page(
        "privacy",
        "Privacy and security",
        Symbol::Privacy,
        "recent files history clear lock permissions location camera microphone encryption firewall software ratings reviews screenshots online network media album covers",
        &[
            ("Lock after", "screen lock idle"),
            ("Location", "gps permission"),
            ("Camera", "webcam permission"),
            ("Microphone", "mic permission record"),
            ("Screen recording", "capture share"),
            ("Disk encryption", "luks"),
            (
                "Firewall",
                "network protection block connections ports ufw firewalld ssh",
            ),
            ("Remember recently opened files", "recent history"),
            ("Recent files", "history clear"),
        ],
    ),
    page(
        "keyboard",
        "Keyboard and mouse",
        Symbol::Keyboard,
        "layout repeat pointer touchpad scrolling scroll speed smooth wheel cursor tap shortcuts keybinds mouse",
        &[
            ("Layouts", "keyboard layout language"),
            ("Delay before a held key repeats", "repeat delay"),
            ("Repeat speed", "repeat rate held key"),
            ("Shortcuts", "keybinds keyboard shortcuts"),
            ("Pointer speed", "mouse touchpad"),
            ("Mouse acceleration", "flat raw pointer games precision"),
            ("Smooth scrolling", "scroll wheel glide jump touchpad"),
            ("Scroll the way the content moves", "natural scrolling"),
            ("Tap to click", "touchpad"),
            ("Cursor size", "pointer large"),
        ],
    ),
    page(
        "accessibility",
        "Accessibility",
        Symbol::Eye,
        "accessibility a11y screen reader orca blind speech read aloud",
        &[("Screen reader", "orca speech read aloud blind")],
    ),
    page(
        "date-time",
        "Date and time",
        Symbol::Clock,
        "clock time zone timezone ntp 24-hour hours",
        &[
            ("Set the time automatically", "ntp network time"),
            ("Time zone", "timezone region city zone"),
            ("24-hour clock", "am pm hours"),
        ],
    ),
    page(
        "storage",
        "Storage",
        Symbol::Storage,
        "disk drive space free trash usb map folders size",
        &[
            ("What is using it", "disk space apps photos documents"),
            ("Disk Map", "folders by size map biggest large files space"),
            ("Trash", "empty free up space"),
            ("Other drives", "usb external disk"),
        ],
    ),
    page(
        "updates",
        "Updates",
        Symbol::Updates,
        "software flatpak apt upgrade packages",
        &[
            ("Ready to install", "app updates flatpak"),
            ("The system", "apt package manager unattended"),
        ],
    ),
    page(
        "about",
        "About",
        Symbol::About,
        "version licence computer name hostname processor memory graphics kernel storage",
        &[
            ("Name", "computer name hostname rename"),
            ("This computer", "processor memory graphics storage"),
            ("Software", "version kernel wayland system"),
            ("Licences and credits", "licence notice fonts icons"),
        ],
    ),
];

/// A match: the page, and the option's name (None: the page itself).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub page: usize,
    pub option: Option<usize>,
}

impl Hit {
    pub fn name(self) -> &'static str {
        let page = &PAGES[self.page];
        self.option.map_or(page.title, |o| page.options[o].0)
    }
}

/// How well `text` matches: 0 starts with it, 1 a later word does.
fn rank(text: &str, query: &str) -> Option<u8> {
    let text = text.to_lowercase();
    if text.starts_with(query) {
        return Some(0);
    }
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(query))
        .then_some(1)
}

fn keyword(words: &str, query: &str) -> bool {
    words.split(' ').any(|w| w.starts_with(query))
}

/// What matches `query` with its class (0 the name starts with it, 1 another word of
/// the name, 2 a keyword), the best first.
pub fn search(query: &str) -> Vec<(u8, Hit)> {
    let query = query.trim().to_lowercase();
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (n, page) in PAGES.iter().enumerate() {
        let whole = Hit {
            page: n,
            option: None,
        };
        if let Some(r) = rank(page.title, &query) {
            hits.push((r, whole));
        } else if keyword(page.words, &query) {
            hits.push((2, whole));
        }
        for (o, (option, words)) in page.options.iter().enumerate() {
            let class = rank(option, &query).or_else(|| keyword(words, &query).then_some(2));
            if let Some(r) = class {
                hits.push((
                    r,
                    Hit {
                        page: n,
                        option: Some(o),
                    },
                ));
            }
        }
    }
    // Stable: the pages' own order within a class.
    hits.sort_by_key(|(r, _)| *r);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_their_options_are_found() {
        let names = |q: &str| {
            search(q)
                .into_iter()
                .map(|(r, h)| (r, h.name()))
                .collect::<Vec<_>>()
        };
        assert_eq!(names("wallp")[0], (0, "Wallpaper"));
        assert_eq!(names("colour")[0], (1, "Accent colour"));
        assert!(names("frosted").contains(&(2, "Blur strength")));
        assert!(names("k").is_empty() && names("zzz").is_empty());
    }
}
