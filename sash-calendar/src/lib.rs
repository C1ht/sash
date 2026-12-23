// SPDX-License-Identifier: Apache-2.0

//! Calendar (owner, 2026-12-22; docs/plan.md "Calendar", designs 66 and 67,
//! docs/design.md "CALENDAR"): calendars kept on this computer, calendars followed by a
//! link (read only) and the Danish holidays. Started by
//! sash-wm like the Calculator (Files' small role: it reads the settings and asks for
//! blur). Events, places, notes, calendar names and searches are the user's data: never
//! logged or recorded, and no type that holds them prints them.
//!
//! - `date`: days, wall-clock times, week numbers, the time zones.
//! - `repeat`: how an event repeats (RFC 5545's RRULE), and saying it in words.
//! - `ical`: the iCalendar text format, read with caps, everything unknown kept.
//! - `store`: the calendars and their files, and every change to them.
//! - `link`: calendars followed by a link: the addresses, and fetching them.
//! - `holidays`: Denmark's public holidays, worked out.
//! - `phrase`: the new event's line ("Dinner with Maya Sunday at 17:30").
//! - `arrange`: events that overlap, side by side, and bars over several days.
//! - `app`: the window.

pub mod app;
pub mod arrange;
pub mod date;
pub mod holidays;
pub mod ical;
pub mod link;
pub mod phrase;
pub mod repeat;
pub mod store;
