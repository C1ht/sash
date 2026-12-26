// SPDX-License-Identifier: Apache-2.0

//! Terminal (owner, 2026-12-26; docs/terminal-investigation.md, docs/design.md
//! "TERMINAL"): one window with the user's shell in it.
//!
//! Everything a program prints is untrusted, and everything on the screen is the user's:
//! nothing printed, typed or pasted, no title and no path ever reaches a log, a file, a
//! panic's message or a Debug output. There is no logger in this process (the engine
//! hands what it reads to the `log` crate) and there must never be one.

pub mod app;
pub mod atlas;
pub mod engine;
pub mod find;
pub mod front;
pub mod grid;
pub mod guard;
pub mod keys;
pub mod link;
pub mod mouse;
pub mod opener;
pub mod paste;
pub mod shell;
