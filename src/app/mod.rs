// src/app/mod.rs
//
// The app layer: document state and reactions to OS events. Safe Rust only;
// handlers mutate state and return Effects, which the floor executes.
//
// This file is the center: AppState, the Effects, command dispatch, and
// what a finished file operation does to the document. Everything else is
// one concern per file, re-exported here, so callers say `app::Name`.

#![forbid(unsafe_code)]

mod clean;
mod command;
mod consent;
mod edit;
mod notice;
#[cfg(test)]
mod testing;
mod theme;

pub use clean::clean_text;
pub use command::{Command, MENU, Menu, MenuItem};
pub use consent::{Consent, ConsentOutcome, Pending, Verdict, discard_verdict, handle_consent};
pub use edit::{
    Move, byte_offset, char_count, char_index_at, handle_backspace, handle_char, handle_click,
    handle_code_unit, handle_delete, handle_double_click, handle_drag, handle_move, handle_paste,
    word_bounds,
};
pub use notice::{Incident, Notice, Question, Severity, about, describe};
pub use theme::{
    DARK, HIGH_CONTRAST, LIGHT, Rgba, Theme, ThemeChoice, handle_settings_changed, luma, theme_for,
    wants_dark_chrome,
};

/// The app's name, from `Cargo.toml` at compile time. One spelling for
/// the title bar, the About box, and whatever comes next.
pub const APP_NAME: &str = "Rusty NotePad";

#[derive(Debug, Default)]
pub struct AppState {
    pub document: String,
    pub file_name: Option<String>, // None = Untitled
    pub dirty: bool,               // unsaved changes exist
    pub width: i32,                // client size, kept current by Resize
    pub height: i32,
    pub caret: usize,  // char index into `document`; always <= char count
    pub anchor: usize, // selection start as a char index; equals `caret` when nothing is selected
    pub pending_surrogate: Option<u16>, // high half of a split UTF-16 character
    // View state, all in DIPs (1/96 inch). The floor measures; the app decides.
    pub goal_x: Option<f32>, // x the caret aims for on Up/Down
    pub scroll_y: f32,       // text scrolled off the top; >= 0
    pub view_height: f32,    // client height in DIPs; 0 until the first WM_SIZE
    pub view_width: f32,     // client width in DIPs
    pub content_height: f32, // laid-out text height, measured by the floor
    pub padding: f32,        // blank band above the text and below the last line
    /// Dots per inch, measured by the floor; `None` until it has. Only the
    /// status bar's scale pane reads it.
    pub dpi: Option<f32>,
    /// Caret index seen at the last paint. The caret is revealed only when
    /// this differs, so scrolling the view never pulls it back.
    caret_at_last_paint: Option<usize>,
    /// The palette the window paints with. Decided by `theme_for` from
    /// what the floor probed; a pure function of the settings.
    pub theme: Theme,
    /// A question is being asked: what we were trying to do when the
    /// dirty document stopped us. The app remembers it (not the floor),
    /// so the answer is matched against the app's own memory and a
    /// second request arriving while the box is up can be refused.
    pub pending: Option<Pending>,
}

impl AppState {
    /// Moves the caret. `extend` keeps the anchor so the selection grows or
    /// shrinks; otherwise the anchor follows and nothing is selected.
    pub fn move_caret(&mut self, to: usize, extend: bool) {
        self.caret = to.min(char_count(&self.document));
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// The selected text as a char range, ordered, or `None` when the anchor
    /// and caret coincide.
    pub fn selection(&self) -> Option<std::ops::Range<usize>> {
        (self.anchor != self.caret)
            .then(|| self.anchor.min(self.caret)..self.anchor.max(self.caret))
    }

    pub fn selected_text(&self) -> &str {
        match self.selection() {
            Some(r) => {
                &self.document
                    [byte_offset(&self.document, r.start)..byte_offset(&self.document, r.end)]
            }
            None => "",
        }
    }

    pub fn document_utf16(&self) -> Vec<u16> {
        self.document.encode_utf16().collect()
    }

    /// What to call the document in a message: its file name, or Untitled.
    pub fn doc_name(&self) -> String {
        let file = self.file_name.as_deref().unwrap_or("Untitled");
        std::path::Path::new(file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.to_owned())
    }

    pub fn title(&self) -> String {
        let star = if self.dirty { "*" } else { "" };
        format!("{star}{} \u{2014} {APP_NAME}", self.doc_name())
    }
}

// ---------------------------------------------------------------------------
// File I/O
//
// The app never touches the disk. File > Save and File > Open are
// intentions (Effects) the floor carries out; the result comes back as
// one of four calls:
//
//   handle_save_done(s, path)      the write succeeded
//   handle_save_failed(s, incident)  it did not; `describe` words it
//   handle_open_done(s, text, path)  a file was read
//   handle_open_failed(s, incident)  it could not be
//
// POLICY, the part that matters: a failed save keeps the document dirty -
// never pretend it was written. A failed open keeps the document exactly
// as it was - the user's unsaved work is not destroyed by a file that
// would not read. (Open is gated by may_discard beforehand, so by the time
// handle_open_failed runs the user has already agreed to let it go; the
// document is still not replaced with nothing.)

/// The write succeeded: the document is clean under `path`.
pub fn handle_save_done(s: &mut AppState, path: String) -> Effect {
    s.file_name = Some(path);
    s.dirty = false;
    Effect::Changed
}

/// The write failed. The document stays dirty; the user is told.
pub fn handle_save_failed(_s: &mut AppState, incident: &Incident) -> Effect {
    Effect::Report(describe(incident))
}

/// A file was read: it becomes the document, named and clean, caret at
/// the start.
pub fn handle_open_done(s: &mut AppState, text: String, path: String) -> Effect {
    s.document = text;
    s.file_name = Some(path);
    s.dirty = false;
    s.caret = 0;
    s.anchor = 0;
    s.goal_x = None;
    s.scroll_y = 0.0;
    Effect::Changed
}

/// A file could not be read. The document is untouched; the user is told.
pub fn handle_open_failed(_s: &mut AppState, incident: &Incident) -> Effect {
    Effect::Report(describe(incident))
}

// Intentions for the floor to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// State changed: retitle and repaint.
    Changed,
    Nothing,
    /// Caret moved; text unchanged.
    CaretMoved,
    /// Show the user a notice - a failure, a question, the About box;
    /// nothing else changes.
    Report(Notice),
    /// Replace the document with a new, empty one. The floor runs
    /// `may_discard` first; on Proceed it calls [`AppState::reset`].
    NewDocument,
    /// Open a file. The floor runs `may_discard`, shows the dialog, reads
    /// the file, and calls `handle_open_done`.
    OpenDocument,
    /// Save the document. The floor writes to `save_target` (or asks for
    /// a name when there is none) and calls `handle_save_done` or
    /// `handle_save_failed`.
    SaveDocument,
    /// Put this text on the clipboard.
    CopyToClipboard(String),
    Quit,
}

pub fn handle_command(s: &mut AppState, command: Command) -> Effect {
    match command {
        // The app authorises; the floor gates each of these with
        // `may_discard(hwnd, intent)` BEFORE acting - the app never
        // discards a document on its own.
        Command::FileNew => Effect::NewDocument,
        // The floor shows the dialog, reads the file, calls handle_open_done.
        Command::FileOpen => Effect::OpenDocument,
        // Save is platform work: the floor writes and comes back through
        // handle_save_done / handle_save_failed.
        Command::FileSave => Effect::SaveDocument,
        Command::Exit => Effect::Quit,
        Command::Cut => {
            let taken = s.selected_text().to_string();
            s.delete_selection();
            if taken.is_empty() {
                Effect::Nothing
            } else {
                Effect::CopyToClipboard(taken)
            }
        }
        Command::Copy => match s.selection() {
            None => Effect::Nothing,
            Some(_) => Effect::CopyToClipboard(s.selected_text().to_string()),
        },
        // The floor reads the clipboard first and calls `handle_paste` instead.
        Command::Paste | Command::PasteClean => Effect::Nothing,
        // The box is platform work; the WORDS are the app's, as an owned
        // Notice ([PAIN] #21, handled by construction, as ever).
        Command::About => Effect::Report(about()),
        Command::SelectAll => {
            s.anchor = 0;
            s.move_caret(char_count(&s.document), true);
            s.goal_x = None;
            Effect::CaretMoved
        }
    }
}

/// Applies a vertical move the floor has resolved. `from_x` is where the
/// caret started this run of vertical moves and `landed_x`/`landed_y` where
/// it is now, in client DIPs. The goal column is captured once, on the first
/// move, so later moves keep aiming at it across shorter lines.
pub fn vertical_moved(s: &mut AppState, from_x: f32, landed_y: f32, caret_h: f32) -> Effect {
    if s.goal_x.is_none() {
        s.goal_x = Some(from_x);
    }
    reveal(s, landed_y, caret_h);
    Effect::CaretMoved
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

impl AppState {
    pub fn reset(&mut self) {
        self.document.clear();
        self.caret = 0;
        self.anchor = 0;
        self.file_name = None;
        self.dirty = false;
        self.goal_x = None;
        self.scroll_y = 0.0;
        self.caret_at_last_paint = None;
        self.pending_surrogate = None;
        self.pending = None;
    }

    /// The path a save writes: the document's own file, or None when it
    /// has never been saved and the floor needs to ask (Save As).
    pub fn save_target(&self) -> Option<String> {
        self.file_name.clone()
    }

    /// Makes the next paint reveal the caret even if its index is unchanged,
    /// as after a resize reflows the text.
    pub fn forget_caret(&mut self) {
        self.caret_at_last_paint = None;
    }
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
pub fn scroll_by(s: &mut AppState, delta: f32) -> Effect {
    let before = s.scroll_y;
    s.scroll_y += delta;
    clamp_scroll(s);
    if (s.scroll_y - before).abs() > f32::EPSILON {
        Effect::CaretMoved
    } else {
        Effect::Nothing
    }
}

pub fn handle_resize(s: &mut AppState, width: i32, height: i32) -> Effect {
    s.width = width;
    s.height = height;
    // No repaint needed: CS_HREDRAW|CS_VREDRAW forces one.
    Effect::Nothing
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::testing::{doc, state};
    use super::*;

    #[test]
    fn save_clears_dirty_and_names_file() {
        // The app only expresses the intention; it never touches the disk,
        // and the document is NOT clean until the floor reports the write.
        let mut s = state();
        s.document = "hello".into();
        s.dirty = true;
        assert_eq!(
            handle_command(&mut s, Command::FileSave),
            Effect::SaveDocument
        );
        assert!(s.dirty, "clean before the write happened");
        assert_eq!(
            handle_save_done(&mut s, r"C:\notes\hello.txt".into()),
            Effect::Changed
        );
        assert!(!s.dirty);
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\hello.txt"));
    }

    #[test]
    fn exit_clean_quits_dirty_asks() {
        let mut s = state();
        assert_eq!(handle_command(&mut s, Command::Exit), Effect::Quit);
        s.dirty = true;
        // Exit on a dirty document is still just "quit" from the app's
        // side; the gate is discard_verdict, tested below.
        assert_eq!(handle_command(&mut s, Command::Exit), Effect::Quit);
    }

    /// A named document is asked about by its file name, not its path.
    #[test]
    fn exit_dirty_with_a_file_names_the_file() {
        let mut s = state();
        s.dirty = true;
        s.file_name = Some(r"C:\notes\todo.txt".into());
        let Verdict::Ask(e) = discard_verdict(&mut s, Pending::Close) else {
            panic!("not a question")
        };
        assert_eq!(e.message, "Save changes to todo.txt?");
    }

    #[test]
    fn file_new_resets_everything() {
        let mut s = state();
        s.document = "stuff".into();
        s.file_name = Some("rusty-notes.txt".into());
        s.dirty = true;
        // The app authorises and does NOT touch the document; the floor
        // calls reset() once may_discard says go.
        assert_eq!(
            handle_command(&mut s, Command::FileNew),
            Effect::NewDocument
        );
        assert_eq!(s.document, "stuff", "the app must not discard on its own");
        s.reset();
        assert_eq!(s.document, "");
        assert_eq!(s.file_name, None);
        assert!(!s.dirty);
        assert_eq!(s.title(), "Untitled \u{2014} Rusty NotePad");
    }

    #[test]
    fn new_and_open_reset_caret() {
        let mut s = doc("abc", 2);
        s.reset();
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn first_vertical_move_adopts_the_caret_x_as_the_goal() {
        let mut s = doc("abc", 0);
        assert_eq!(vertical_moved(&mut s, 34.0, 20.0, 18.0), Effect::CaretMoved);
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
        assert_eq!(scroll_by(&mut s, 30.0), Effect::CaretMoved);
        assert_eq!(s.scroll_y, 30.0);
        assert_eq!(scroll_by(&mut s, 1000.0), Effect::CaretMoved);
        assert_eq!(s.scroll_y, 400.0);
        assert_eq!(scroll_by(&mut s, 10.0), Effect::Nothing); // already at the end
        assert_eq!(scroll_by(&mut s, -30.0), Effect::CaretMoved);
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

    // ---- selection: an anchor plus the caret -----------------------------

    #[test]
    fn a_fresh_state_has_no_selection() {
        let s = state();
        assert_eq!(s.selection(), None);
        assert_eq!(s.selected_text(), "");
    }

    #[test]
    fn selection_is_the_text_between_anchor_and_caret() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        assert_eq!(s.selection(), Some(0..5));
        assert_eq!(s.selected_text(), "hello");
    }

    #[test]
    fn selection_is_ordered_whichever_end_the_caret_is() {
        // Caret *before* the anchor: still a selection, read backwards.
        let mut s = doc("hello world", 0);
        s.anchor = 5;
        assert_eq!(s.selection(), Some(0..5));
        assert_eq!(s.selected_text(), "hello");
    }

    #[test]
    fn anchor_equal_to_caret_is_no_selection() {
        let mut s = doc("hello", 3);
        s.anchor = 3;
        assert_eq!(s.selection(), None);
    }

    #[test]
    fn move_caret_without_extend_collapses_the_selection() {
        let mut s = doc("hello world", 5);
        s.anchor = 0; // "hello" selected
        s.move_caret(7, false);
        assert_eq!(s.caret, 7);
        assert_eq!(s.selection(), None, "a plain move clears the selection");
    }

    #[test]
    fn move_caret_with_extend_keeps_the_anchor() {
        let mut s = doc("hello world", 5);
        s.move_caret(8, true);
        assert_eq!((s.anchor, s.caret), (5, 8));
        assert_eq!(s.selected_text(), " wo"); // chars 5, 6, 7
        s.move_caret(2, true); // back past the anchor
        assert_eq!((s.anchor, s.caret), (5, 2));
        assert_eq!(s.selection(), Some(2..5));
    }

    #[test]
    fn extending_back_to_the_anchor_collapses() {
        let mut s = doc("hello", 2);
        s.move_caret(4, true);
        assert!(s.selection().is_some());
        s.move_caret(2, true);
        assert_eq!(s.selection(), None);
    }

    #[test]
    fn move_caret_clamps_to_the_document() {
        let mut s = doc("abc", 0);
        s.move_caret(99, true);
        assert_eq!(s.caret, 3);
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

    #[test]
    fn new_and_open_clear_the_selection() {
        let mut s = doc("abc", 3);
        s.anchor = 0;
        s.reset();
        assert_eq!((s.caret, s.anchor, s.selection()), (0, 0, None));
    }

    // ---- clipboard commands ------------------------------------------------

    #[test]
    fn copy_hands_the_selection_to_the_floor_and_changes_nothing() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        assert_eq!(
            handle_command(&mut s, Command::Copy),
            Effect::CopyToClipboard("hello".into())
        );
        assert_eq!(s.document, "hello world");
        assert_eq!((s.caret, s.anchor), (5, 0)); // selection intact
        assert!(!s.dirty);
    }

    #[test]
    fn copy_with_no_selection_is_a_noop() {
        let mut s = doc("hello", 2);
        assert_eq!(handle_command(&mut s, Command::Copy), Effect::Nothing);
    }

    #[test]
    fn cut_copies_and_deletes_the_selection() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        assert_eq!(
            handle_command(&mut s, Command::Cut),
            Effect::CopyToClipboard("hello".into())
        );
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
        assert!(s.dirty);
    }

    #[test]
    fn cut_a_backwards_selection_removes_the_same_text() {
        let mut s = doc("hello world", 0);
        s.anchor = 5;
        assert_eq!(
            handle_command(&mut s, Command::Cut),
            Effect::CopyToClipboard("hello".into())
        );
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
    }

    #[test]
    fn cut_with_no_selection_is_a_noop() {
        let mut s = doc("hello", 2);
        assert_eq!(handle_command(&mut s, Command::Cut), Effect::Nothing);
        assert_eq!(s.document, "hello");
    }

    #[test]
    fn select_all_selects_the_whole_document() {
        let mut s = doc("abc\ndef", 5);
        assert_eq!(
            handle_command(&mut s, Command::SelectAll),
            Effect::CaretMoved
        );
        assert_eq!(s.selection(), Some(0..7));
        assert_eq!((s.anchor, s.caret), (0, 7));
    }

    #[test]
    fn select_all_on_an_empty_document_selects_nothing() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::SelectAll),
            Effect::CaretMoved
        );
        assert_eq!(s.selection(), None);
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
        assert_eq!(handle_resize(&mut s, 800, 500), Effect::Nothing);
        assert_eq!((s.width, s.height), (800, 500));
        assert_eq!(s.document, "keep");
    }

    /// After consent to discard, `reset` produces the pristine document:
    /// empty, clean, unnamed, caret at 0, no pending question.
    #[test]
    fn reset_is_pristine() {
        let mut s = doc("keep me", 3);
        s.dirty = true;
        s.file_name = Some(
            r"C:
otes	odo.txt"
                .into(),
        );
        discard_verdict(&mut s, Pending::New);
        handle_consent(&mut s, Consent::DiscardAndProceed);
        s.reset();
        assert_eq!(s.document, "");
        assert!(!s.dirty);
        assert_eq!(s.file_name, None);
        assert_eq!(s.caret, 0);
        assert_eq!(s.pending, None);
    }

    /// reset clears the WHOLE view (fix-list C): scroll, goal column, the
    /// caret memory, and the parked surrogate half. A parked high
    /// surrogate surviving a New is the one that corrupts the next
    /// keystroke: "D83D" + New + "a" must type "a", not U+FFFD.
    #[test]
    fn reset_clears_the_view_and_the_parked_surrogate() {
        let mut s = doc("long\nline", 5);
        s.scroll_y = 120.0;
        s.goal_x = Some(88.0);
        s.pending_surrogate = Some(0xD83D);
        s.reset();
        assert_eq!(s.scroll_y, 0.0);
        assert_eq!(s.goal_x, None);
        assert_eq!(s.pending_surrogate, None);
        assert_eq!(s.caret_at_last_paint, None);
        handle_char(&mut s, 'a');
        assert_eq!(
            s.document, "a",
            "the stale surrogate half leaked into the new document"
        );
    }

    /// The title shows the FILE name, not the path: once the Save As
    /// dialog hands back "C:\...\notes.txt", the title bar must read
    /// "notes.txt - Rusty NotePad" like every other editor, not the path.
    #[test]
    fn title_shows_the_file_name_not_the_path() {
        let mut s = state();
        s.file_name = Some(r"C:\Users\x\Temp\notes.txt".into());
        assert_eq!(s.title(), "notes.txt \u{2014} Rusty NotePad");
        assert_eq!(s.doc_name(), "notes.txt");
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

    // ---- file I/O: the floor reads/writes, the app records ---------------
    //
    // The app never touches the disk. The floor reads the file and hands
    // the text to handle_open_done; it writes and reports success through
    // handle_save_done, or classifies the failure into an Incident which
    // describe() words.

    /// A file was read: it becomes the document, named and clean, caret
    /// at the start, selection gone, goal column forgotten.
    #[test]
    fn open_done_installs_the_text_clean_and_named() {
        let mut s = doc("old", 2);
        s.dirty = true;
        s.anchor = 0;
        s.goal_x = Some(40.0);
        let effect = handle_open_done(&mut s, "new text".into(), r"C:\notes\a.txt".into());
        assert_eq!(effect, Effect::Changed);
        assert_eq!(s.document, "new text");
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\a.txt"));
        assert!(!s.dirty);
        assert_eq!((s.caret, s.anchor), (0, 0));
        assert_eq!(s.goal_x, None);
    }

    /// A failed open leaves the document EXACTLY as it was - the user's
    /// unsaved work is not destroyed by a file that would not read.
    #[test]
    fn open_failed_keeps_the_document() {
        let mut s = doc("keep me", 3);
        s.dirty = true;
        let effect = handle_open_failed(
            &mut s,
            &Incident::OpenFailed {
                path: r"C:\notes\missing.txt".into(),
                kind: std::io::ErrorKind::NotFound,
            },
        );
        assert_eq!(s.document, "keep me");
        assert!(s.dirty);
        assert!(matches!(effect, Effect::Report(_)), "got {effect:?}");
    }

    /// A save succeeded: the document is clean under that name.
    #[test]
    fn save_done_clears_the_dirty_flag_and_names_the_file() {
        let mut s = doc("typed", 5);
        s.dirty = true;
        assert_eq!(
            handle_save_done(&mut s, r"C:\notes\b.txt".into()),
            Effect::Changed
        );
        assert!(!s.dirty);
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\b.txt"));
    }

    /// A failed save keeps the document dirty: do not pretend it was
    /// written. The next Exit still asks.
    #[test]
    fn save_failed_keeps_the_document_dirty() {
        let mut s = doc("typed", 5);
        s.dirty = true;
        let effect = handle_save_failed(
            &mut s,
            &Incident::SaveFailed {
                path: r"C:\notes\ro.txt".into(),
                kind: std::io::ErrorKind::PermissionDenied,
            },
        );
        assert!(s.dirty, "a failed save must not look like it worked");
        let Effect::Report(e) = effect else {
            panic!("not a report")
        };
        assert_eq!(e.title, "Save");
        assert!(matches!(
            discard_verdict(&mut s, Pending::Close),
            Verdict::Ask(_)
        ));
    }

    /// The path a save uses: the document's own file, or None when it has
    /// never been saved (the floor then needs a Save As dialog).
    #[test]
    fn save_target_is_the_file_or_none_for_untitled() {
        let mut s = state();
        assert_eq!(s.save_target(), None);
        s.file_name = Some(r"C:\notes\c.txt".into());
        assert_eq!(s.save_target(), Some(r"C:\notes\c.txt".to_owned()));
    }
}
