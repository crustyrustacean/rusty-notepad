// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/testing.rs
//
// Fixtures the app layer's test modules share. Test builds only.

use super::AppState;

pub fn state() -> AppState {
    AppState::default()
}

/// A document with the caret at `caret` and nothing selected.
pub fn doc(text: &str, caret: usize) -> AppState {
    AppState {
        document: text.into(),
        caret,
        anchor: caret,
        ..Default::default()
    }
}

pub fn dirty_state() -> AppState {
    let mut s = state();
    s.dirty = true;
    s
}
