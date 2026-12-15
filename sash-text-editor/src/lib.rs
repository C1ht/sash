// SPDX-License-Identifier: Apache-2.0

//! Text Editor (owner, 2026-12-14; CLAUDE.md "Text Editor"; docs/design.md "TEXT
//! EDITOR"): one file per window (step X1), JetBrains Mono, its own top row, Sash's
//! own small highlighters. Contents and file names are the user's text: never logged.

pub mod app;
pub mod buffer;
pub mod doc;
pub mod file;
pub mod find;
pub mod folder;
pub mod highlight;
pub mod outline;
pub mod view;
