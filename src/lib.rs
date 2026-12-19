// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/lib.rs
//
// Library root: `app` is the OS-blind state machine; `win` is the only
// module tree allowed to name windows::Win32.

pub mod app;
pub mod win;

pub use windows::core::Result;
