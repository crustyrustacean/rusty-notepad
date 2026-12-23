// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/edit.rs
//
// Editing: typing, deleting, pasting, and moving the caret or selection by
// key or mouse. Positions are CHAR indexes; UTF-16 and byte offsets are
// converted here, at the edges.

use super::{AppState, Effect, Effects, clean_text};

/// Byte offset of the `n`-th char boundary. `n` is clamped to the char count.
pub fn byte_offset(s: &str, n: usize) -> usize {
    s.char_indices().map(|(i, _)| i).nth(n).unwrap_or(s.len())
}

pub fn char_count(s: &str) -> usize {
    s.chars().count()
}

impl AppState {
    pub fn caret_offset(&self) -> usize {
        byte_offset(&self.document, self.caret)
    }

    pub fn clamp_caret(&mut self) {
        self.caret = self.caret.min(char_count(&self.document));
    }

    /// Places the caret from a UTF-16 text position (a DirectWrite hit-test).
    /// A position inside a surrogate pair snaps to the char boundary before it.
    pub fn set_caret_utf16(&mut self, utf16: usize, extend: bool) {
        let mut units = 0usize;
        let mut chars = 0usize;
        for c in self.document.chars() {
            if units + c.len_utf16() > utf16 {
                break; // this char would overshoot: stop at the boundary before it
            }
            units += c.len_utf16();
            chars += 1;
        }
        self.move_caret(chars, extend);
    }

    /// Inserts at the caret, replacing any selection. The caret ends up
    /// after the inserted character with nothing selected.
    ///
    /// An edit forgets the goal column: the next Up/Down aims at where the
    /// caret now IS, not at an x captured before the text changed.
    fn insert(&mut self, c: char) {
        self.delete_selection();
        let at = self.caret_offset();
        self.document.insert(at, c);
        self.caret += 1;
        self.anchor = self.caret;
        self.goal_x = None;
        self.dirty = true;
    }

    /// Removes the selected text and puts the caret at where it started.
    /// Returns whether anything was deleted.
    pub(super) fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selection() else {
            self.goal_x = None;
            return false;
        };
        let start = byte_offset(&self.document, range.start);
        let end = byte_offset(&self.document, range.end);
        self.document.replace_range(start..end, "");
        self.caret = range.start;
        self.anchor = range.start;
        self.goal_x = None;
        self.dirty = true;
        true
    }
}

// Vertical moves need line geometry the app layer does not have; the floor
// answers them by hit-testing and reports the resulting index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    LineStart,
    LineEnd,
    Up,
    Down,
}

pub fn handle_char(s: &mut AppState, ch: char) -> Effects {
    match ch {
        '\u{8}' => return handle_backspace(s),
        '\r' => s.insert('\n'),
        // NUL, bell, ESC: not document text.
        '\0' | '\u{7}' | '\u{1b}' => return Effects::none(),
        _ => s.insert(ch),
    }
    Effects::one(Effect::Changed)
}

/// Pastes `text` at the caret, replacing any selection. Line endings are
/// always normalized to LF so the in-memory document invariant holds.
pub fn handle_paste(s: &mut AppState, text: &str, clean: bool) -> Effects {
    let text = if clean {
        clean_text(text)
    } else {
        text.replace("\r\n", "\n").replace('\r', "\n")
    };
    if text.is_empty() {
        return Effects::none();
    }
    s.delete_selection();
    let at = byte_offset(&s.document, s.caret);
    s.document.insert_str(at, &text);
    let moved = text.chars().count();
    s.caret += moved;
    s.anchor = s.caret;
    s.dirty = true;
    Effects::one(Effect::Changed)
}

/// Feeds one WM_CHAR code unit. Characters outside the BMP (emoji, rare CJK)
/// arrive as two consecutive units: the first is parked until its partner
/// arrives, and the pair is inserted as one character.
pub fn handle_code_unit(s: &mut AppState, unit: u16) -> Effects {
    match (s.pending_surrogate, unit) {
        // Second half of a pair.
        (Some(high), low @ 0xDC00..=0xDFFF) => {
            s.pending_surrogate = None;
            let c =
                char::from_u32(0x10000 + ((high as u32 - 0xD800) << 10) + (low as u32 - 0xDC00))
                    .unwrap_or(REPLACEMENT);
            s.insert(c);
            Effects::one(Effect::Changed)
        }
        // First half of a pair: park it and wait.
        (None, high @ 0xD800..=0xDBFF) => {
            s.pending_surrogate = Some(high);
            Effects::none()
        }
        // A low half with no partner: not a character, dropped.
        (_, 0xDC00..=0xDFFF) => Effects::none(),
        // A parked high half interrupted by ordinary text: the half is dropped.
        (Some(_), _) => {
            s.pending_surrogate = None;
            handle_char(s, unit_to_char(unit))
        }
        (None, _) => handle_char(s, unit_to_char(unit)),
    }
}

/// A lone UTF-16 code unit as a character. Surrogate halves are not
/// characters on their own, so they become U+FFFD.
fn unit_to_char(unit: u16) -> char {
    char::from_u32(unit as u32).unwrap_or(REPLACEMENT)
}

const REPLACEMENT: char = '\u{FFFD}';

pub fn handle_delete(s: &mut AppState) -> Effects {
    if s.delete_selection() {
        return Effects::one(Effect::Changed);
    }
    let at = s.caret_offset();
    match s.document[at..].chars().next() {
        Some(c) => {
            s.document.replace_range(at..at + c.len_utf8(), "");
            s.dirty = true;
            Effects::one(Effect::Changed)
        }
        None => Effects::none(), // caret at end of document
    }
}

pub fn handle_backspace(s: &mut AppState) -> Effects {
    if s.delete_selection() {
        return Effects::one(Effect::Changed);
    }
    if s.caret == 0 {
        return Effects::none();
    }
    let end = s.caret_offset();
    let start = s.document[..end]
        .char_indices()
        .last()
        .map_or(0, |(i, _)| i);
    s.document.replace_range(start..end, "");
    s.caret -= 1;
    s.anchor = s.caret;
    s.dirty = true;
    Effects::one(Effect::Changed)
}

/// Horizontal moves are pure index math; Up/Down return `None` so the floor
/// can resolve them against the layout. `extend` grows the selection from
/// the anchor instead of collapsing it.
pub fn handle_move(s: &mut AppState, move_: Move, extend: bool) -> Option<Effects> {
    let at = s.caret_offset();
    let doc = &s.document;
    // Without Shift, Left/Right first dismiss a selection: the caret goes to
    // the selection's near edge rather than one step past it.
    if let (false, Some(range), Move::Left | Move::Right) = (extend, s.selection(), move_) {
        let edge = if move_ == Move::Left {
            range.start
        } else {
            range.end
        };
        s.move_caret(edge, false);
        s.goal_x = None;
        return Some(Effects::one(Effect::CaretMoved));
    }
    let target = match move_ {
        Move::Left => {
            if s.caret == 0 {
                0
            } else {
                s.caret - 1
            }
        }
        Move::Right => {
            if doc[at..].chars().next().is_some() {
                s.caret + 1
            } else {
                s.caret
            }
        }
        Move::LineStart => {
            let line_start = doc[..at].rfind('\n').map_or(0, |i| i + 1);
            char_count(&doc[..line_start])
        }
        Move::LineEnd => {
            let line_end = at + doc[at..].find('\n').unwrap_or(doc.len() - at);
            char_count(&doc[..line_end])
        }
        Move::Up | Move::Down => return None,
    };
    s.move_caret(target, extend);
    s.goal_x = None; // a horizontal move re-anchors the goal column
    Some(Effects::one(Effect::CaretMoved))
}

/// The word containing the char at `index`, as a char range.
///
/// A "word" is a run of one kind of character: alphanumeric (Unicode
/// aware), or any other non-whitespace, or a single whitespace char.
///
/// `index` is a caret position, not a character. A click on the right
/// half of a word's last letter reports the position just past the
/// word, so a position that sits on whitespace directly after a word
/// selects that word.
pub fn word_bounds(text: &str, index: usize) -> std::ops::Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let mut index = index.min(chars.len() - 1);
    if index > 0 && chars[index].is_whitespace() && !chars[index - 1].is_whitespace() {
        index -= 1;
    }
    let class = |c: char| WordClass::of(c);
    let kind = class(chars[index]);
    let mut start = index;
    while start > 0 && class(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = index + 1;
    while end < chars.len() && class(chars[end]) == kind {
        end += 1;
    }
    start..end
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Alphanumeric,
    Whitespace,
    Other,
}

impl WordClass {
    fn of(c: char) -> Self {
        if c.is_alphanumeric() {
            Self::Alphanumeric
        } else if c.is_whitespace() {
            Self::Whitespace
        } else {
            Self::Other
        }
    }
}

/// A mouse click at char `index`. With Shift it extends the selection.
/// A plain press ALSO starts a drag: the capture is taken now (the
/// selection may continue outside the window), and moves extend the
/// selection until the release - or until Windows takes the capture
/// back, which arrives as [`handle_capture_lost`].
pub fn handle_click(s: &mut AppState, index: usize, extend: bool) -> Effects {
    s.move_caret(index, extend);
    s.goal_x = None;
    if extend {
        // A Shift-press extends an existing selection; it is not the
        // start of a drag, so no capture is taken.
        Effects::one(Effect::CaretMoved)
    } else {
        s.dragging = true;
        Effects::many([Effect::Capture(true), Effect::CaretMoved])
    }
}

/// The mouse moved to char `index` during the drag: the selection runs
/// from the anchor (where the press happened) to here.
pub fn handle_drag(s: &mut AppState, index: usize) -> Effects {
    s.move_caret(index, true);
    s.goal_x = None;
    Effects::one(Effect::CaretMoved)
}

/// The drag ended: the button came up (the floor releases the capture
/// the app asked for) or Windows took it back. The selection stays
/// where the drag left it.
pub fn handle_drag_end(s: &mut AppState) -> Effects {
    s.dragging = false;
    Effects::none()
}

/// Windows took the capture away - another window, a menu. The drag
/// ends silently; the selection stays where the drag left it.
pub fn handle_capture_lost(s: &mut AppState) -> Effects {
    handle_drag_end(s)
}

/// A double-click at char `index`: select the word there.
pub fn handle_double_click(s: &mut AppState, index: usize) -> Effects {
    let word = word_bounds(&s.document, index);
    s.caret = word.end;
    s.anchor = word.start;
    s.goal_x = None;
    Effects::one(Effect::CaretMoved)
}

/// The char index for a UTF-16 text position, as DirectWrite reports
/// one. A position inside a surrogate pair rounds down to the char.
pub fn char_index_at(s: &AppState, utf16: usize) -> usize {
    let mut units = 0usize;
    let mut chars = 0usize;
    for c in s.document.chars() {
        if units + c.len_utf16() > utf16 {
            break;
        }
        units += c.len_utf16();
        chars += 1;
    }
    chars
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::testing::{doc, state};

    #[test]
    fn a_plain_press_starts_a_drag_and_asks_for_the_capture() {
        let mut s = state();
        let e = handle_click(&mut s, 0, false);
        assert!(s.dragging, "a plain press must start a drag");
        assert_eq!(
            e.as_slice(),
            [Effect::Capture(true), Effect::CaretMoved],
            "the press asks for the capture BEFORE the caret moves"
        );
    }

    #[test]
    fn a_shift_press_extends_without_a_drag() {
        let mut s = doc("alpha bravo", 5);
        s.anchor = 0;
        let e = handle_click(&mut s, 8, true);
        assert!(!s.dragging, "a Shift-press extends; it is not a drag");
        assert_eq!(e.as_slice(), [Effect::CaretMoved]);
        assert_eq!(s.selected_text(), "alpha br");
    }

    #[test]
    fn drag_end_clears_dragging_and_keeps_the_selection() {
        let mut s = doc("alpha bravo", 0);
        handle_click(&mut s, 0, false);
        handle_drag(&mut s, 5);
        let e = handle_drag_end(&mut s);
        assert!(!s.dragging, "the drag must end");
        assert_eq!(e, Effects::none(), "the selection just stays");
        assert_eq!(s.selected_text(), "alpha");
    }

    #[test]
    fn capture_lost_ends_the_drag_silently() {
        let mut s = doc("alpha bravo", 0);
        handle_click(&mut s, 0, false);
        let e = handle_capture_lost(&mut s);
        assert!(!s.dragging, "CaptureLost must end the drag");
        assert_eq!(e, Effects::none());
        assert_eq!(s.selected_text(), "");
    }

    #[test]
    fn pressing_again_during_a_drag_ends_it_and_starts_a_new_one() {
        let mut s = doc("alpha bravo charlie", 0);
        handle_click(&mut s, 0, false);
        handle_drag(&mut s, 5);
        // A second plain press: the old drag ends (no stuck capture),
        // a new one starts at the press point.
        let e = handle_click(&mut s, 13, false);
        assert!(s.dragging, "the new press starts a new drag");
        assert_eq!(
            e.as_slice(),
            [Effect::Capture(true), Effect::CaretMoved],
            "the second press re-asks for the capture"
        );
    }
    #[test]
    fn typing_dirties_and_changes() {
        let mut s = state();
        assert_eq!(handle_char(&mut s, 'a'), Effects::one(Effect::Changed));
        assert_eq!(s.document, "a");
        assert!(s.dirty);
        assert_eq!(s.title(), "*Untitled \u{2014} Rusty NotePad");
    }

    #[test]
    fn backspace_pops_last_char() {
        let mut s = doc("ab", 2);
        handle_char(&mut s, '\u{8}');
        assert_eq!(s.document, "a");
    }

    #[test]
    fn enter_is_newline() {
        let mut s = state();
        handle_char(&mut s, 'x');
        handle_char(&mut s, '\r');
        assert_eq!(s.document, "x\n");
    }

    #[test]
    fn ignored_chars_change_nothing() {
        let mut s = state();
        assert_eq!(handle_char(&mut s, '\0'), Effects::none());
        assert_eq!(handle_char(&mut s, '\u{7}'), Effects::none());
        assert_eq!(handle_char(&mut s, '\u{1b}'), Effects::none());
        assert_eq!(s.document, "");
        assert!(!s.dirty);
    }

    #[test]
    fn surrogate_pairs_become_one_char() {
        let mut s = state();
        // U+1F600 (grinning face) arrives as D83D DE00.
        assert_eq!(handle_code_unit(&mut s, 0xD83D), Effects::none());
        assert_eq!(s.document, ""); // parked, nothing inserted yet
        assert_eq!(
            handle_code_unit(&mut s, 0xDE00),
            Effects::one(Effect::Changed)
        );
        assert_eq!(s.document, "\u{1F600}");
        assert_eq!(s.caret, 1);
        assert_eq!(s.pending_surrogate, None);
    }

    #[test]
    fn code_units_round_trip_bmp_and_non_bmp() {
        let text = "hi \u{1F600}\u{4e2d}\u{1D11E}!";
        let mut s = state();
        for unit in text.encode_utf16() {
            handle_code_unit(&mut s, unit);
        }
        assert_eq!(s.document, text);
        assert_eq!(s.caret, char_count(text));
    }

    #[test]
    fn stray_low_surrogate_is_dropped() {
        let mut s = state();
        handle_code_unit(&mut s, 0xDE00);
        assert_eq!(s.document, "");
        assert!(!s.dirty);
    }

    #[test]
    fn parked_high_surrogate_interrupted_by_text_is_dropped() {
        let mut s = state();
        handle_code_unit(&mut s, 0xD83D); // high half parks
        handle_code_unit(&mut s, b'a' as u16); // ordinary text interrupts
        assert_eq!(s.document, "a");
        assert_eq!(s.pending_surrogate, None);
    }

    #[test]
    fn ordinary_text_still_works_through_code_units() {
        let mut s = state();
        for unit in "ab\nc".encode_utf16() {
            handle_code_unit(&mut s, unit);
        }
        assert_eq!(s.document, "ab\nc");
        assert_eq!(s.caret, 4);
    }

    // ---- caret: editing at position ---------------------------------------

    #[test]
    fn typing_inserts_at_caret_and_advances() {
        let mut s = doc("ac", 1);
        assert_eq!(handle_char(&mut s, 'b'), Effects::one(Effect::Changed));
        assert_eq!(s.document, "abc");
        assert_eq!(s.caret, 2);
    }

    #[test]
    fn typing_at_end_still_appends() {
        let mut s = state();
        handle_char(&mut s, 'a');
        handle_char(&mut s, 'b');
        assert_eq!(s.document, "ab");
        assert_eq!(s.caret, 2);
    }

    #[test]
    fn enter_inserts_newline_at_caret() {
        let mut s = doc("ab", 1);
        handle_char(&mut s, '\r');
        assert_eq!(s.document, "a\nb");
        assert_eq!(s.caret, 2);
    }

    #[test]
    fn backspace_removes_char_before_caret() {
        let mut s = doc("abc", 2);
        assert_eq!(handle_backspace(&mut s), Effects::one(Effect::Changed));
        assert_eq!(s.document, "ac");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn backspace_at_start_is_noop() {
        let mut s = doc("abc", 0);
        assert_eq!(handle_backspace(&mut s), Effects::none());
        assert_eq!(s.document, "abc");
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn delete_removes_char_after_caret() {
        let mut s = doc("abc", 1);
        assert_eq!(handle_delete(&mut s), Effects::one(Effect::Changed));
        assert_eq!(s.document, "ac");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn delete_at_end_is_noop() {
        let mut s = doc("abc", 3);
        assert_eq!(handle_delete(&mut s), Effects::none());
        assert_eq!(s.document, "abc");
    }

    #[test]
    fn backspace_and_delete_handle_multibyte_chars() {
        // e-acute is 2 bytes in UTF-8; the whole char must go, not half.
        let mut s = doc("a\u{e9}b", 2);
        handle_backspace(&mut s);
        assert_eq!(s.document, "ab");
        assert_eq!(s.caret, 1);

        let mut s = doc("a\u{e9}b", 1);
        handle_delete(&mut s);
        assert_eq!(s.document, "ab");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn backspace_across_emoji_removes_whole_emoji() {
        // 4 UTF-8 bytes, 2 UTF-16 units, 1 char.
        let mut s = doc("a\u{1F600}b", 2);
        handle_backspace(&mut s);
        assert_eq!(s.document, "ab");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn moves_are_char_indexed() {
        let mut s = doc("a\u{1F600}c", 0);
        assert_eq!(
            handle_move(&mut s, Move::Right, false),
            Some(Effects::one(Effect::CaretMoved))
        );
        assert_eq!(s.caret, 1);
        handle_move(&mut s, Move::Right, false);
        assert_eq!(s.caret, 2); // one press per emoji, not per byte or unit

        handle_move(&mut s, Move::Right, false);
        assert_eq!(s.caret, 3); // end
        handle_move(&mut s, Move::Right, false);
        assert_eq!(s.caret, 3); // clamped at end

        handle_move(&mut s, Move::Left, false);
        assert_eq!(s.caret, 2);
        handle_move(&mut s, Move::Left, false);
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn move_left_at_start_clamps() {
        let mut s = doc("abc", 1);
        handle_move(&mut s, Move::Left, false);
        handle_move(&mut s, Move::Left, false);
        assert_eq!(s.caret, 0);
        assert_eq!(
            handle_move(&mut s, Move::Left, false),
            Some(Effects::one(Effect::CaretMoved))
        );
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn home_and_end_work_per_logical_line() {
        let mut s = doc("ab\ncd\nef", 5); // after the 'd'
        handle_move(&mut s, Move::LineStart, false);
        assert_eq!(s.caret, 3);
        handle_move(&mut s, Move::LineEnd, false);
        assert_eq!(s.caret, 5);

        handle_move(&mut s, Move::LineStart, false);
        handle_move(&mut s, Move::LineStart, false);
        assert_eq!(s.caret, 3); // stays at this line's start

        let mut s = doc("ab\ncd\nef", 8);
        handle_move(&mut s, Move::LineStart, false);
        assert_eq!(s.caret, 6); // last line's start
        handle_move(&mut s, Move::LineEnd, false);
        assert_eq!(s.caret, 8); // end of document

        let mut s = doc("ab\ncd", 4);
        handle_move(&mut s, Move::LineEnd, false);
        assert_eq!(s.caret, 5);
    }

    #[test]
    fn vertical_moves_defer_to_the_floor() {
        let mut s = doc("ab\ncd", 2);
        assert_eq!(handle_move(&mut s, Move::Up, false), None);
        assert_eq!(handle_move(&mut s, Move::Down, false), None);
        assert_eq!(s.caret, 2); // untouched; floor will set it
    }

    #[test]
    fn set_caret_clamps_to_char_boundaries() {
        let mut s = doc("abc", 0);
        s.caret = 99;
        s.clamp_caret();
        assert_eq!(s.caret, 3);
    }

    #[test]
    fn set_caret_utf16_counts_units_not_chars() {
        // "a" = 1 unit, emoji = 2 units, "b" = 1 unit.
        let mut s = doc("a\u{1F600}b", 0);
        s.set_caret_utf16(0, false);
        assert_eq!(s.caret, 0);
        s.set_caret_utf16(1, false);
        assert_eq!(s.caret, 1); // between a and emoji
        s.set_caret_utf16(2, false);
        assert_eq!(s.caret, 1); // inside the pair: snaps before the emoji
        s.set_caret_utf16(3, false);
        assert_eq!(s.caret, 2); // after emoji
        s.set_caret_utf16(4, false);
        assert_eq!(s.caret, 3); // end
        s.set_caret_utf16(99, false);
        assert_eq!(s.caret, 3); // clamped
    }

    #[test]
    fn utf16_round_trips_through_char_index() {
        let text = "ab\u{1F600}cd\u{e9}";
        for n in 0..=char_count(text) {
            let units = text[..byte_offset(text, n)].encode_utf16().count();
            let mut t = doc(text, 0);
            t.set_caret_utf16(units, false);
            assert_eq!(t.caret, n, "char {n} (utf16 {units})");
        }
    }

    #[test]
    fn byte_offset_never_lands_inside_a_char() {
        let s = "a\u{1F600}c";
        assert_eq!(byte_offset(s, 1), 1);
        assert_eq!(byte_offset(s, 2), 5);
        assert_eq!(byte_offset(s, 9), s.len()); // clamped
        assert_eq!(char_count(s), 3);
    }

    // ---- Up/Down goal column and scroll -------------------------------------

    #[test]
    fn horizontal_moves_reset_the_goal_column() {
        let mut s = doc("abc", 0);
        s.goal_x = Some(42.0);
        handle_move(&mut s, Move::Right, false);
        assert_eq!(s.goal_x, None);
        s.goal_x = Some(42.0);
        handle_move(&mut s, Move::LineStart, false);
        assert_eq!(s.goal_x, None);
    }

    #[test]
    fn shift_arrows_extend_the_selection() {
        let mut s = doc("abcdef", 2);
        handle_move(&mut s, Move::Right, true);
        handle_move(&mut s, Move::Right, true);
        assert_eq!(s.selection(), Some(2..4));
        assert_eq!(s.selected_text(), "cd");
        handle_move(&mut s, Move::Left, true);
        handle_move(&mut s, Move::Left, true);
        handle_move(&mut s, Move::Left, true);
        assert_eq!(s.selection(), Some(1..2)); // crossed back past the anchor
    }

    #[test]
    fn shift_home_and_end_select_to_the_line_edges() {
        let mut s = doc("one two\nthree", 4);
        handle_move(&mut s, Move::LineStart, true);
        assert_eq!(s.selected_text(), "one ");
        // The anchor stays where the selection began (4): End from the
        // caret's new position selects the other side of it.
        handle_move(&mut s, Move::LineEnd, true);
        assert_eq!(s.selection(), Some(4..7));
        assert_eq!(s.selected_text(), "two");
    }

    #[test]
    fn plain_arrows_clear_the_selection() {
        let mut s = doc("abcdef", 2);
        handle_move(&mut s, Move::Right, true);
        assert!(s.selection().is_some());
        handle_move(&mut s, Move::Right, false);
        assert_eq!(s.selection(), None);
        assert_eq!(s.caret, 3);
    }

    #[test]
    fn shift_moves_reset_the_goal_column_like_plain_moves() {
        let mut s = doc("abc", 0);
        s.goal_x = Some(42.0);
        handle_move(&mut s, Move::Right, true);
        assert_eq!(s.goal_x, None);
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut s = doc("hello world", 5);
        s.anchor = 0; // "hello" selected
        assert_eq!(handle_char(&mut s, 'X'), Effects::one(Effect::Changed));
        assert_eq!(s.document, "X world");
        assert_eq!((s.caret, s.anchor), (1, 1));
        assert_eq!(s.selection(), None);
    }

    #[test]
    fn enter_replaces_the_selection() {
        let mut s = doc("abXYcd", 4);
        s.anchor = 2; // "XY"
        handle_char(&mut s, '\r');
        assert_eq!(s.document, "ab\ncd");
        assert_eq!((s.caret, s.anchor), (3, 3));
    }

    #[test]
    fn a_code_unit_replaces_the_selection_like_any_other_char() {
        let mut s = doc("ab", 2);
        s.anchor = 0;
        handle_code_unit(&mut s, 0xD83D);
        handle_code_unit(&mut s, 0xDE00); // one emoji
        assert_eq!(s.document, "\u{1F600}");
        assert_eq!((s.caret, s.anchor), (1, 1));
    }

    #[test]
    fn backspace_deletes_the_selection_whole() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        assert_eq!(handle_backspace(&mut s), Effects::one(Effect::Changed));
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
    }

    #[test]
    fn backspace_deletes_a_backwards_selection_too() {
        // Caret before the anchor: the whole selection goes, not the char
        // before the caret.
        let mut s = doc("hello world", 0);
        s.anchor = 5;
        handle_backspace(&mut s);
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
    }

    #[test]
    fn delete_deletes_the_selection_whole() {
        let mut s = doc("hello world", 0);
        s.anchor = 5;
        assert_eq!(handle_delete(&mut s), Effects::one(Effect::Changed));
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
    }

    #[test]
    fn backspace_and_delete_still_work_with_no_selection() {
        let mut s = doc("abc", 1);
        handle_backspace(&mut s);
        assert_eq!(s.document, "bc");
        let mut s = doc("abc", 1);
        handle_delete(&mut s);
        assert_eq!(s.document, "ac");
    }

    #[test]
    fn deleting_a_selection_leaves_no_surrogate_half_behind() {
        let mut s = doc("a\u{1F600}b", 2);
        s.anchor = 1; // just the emoji (char index 1)
        handle_backspace(&mut s);
        assert_eq!(s.document, "ab");
    }

    #[test]
    fn left_or_right_without_shift_collapses_to_the_selection_edge() {
        // Standard editor behaviour: the first arrow press dismisses the
        // selection and lands on its edge, without stepping past it.
        let mut s = doc("abcdef", 4);
        s.anchor = 2; // "cd" selected, caret at the right end
        handle_move(&mut s, Move::Left, false);
        assert_eq!((s.caret, s.selection()), (2, None));
        let mut s = doc("abcdef", 2);
        s.anchor = 4; // selected backwards: caret at the left end
        handle_move(&mut s, Move::Right, false);
        assert_eq!((s.caret, s.selection()), (4, None));
    }

    #[test]
    fn a_click_collapses_the_selection_and_shift_click_extends_it() {
        let mut s = doc("hello world", 5);
        s.anchor = 0; // "hello" selected
        s.set_caret_utf16(7, false); // plain click
        assert_eq!((s.caret, s.anchor), (7, 7));
        s.anchor = 0;
        s.set_caret_utf16(7, true); // Shift+click
        assert_eq!(s.selection(), Some(0..7));
    }

    #[test]
    fn paste_inserts_at_the_caret_and_leaves_the_caret_after_it() {
        let mut s = doc("ab", 1);
        assert_eq!(
            handle_paste(&mut s, "XY", false),
            Effects::one(Effect::Changed)
        );
        assert_eq!(s.document, "aXYb");
        assert_eq!((s.caret, s.anchor), (3, 3));
        assert!(s.dirty);
    }

    #[test]
    fn paste_replaces_the_selection() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        handle_paste(&mut s, "goodbye", false);
        assert_eq!(s.document, "goodbye world");
        assert_eq!((s.caret, s.anchor), (7, 7));
    }

    #[test]
    fn pasting_nothing_is_a_noop() {
        let mut s = doc("abc", 1);
        assert_eq!(handle_paste(&mut s, "", false), Effects::none());
        assert_eq!(s.document, "abc");
        assert!(!s.dirty);
    }

    #[test]
    fn paste_preserves_multi_line_and_non_bmp_text() {
        let mut s = state();
        handle_paste(&mut s, "a\u{1F600}\nb", false);
        assert_eq!(s.document, "a\u{1F600}\nb");
        assert_eq!(s.caret, 4);
    }

    /// Clean paste runs the clipboard text through `clean_text` first.
    #[test]
    fn paste_clean_rewrites_the_text() {
        let mut s = doc("[]", 1);
        handle_paste(&mut s, "caf\u{00E9} \u{201C}x\u{201D}\r\n", true);
        assert_eq!(s.document, "[caf\u{00E9} \"x\"\n]");
        assert_eq!(s.caret, 10);
    }

    /// Ordinary paste leaves the text alone (other than normalizing line
    /// endings to LF so the in-memory document invariant holds).
    #[test]
    fn paste_verbatim_is_unchanged() {
        let mut s = doc("[]", 1);
        handle_paste(&mut s, "a\u{00A0}b", false);
        assert_eq!(s.document, "[a\u{00A0}b]");
        assert_eq!(s.caret, 4);
    }

    /// Plain paste normalizes CRLF and lone CR to LF: the in-memory document
    /// is always LF so `file::encode` does not write `\r\r\n` on save and
    /// caret navigation never steps inside a CRLF pair.
    #[test]
    fn paste_normalises_crlf_and_lone_cr_to_lf() {
        let mut s = state();
        assert_eq!(
            handle_paste(&mut s, "a\r\nb\rc\nd", false),
            Effects::one(Effect::Changed)
        );
        assert_eq!(s.document, "a\nb\nc\nd");
        assert_eq!((s.caret, s.anchor), (7, 7));
        assert!(s.dirty);

        // One Left steps across `d`, the next across `\n` (not an orphan `\r`).
        handle_move(&mut s, Move::Left, false);
        assert_eq!(s.caret, 6);
        assert_eq!(handle_backspace(&mut s), Effects::one(Effect::Changed));
        assert_eq!(s.document, "a\nb\ncd");
        assert_eq!(s.caret, 5);
    }

    // ---- word selection ---------------------------------------------------

    /// Selects the word under `index`, as a char range.
    #[test]
    fn word_bounds_selects_a_word() {
        assert_eq!(word_bounds("one two three", 5), 4..7);
    }

    /// The index just past a word still selects it.
    #[test]
    fn word_bounds_index_at_the_end_of_a_word() {
        assert_eq!(word_bounds("one two three", 7), 4..7);
    }

    /// A run of punctuation is a unit.
    #[test]
    fn word_bounds_selects_punctuation_runs() {
        assert_eq!(word_bounds("a -> b", 3), 2..4);
    }

    /// A run of whitespace is a unit, except at its first char, which a
    /// click at the trailing edge of the word before also produces. That
    /// position selects the word; see `word_bounds`.
    #[test]
    fn word_bounds_selects_a_whitespace_run() {
        assert_eq!(word_bounds("a    b", 3), 1..5);
        assert_eq!(word_bounds("a\n\nb", 2), 1..3);
        assert_eq!(word_bounds("a\n\nb", 1), 0..1);
    }

    /// Word characters are Unicode-aware.
    #[test]
    fn word_bounds_is_unicode_aware() {
        assert_eq!(word_bounds("un caf\u{00E9}!", 4), 3..7);
    }

    /// An emoji is one char and its own unit.
    #[test]
    fn word_bounds_treats_an_emoji_as_one_char() {
        assert_eq!(word_bounds("a \u{1F600} b", 3), 2..3);
    }

    /// Out-of-range and empty inputs clamp instead of panicking. An
    /// index past the end lands in the last word, which is "abc" whole.
    #[test]
    fn word_bounds_clamps() {
        assert_eq!(word_bounds("", 0), 0..0);
        assert_eq!(word_bounds("abc", 99), 0..3);
        assert_eq!(word_bounds("ab cd", 99), 3..5);
    }

    // ---- mouse selection --------------------------------------------------

    /// A click puts the caret there and clears any selection.
    #[test]
    fn click_moves_caret_and_clears_selection() {
        let mut s = doc("hello world", 11);
        s.anchor = 0;
        handle_click(&mut s, 6, false);
        assert_eq!((s.caret, s.anchor), (6, 6));
        assert_eq!(s.selection(), None);
    }

    /// Shift+click extends the selection from the anchor.
    #[test]
    fn shift_click_extends_selection() {
        let mut s = doc("hello world", 0);
        handle_click(&mut s, 5, true);
        assert_eq!(s.selection(), Some(0..5));
        handle_click(&mut s, 8, true);
        assert_eq!(s.selection(), Some(0..8));
    }

    /// Dragging with the button held extends the selection, anchored
    /// where the drag began.
    #[test]
    fn drag_extends_selection_from_the_press_point() {
        let mut s = doc("hello world", 0);
        handle_click(&mut s, 2, false);
        handle_drag(&mut s, 7);
        assert_eq!(s.selection(), Some(2..7));
        handle_drag(&mut s, 1);
        assert_eq!(s.selection(), Some(1..2));
    }

    /// A drag that ends where it began leaves no selection.
    #[test]
    fn drag_back_to_the_start_collapses() {
        let mut s = doc("hello world", 0);
        handle_click(&mut s, 2, false);
        handle_drag(&mut s, 7);
        handle_drag(&mut s, 2);
        assert_eq!(s.selection(), None);
    }

    /// Double-click selects the word under the caret.
    #[test]
    fn double_click_selects_the_word() {
        let mut s = doc("one two three", 0);
        handle_double_click(&mut s, 5);
        assert_eq!(s.selection(), Some(4..7));
        assert_eq!(s.selected_text(), "two");
    }

    /// Double-click at the trailing edge of a word selects that word.
    #[test]
    fn double_click_at_a_word_edge_selects_the_word() {
        let mut s = doc("one two three", 0);
        handle_double_click(&mut s, 7);
        assert_eq!(s.selection(), Some(4..7));
    }

    /// UTF-16 text position -> char index. Surrogate pairs count once.
    #[test]
    fn char_index_at_converts_utf16_positions() {
        let s = doc("a\u{1F600}b", 0);
        assert_eq!(char_index_at(&s, 0), 0);
        assert_eq!(char_index_at(&s, 1), 1); // inside the pair lands before it
        assert_eq!(char_index_at(&s, 3), 2);
        assert_eq!(char_index_at(&s, 4), 3);
        assert_eq!(char_index_at(&s, 99), 3);
    }

    /// Fix-list A: an EDIT forgets the goal column. Up captures the x of
    /// the line you left; if you then type, the next Up must aim at where
    /// you typed, not at the stale goal. Before the fix each edit left
    /// `goal_x` captured from a previous x.
    #[test]
    fn an_edit_forgets_the_goal_column() {
        // Capture a goal as a real move would.
        let mut s = doc("abcd\nx", 5);
        s.goal_x = Some(40.0);
        handle_char(&mut s, 'y');
        assert_eq!(s.goal_x, None, "typing must forget the goal column");

        s.goal_x = Some(40.0);
        handle_backspace(&mut s);
        assert_eq!(s.goal_x, None, "backspace must forget the goal column");

        s.goal_x = Some(40.0);
        handle_delete(&mut s);
        assert_eq!(s.goal_x, None, "delete must forget the goal column");

        s.goal_x = Some(40.0);
        handle_paste(&mut s, "pasted", false);
        assert_eq!(s.goal_x, None, "paste must forget the goal column");
    }
}
