// SPDX-License-Identifier: Apache-2.0

//! Calculator (owner, 2026-12-15; docs/plan.md "Calculator", mockup 32,
//! docs/design.md "CALCULATOR"): Basic, Scientific and Convert, with a History pane.
//! Started by sash-wm like the System monitor (Files' small role: it reads the
//! settings and asks for blur). Sums, results and history are the user's data: never
//! logged or recorded.

pub mod app;
pub mod eval;
pub mod history;
pub mod number;
pub mod rates;
pub mod units;
