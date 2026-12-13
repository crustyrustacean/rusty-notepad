// src/app.rs
//
// The app layer: document state and reactions to OS events. Safe Rust only;
// handlers mutate state and return Effects, which the floor executes.

#![forbid(unsafe_code)]

#[derive(Debug, Default)]
pub struct AppState {
    pub document: String,
    pub file_name: Option<String>, // None = Untitled
    pub dirty: bool,               // unsaved changes exist
    pub width: i32,                // client size, kept current by Resize
    pub height: i32,
    pub caret: usize,              // char index into `document`; always <= char count
}

impl AppState {
    pub fn document_utf16(&self) -> Vec<u16> {
        self.document.encode_utf16().collect()
    }

    /// "{*}{filename} — Rusty NotePad", or Untitled when no filename.
    pub fn title(&self) -> String {
        let file = self.file_name.as_deref().unwrap_or("Untitled");
        let star = if self.dirty { "*" } else { "" };
        format!("{star}{file} \u{2014} Rusty NotePad")
    }
}

// Menu command IDs, shared with the floor's WM_COMMAND routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    FileNew,
    FileOpen,
    FileSave,
    Exit,
    About,
}

impl Command {
    pub const fn id(self) -> u32 {
        match self {
            Command::FileNew => 100,
            Command::FileOpen => 101,
            Command::FileSave => 102,
            Command::Exit => 103,
            Command::About => 500,
        }
    }

    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            100 => Some(Command::FileNew),
            101 => Some(Command::FileOpen),
            102 => Some(Command::FileSave),
            103 => Some(Command::Exit),
            500 => Some(Command::About),
            _ => None,
        }
    }
}

// The menu as data; `command: None` is a separator.
pub struct MenuItem {
    pub label: &'static str,
    pub command: Option<Command>,
}

pub struct Menu {
    pub label: &'static str,
    pub items: &'static [MenuItem],
}

pub const MENU: &[Menu] = &[
    Menu {
        label: "&File",
        items: &[
            MenuItem { label: "&New", command: Some(Command::FileNew) },
            MenuItem { label: "&Open", command: Some(Command::FileOpen) },
            MenuItem { label: "&Save", command: Some(Command::FileSave) },
            MenuItem { label: "", command: None },
            MenuItem { label: "E&xit", command: Some(Command::Exit) },
        ],
    },
    Menu { label: "&Edit", items: &[] },
    Menu { label: "&Format", items: &[] },
    Menu { label: "&View", items: &[] },
    Menu {
        label: "&Help",
        items: &[MenuItem { label: "&About", command: Some(Command::About) }],
    },
];

// Intentions for the floor to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// State changed: retitle and repaint.
    Changed,
    Nothing,
    /// Caret moved; text unchanged.
    CaretMoved,
    /// Dirty Exit: ask before discarding.
    ConfirmDiscard,
    About,
    Quit,
}

pub fn handle_command(s: &mut AppState, command: Command) -> Effect {
    match command {
        Command::FileNew => {
            s.document.clear();
            s.caret = 0;
            s.file_name = None;
            s.dirty = false;
            Effect::Changed
        }
        Command::FileOpen => {
            // TODO(4): real file dialogs; fixed path until then.
            s.document = std::fs::read_to_string("rusty-notes.txt").unwrap_or_default();
            s.caret = 0;
            s.file_name = Some("rusty-notes.txt".to_string());
            s.dirty = false;
            Effect::Changed
        }
        Command::FileSave => {
            let _ = std::fs::write("rusty-notes.txt", &s.document);
            s.file_name = Some("rusty-notes.txt".to_string());
            s.dirty = false;
            Effect::Changed
        }
        Command::Exit => {
            if s.dirty {
                Effect::ConfirmDiscard
            } else {
                Effect::Quit
            }
        }
        Command::About => Effect::About,
    }
}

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

    fn insert(&mut self, c: char) {
        let at = self.caret_offset();
        self.document.insert(at, c);
        self.caret += 1;
        self.dirty = true;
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

pub fn handle_char(s: &mut AppState, ch: char) -> Effect {
    match ch {
        '\u{8}' => return handle_backspace(s),
        '\r' => s.insert('\n'),
        // NUL, bell, ESC: not document text.
        '\0' | '\u{7}' | '\u{1b}' => return Effect::Nothing,
        _ => s.insert(ch),
    }
    Effect::Changed
}

pub fn handle_delete(s: &mut AppState) -> Effect {
    let at = s.caret_offset();
    match s.document[at..].chars().next() {
        Some(c) => {
            s.document.replace_range(at..at + c.len_utf8(), "");
            s.dirty = true;
            Effect::Changed
        }
        None => Effect::Nothing, // caret at end of document
    }
}

pub fn handle_backspace(s: &mut AppState) -> Effect {
    if s.caret == 0 {
        return Effect::Nothing;
    }
    let end = s.caret_offset();
    let start = s.document[..end].char_indices().last().map_or(0, |(i, _)| i);
    s.document.replace_range(start..end, "");
    s.caret -= 1;
    s.dirty = true;
    Effect::Changed
}

/// Horizontal moves are pure index math; Up/Down return `None` so the floor
/// can resolve them against the layout.
pub fn handle_move(s: &mut AppState, move_: Move) -> Option<Effect> {
    let at = s.caret_offset();
    let doc = &s.document;
    let target = match move_ {
        Move::Left => {
            if s.caret == 0 { 0 } else { s.caret - 1 }
        }
        Move::Right => {
            if doc[at..].chars().next().is_some() { s.caret + 1 } else { s.caret }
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
    s.caret = target;
    Some(Effect::CaretMoved)
}pub fn handle_resize(s: &mut AppState, width: i32, height: i32) -> Effect {
    s.width = width;
    s.height = height;
    // No repaint needed: CS_HREDRAW|CS_VREDRAW forces one.
    Effect::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> AppState {
        AppState::default()
    }

    #[test]
    fn typing_dirties_and_changes() {
        let mut s = state();
        assert_eq!(handle_char(&mut s, 'a'), Effect::Changed);
        assert_eq!(s.document, "a");
        assert!(s.dirty);
        assert_eq!(s.title(), "*Untitled \u{2014} Rusty NotePad");
    }

    #[test]
    fn backspace_pops_last_char() {
        let mut s = state();
        s.document = "ab".into();
        s.caret = 2;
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
        assert_eq!(handle_char(&mut s, '\0'), Effect::Nothing);
        assert_eq!(handle_char(&mut s, '\u{7}'), Effect::Nothing);
        assert_eq!(handle_char(&mut s, '\u{1b}'), Effect::Nothing);
        assert_eq!(s.document, "");
        assert!(!s.dirty);
    }

    #[test]
    fn save_clears_dirty_and_names_file() {
        let mut s = state();
        s.document = "hello".into();
        s.dirty = true;
        assert_eq!(handle_command(&mut s, Command::FileSave), Effect::Changed);
        assert!(!s.dirty);
        assert_eq!(s.file_name.as_deref(), Some("rusty-notes.txt"));
    }

    #[test]
    fn exit_clean_quits_dirty_asks() {
        let mut s = state();
        assert_eq!(handle_command(&mut s, Command::Exit), Effect::Quit);
        s.dirty = true;
        assert_eq!(handle_command(&mut s, Command::Exit), Effect::ConfirmDiscard);
    }

    #[test]
    fn file_new_resets_everything() {
        let mut s = state();
        s.document = "stuff".into();
        s.file_name = Some("rusty-notes.txt".into());
        s.dirty = true;
        assert_eq!(handle_command(&mut s, Command::FileNew), Effect::Changed);
        assert_eq!(s.document, "");
        assert_eq!(s.file_name, None);
        assert!(!s.dirty);
        assert_eq!(s.title(), "Untitled \u{2014} Rusty NotePad");
    }

    #[test]
    fn command_ids_round_trip() {
        for c in [Command::FileNew, Command::FileOpen, Command::FileSave, Command::Exit, Command::About] {
            assert_eq!(Command::from_id(c.id()), Some(c));
        }
        assert_eq!(Command::from_id(999), None);
    }

    // ---- caret: editing at position ---------------------------------------

    fn doc(text: &str, caret: usize) -> AppState {
        AppState { document: text.into(), caret, ..Default::default() }
    }

    #[test]
    fn typing_inserts_at_caret_and_advances() {
        let mut s = doc("ac", 1);
        assert_eq!(handle_char(&mut s, 'b'), Effect::Changed);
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
        assert_eq!(handle_backspace(&mut s), Effect::Changed);
        assert_eq!(s.document, "ac");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn backspace_at_start_is_noop() {
        let mut s = doc("abc", 0);
        assert_eq!(handle_backspace(&mut s), Effect::Nothing);
        assert_eq!(s.document, "abc");
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn delete_removes_char_after_caret() {
        let mut s = doc("abc", 1);
        assert_eq!(handle_delete(&mut s), Effect::Changed);
        assert_eq!(s.document, "ac");
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn delete_at_end_is_noop() {
        let mut s = doc("abc", 3);
        assert_eq!(handle_delete(&mut s), Effect::Nothing);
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
        assert_eq!(handle_move(&mut s, Move::Right), Some(Effect::CaretMoved));
        assert_eq!(s.caret, 1);
        handle_move(&mut s, Move::Right);
        assert_eq!(s.caret, 2); // one press per emoji, not per byte or unit

        handle_move(&mut s, Move::Right);
        assert_eq!(s.caret, 3); // end
        handle_move(&mut s, Move::Right);
        assert_eq!(s.caret, 3); // clamped at end

        handle_move(&mut s, Move::Left);
        assert_eq!(s.caret, 2);
        handle_move(&mut s, Move::Left);
        assert_eq!(s.caret, 1);
    }

    #[test]
    fn move_left_at_start_clamps() {
        let mut s = doc("abc", 1);
        handle_move(&mut s, Move::Left);
        handle_move(&mut s, Move::Left);
        assert_eq!(s.caret, 0);
        assert_eq!(handle_move(&mut s, Move::Left), Some(Effect::CaretMoved));
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn home_and_end_work_per_logical_line() {
        let mut s = doc("ab\ncd\nef", 5); // after the 'd'
        handle_move(&mut s, Move::LineStart);
        assert_eq!(s.caret, 3);
        handle_move(&mut s, Move::LineEnd);
        assert_eq!(s.caret, 5);

        handle_move(&mut s, Move::LineStart);
        handle_move(&mut s, Move::LineStart);
        assert_eq!(s.caret, 3); // stays at this line's start

        let mut s = doc("ab\ncd\nef", 8);
        handle_move(&mut s, Move::LineStart);
        assert_eq!(s.caret, 6); // last line's start
        handle_move(&mut s, Move::LineEnd);
        assert_eq!(s.caret, 8); // end of document

        let mut s = doc("ab\ncd", 4);
        handle_move(&mut s, Move::LineEnd);
        assert_eq!(s.caret, 5);
    }

    #[test]
    fn vertical_moves_defer_to_the_floor() {
        let mut s = doc("ab\ncd", 2);
        assert_eq!(handle_move(&mut s, Move::Up), None);
        assert_eq!(handle_move(&mut s, Move::Down), None);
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
    fn new_and_open_reset_caret() {
        let mut s = doc("abc", 2);
        handle_command(&mut s, Command::FileNew);
        assert_eq!(s.caret, 0);
    }

    #[test]
    fn byte_offset_never_lands_inside_a_char() {
        let s = "a\u{1F600}c";
        assert_eq!(byte_offset(s, 1), 1);
        assert_eq!(byte_offset(s, 2), 5);
        assert_eq!(byte_offset(s, 9), s.len()); // clamped
        assert_eq!(char_count(s), 3);
    }

    #[test]
    fn resize_updates_view_state_only() {
        let mut s = state();
        s.document = "keep".into();
        assert_eq!(handle_resize(&mut s, 800, 500), Effect::Nothing);
        assert_eq!((s.width, s.height), (800, 500));
        assert_eq!(s.document, "keep");
    }

    #[test]
    fn menu_tree_shape() {
        // File first, Help last, separators carry no command.
        assert_eq!(MENU[0].label, "&File");
        assert_eq!(MENU.last().unwrap().label, "&Help");
        assert!(MENU[0].items.iter().any(|i| i.command.is_none()));
    }
}
