// src/lib.rs
//
// Library root: `app` is the OS-blind state machine; `win` is the only
// module tree allowed to name windows::Win32.

pub mod app;
pub mod win;

pub use windows::core::Result;
