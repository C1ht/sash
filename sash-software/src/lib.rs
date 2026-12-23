// SPDX-License-Identifier: Apache-2.0

//! Software, the desktop's app store for Flatpak (owner, 2026-12-14;
//! docs/app-store-investigation.md, CLAUDE.md "Software"). W1: the catalogue,
//! Discover, categories, search, the app page, installs and removals, Installed and
//! Updates. Everything from a listing is client text, never logged.

pub mod app;
pub mod auto;
pub mod catalog;
pub mod flatpak;
pub mod online;
