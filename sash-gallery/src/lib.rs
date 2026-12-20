// SPDX-License-Identifier: Apache-2.0

//! Gallery, the desktop's pictures (owner, 2026-12-15; CLAUDE.md "Gallery", mockup 25):
//! the library (a timeline of the watched folders, newest first, favourites, folders,
//! search, select), the viewer (with the camera's details) and the editor (crop,
//! straighten, light and colour, saved as a copy). File names, paths, pictures and
//! EXIF are the user's data: never logged or recorded.

pub mod app;
pub mod dates;
pub mod edit;
pub mod library;
pub mod meta;
pub mod picture;
pub mod store;
pub mod subtitles;
pub mod thumbs;
pub mod video;
