// SPDX-License-Identifier: Apache-2.0

//! The icons of Sash's own apps (owner, 2026-12-15): full-colour SVGs bundled in
//! sash-ui/icons/apps, each with its own rounded background, so they are drawn as
//! they are (no stand-in plate, no tint). Drawn through the same SVG path and caps as
//! every other icon; each size is drawn once and kept.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use super::{IconRaster, IconSource, svg};
use crate::apps::Apps;

/// One of Sash's apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppIcon {
    Files,
    Settings,
    Software,
    TextEditor,
}

impl AppIcon {
    pub const ALL: [AppIcon; 4] = [
        AppIcon::Files,
        AppIcon::Settings,
        AppIcon::Software,
        AppIcon::TextEditor,
    ];

    fn bytes(self) -> &'static [u8] {
        match self {
            AppIcon::Files => include_bytes!("../../icons/apps/files.svg"),
            AppIcon::Settings => include_bytes!("../../icons/apps/settings.svg"),
            AppIcon::Software => include_bytes!("../../icons/apps/store.svg"),
            AppIcon::TextEditor => include_bytes!("../../icons/apps/text-editor.svg"),
        }
    }

    /// The icon of `apps.entries[index]` when it is one of Sash's apps.
    pub fn of(apps: &Apps, index: usize) -> Option<AppIcon> {
        let i = Some(index);
        if i == apps.settings {
            Some(AppIcon::Settings)
        } else if i == apps.files_app {
            Some(AppIcon::Files)
        } else if i == apps.software {
            Some(AppIcon::Software)
        } else if i == apps.text_editor {
            Some(AppIcon::TextEditor)
        } else {
            None
        }
    }

    pub fn source(self) -> Rc<AppIconSource> {
        Rc::new(AppIconSource {
            icon: self,
            drawn: RefCell::new(HashMap::new()),
        })
    }
}

/// An app icon for a widget.
pub struct AppIconSource {
    icon: AppIcon,
    drawn: RefCell<HashMap<u32, Option<Rc<IconRaster>>>>,
}

impl IconSource for AppIconSource {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        self.drawn
            .borrow_mut()
            .entry(px)
            .or_insert_with(|| {
                svg::render(self.icon.bytes(), px, svg::GUARD)
                    .ok()
                    .map(|p| Rc::new(IconRaster::Color(p.take())))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bundled icon draws in colour within the SVG caps, at the dock's and the
    /// launcher's sizes and at scale 2; its corners are clear (its own rounded
    /// background) and its middle is opaque.
    #[test]
    fn every_app_icon_draws() {
        for icon in AppIcon::ALL {
            for px in [34, 48, 55, 110] {
                let raster = icon.source().raster(px, 1.0).expect("drawn");
                let IconRaster::Color(data) = &*raster else {
                    panic!("{icon:?}: a colour icon");
                };
                assert_eq!(data.len(), (px * px * 4) as usize);
                let alpha = |x: u32, y: u32| data[((y * px + x) * 4 + 3) as usize];
                assert_eq!(alpha(0, 0), 0, "{icon:?} {px}: a rounded corner");
                assert_eq!(alpha(px / 2, px / 2), 255, "{icon:?} {px}: opaque");
            }
        }
    }
}
