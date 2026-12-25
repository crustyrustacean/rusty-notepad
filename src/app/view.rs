// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/view.rs
//
// View state: scrolling, revealing the caret, and the status bar's text.
// The floor measures; this module decides.

use super::{AppState, Effect, Effects};

/// Applies a vertical move the floor has resolved. `from_x` is where the
/// caret started this run of vertical moves and `landed_x`/`landed_y` where
/// it is now, in client DIPs. The goal column is captured once, on the first
/// move, so later moves keep aiming at it across shorter lines.
pub fn vertical_moved(s: &mut AppState, from_x: f32, landed_y: f32, caret_h: f32) -> Effects {
    if s.goal_x.is_none() {
        s.goal_x = Some(from_x);
    }
    reveal(s, landed_y, caret_h);
    Effects::one(Effect::CaretMoved)
}

/// Called at paint time with the caret's fresh geometry. Brings the caret
/// into view if its index changed since the last paint (typing, arrows, a
/// click); a view-only scroll leaves the index alone, so the view holds.
pub fn sync_caret(s: &mut AppState, caret_y: f32, caret_h: f32) {
    if s.caret_at_last_paint == Some(s.caret) {
        return;
    }
    s.caret_at_last_paint = Some(s.caret);
    reveal(s, caret_y, caret_h);
}

/// Scrolls just enough to bring a caret at `caret_y` (client DIPs) fully
/// into view. Does nothing while the view size is still unknown.
pub fn reveal(s: &mut AppState, caret_y: f32, caret_h: f32) {
    if s.view_height <= 0.0 {
        return;
    }
    let bottom = caret_y + caret_h;
    if caret_y < s.padding {
        s.scroll_y += caret_y - s.padding;
    } else if bottom > s.view_height - s.padding {
        s.scroll_y += bottom - (s.view_height - s.padding);
    }
    clamp_scroll(s);
}

/// The caret's line and column, both 1-based. The column counts CHARACTERS
/// (not bytes, not UTF-16 units - what a user counts) from the line's
/// start, tabs included as one; a CRLF pair is one line break. A pure
/// function over `document[..caret]`.
pub fn line_col(s: &AppState) -> (usize, usize) {
    // `caret` is a CHAR index; slicing takes bytes. The boundary always
    // exists (the app never parks a caret inside a character).
    let before = match s.document.char_indices().nth(s.caret) {
        Some((byte, _)) => &s.document[..byte],
        None => &s.document[..],
    };
    let line = before.matches('\n').count() + 1;
    let col = before
        .rsplit(['\n', '\r'])
        .next()
        .map_or(0, |l| l.chars().count())
        + 1;
    (line, col)
}

/// The status panes, left to right. The dirty mark lives in the title
/// (`title`), so it is not repeated here.
pub fn status_text(s: &AppState) -> Vec<String> {
    let (line, col) = line_col(s);
    let mut panes = vec![format!("Ln {line}, Col {col}"), size_text(s)];
    if let Some(scale) = scale_text(s) {
        panes.push(scale);
    }
    panes
}

/// "N lines, M chars" - the document's size, in characters.
fn size_text(s: &AppState) -> String {
    let lines = s.document.matches('\n').count()
        + usize::from(!s.document.is_empty() && !s.document.ends_with('\n'));
    let chars = s.document.chars().count();
    let line_s = if lines == 1 { "line" } else { "lines" };
    format!("{lines} {line_s}, {chars} chars")
}

/// The scale pane: "125%" at 120 dpi, and so on; `None` at 100% or when
/// the DPI is not known. Rounded to a whole percent, as Windows rounds.
fn scale_text(s: &AppState) -> Option<String> {
    let dpi = s.dpi?;
    let percent = (dpi / 96.0 * 100.0).round() as u32;
    (percent != 100).then(|| format!("{percent}%"))
}

/// Keeps the scroll offset within the document: not above its first line
/// and not so far down that the padding under the last line shows.
pub fn clamp_scroll(s: &mut AppState) {
    let max = (s.content_height + 2.0 * s.padding - s.view_height).max(0.0);
    s.scroll_y = s.scroll_y.clamp(0.0, max);
}

/// Scrolls by `delta` DIPs (mouse wheel). The caret does not move.
pub fn scroll_by(s: &mut AppState, delta: f32) -> Effects {
    let before = s.scroll_y;
    s.scroll_y += delta;
    clamp_scroll(s);
    if (s.scroll_y - before).abs() > f32::EPSILON {
        Effects::one(Effect::CaretMoved)
    } else {
        Effects::none()
    }
}

/// Logical line count in the document, always at least 1 (an empty
/// document is line 1; a trailing `\n` starts a new empty line at the
/// bottom where the caret can sit).
pub fn line_count(document: &str) -> usize {
    document.matches('\n').count() + 1
}

/// How many digit columns the line-number gutter reserves for a document
/// with `lines` logical lines. Minimum 2 so single-digit files have
/// breathing room and don't jump on line 10.
pub fn gutter_digits(lines: usize) -> usize {
    let mut digits = 1usize;
    let mut n = lines;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits.max(2)
}

/// Maps DirectWrite's per-visual-line `(length, newline_length)` metrics
/// to 1-based logical line numbers: `Some(n)` for the first visual row of
/// logical line `n`, and `None` for soft-wrapped continuation rows.
///
/// Visual line 0 is always line 1. Any later visual line starts a new
/// logical line if and only if the preceding visual line ended with a
/// hard line break (`newline_length > 0`).
pub fn visual_line_numbers(lines: &[(u32, u32)]) -> Vec<Option<usize>> {
    let mut out = Vec::with_capacity(lines.len());
    let mut logical = 1usize;
    let mut prev_had_newline = true;
    for &(_len, newline_len) in lines {
        if prev_had_newline {
            out.push(Some(logical));
            logical += 1;
        } else {
            out.push(None);
        }
        prev_had_newline = newline_len > 0;
    }
    out
}

pub fn handle_resize(s: &mut AppState, width: i32, height: i32) -> Effects {
    s.width = width;
    s.height = height;
    // No repaint needed: CS_HREDRAW|CS_VREDRAW forces one.
    Effects::none()
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::testing::{doc, state};

    #[test]
    fn first_vertical_move_adopts_the_caret_x_as_the_goal() {
        let mut s = doc("abc", 0);
        assert_eq!(
            vertical_moved(&mut s, 34.0, 20.0, 18.0),
            Effects::one(Effect::CaretMoved)
        );
        assert_eq!(s.goal_x, Some(34.0)); // the START x, not where it landed
    }

    #[test]
    fn goal_column_survives_landing_on_a_shorter_line() {
        let mut s = doc("abcdef\nab\nabcdef", 3);
        s.goal_x = Some(34.0); // aiming at column 3
        // Up from the middle line landed at its end (x ~ 2 chars); the goal
        // must stay 34 so the next Up aims at column 3 again.
        vertical_moved(&mut s, 34.0, 20.0, 18.0);
        assert_eq!(s.goal_x, Some(34.0));
    }

    #[test]
    fn reveal_scrolls_down_when_caret_passes_the_bottom() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        s.scroll_y = 50.0;
        // caret at y=95, 18 tall: bottom 113 > 100
        reveal(&mut s, 95.0, 18.0);
        assert_eq!(s.scroll_y, 63.0);
    }

    #[test]
    fn reveal_scrolls_up_when_caret_passes_the_top() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        s.scroll_y = 50.0;
        reveal(&mut s, -7.0, 18.0); // 7 DIPs above the top edge
        assert_eq!(s.scroll_y, 43.0);
    }

    #[test]
    fn reveal_does_nothing_when_caret_is_visible() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        s.scroll_y = 50.0;
        reveal(&mut s, 10.0, 18.0);
        assert_eq!(s.scroll_y, 50.0);
    }

    #[test]
    fn reveal_is_a_noop_before_the_view_size_is_known() {
        let mut s = state(); // view_height == 0
        reveal(&mut s, -100.0, 18.0);
        assert_eq!(s.scroll_y, 0.0);
    }

    #[test]
    fn scroll_never_goes_negative_or_past_the_content() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        reveal(&mut s, -1000.0, 18.0);
        assert_eq!(s.scroll_y, 0.0);
        reveal(&mut s, 1000.0, 18.0);
        assert_eq!(s.scroll_y, 400.0);
    }

    #[test]
    fn short_document_never_scrolls() {
        let mut s = state();
        s.view_height = 500.0;
        s.content_height = 100.0;
        s.scroll_y = 200.0;
        clamp_scroll(&mut s);
        assert_eq!(s.scroll_y, 0.0);
    }

    #[test]
    fn wheel_scrolls_and_reports_whether_it_moved() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        assert_eq!(scroll_by(&mut s, 30.0), Effects::one(Effect::CaretMoved));
        assert_eq!(s.scroll_y, 30.0);
        assert_eq!(scroll_by(&mut s, 1000.0), Effects::one(Effect::CaretMoved));
        assert_eq!(s.scroll_y, 400.0);
        assert_eq!(scroll_by(&mut s, 10.0), Effects::none()); // already at the end
        assert_eq!(scroll_by(&mut s, -30.0), Effects::one(Effect::CaretMoved));
        assert_eq!(s.scroll_y, 370.0);
    }

    #[test]
    fn document_shrinking_clamps_the_scroll() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        scroll_by(&mut s, 400.0);
        s.content_height = 150.0; // text deleted
        clamp_scroll(&mut s);
        assert_eq!(s.scroll_y, 50.0);
    }

    #[test]
    fn padding_is_part_of_the_scrollable_extent() {
        // Symptom: the last line of a 27-line document was cut off at the
        // bottom and the wheel could not reach it.
        let mut s = state();
        s.view_height = 181.0;
        s.content_height = 505.83;
        s.padding = 8.0;
        scroll_by(&mut s, 10_000.0);
        // The text ends at padding + content; the view shows its last
        // `view_height` DIPs, with padding left under the final line.
        assert!(
            (s.scroll_y - (505.83 + 16.0 - 181.0)).abs() < 0.01,
            "{}",
            s.scroll_y
        );
        let text_bottom_on_screen = s.padding + s.content_height - s.scroll_y;
        assert!((text_bottom_on_screen - (181.0 - 8.0)).abs() < 0.01);
    }

    #[test]
    fn reveal_keeps_padding_clear_at_the_top() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        s.padding = 8.0;
        s.scroll_y = 100.0;
        // The caret is a full line above the view (Up from the first visible line).
        reveal(&mut s, -10.73, 18.73);
        assert!(
            (s.scroll_y - (100.0 - 8.0 - 10.73)).abs() < 0.01,
            "{}",
            s.scroll_y
        );
    }

    #[test]
    fn reveal_keeps_padding_clear_at_the_bottom() {
        let mut s = state();
        s.view_height = 100.0;
        s.content_height = 500.0;
        s.padding = 8.0;
        // The caret bottom is at 97: inside the view, but inside the padding.
        reveal(&mut s, 78.27, 18.73);
        assert!((s.scroll_y - 5.0).abs() < 0.01, "{}", s.scroll_y);
    }

    #[test]
    fn a_short_document_leaves_padding_on_every_side() {
        let mut s = state();
        s.view_height = 300.0;
        s.content_height = 18.73;
        s.padding = 8.0;
        clamp_scroll(&mut s);
        assert_eq!(s.scroll_y, 0.0); // nothing to scroll
        s.content_height = 290.0; // 2*8 + 290 = 306 > 300: scrollable by 6
        clamp_scroll(&mut s);
        scroll_by(&mut s, 100.0);
        assert!((s.scroll_y - 6.0).abs() < 0.01, "{}", s.scroll_y);
    }

    #[test]
    fn a_moved_caret_is_revealed_on_the_next_paint() {
        // A moved caret must be revealed (the wheel bug); an unmoved one must not.
        let mut s = state();
        s.view_height = 181.0;
        s.content_height = 505.83;
        s.scroll_y = 0.0;
        sync_caret(&mut s, 495.09, 18.73); // first paint: reveals, and remembers
        let revealed_to = s.scroll_y;
        s.scroll_y = 0.0; // user wheels to the top
        sync_caret(&mut s, 495.09, 18.73); // caret unmoved: view holds
        assert_eq!(s.scroll_y, 0.0);
        s.move_caret(0, false); // Home
        sync_caret(&mut s, 8.0, 18.73); // caret moved: synced (already in view)
        assert_eq!(s.scroll_y, 0.0);
        s.caret = 52;
        s.scroll_y = 0.0;
        sync_caret(&mut s, 495.09, 18.73);
        assert!((s.scroll_y - revealed_to).abs() < 0.01);
    }

    // ---- reveal only follows the caret --------------------------------------

    #[test]
    fn wheel_scrolling_up_holds_after_typing_at_the_bottom() {
        // Symptom: after typing to the end, every wheel notch up snapped
        // back to the caret on the next frame.
        let mut s = state();
        s.view_height = 181.0;
        s.padding = 8.0;
        s.content_height = 505.83;
        s.caret = 52;
        s.scroll_y = 340.83; // typed to the end; the caret sits at the bottom edge
        // Paint 1: the caret index is new, so it is synced (no scroll needed:
        // it is already in view).
        sync_caret(&mut s, 154.27, 18.73);
        assert!((s.scroll_y - 340.83).abs() < 0.01);
        // The user wheels up. Each paint sees the same caret index.
        scroll_by(&mut s, -56.2);
        let after_wheel = s.scroll_y;
        sync_caret(&mut s, 210.47, 18.73); // caret now below the view, by choice
        assert!(
            (s.scroll_y - after_wheel).abs() < 0.01,
            "view snapped back: {}",
            s.scroll_y
        );
        scroll_by(&mut s, -300.0);
        let after_wheel = s.scroll_y;
        sync_caret(&mut s, 510.0, 18.73);
        assert!(
            (s.scroll_y - after_wheel).abs() < 0.01,
            "view snapped back: {}",
            s.scroll_y
        );
        assert_eq!(s.scroll_y, 0.0); // the 'a' is reachable again
    }

    #[test]
    fn typing_after_scrolling_away_pulls_the_view_back_to_the_caret() {
        let mut s = state();
        s.view_height = 181.0;
        s.padding = 8.0;
        s.content_height = 505.83;
        s.caret = 52;
        s.scroll_y = 0.0; // scrolled to the top; caret still at the end
        sync_caret(&mut s, 495.09, 18.73);
        assert!((s.scroll_y - 340.83).abs() < 0.01, "{}", s.scroll_y);
    }

    #[test]
    fn a_changed_caret_index_is_revealed_even_if_the_scroll_did_not_move() {
        // Left/Right within the visible area: index changes, scroll doesn't.
        let mut s = state();
        s.view_height = 181.0;
        s.padding = 8.0;
        s.content_height = 505.83;
        s.caret = 10;
        s.scroll_y = 100.0;
        sync_caret(&mut s, 60.0, 18.73);
        let first = s.scroll_y;
        s.caret = 11;
        sync_caret(&mut s, 60.0, 18.73);
        assert_eq!(s.scroll_y, first); // nothing to reveal
        // ...but the very next index change off-screen is still honoured.
        s.caret = 52;
        sync_caret(&mut s, 600.0, 18.73);
        assert!(s.scroll_y > first);
    }

    #[test]
    fn resize_reveals_the_caret_without_an_index_change() {
        // Reflow can move the caret's line off-screen though its index is the
        // same; the airlock clears the remembered index on WM_SIZE.
        let mut s = state();
        s.view_height = 181.0;
        s.padding = 8.0;
        s.content_height = 505.83;
        s.caret = 52;
        s.scroll_y = 0.0;
        sync_caret(&mut s, 495.09, 18.73);
        assert!(s.scroll_y > 0.0);
        s.scroll_y = 0.0;
        s.view_height = 400.0; // taller window; reflow puts the caret here:
        sync_caret(&mut s, 300.0, 18.73); // same index: ignored without the reset
        assert_eq!(s.scroll_y, 0.0);
        // A resize that reflows the caret BELOW the view must reveal it.
        s.forget_caret();
        sync_caret(&mut s, 450.0, 18.73); // bottom 468.73 > 400 - 8
        assert!(
            (s.scroll_y - (468.73 - 392.0)).abs() < 0.01,
            "{}",
            s.scroll_y
        );
    }

    #[test]
    fn resize_updates_view_state_only() {
        let mut s = state();
        s.document = "keep".into();
        assert_eq!(handle_resize(&mut s, 800, 500), Effects::none());
        assert_eq!((s.width, s.height), (800, 500));
        assert_eq!(s.document, "keep");
    }

    // ---- status bar ---------------------------------------------------------

    /// Ln / Col of the caret: 1-based line, 1-based column in CHARACTERS
    /// (not bytes, not UTF-16 units - what a user counts), with tabs
    /// counting as one. A pure function over document[..caret].
    #[test]
    fn line_col_counts_lines_and_characters_before_the_caret() {
        let mut s = state();
        s.document = "ab\ncd\n".into();
        assert_eq!(line_col(&s), (1, 1));
        s.caret = 1;
        assert_eq!(line_col(&s), (1, 2));
        s.caret = 2;
        assert_eq!(line_col(&s), (1, 3));
        // Just past the newline is the start of the second line: the
        // break belongs to the line it ends, the position after it to the
        // next. (Notepad agrees: a caret never sits "on" a line break.)
        s.caret = 3;
        assert_eq!(line_col(&s), (2, 1));
        // After the "c".
        s.caret = 4;
        assert_eq!(line_col(&s), (2, 2));
        // Past a CRLF pair: one line, counted as one break.
        s.document = "ab\r\ncd".into();
        s.caret = 5;
        assert_eq!(line_col(&s), (2, 2));
        // A character outside the BMP is ONE column (a=1, emoji=2, b=3,
        // so the caret at the end is Col 4 - not 5 as UTF-16 would count).
        s.document = "a\u{1F600}b".into();
        s.caret = 3;
        assert_eq!(line_col(&s), (1, 4));
        // A line with no break at the end still counts.
        s.document = "ab\ncd".into();
        s.caret = 5;
        assert_eq!(line_col(&s), (2, 3));
    }

    /// The panes, left to right: caret position, document size, and the
    /// scale when it is not 100%. Pure over the state; the floor draws.
    #[test]
    fn status_text_has_the_caret_the_size_and_the_scale() {
        let mut s = state();
        s.document = "ab\ncd".into();
        s.caret = 3;
        assert_eq!(status_text(&s), vec!["Ln 2, Col 1", "2 lines, 5 chars"]);
        s.dpi = Some(144.0); // 150%
        assert_eq!(
            status_text(&s),
            vec!["Ln 2, Col 1", "2 lines, 5 chars", "150%"]
        );
        s.document = "only".into();
        s.caret = 4;
        s.dpi = Some(96.0);
        assert_eq!(status_text(&s), vec!["Ln 1, Col 5", "1 line, 4 chars"]);
    }

    /// The scale pane is an integer percentage, rounded the way Windows
    /// rounds: 120 dpi is 125%, 144 is 150%, 168 is 175%. Unknown DPI
    /// (before the first measurement) shows no pane at all, never "0%".
    #[test]
    fn scale_pane_rounds_to_whole_percent() {
        let mut s = state();
        for (dpi, text) in [
            (96.0, None),
            (120.0, Some("125%")),
            (144.0, Some("150%")),
            (168.0, Some("175%")),
            (192.0, Some("200%")),
        ] {
            // `text` is `Option<&str>`; compare against an owned Option<String>.
            s.dpi = Some(dpi);
            assert_eq!(scale_text(&s).as_deref(), text, "{dpi} dpi");
        }
        s.dpi = None;
        assert_eq!(scale_text(&s), None, "unknown DPI is silent");
    }

    #[test]
    fn line_count_starts_at_one_and_counts_trailing_newline() {
        assert_eq!(line_count(""), 1);
        assert_eq!(line_count("hello"), 1);
        assert_eq!(line_count("a\nb"), 2);
        assert_eq!(line_count("a\n"), 2);
        assert_eq!(line_count("a\nb\nc"), 3);
    }

    #[test]
    fn gutter_digits_minimum_two_and_grows_at_powers_of_ten() {
        assert_eq!(gutter_digits(1), 2);
        assert_eq!(gutter_digits(9), 2);
        assert_eq!(gutter_digits(99), 2);
        assert_eq!(gutter_digits(100), 3);
        assert_eq!(gutter_digits(999), 3);
        assert_eq!(gutter_digits(1000), 4);
    }

    #[test]
    fn visual_line_numbers_leaves_wrapped_continuations_blank() {
        // Empty document: one visual line, numbered 1.
        assert_eq!(visual_line_numbers(&[(0, 0)]), vec![Some(1)]);
        // Three hard lines, no wrap.
        assert_eq!(
            visual_line_numbers(&[(4, 1), (4, 1), (3, 0)]),
            vec![Some(1), Some(2), Some(3)]
        );
        // Line 1 wraps across two visual rows; line 2 is single-row;
        // line 3 wraps across three visual rows.
        assert_eq!(
            visual_line_numbers(&[(10, 0), (6, 1), (5, 1), (10, 0), (10, 0), (2, 0)]),
            vec![Some(1), None, Some(2), Some(3), None, None]
        );
        // Trailing newline creates an empty final logical line.
        assert_eq!(
            visual_line_numbers(&[(3, 1), (0, 0)]),
            vec![Some(1), Some(2)]
        );
    }
}
