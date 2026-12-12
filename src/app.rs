// ============================================================================
// rusty-notepad -- src/app.rs -- the app layer.
// ============================================================================
//
// Document state, view state, and the app's reactions to OS events. SAFE Rust
// only: #![forbid(unsafe_code)] plus the absence of any windows::Win32
// import makes the OS unreachable from this file. Handlers MUTATE STATE and
// return Effects (intentions); the floor executes them. The app decides, the
// floor acts: no handler code draws, and no floor code ever decides.
//
// Because nothing here touches the OS, the whole state machine is
// unit-testable with plain cargo test.
//
// Terminology (kept front of mind):
//   - Document state: what the app is ABOUT (the text).
//   - View state: how you're LOOKING at it (client size).
//   - Platform state: what the OS owns (HWND, DC, menu) -- lives in `win`,
//     never here.

#![forbid(unsafe_code)]

// ----------------------------------------------------------------------------
// Per-window state. The window is a pure function of this.
#[derive(Debug, Default)]
pub struct AppState {
    pub document: String,
    pub file_name: Option<String>, // None = Untitled
    pub dirty: bool,               // unsaved changes exist
    pub width: i32,                // client size, kept current by Resize
    pub height: i32,
}

impl AppState {
    /// What the title bar should read right now: filename + dirty star.
    /// The title is a pure function of state; the floor displays it.
    /// Owned UTF-16 summary of the document for the floor's painter.
    /// Part of the airlock contract: owned data crosses every boundary.
    pub fn document_utf16(&self) -> Vec<u16> {
        self.document.encode_utf16().collect()
    }

    pub fn title(&self) -> String {
        let file = self.file_name.as_deref().unwrap_or("Untitled");
        let star = if self.dirty { "*" } else { "" };
        format!("{star}{file} \u{2014} Rusty NotePad")
    }
}

// ----------------------------------------------------------------------------
// Commands: the app's chosen IDs for menu items. The floor renders the menu
// with these IDs and routes WM_COMMAND's low word here.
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

// ----------------------------------------------------------------------------
// The menu, declared as data. The floor walks this tree with AppendMenuW --
// the app knows WHAT the menu says, the floor knows HOW it becomes Win32.
pub struct MenuItem {
    pub label: &'static str,
    pub command: Option<Command>, // None = separator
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
            MenuItem { label: "", command: None }, // separator
            MenuItem { label: "E&xit", command: Some(Command::Exit) },
        ],
    },
    Menu {
        label: "&Edit",
        items: &[],
    },
    Menu {
        label: "&Format",
        items: &[],
    },
    Menu {
        label: "&View",
        items: &[],
    },
    Menu {
        label: "&Help",
        items: &[MenuItem { label: "&About", command: Some(Command::About) }],
    },
];

// ----------------------------------------------------------------------------
// Effects: intentions the app hands back for the floor to execute.
// The app decides; the floor acts. No app code draws; no floor code decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// State changed: retitle and repaint.
    Changed,
    /// Nothing state-visible happened (e.g. swallowed command, ignored key).
    Nothing,
    /// Ask "discard unsaved changes?" before quitting (dirty Exit).
    ConfirmDiscard,
    /// Show the About box.
    About,
    /// Quit the message loop (PostQuitMessage).
    Quit,
}

// ----------------------------------------------------------------------------
// Handlers: pure state + effect. One function per message family, so each
pub fn handle_command(s: &mut AppState, command: Command) -> Effect {
// stays small and each is directly testable.

    match command {
        Command::FileNew => {
            s.document.clear();
            s.file_name = None;
            s.dirty = false;
            Effect::Changed
        }
        Command::FileOpen => {
            // Roadmap item 4 (real dialogs) will replace the fixed path.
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
        // NUL, bell, ESC: not document text; ignore without dirtying.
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
    // CS_HREDRAW|CS_VREDRAW on the class forces the full repaint; no
    // InvalidateRect needed here. (The old software renderer had to
    // reallocate its whole DIB backbuffer on every resize -- one of the
    // quiet costs of the handmade approach.)
    Effect::Nothing
}

// ============================================================================
// Tests: the state machine runs with no OS attached.
// ============================================================================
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
