// SPDX-License-Identifier: Apache-2.0

//! Files, the desktop's file manager (owner, 2026-12-13; docs/files-investigation.md,
//! docs/design.md "FILES"). F1: browsing.

pub mod app;
pub mod archive;
pub mod bookmarks;
pub mod choose;
pub mod chooser;
pub mod drives;
pub mod format;
pub mod groups;
pub mod io;
pub mod listing;
pub mod mime;
pub mod notices;
pub mod ops;
pub mod pack;
#[cfg(test)]
mod pipes;
pub mod places;
pub mod remember;
pub mod rights;
pub mod search;
pub mod uri;
pub mod views;
