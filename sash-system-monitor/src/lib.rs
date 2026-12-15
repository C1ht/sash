// SPDX-License-Identifier: Apache-2.0

//! System monitor (owner, 2026-12-15; CLAUDE.md "System monitor", mockups 26 to 28,
//! docs/design.md "SYSTEM MONITOR"): what runs and what it uses, read from /proc and
//! /sys. Process names, command lines and user names are client text, never logged
//! or recorded.

pub mod app;
pub mod format;
pub mod gpu;
pub mod model;
pub mod os;
pub mod proc;
pub mod system;

/// At most this many bytes of a command line are kept.
pub const MAX_TEXT: usize = 4096;
