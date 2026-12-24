// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! One document's edit history. Only the changed text is retained.

use super::{AppState, Effect, Effects, byte_offset, char_count};
use std::ops::Range;

#[derive(Debug)]
struct Edit {
    // Byte offsets are valid again when we replay in order. The caret and
    // anchor, like the rest of the editor, count Unicode scalar values.
    byte: usize,
    removed: String,
    inserted: String,
    caret: usize,
    anchor: usize,
    after: usize,
}

#[derive(Debug)]
pub(super) struct History {
    edits: Vec<Edit>,
    // Entries before this boundary are applied; the rest are redoable.
    applied: usize,
    saved: Option<usize>,
    typing: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            edits: Vec::new(),
            applied: 0,
            saved: Some(0),
            typing: false,
        }
    }
}

impl History {
    pub(super) fn break_typing(&mut self) {
        self.typing = false;
    }

    pub(super) fn mark_saved(&mut self) {
        self.break_typing();
        self.saved = Some(self.applied);
    }
}

impl AppState {
    /// A replacement, including an insertion or deletion. A run of typing
    /// keeps the first keystroke's selection and the final caret.
    pub(super) fn replace(&mut self, range: Range<usize>, text: &str, typing: bool) {
        let byte = byte_offset(&self.document, range.start);
        let after = range.start + char_count(text);
        let h = &mut self.history;
        if typing
            && h.typing
            && range.is_empty()
            && let Some(last) = h.edits.last_mut()
            && last.after == range.start
        {
            last.inserted.push_str(text);
            last.after = after;
            self.document.insert_str(byte, text);
        } else {
            // A new branch cannot reach a save in the discarded future,
            // even when the new branch later reaches the same length.
            if h.saved.is_some_and(|saved| saved > h.applied) {
                h.saved = None;
            }
            h.edits.truncate(h.applied);
            let end = if range.is_empty() {
                byte
            } else {
                byte_offset(&self.document, range.end)
            };
            h.edits.push(Edit {
                byte,
                removed: self.document[byte..end].to_owned(),
                inserted: text.to_owned(),
                caret: self.caret,
                anchor: self.anchor,
                after,
            });
            h.applied += 1;
            self.document.replace_range(byte..end, text);
        }
        h.typing = typing;
        self.caret = after;
        self.anchor = after;
        self.goal_x = None;
        self.dirty = true;
    }

    pub(super) fn undo(&mut self) -> Effects {
        let h = &mut self.history;
        if h.applied == 0 {
            return Effects::none();
        }
        h.applied -= 1;
        let edit = &h.edits[h.applied];
        self.document
            .replace_range(edit.byte..edit.byte + edit.inserted.len(), &edit.removed);
        self.caret = edit.caret;
        self.anchor = edit.anchor;
        self.history_changed()
    }

    pub(super) fn redo(&mut self) -> Effects {
        let h = &mut self.history;
        let Some(edit) = h.edits.get(h.applied) else {
            return Effects::none();
        };
        self.document
            .replace_range(edit.byte..edit.byte + edit.removed.len(), &edit.inserted);
        self.caret = edit.after;
        self.anchor = edit.after;
        h.applied += 1;
        self.history_changed()
    }

    fn history_changed(&mut self) -> Effects {
        self.history.break_typing();
        self.dirty = self.history.saved != Some(self.history.applied);
        self.goal_x = None;
        self.forget_caret();
        Effects::one(Effect::Changed)
    }
}
