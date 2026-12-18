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
