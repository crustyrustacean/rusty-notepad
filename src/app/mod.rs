// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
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
mod config;
mod consent;
mod edit;
mod font;
mod history;
mod notice;
#[cfg(test)]
mod testing;
mod theme;
mod view;

pub use clean::clean_text;
pub use command::{Command, MENU, Menu, MenuItem};
pub use config::{
    Config, DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_HEIGHT, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH,
};
pub use consent::{Consent, ConsentOutcome, Pending, Verdict, discard_verdict, handle_consent};
pub use edit::{
    Move, byte_offset, char_count, char_index_at, handle_backspace, handle_capture_lost,
    handle_char, handle_click, handle_delete, handle_double_click, handle_drag, handle_drag_end,
    handle_move, handle_paste, word_bounds,
};
pub use font::{DEFAULT_FONT_FAMILY, DEFAULT_FONT_TENTHS_PT, DEFAULT_FONT_WEIGHT, FontSpec};
pub use notice::{Incident, Notice, Question, Severity, about, describe};
pub use theme::{
    DARK, HIGH_CONTRAST, LIGHT, Rgba, Theme, ThemeChoice, handle_settings_changed, luma, theme_for,
    wants_dark_chrome,
};
pub use view::{
    clamp_scroll, gutter_digits, handle_resize, line_col, line_count, reveal, scroll_by,
    status_text, sync_caret, vertical_moved, visual_line_numbers,
};

/// The app's name, from `Cargo.toml` at compile time. One spelling for
/// the title bar, the About box, and whatever comes next.
pub const APP_NAME: &str = "Rusty NotePad";

// What the file dialog offers, as data. Which file types the Open and
// Save boxes list, and what a bare name gets on Save, are the app's
// to decide - a user who never opens the box still sees the choice in
// the "Save as type" list - so it is answered here, beside MENU. An
// app that edits something else changes these two constants and the
// dialog follows; the floor never names an extension.

/// One row of the file dialog's "Save as type" list: what the user
/// reads (`label`) and what matches (`pattern`), a Win32 wildcard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFilter {
    pub label: &'static str,
    pub pattern: &'static str,
}

/// Notepad is a text editor: text files, then everything.
pub const FILE_FILTERS: &[FileFilter] = &[
    FileFilter {
        label: "Text files",
        pattern: "*.txt",
    },
    FileFilter {
        label: "All files",
        pattern: "*.*",
    },
];

/// What a bare name gets on Save ("notes" -> "notes.txt"), and what the
/// dialog appends when the user omits it. No dot.
pub const DEFAULT_EXT: &str = "txt";
#[derive(Debug)]
pub struct AppState {
    pub document: String,
    history: history::History,
    pub file_name: Option<String>, // None = Untitled
    pub dirty: bool,               // unsaved changes exist
    pub width: i32,                // client size, kept current by Resize
    pub height: i32,
    pub caret: usize,  // char index into `document`; always <= char count
    pub anchor: usize, // selection start as a char index; equals `caret` when nothing is selected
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
    /// Whether the left-hand line-number gutter is shown (View > Line Numbers).
    /// A view preference, so it survives File > New and File > Open.
    pub show_line_numbers: bool,
    /// The editor's chosen font (Format > Font...). A view preference, so it
    /// survives File > New and File > Open.
    pub font: FontSpec,
    /// A pointer drag is in progress: a press started a selection and
    /// moves extend it until an Up or a lost capture ends it.
    pub dragging: bool,
    /// A question is being asked: what we were trying to do when the
    /// dirty document stopped us. The app remembers it (not the floor),
    /// so the answer is matched against the app's own memory and a
    /// second request arriving while the box is up can be refused.
    pub pending: Option<Pending>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            document: String::new(),
            history: history::History::default(),
            file_name: None,
            dirty: false,
            width: 0,
            height: 0,
            caret: 0,
            anchor: 0,
            goal_x: None,
            scroll_y: 0.0,
            view_height: 0.0,
            view_width: 0.0,
            content_height: 0.0,
            padding: 0.0,
            dpi: None,
            caret_at_last_paint: None,
            theme: Theme::default(),
            show_line_numbers: true,
            font: FontSpec::default(),
            dragging: false,
            pending: None,
        }
    }
}

impl AppState {
    /// Moves the caret. `extend` keeps the anchor so the selection grows or
    /// shrinks; otherwise the anchor follows and nothing is selected.
    pub fn move_caret(&mut self, to: usize, extend: bool) {
        self.history.break_typing();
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
//   handle_save_as_done(s, path)  Save As succeeded: the document now
//                                  lives at `path`, clean
//   handle_save_as_failed(s, incident)  it did not; the OLD name stands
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
pub fn handle_save_done(s: &mut AppState, path: String) -> Effects {
    s.file_name = Some(path);
    s.history.mark_saved();
    s.dirty = false;
    Effects::one(Effect::Changed)
}

/// The write failed. The document stays dirty; the user is told.
pub fn handle_save_failed(_s: &mut AppState, incident: &Incident) -> Effects {
    Effects::one(Effect::Report(describe(incident)))
}

/// Save As succeeded: the document is clean under its NEW path. From
/// here on, a plain Save writes there - which is the point of the
/// feature, and the only difference from `handle_save_done`.
pub fn handle_save_as_done(s: &mut AppState, path: String) -> Effects {
    handle_save_done(s, path)
}

/// Save As failed. The document keeps its OLD name and its dirty flag:
/// it did not move, and must not look like it did.
pub fn handle_save_as_failed(_s: &mut AppState, incident: &Incident) -> Effects {
    Effects::one(Effect::Report(describe(incident)))
}

/// A file was read: it becomes the document, named and clean, caret at
/// the start.
pub fn handle_open_done(s: &mut AppState, text: String, path: String) -> Effects {
    s.history = history::History::default();
    s.document = text;
    s.file_name = Some(path);
    s.dirty = false;
    s.caret = 0;
    s.anchor = 0;
    s.goal_x = None;
    s.scroll_y = 0.0;
    Effects::one(Effect::Changed)
}

/// A file could not be read. The document is untouched; the user is told.
pub fn handle_open_failed(_s: &mut AppState, incident: &Incident) -> Effects {
    Effects::one(Effect::Report(describe(incident)))
}

// Intentions for the floor to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// State changed: retitle and repaint. The title follows the state
    /// via `act` - this effect itself asks only for the repaint.
    Changed,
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
    /// `handle_save_done` or `handle_save_failed`.
    SaveDocument,
    /// Save the document under a NEW name. The floor ALWAYS asks - even
    /// when the document has a name, which is what makes this different
    /// from [`Effect::SaveDocument`] - then writes and calls
    /// `handle_save_as_done` or `handle_save_as_failed`.
    SaveDocumentAs,
    /// Put this text on the clipboard.
    CopyToClipboard(String),
    /// Read text from the clipboard and pass it to `handle_paste`. Executed
    /// borrow-free in the floor because clipboard calls can re-enter WndProc.
    Paste {
        clean: bool,
    },
    /// Open the native font chooser dialog with the current `AppState::font`.
    /// On OK, the floor applies it and calls [`handle_font_chosen`].
    ChooseFont,
    /// Take (true) or release (false) the mouse capture. A drag asks for
    /// the capture so moves keep arriving outside the client area, and
    /// its ending asks for the release. Windows may take it back first;
    /// the floor reports that to [`handle_capture_lost`].
    Capture(bool),
    Quit,
}

/// A handler's whole answer: zero or more [`Effect`]s, in the order the
/// floor executes them. Owned data. "Do nothing" is the empty list, so
/// every variant of [`Effect`] is a thing the floor does, and a handler
/// that wants a repaint and some work says both.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effects(Vec<Effect>);

impl Effects {
    /// Do nothing.
    pub fn none() -> Self {
        Self(Vec::new())
    }

    /// Exactly one effect.
    pub fn one(effect: Effect) -> Self {
        Self(vec![effect])
    }

    /// Several, in order.
    pub fn many(effects: impl IntoIterator<Item = Effect>) -> Self {
        Self(effects.into_iter().collect())
    }

    /// Append one more; the builder shape for a handler with branches.
    pub fn push(&mut self, effect: Effect) {
        self.0.push(effect);
    }

    /// Appends another handler's effects in order: the composition a
    /// wrapper needs.
    pub fn extend(&mut self, effects: impl IntoIterator<Item = Effect>) {
        self.0.extend(effects);
    }

    /// The list, to execute in order.
    pub fn as_slice(&self) -> &[Effect] {
        &self.0
    }

    /// Whether there is nothing to execute.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// By value: `for effect in effects` consumes the list - what `execute`
/// does.
impl IntoIterator for Effects {
    type Item = Effect;
    type IntoIter = std::vec::IntoIter<Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// By reference: iterate without consuming, for a test or a reader.
impl<'a> IntoIterator for &'a Effects {
    type Item = &'a Effect;
    type IntoIter = std::slice::Iter<'a, Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

pub fn handle_command(s: &mut AppState, command: Command) -> Effects {
    match command {
        // The app authorises; the floor gates each of these with
        // `may_discard(hwnd, intent)` BEFORE acting - the app never
        // discards a document on its own.
        Command::FileNew => Effects::one(Effect::NewDocument),
        // The floor shows the dialog, reads the file, calls handle_open_done.
        Command::FileOpen => Effects::one(Effect::OpenDocument),
        // Save is platform work: the floor writes and comes back through
        // handle_save_done / handle_save_failed.
        Command::FileSave => Effects::one(Effect::SaveDocument),
        // Save As is the same platform work with one difference the app
        // states here: the floor must ask for the name, every time.
        Command::FileSaveAs => Effects::one(Effect::SaveDocumentAs),
        Command::Exit => Effects::one(Effect::Quit),
        Command::Undo => s.undo(),
        Command::Redo => s.redo(),
        Command::Cut => {
            let taken = s.selected_text().to_string();
            if taken.is_empty() {
                // Nothing selected: nothing to take, nothing changes.
                Effects::none()
            } else {
                // The clipboard first, then the state change the delete
                // made: two effects, in order.
                s.delete_selection();
                Effects::many([Effect::CopyToClipboard(taken), Effect::Changed])
            }
        }
        Command::Copy => match s.selection() {
            None => Effects::none(),
            Some(_) => Effects::one(Effect::CopyToClipboard(s.selected_text().to_string())),
        },
        // The floor reads the clipboard borrow-free in `execute` and calls
        // `handle_paste` with the result.
        Command::Paste => Effects::one(Effect::Paste { clean: false }),
        Command::PasteClean => Effects::one(Effect::Paste { clean: true }),
        // The box is platform work; the WORDS are the app's, as an owned
        // Notice ([PAIN] #21, handled by construction, as ever).
        Command::About => Effects::one(Effect::Report(about())),
        Command::SelectAll => {
            s.anchor = 0;
            s.move_caret(char_count(&s.document), true);
            s.goal_x = None;
            Effects::one(Effect::CaretMoved)
        }
        Command::FormatFont => Effects::one(Effect::ChooseFont),
        Command::ViewLineNumbers => {
            s.show_line_numbers = !s.show_line_numbers;
            // Toggling the gutter changes the text wrap width, which can
            // move the caret's visual line: re-reveal on the next paint.
            s.forget_caret();
            Effects::one(Effect::Changed)
        }
    }
}

/// Applies a font chosen in `Format > Font...`. Changing the font is a view
/// preference: it never dirties the document, survives `File > New` and
/// `File > Open`, and re-reveals the caret on the next paint because line
/// height and wrap width may have changed.
pub fn handle_font_chosen(s: &mut AppState, font: FontSpec) -> Effects {
    if s.font == font {
        return Effects::none();
    }
    s.font = font;
    s.goal_x = None;
    s.forget_caret();
    Effects::one(Effect::Changed)
}

impl AppState {
    pub fn reset(&mut self) {
        self.history = history::History::default();
        self.document.clear();
        self.caret = 0;
        self.anchor = 0;
        self.file_name = None;
        self.dirty = false;
        self.goal_x = None;
        self.scroll_y = 0.0;
        self.caret_at_last_paint = None;
        self.pending = None;
    }

    /// The path a save writes: the document's own file, or None when it
    /// has never been saved and the floor needs to ask (Save As).
    pub fn save_target(&self) -> Option<String> {
        self.file_name.clone()
    }

    /// What Save As pre-fills the dialog's file box with: the current
    /// file's name, or None for an untitled document. An owned copy -
    /// the dialog pumps ([PAIN] #20), so nothing borrowed may cross it.
    pub fn save_as_suggestion(&self) -> Option<String> {
        self.file_name.clone()
    }

    /// Makes the next paint reveal the caret even if its index is unchanged,
    /// as after a resize reflows the text.
    pub fn forget_caret(&mut self) {
        self.caret_at_last_paint = None;
    }
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::testing::{doc, state};
    use super::*;

    // ---- file filters: the app's, as data --------------------------------

    /// Notepad is a text editor: it offers text files, then
    /// everything, and a bare name on Save gets `.txt`.
    #[test]
    fn notepad_filters_text_and_everything() {
        assert_eq!(
            FILE_FILTERS,
            &[
                FileFilter {
                    label: "Text files",
                    pattern: "*.txt",
                },
                FileFilter {
                    label: "All files",
                    pattern: "*.*",
                },
            ]
        );
        assert_eq!(DEFAULT_EXT, "txt");
    }

    /// The dialog builds its buffer by walking pairs; a filter with an
    /// embedded NUL would end the string early and silently truncate
    /// every filter after it.
    #[test]
    fn no_filter_contains_a_nul() {
        for f in FILE_FILTERS {
            assert!(!f.label.contains('\0'), "{f:?}");
            assert!(!f.pattern.contains('\0'), "{f:?}");
        }
        assert!(!DEFAULT_EXT.contains('\0'));
    }

    // --- Effects: the handler answer is a LIST ----------------------------

    #[test]
    fn empty_effects_execute_nothing() {
        let e = Effects::none();
        assert!(e.is_empty());
        assert!(e.as_slice().is_empty());
        assert_eq!(e, Effects::default());
    }

    #[test]
    fn one_effect_is_a_list_of_one() {
        let e = Effects::one(Effect::CaretMoved);
        assert!(!e.is_empty());
        assert_eq!(e.as_slice(), [Effect::CaretMoved]);
    }

    #[test]
    fn effects_keep_their_order() {
        let e = Effects::many([Effect::Report(about()), Effect::CaretMoved]);
        assert_eq!(e.as_slice(), [Effect::Report(about()), Effect::CaretMoved]);
    }

    #[test]
    fn push_and_extend_build_a_handler_answer() {
        let mut e = Effects::one(Effect::CopyToClipboard("x".into()));
        e.push(Effect::CaretMoved);
        e.extend(Effects::one(Effect::Changed));
        assert_eq!(
            e.as_slice(),
            [
                Effect::CopyToClipboard("x".into()),
                Effect::CaretMoved,
                Effect::Changed
            ]
        );
    }

    #[test]
    fn effects_iterate_by_value_and_by_reference() {
        let e = Effects::many([Effect::CaretMoved, Effect::Changed]);
        let by_value: Vec<Effect> = e.into_iter().collect();
        assert_eq!(by_value, vec![Effect::CaretMoved, Effect::Changed]);
        let e = Effects::many([Effect::CaretMoved, Effect::Changed]);
        let by_ref: Vec<&Effect> = (&e).into_iter().collect();
        assert_eq!(by_ref, vec![&Effect::CaretMoved, &Effect::Changed]);
    }

    #[test]
    fn nothing_to_do_is_the_empty_list_not_a_variant() {
        // The smell this removes: an arm the floor could forget. "Nothing"
        // is expressed as no effects at all - and a handler that DID
        // something does not read back as empty.
        let e: Effects = Effects::none();
        assert_eq!((&e).into_iter().next(), None);
        let e = Effects::one(Effect::CaretMoved);
        assert_eq!((&e).into_iter().next(), Some(&Effect::CaretMoved));
    }

    #[test]
    fn save_clears_dirty_and_names_file() {
        // The app only expresses the intention; it never touches the disk,
        // and the document is NOT clean until the floor reports the write.
        let mut s = state();
        s.document = "hello".into();
        s.dirty = true;
        assert_eq!(
            handle_command(&mut s, Command::FileSave),
            Effects::one(Effect::SaveDocument)
        );
        assert!(s.dirty, "clean before the write happened");
        assert_eq!(
            handle_save_done(&mut s, r"C:\notes\hello.txt".into()),
            Effects::one(Effect::Changed)
        );
        assert!(!s.dirty);
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\hello.txt"));
    }

    #[test]
    fn exit_clean_quits_dirty_asks() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::Exit),
            Effects::one(Effect::Quit)
        );
        s.dirty = true;
        // Exit on a dirty document is still just "quit" from the app's
        // side; the gate is discard_verdict, tested below.
        assert_eq!(
            handle_command(&mut s, Command::Exit),
            Effects::one(Effect::Quit)
        );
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
            Effects::one(Effect::NewDocument)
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
            Effects::one(Effect::CopyToClipboard("hello".into()))
        );
        assert_eq!(s.document, "hello world");
        assert_eq!((s.caret, s.anchor), (5, 0)); // selection intact
        assert!(!s.dirty);
    }

    #[test]
    fn copy_with_no_selection_is_a_noop() {
        let mut s = doc("hello", 2);
        assert_eq!(handle_command(&mut s, Command::Copy), Effects::none());
    }

    #[test]
    fn cut_copies_and_deletes_the_selection() {
        let mut s = doc("hello world", 5);
        s.anchor = 0;
        assert_eq!(
            handle_command(&mut s, Command::Cut),
            Effects::many([Effect::CopyToClipboard("hello".into()), Effect::Changed,])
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
            Effects::many([Effect::CopyToClipboard("hello".into()), Effect::Changed,])
        );
        assert_eq!(s.document, " world");
        assert_eq!((s.caret, s.anchor), (0, 0));
    }

    #[test]
    fn cut_with_no_selection_is_a_noop() {
        let mut s = doc("hello", 2);
        assert_eq!(handle_command(&mut s, Command::Cut), Effects::none());
        assert_eq!(s.document, "hello");
    }

    /// Paste and Paste Clean are platform work (reading the clipboard may
    /// re-enter WndProc), so the app returns an `Effect` and the floor
    /// executes it borrow-free before calling `handle_paste`.
    #[test]
    fn paste_commands_request_clipboard_read_as_effects() {
        let mut s = doc("hello", 5);
        assert_eq!(
            handle_command(&mut s, Command::Paste),
            Effects::one(Effect::Paste { clean: false })
        );
        assert_eq!(
            handle_command(&mut s, Command::PasteClean),
            Effects::one(Effect::Paste { clean: true })
        );
        assert_eq!(s.document, "hello");
        assert!(!s.dirty);
    }

    #[test]
    fn select_all_selects_the_whole_document() {
        let mut s = doc("abc\ndef", 5);
        assert_eq!(
            handle_command(&mut s, Command::SelectAll),
            Effects::one(Effect::CaretMoved)
        );
        assert_eq!(s.selection(), Some(0..7));
        assert_eq!((s.anchor, s.caret), (0, 7));
    }

    #[test]
    fn select_all_on_an_empty_document_selects_nothing() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::SelectAll),
            Effects::one(Effect::CaretMoved)
        );
        assert_eq!(s.selection(), None);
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

    /// reset clears the WHOLE view: scroll, goal column, the caret
    /// memory. (The parked surrogate half is the floor's state, cleared
    /// by `WindowBundle::reset_document` alongside this.)
    #[test]
    fn reset_clears_the_view() {
        let mut s = doc("long\nline", 5);
        s.scroll_y = 120.0;
        s.goal_x = Some(88.0);
        s.reset();
        assert_eq!(s.scroll_y, 0.0);
        assert_eq!(s.goal_x, None);
        assert_eq!(s.caret_at_last_paint, None);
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
        let effects = handle_open_done(&mut s, "new text".into(), r"C:\notes\a.txt".into());
        assert_eq!(effects, Effects::one(Effect::Changed));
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
        let effects = handle_open_failed(
            &mut s,
            &Incident::OpenFailed {
                path: r"C:\notes\missing.txt".into(),
                kind: std::io::ErrorKind::NotFound,
            },
        );
        assert_eq!(s.document, "keep me");
        assert!(s.dirty);
        assert!(
            matches!(effects.as_slice(), [Effect::Report(_)]),
            "got {effects:?}"
        );
    }

    /// A save succeeded: the document is clean under that name.
    #[test]
    fn save_done_clears_the_dirty_flag_and_names_the_file() {
        let mut s = doc("typed", 5);
        s.dirty = true;
        assert_eq!(
            handle_save_done(&mut s, r"C:\notes\b.txt".into()),
            Effects::one(Effect::Changed)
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
        let effects = handle_save_failed(
            &mut s,
            &Incident::SaveFailed {
                path: r"C:\notes\ro.txt".into(),
                kind: std::io::ErrorKind::PermissionDenied,
            },
        );
        assert!(s.dirty, "a failed save must not look like it worked");
        let [Effect::Report(e)] = effects.as_slice() else {
            panic!("not a report: {effects:?}")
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

    // ---- Save As: always the dialog, never the current path ----------------
    //
    // Save writes to the document's path and only asks when there is
    // none. Save As asks EVERY time - that is the whole feature: the
    // one way a named document gets written somewhere else.

    /// Save As is a different Effect from Save, on a document that
    /// already has a name - where Save would write silently.
    #[test]
    fn save_as_asks_even_when_the_document_has_a_name() {
        let mut s = doc("typed", 5);
        s.dirty = true;
        s.file_name = Some(r"C:\notes\old.txt".into());
        assert_eq!(
            handle_command(&mut s, Command::FileSave),
            Effects::one(Effect::SaveDocument)
        );
        assert_eq!(
            handle_command(&mut s, Command::FileSaveAs),
            Effects::one(Effect::SaveDocumentAs)
        );
        // Authorising is not saving: nothing has changed yet.
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\old.txt"));
        assert!(s.dirty);
    }

    /// Save As on an UNTITLED document is the same request - there is
    /// no name to fall back on, and nothing to special-case.
    #[test]
    fn save_as_on_an_untitled_document_is_the_same_request() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::FileSaveAs),
            Effects::one(Effect::SaveDocumentAs)
        );
        assert_eq!(s.file_name, None);
    }

    /// A clean document can be Save-As'd too: the new file gets the
    /// text, and the document is now THAT file, still clean.
    #[test]
    fn save_as_done_renames_a_clean_document_and_keeps_it_clean() {
        let mut s = doc("same text", 0);
        s.file_name = Some(r"C:\notes\old.txt".into());
        assert!(!s.dirty);
        assert_eq!(
            handle_save_as_done(&mut s, r"C:\notes\new.txt".into()),
            Effects::one(Effect::Changed)
        );
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\new.txt"));
        assert!(!s.dirty);
        assert_eq!(s.title(), "new.txt \u{2014} Rusty NotePad");
    }

    /// A Save As that failed keeps the OLD name and the dirty flag:
    /// the document did not move, and must not look like it did.
    #[test]
    fn save_as_failed_keeps_the_old_name_and_stays_dirty() {
        let mut s = doc("typed", 5);
        s.dirty = true;
        s.file_name = Some(r"C:\notes\old.txt".into());
        let effects = handle_save_as_failed(
            &mut s,
            &Incident::SaveFailed {
                path: r"C:\notes\new.txt".into(),
                kind: std::io::ErrorKind::PermissionDenied,
            },
        );
        assert_eq!(s.file_name.as_deref(), Some(r"C:\notes\old.txt"));
        assert!(s.dirty);
        let [Effect::Report(e)] = effects.as_slice() else {
            panic!("not a report: {effects:?}")
        };
        assert_eq!(e.title, "Save");
    }

    /// The name Save As offers in the dialog's file box: the current
    /// file's, so "name.txt -> name-v2.txt" is one edit, not a retype.
    #[test]
    fn save_as_suggests_the_current_name_and_nothing_for_untitled() {
        let mut s = state();
        assert_eq!(s.save_as_suggestion(), None);
        s.file_name = Some(r"C:\notes\old.txt".into());
        assert_eq!(s.save_as_suggestion(), Some(r"C:\notes\old.txt".to_owned()));
    }

    #[test]
    fn view_line_numbers_defaults_on_toggles_and_survives_new_and_open() {
        let mut s = AppState::default();
        assert!(s.show_line_numbers, "line numbers start enabled");

        assert_eq!(
            handle_command(&mut s, Command::ViewLineNumbers),
            Effects::one(Effect::Changed)
        );
        assert!(!s.show_line_numbers);

        // View preference survives File > New and File > Open.
        s.reset();
        assert!(!s.show_line_numbers);
        handle_open_done(&mut s, "hello\nworld".into(), "a.txt".into());
        assert!(!s.show_line_numbers);

        assert_eq!(
            handle_command(&mut s, Command::ViewLineNumbers),
            Effects::one(Effect::Changed)
        );
        assert!(s.show_line_numbers);
    }
}

#[cfg(test)]
mod history_tests {
    use super::{testing::doc, *};

    fn shortcut(s: &mut AppState, key: char) -> Effects {
        let command = Command::ALL
            .iter()
            .find(|c| c.accel() == Some((key, true, false)))
            .unwrap_or_else(|| panic!("missing Ctrl+{key}"));
        handle_command(s, *command)
    }

    #[test]
    fn typing_groups_until_navigation_or_newline() {
        let mut s = AppState::default();
        for c in "a😀".chars() {
            handle_char(&mut s, c);
        }
        s.move_caret(0, false);
        s.move_caret(2, false);
        for c in "bc\rd".chars() {
            handle_char(&mut s, c);
        }
        for want in ["a😀bc\n", "a😀bc", "a😀", ""] {
            assert_eq!(shortcut(&mut s, 'Z').as_slice(), &[Effect::Changed]);
            assert_eq!(s.document, want);
        }
        assert!(!s.dirty);
        assert!(shortcut(&mut s, 'Z').is_empty());
        for want in ["a😀", "a😀bc", "a😀bc\n", "a😀bc\nd"] {
            shortcut(&mut s, 'Y');
            assert_eq!(s.document, want);
        }
        assert!(shortcut(&mut s, 'Y').is_empty());
    }

    #[test]
    fn replacement_restores_backwards_selection_and_replays_clean_text() {
        let mut s = doc("é😀x!", 3);
        s.move_caret(1, true);
        handle_paste(&mut s, "…\r\nΩ", true);
        shortcut(&mut s, 'Z');
        assert_eq!((&*s.document, s.caret, s.anchor), ("é😀x!", 1, 3));
        shortcut(&mut s, 'Y');
        assert_eq!((&*s.document, s.caret, s.anchor), ("é...\nΩ!", 6, 6));
    }

    #[test]
    fn cut_delete_backspace_and_paste_are_independent_steps() {
        let mut s = doc("a😀b", 1);
        handle_delete(&mut s);
        handle_backspace(&mut s);
        handle_paste(&mut s, "xy", false);
        handle_command(&mut s, Command::SelectAll);
        handle_command(&mut s, Command::Cut);
        for want in ["xyb", "b", "ab", "a😀b"] {
            assert_eq!(shortcut(&mut s, 'Z').as_slice(), &[Effect::Changed]);
            assert_eq!(s.document, want);
        }
        for want in ["ab", "b", "xyb", ""] {
            assert_eq!(shortcut(&mut s, 'Y').as_slice(), &[Effect::Changed]);
            assert_eq!(s.document, want);
        }
    }

    #[test]
    fn saves_mark_history_and_a_fork_cannot_look_saved() {
        let mut s = AppState::default();
        handle_char(&mut s, 'a');
        handle_save_as_done(&mut s, "a.txt".into());
        handle_char(&mut s, 'b');
        shortcut(&mut s, 'Z');
        assert_eq!(s.document, "a");
        assert!(!s.dirty);
        shortcut(&mut s, 'Y');
        assert!(s.dirty);
        handle_save_done(&mut s, "a.txt".into());
        shortcut(&mut s, 'Z');
        assert!(s.dirty);
        handle_delete(&mut s);
        shortcut(&mut s, 'Y');
        assert!(!s.dirty);
        shortcut(&mut s, 'Z');
        handle_char(&mut s, 'c');
        assert!(shortcut(&mut s, 'Y').is_empty());
        shortcut(&mut s, 'Z');
        shortcut(&mut s, 'Y');
        assert_eq!(s.document, "ac");
        assert!(s.dirty);
    }

    #[test]
    fn new_and_open_drop_both_directions() {
        for open in [false, true] {
            let mut s = AppState::default();
            handle_char(&mut s, 'x');
            handle_paste(&mut s, "y", false);
            shortcut(&mut s, 'Z');
            if open {
                handle_open_done(&mut s, "file".into(), "f".into());
            } else {
                s.reset();
            }
            assert!(shortcut(&mut s, 'Z').is_empty());
            assert!(shortcut(&mut s, 'Y').is_empty());
        }
    }

    #[test]
    fn format_font_command_and_chosen_font_lifecycle() {
        let mut s = AppState {
            goal_x: Some(42.0),
            ..Default::default()
        };
        assert_eq!(
            handle_command(&mut s, Command::FormatFont).as_slice(),
            &[Effect::ChooseFont]
        );

        // Picking the exact same font is a no-op.
        assert!(handle_font_chosen(&mut s, FontSpec::default()).is_empty());
        assert_eq!(s.goal_x, Some(42.0));

        // Picking a new font updates state, clears goal_x, keeps doc clean.
        let bigger = FontSpec::new("Segoe UI", 240, 700, true);
        assert_eq!(
            handle_font_chosen(&mut s, bigger.clone()).as_slice(),
            &[Effect::Changed]
        );
        assert_eq!(s.font, bigger);
        assert_eq!(s.goal_x, None);
        assert!(!s.dirty);

        // View preference: survives File > New (reset) and File > Open.
        s.reset();
        assert_eq!(s.font, bigger);
        handle_open_done(&mut s, "hello".into(), "a.txt".into());
        assert_eq!(s.font, bigger);
    }
}
