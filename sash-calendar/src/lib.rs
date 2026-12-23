// SPDX-License-Identifier: Apache-2.0

//! Calendar (owner, 2026-12-22; docs/plan.md "Calendar", designs 66 and 67,
//! docs/design.md "CALENDAR"). Step 1: calendars kept on this computer. Started by
//! sash-wm like the Calculator (Files' small role: it reads the settings and asks for
//! blur). Events, places, notes, calendar names and searches are the user's data: never
//! logged or recorded, and no type that holds them prints them.
//!
//! - `date`: days, wall-clock times, week numbers, the time zones.
//! - `repeat`: how an event repeats (RFC 5545's RRULE), and saying it in words.
//! - `ical`: the iCalendar text format, read with caps, everything unknown kept.
//! - `store`: the calendars and their files, and every change to them.
//! - `phrase`: the new event's line ("Dinner with Maya Sunday at 17:30").
//! - `arrange`: events that overlap, side by side, and bars over several days.
//! - `app`: the window.

pub mod app;
pub mod arrange;
pub mod date;
pub mod ical;
pub mod phrase;
pub mod repeat;
pub mod store;
