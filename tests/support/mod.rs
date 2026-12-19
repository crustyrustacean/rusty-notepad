//! The harness's plumbing. One `App` per scenario; everything else is
//! a free function. See the plan: `.plans/rust-harness/plan.md`.
#![allow(unsafe_code)]

pub mod app;
pub mod theme;
pub mod win;

pub use app::{App, Failure, Result, Scratch, fail, run, secs, wait_for};

#[macro_use]
mod macros;
