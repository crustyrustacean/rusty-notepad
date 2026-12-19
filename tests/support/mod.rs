// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! The harness's plumbing. One `App` per scenario; everything else is
//! a free function. The rules are in `AGENTS.md`, "Harness, in one
//! screen".
#![allow(unsafe_code)]

pub mod app;
pub mod theme;
pub mod win;

pub use app::{App, Failure, Result, Scratch, fail, run, secs, wait_for};

#[macro_use]
mod macros;
