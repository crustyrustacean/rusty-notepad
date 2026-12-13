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
    /// Dirty Exit: ask before discarding.
    ConfirmDiscard,
    About,
    Quit,
}

pub fn handle_command(s: &mut AppState, command: Command) -> Effect {
    match command {
        Command::FileNew => {
            s.document.clear();
            s.file_name = None;
            s.dirty = false;
            Effect::Changed
        }
        Command::FileOpen => {
            // TODO(4): real file dialogs; fixed path until then.
            s.document = std::fs::read_to_string("rusty-notes.txt").unwrap_or_default();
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

pub fn handle_char(s: &mut AppState, ch: char) -> Effect {
    match ch {
        '\u{8}' => {
            s.document.pop();
        }
        '\r' => s.document.push('\n'),
        // NUL, bell, ESC: not document text.
        '\0' | '\u{7}' | '\u{1b}' => {}
        _ => s.document.push(ch),
    }
    if matches!(ch, '\0' | '\u{7}' | '\u{1b}') {
        Effect::Nothing
    } else {
        s.dirty = true;
        Effect::Changed
    }
}

pub fn handle_resize(s: &mut AppState, width: i32, height: i32) -> Effect {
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
