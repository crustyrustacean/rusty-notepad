// src/app.rs
//
// The app layer: document state and reactions to OS events. Safe Rust only;
// handlers mutate state and return Effects, which the floor executes.

#![forbid(unsafe_code)]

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

// Menu command IDs, shared with the floor's WM_COMMAND routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    FileNew,
    FileOpen,
    FileSave,
    Exit,
    Cut,
    Copy,
    Paste,
    PasteClean,
    SelectAll,
    About,
}

impl Command {
    pub const fn id(self) -> u32 {
        match self {
            Command::FileNew => 100,
            Command::FileOpen => 101,
            Command::FileSave => 102,
            Command::Exit => 103,
            Command::Cut => 200,
            Command::Copy => 201,
            Command::Paste => 202,
            Command::PasteClean => 204,
            Command::SelectAll => 203,
            Command::About => 500,
        }
    }

    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            100 => Some(Command::FileNew),
            101 => Some(Command::FileOpen),
            102 => Some(Command::FileSave),
            103 => Some(Command::Exit),
            200 => Some(Command::Cut),
            201 => Some(Command::Copy),
            202 => Some(Command::Paste),
            204 => Some(Command::PasteClean),
            203 => Some(Command::SelectAll),
            500 => Some(Command::About),
            _ => None,
        }
    }

    /// Every command, for the floor to build its accelerator table.
    pub const ALL: &'static [Command] = &[
        Command::FileNew,
        Command::FileOpen,
        Command::FileSave,
        Command::Exit,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::PasteClean,
        Command::SelectAll,
        Command::About,
    ];

    /// The keyboard shortcut as (ASCII key, Ctrl, Shift), if the command has one.
    pub const fn accel(self) -> Option<(char, bool, bool)> {
        match self {
            Command::Cut => Some(('X', true, false)),
            Command::Copy => Some(('C', true, false)),
            Command::Paste => Some(('V', true, false)),
            Command::PasteClean => Some(('V', true, true)),
            Command::SelectAll => Some(('A', true, false)),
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
            MenuItem {
                label: "&New",
                command: Some(Command::FileNew),
            },
            MenuItem {
                label: "&Open",
                command: Some(Command::FileOpen),
            },
            MenuItem {
                label: "&Save",
                command: Some(Command::FileSave),
            },
            MenuItem {
                label: "",
                command: None,
            },
            MenuItem {
                label: "E&xit",
                command: Some(Command::Exit),
            },
        ],
    },
    Menu {
        label: "&Edit",
        items: &[
            MenuItem {
                label: "Cu&t",
                command: Some(Command::Cut),
            },
            MenuItem {
                label: "&Copy",
                command: Some(Command::Copy),
            },
            MenuItem {
                label: "&Paste",
                command: Some(Command::Paste),
            },
            MenuItem {
                label: "Paste Cle&an",
                command: Some(Command::PasteClean),
            },
            MenuItem {
                label: "",
                command: None,
            },
            MenuItem {
                label: "Select &All",
                command: Some(Command::SelectAll),
            },
        ],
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
        items: &[MenuItem {
            label: "&About",
            command: Some(Command::About),
        }],
    },
];

// ---------------------------------------------------------------------------
// Errors
//
// The app words every message the user reads; the floor only classifies a
// failure into an `Incident` - plain data, no std::io::Error or HRESULT
// crosses - and `describe` turns that into a `Notice`, a pure function
// with tests. The floor's `win/message.rs` shows the result and never
// invents a word.
// ---------------------------------------------------------------------------

/// How serious a [`Notice`] is. The app picks the severity; the floor
/// picks the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Something failed; nothing was lost.
    Error,
    /// Something might be wrong; the user decides.
    Warning,
    /// The app needs an answer before it can continue.
    Question,
    /// Nothing is wrong; the user asked to know something (About).
    Info,
}

/// A question's shape, as the app specifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Two buttons: do it, or back out.
    YesNo,
    /// Three buttons, in the order the OS shows them: Yes, No, Cancel.
    /// The app's wording decides what Yes and No MEAN; see
    /// [`Incident::UnsavedChanges`], where Yes = save, No = don't.
    YesNoCancel,
}

/// A message for the user, as data: everything the floor needs to show a
/// dialog, and nothing that names a window. One type for every message
/// the app words - a failure, a question, a piece of information - with
/// [`Severity`] saying which; the name is deliberately neutral, because
/// an error report and the About box are the same kind of thing here: a
/// notice the app words and the floor only shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The dialog's title: the operation that failed ("Open"), or the
    /// subject ("About Rusty NotePad").
    pub title: String,
    /// What happened, in the user's terms.
    pub message: String,
    /// Drives the icon.
    pub severity: Severity,
    /// For a [`Severity::Question`]: which buttons. The app picks them
    /// so the wording AND the choices are testable in one place.
    pub question: Option<Question>,
}

impl Notice {
    /// An error, which only acknowledges.
    pub fn error(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Error,
            question: None,
        }
    }

    /// Information, which only acknowledges: the About box.
    pub fn info(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Info,
            question: None,
        }
    }
}

/// What went wrong, in the app's vocabulary. The floor's job is to
/// classify a failure into one of these; `describe` does the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incident {
    /// A file could not be read.
    OpenFailed {
        /// The file, for the message.
        path: std::path::PathBuf,
        /// The std classification, carried as plain data.
        kind: std::io::ErrorKind,
    },
    /// A file could not be written.
    SaveFailed {
        /// The file, for the message.
        path: std::path::PathBuf,
        /// The std classification, carried as plain data.
        kind: std::io::ErrorKind,
    },
    /// A dirty document is about to be discarded, and the user has not
    /// said whether that is fine.
    UnsavedChanges {
        /// What to call the document ("Untitled", or its file name).
        name: String,
    },
    /// Another process holds the clipboard and did not give it up. The
    /// editor's own failure: there is nothing to paste until it does.
    ClipboardBusy,
    /// The clipboard could not be used for a reason that is not "busy".
    /// The operation names the dialog: "Copy" or "Paste".
    ClipboardFailed {
        /// The command the user chose.
        operation: &'static str,
    },
}

/// Words an incident for the user. Pure: same incident, same message.
///
/// This is where the user-facing text lives, so it is where a test can
/// read it. The floor's `execute` renders the result; it never invents a
/// word.
pub fn describe(incident: &Incident) -> Notice {
    if let Incident::UnsavedChanges { name } = incident {
        return Notice {
            title: "Unsaved changes".to_owned(),
            message: format!("Save changes to {name}?"),
            severity: Severity::Question,
            // The Notepad triad. Yes = save first, No = discard, Cancel =
            // back out; the message is a question so Yes is unambiguously
            // "save", not "go ahead".
            question: Some(Question::YesNoCancel),
        };
    }
    if let Incident::ClipboardBusy = incident {
        return Notice::error(
            "Paste",
            "The clipboard is being used by another program. Try again in a moment.".to_owned(),
        );
    }
    if let Incident::ClipboardFailed { operation } = incident {
        return Notice::error(operation, "The clipboard could not be used.".to_owned());
    }
    let (title, verb, path, kind) = match incident {
        Incident::OpenFailed { path, kind } => ("Open", "open", path, *kind),
        Incident::SaveFailed { path, kind } => ("Save", "save", path, *kind),
        Incident::UnsavedChanges { .. }
        | Incident::ClipboardBusy
        | Incident::ClipboardFailed { .. } => unreachable!("handled above"),
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let writing = matches!(incident, Incident::SaveFailed { .. });
    Notice::error(
        title,
        format!("Could not {verb} {name}: {}.", reason_for(kind, writing)),
    )
}

/// The reason in the user's terms. `writing` selects the phrasing when one
/// kind reads differently for a write (NotFound on save means the FOLDER
/// is gone, not the file; PermissionDenied on save is nearly always a
/// read-only file or one open elsewhere).
fn reason_for(kind: std::io::ErrorKind, writing: bool) -> String {
    use std::io::ErrorKind::*;
    match (kind, writing) {
        (NotFound, true) => "the folder does not exist".to_owned(),
        (NotFound, false) => "the file does not exist".to_owned(),
        (PermissionDenied, true) => "the file is read-only or in use".to_owned(),
        (PermissionDenied, false) => "access is denied".to_owned(),
        // decode()'s answer for not-UTF-8 or a NUL (really UTF-16).
        (InvalidData, _) => "the file is not UTF-8 text".to_owned(),
        _ => "the system reported an error".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// The unsaved-changes triad
//
// A request that would discard a dirty document (New, Open, Close) does
// not happen directly: the app decides whether to ask, remembers what was
// interrupted (`pending`), and interprets the answer. The floor only shows
// the question and reports which button.
//
//   discard_verdict(s, intent) -> Proceed | Refused | Ask(question)
//   handle_consent(s, answer)   -> Proceed | Cancelled | Stale
//
// - `Refused` - a question is already pending. MessageBoxW pumps messages
//   ([PAIN] #21): a second request can arrive while the first box is up,
//   and two boxes answered for one document is the bug this prevents. The
//   FIRST question wins.
// - `Ask`     - show this question, then call `handle_consent` with the
//   answer.
//
// Pure, and the app remembers the pending intent itself, so the answer is
// matched against the app's memory rather than a floor-side variable that
// could disagree with it.

/// What was interrupted by an unsaved-changes question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// A new document was requested.
    New,
    /// A file open was requested.
    Open,
    /// The window was asked to close (X, Alt+F4, File > Exit).
    Close,
}

/// What the app decided about a request that would discard the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing stands in the way; do it.
    Proceed,
    /// Not now: a question is already pending.
    Refused,
    /// Ask this first, then report the answer with [`handle_consent`].
    Ask(Notice),
}

/// The user's answer to a pending question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    /// Yes: for an unsaved document, save it first, then go ahead.
    /// The floor performs the save (it is platform work) and comes back
    /// through [`handle_save_done`]; [`handle_consent`] only authorises.
    SaveAndProceed,
    /// No: discard the document and go ahead.
    DiscardAndProceed,
    /// Cancel: do nothing; the document stays as it is.
    Cancel,
}

/// What [`handle_consent`] made of an answer: the caller goes ahead only
/// on `Proceed` - and if the answer was [`Consent::SaveAndProceed`], the
/// floor saves BEFORE going ahead. `Stale` means no question was pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentOutcome {
    Proceed,
    Cancelled,
    Stale,
}

/// Decides whether a request that would discard the document may proceed.
pub fn discard_verdict(s: &mut AppState, intent: Pending) -> Verdict {
    if s.pending.is_some() {
        return Verdict::Refused;
    }
    if !s.dirty {
        return Verdict::Proceed;
    }
    let question = describe(&Incident::UnsavedChanges { name: s.doc_name() });
    s.pending = Some(intent);
    Verdict::Ask(question)
}

/// The user answered the unsaved-changes question. Pure: the floor only
/// reports which button; the app remembers what was being attempted
/// (`pending`) and says whether to go ahead.
///
/// "Save first" authorises the floor to save and then go ahead. Whether a
/// save actually HAPPENED is not the app's to know here - for an untitled
/// document the floor must ask for a name, and the user can back out - so
/// `may_discard` verifies it (the document is no longer dirty) before
/// proceeding. A stale answer discards nothing.
pub fn handle_consent(s: &mut AppState, consent: Consent) -> ConsentOutcome {
    let Some(_intent) = s.pending.take() else {
        // No question was pending (a stale answer). Nothing to finish.
        return ConsentOutcome::Stale;
    };
    match consent {
        Consent::SaveAndProceed | Consent::DiscardAndProceed => ConsentOutcome::Proceed,
        Consent::Cancel => ConsentOutcome::Cancelled,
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

// ---------------------------------------------------------------------------
// Theme
//
// A theme is a decision the app makes; the OS only reports what the user
// prefers (win/theme.rs probes, this module decides). Colors are u8 RGBA so
// palettes compare with `==` in tests and convert to floats at the
// boundary - owned data crossing, as everywhere else in this crate.
// ---------------------------------------------------------------------------

/// A color: red, green, blue, alpha, 0-255 each.
///
/// Not a Win32 type on purpose. GDI's COLORREF was BGR with no note in the
/// type (boilerplate [PAIN] #5); this one is RGBA, documented, and `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    /// The colour as straight floats, 0.0-1.0, in (r, g, b, a) order.
    /// The renderer turns this into its own colour struct at the boundary.
    pub fn to_floats(self) -> (f32, f32, f32, f32) {
        (
            self.0 as f32 / 255.0,
            self.1 as f32 / 255.0,
            self.2 as f32 / 255.0,
            self.3 as f32 / 255.0,
        )
    }
}

/// A named palette: every color the window draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// The window's background, the "paper".
    pub paper: Rgba,
    /// Text and the caret, drawn on the paper.
    pub ink: Rgba,
    /// The band behind a selection. The text stays `ink` on top of it.
    pub selection: Rgba,
    /// The status strip at the bottom: chrome, a shade off the paper so
    /// the text area reads as the page.
    pub status: Rgba,
}

/// The default is the light palette - an explicit decision, not a
/// `#[derive(Default)]` that would silently pick black.
impl Default for Theme {
    fn default() -> Self {
        LIGHT
    }
}

/// The classic Windows light palette: white paper, black ink, the
/// Explorer selection blue.
pub const LIGHT: Theme = Theme {
    paper: Rgba(255, 255, 255, 255),
    ink: Rgba(0, 0, 0, 255),
    selection: Rgba(153, 194, 237, 255),
    status: Rgba(240, 240, 240, 255),
};

/// The dark palette, for the user's `AppsUseLightTheme = 0`.
pub const DARK: Theme = Theme {
    paper: Rgba(32, 32, 32, 255),
    ink: Rgba(240, 240, 240, 255),
    selection: Rgba(38, 79, 120, 255),
    status: Rgba(24, 24, 24, 255),
};

/// The High Contrast palette of LAST RESORT: what to use when High
/// Contrast is on and the user's system colors could not be read. The
/// real colors come from `GetSysColor` via [`ThemeChoice::system`].
pub const HIGH_CONTRAST: Theme = Theme {
    paper: Rgba(0, 0, 0, 255),
    ink: Rgba(255, 255, 255, 255),
    selection: Rgba(0, 0, 255, 255),
    status: Rgba(0, 0, 0, 255),
};

/// What the floor learned from the user's settings. Plain data: `app`
/// cannot name the registry, and the floor cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeChoice {
    /// The user asked for dark apps (registry `AppsUseLightTheme = 0`).
    pub dark: bool,
    /// High Contrast mode is on (`SPI_GETHIGHCONTRAST`).
    pub high_contrast: bool,
    /// In High Contrast: the user's own system colors (`GetSysColor`),
    /// as a palette. `None` otherwise, or if the floor could not read
    /// them - then the fallback is ours.
    pub system: Option<Theme>,
}

impl ThemeChoice {
    /// Light, no High Contrast, no system palette.
    pub const LIGHT: ThemeChoice = ThemeChoice {
        dark: false,
        high_contrast: false,
        system: None,
    };

    /// Dark, no High Contrast, no system palette.
    pub const DARK: ThemeChoice = ThemeChoice {
        dark: true,
        high_contrast: false,
        system: None,
    };
}

/// The palette for a [`ThemeChoice`]. High Contrast wins: accessibility
/// beats preference. And in High Contrast the colors are the USER's, not
/// ours - they chose them in Windows settings, often to a specific need
/// (a yellow-on-black reader, say) - so `system` is used when the floor
/// could read it, and [`HIGH_CONTRAST`] is only the fallback.
pub fn theme_for(choice: ThemeChoice) -> Theme {
    if choice.high_contrast {
        choice.system.unwrap_or(HIGH_CONTRAST)
    } else if choice.dark {
        DARK
    } else {
        LIGHT
    }
}

/// Rec.709 luma of a color, 0.0-1.0. The entire color-science budget this
/// app needs: enough to tell a dark palette from a light one.
pub fn luma(c: Rgba) -> f32 {
    (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0
}

/// Whether this palette calls for dark window chrome (title bar).
///
/// A property of the PALETTE, decided here - "dark paper is a dark app" -
/// not of a message or a probe. The floor (`win/theme.rs`) owns the
/// mechanism (`DwmSetWindowAttribute`); the system's High Contrast
/// handling overrides the hint regardless, so no special case is made.
///
/// Derived from the paper's luma rather than `theme == DARK` so a future
/// custom palette gets the right chrome for free: no new decision, no
/// second policy to drift away from `theme_for`.
pub fn wants_dark_chrome(theme: Theme) -> bool {
    luma(theme.paper) < 0.5
}

/// The user's theme preference changed (WM_SETTINGCHANGE). Re-theme and
/// repaint; the floor also updates the chrome from `wants_dark_chrome`.
pub fn handle_settings_changed(s: &mut AppState, choice: ThemeChoice) -> Effect {
    s.theme = theme_for(choice);
    Effect::Changed
}

/// What the About box says. The version is read from `Cargo.toml` at
/// compile time (`env!`), so it cannot drift from the real one.
pub fn about() -> Notice {
    Notice::info(
        &format!("About {APP_NAME}"),
        format!(
            "{} {}

A Notepad on the win32 floor; Direct2D and DirectWrite for text, a windowless app layer above it.",
            APP_NAME,
            env!("CARGO_PKG_VERSION"),
        ),
    )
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
    fn delete_selection(&mut self) -> bool {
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

/// Pastes `text` at the caret, replacing any selection.
pub fn handle_paste(s: &mut AppState, text: &str, clean: bool) -> Effect {
    let text = if clean {
        clean_text(text)
    } else {
        text.to_string()
    };
    if text.is_empty() {
        return Effect::Nothing;
    }
    s.delete_selection();
    let at = byte_offset(&s.document, s.caret);
    s.document.insert_str(at, &text);
    let moved = text.chars().count();
    s.caret += moved;
    s.anchor = s.caret;
    s.dirty = true;
    Effect::Changed
}

/// The rules `clean_text` applies, in order:
///
/// 1. Every line ending becomes LF.
/// 2. C0 control characters are removed, except tab and newline.
/// 3. Invisible format characters are removed.
/// 4. Exotic spaces become raw spaces.
/// 5. Curly quotes, dashes and ellipsis become ASCII.
/// 6. Trailing spaces are trimmed from each line.
/// 7. Three or more consecutive blank lines collapse to two.
///
/// A document that breaks none of these rules comes back unchanged.
pub fn clean_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' | '\n' => out.push(c),
            c if c.is_control() => {}
            c if is_format_char(c) => {}
            '\u{00A0}' | '\u{2007}' | '\u{202F}' => out.push(' '),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            '\u{2019}' => out.push('\''),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            _ => out.push(c),
        }
    }
    collapse_blank_lines(&trim_trailing_spaces(&out))
}

/// True for characters that are invisible and carry formatting rather
/// than content. Rule 3.
fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}'
    )
}

/// Rule 6.
fn trim_trailing_spaces(text: &str) -> String {
    text.lines()
        .map(|line| line.trim_end_matches(' '))
        .collect::<Vec<_>>()
        .join("\n")
        + if text.ends_with('\n') { "\n" } else { "" }
}

/// Rule 7.
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0;
    for line in text.split_inclusive('\n') {
        if line == "\n" {
            blank_run += 1;
            if blank_run > 2 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line);
    }
    out
}

/// Feeds one WM_CHAR code unit. Characters outside the BMP (emoji, rare CJK)
/// arrive as two consecutive units: the first is parked until its partner
/// arrives, and the pair is inserted as one character.
pub fn handle_code_unit(s: &mut AppState, unit: u16) -> Effect {
    match (s.pending_surrogate, unit) {
        // Second half of a pair.
        (Some(high), low @ 0xDC00..=0xDFFF) => {
            s.pending_surrogate = None;
            let c =
                char::from_u32(0x10000 + ((high as u32 - 0xD800) << 10) + (low as u32 - 0xDC00))
                    .unwrap_or(REPLACEMENT);
            s.insert(c);
            Effect::Changed
        }
        // First half of a pair: park it and wait.
        (None, high @ 0xD800..=0xDBFF) => {
            s.pending_surrogate = Some(high);
            Effect::Nothing
        }
        // A low half with no partner: not a character, dropped.
        (_, 0xDC00..=0xDFFF) => Effect::Nothing,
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

pub fn handle_delete(s: &mut AppState) -> Effect {
    if s.delete_selection() {
        return Effect::Changed;
    }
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
    if s.delete_selection() {
        return Effect::Changed;
    }
    if s.caret == 0 {
        return Effect::Nothing;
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
    Effect::Changed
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

/// Horizontal moves are pure index math; Up/Down return `None` so the floor
/// can resolve them against the layout. `extend` grows the selection from
/// the anchor instead of collapsing it.
pub fn handle_move(s: &mut AppState, move_: Move, extend: bool) -> Option<Effect> {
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
        return Some(Effect::CaretMoved);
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
    Some(Effect::CaretMoved)
}

pub fn handle_resize(s: &mut AppState, width: i32, height: i32) -> Effect {
    s.width = width;
    s.height = height;
    // No repaint needed: CS_HREDRAW|CS_VREDRAW forces one.
    Effect::Nothing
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
pub fn handle_click(s: &mut AppState, index: usize, extend: bool) -> Effect {
    s.move_caret(index, extend);
    s.goal_x = None;
    Effect::CaretMoved
}

/// The mouse moved to char `index` with the button held: the selection
/// runs from the anchor (where the press happened) to here.
pub fn handle_drag(s: &mut AppState, index: usize) -> Effect {
    s.move_caret(index, true);
    s.goal_x = None;
    Effect::CaretMoved
}

/// A double-click at char `index`: select the word there.
pub fn handle_double_click(s: &mut AppState, index: usize) -> Effect {
    let word = word_bounds(&s.document, index);
    s.caret = word.end;
    s.anchor = word.start;
    s.goal_x = None;
    Effect::CaretMoved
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
        assert_eq!(handle_char(&mut s, '\0'), Effect::Nothing);
        assert_eq!(handle_char(&mut s, '\u{7}'), Effect::Nothing);
        assert_eq!(handle_char(&mut s, '\u{1b}'), Effect::Nothing);
        assert_eq!(s.document, "");
        assert!(!s.dirty);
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
    fn command_ids_round_trip() {
        for c in [
            Command::FileNew,
            Command::FileOpen,
            Command::FileSave,
            Command::Exit,
            Command::About,
        ] {
            assert_eq!(Command::from_id(c.id()), Some(c));
        }
        assert_eq!(Command::from_id(999), None);
    }

    #[test]
    fn surrogate_pairs_become_one_char() {
        let mut s = state();
        // U+1F600 (grinning face) arrives as D83D DE00.
        assert_eq!(handle_code_unit(&mut s, 0xD83D), Effect::Nothing);
        assert_eq!(s.document, ""); // parked, nothing inserted yet
        assert_eq!(handle_code_unit(&mut s, 0xDE00), Effect::Changed);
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

    /// A document with the caret at `caret` and nothing selected.
    fn doc(text: &str, caret: usize) -> AppState {
        AppState {
            document: text.into(),
            caret,
            anchor: caret,
            ..Default::default()
        }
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
        assert_eq!(
            handle_move(&mut s, Move::Right, false),
            Some(Effect::CaretMoved)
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
            Some(Effect::CaretMoved)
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
    fn new_and_open_reset_caret() {
        let mut s = doc("abc", 2);
        s.reset();
        assert_eq!(s.caret, 0);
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
        assert_eq!(handle_char(&mut s, 'X'), Effect::Changed);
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
        assert_eq!(handle_backspace(&mut s), Effect::Changed);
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
        assert_eq!(handle_delete(&mut s), Effect::Changed);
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
    fn new_and_open_clear_the_selection() {
        let mut s = doc("abc", 3);
        s.anchor = 0;
        s.reset();
        assert_eq!((s.caret, s.anchor, s.selection()), (0, 0, None));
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
    fn paste_inserts_at_the_caret_and_leaves_the_caret_after_it() {
        let mut s = doc("ab", 1);
        assert_eq!(handle_paste(&mut s, "XY", false), Effect::Changed);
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
        assert_eq!(handle_paste(&mut s, "", false), Effect::Nothing);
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

    #[test]
    fn clipboard_commands_have_ids_and_shortcuts() {
        assert_eq!(Command::Cut.id(), 200);
        assert_eq!(Command::Copy.id(), 201);
        assert_eq!(Command::Paste.id(), 202);
        assert_eq!(Command::SelectAll.id(), 203);
        assert_eq!(Command::from_id(202), Some(Command::Paste));
        assert_eq!(Command::Paste.accel(), Some(('V', true, false)));
        assert_eq!(Command::Cut.accel(), Some(('X', true, false)));
        assert_eq!(Command::Copy.accel(), Some(('C', true, false)));
        assert_eq!(Command::SelectAll.accel(), Some(('A', true, false)));
        assert_eq!(Command::FileSave.accel(), None); // not yet
        assert_eq!(Command::About.accel(), None);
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

    #[test]
    fn menu_tree_shape() {
        // File first, Help last, separators carry no command.
        assert_eq!(MENU[0].label, "&File");
        assert_eq!(MENU.last().unwrap().label, "&Help");
        assert!(MENU[0].items.iter().any(|i| i.command.is_none()));
    }

    // ---- clean paste -------------------------------------------------------

    /// Rule 1: every line ending becomes LF.
    #[test]
    fn clean_normalises_line_endings() {
        assert_eq!(clean_text("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    /// Rule 2: C0 control characters go, except tab and newline.
    #[test]
    fn clean_strips_control_characters() {
        assert_eq!(clean_text("a\u{0}b\u{7}c\u{1B}d\u{7F}e"), "abcde");
        assert_eq!(clean_text("x\ty"), "x\ty");
    }

    /// Rule 3: invisible format characters go.
    #[test]
    fn clean_strips_invisible_format_characters() {
        assert_eq!(clean_text("a\u{200B}b\u{FEFF}c\u{202E}d"), "abcd");
    }

    /// Rule 4: exotic spaces become plain spaces.
    #[test]
    fn clean_normalises_spaces() {
        assert_eq!(clean_text("a\u{00A0}b\u{2007}c\u{202F}d"), "a b c d");
    }

    /// Rule 5: curly quotes and dashes become ASCII.
    #[test]
    fn clean_normalises_punctuation() {
        assert_eq!(
            clean_text("\u{201C}hi\u{201D} it\u{2019}s \u{2013} \u{2014} \u{2026}"),
            "\"hi\" it's - - ..."
        );
    }

    /// Rule 6: trailing spaces per line are removed. Tabs are left alone.
    #[test]
    fn clean_trims_trailing_spaces() {
        assert_eq!(clean_text("a  \n  b\t\n"), "a\n  b\t\n");
    }

    /// Rule 7: three or more blank lines collapse to two.
    #[test]
    fn clean_collapses_blank_lines() {
        assert_eq!(clean_text("a\n\n\n\n\nb"), "a\n\n\nb");
        assert_eq!(clean_text("a\n\nb"), "a\n\nb");
    }

    /// A document that is already clean comes back byte-identical. This
    /// is the guard against over-eager cleaning.
    #[test]
    fn clean_leaves_ordinary_text_alone() {
        let text = "fn main() {\n    println!(\"hello\");\n}\n\n// done\n";
        assert_eq!(clean_text(text), text);
    }

    /// Rules compose, in order: the BOM goes, the ellipsis becomes "...",
    /// the trailing NBSP becomes a space that rule 6 then trims. Only
    /// two blank lines separate "Hi..." from "bye", so rule 7 leaves them.
    #[test]
    fn clean_combines_rules() {
        assert_eq!(
            clean_text("\u{FEFF}Hi\u{2026}\r\n\r\n\r\n\tbye\u{00A0}\n"),
            "Hi...\n\n\n\tbye\n"
        );
    }

    /// Clean paste runs the clipboard text through `clean_text` first.
    #[test]
    fn paste_clean_rewrites_the_text() {
        let mut s = doc("[]", 1);
        handle_paste(&mut s, "caf\u{00E9} \u{201C}x\u{201D}\r\n", true);
        assert_eq!(s.document, "[caf\u{00E9} \"x\"\n]");
        assert_eq!(s.caret, 10);
    }

    /// Ordinary paste leaves the text alone.
    #[test]
    fn paste_verbatim_is_unchanged() {
        let mut s = doc("[]", 1);
        handle_paste(&mut s, "a\u{00A0}b", false);
        assert_eq!(s.document, "[a\u{00A0}b]");
        assert_eq!(s.caret, 4);
    }

    /// The accelerator table is built from this metadata; these ids and
    /// keys must stay in step with the menu.
    #[test]
    fn every_command_round_trips_through_its_id() {
        for command in Command::ALL {
            assert_eq!(Command::from_id(command.id()), Some(*command));
        }
    }

    #[test]
    fn paste_clean_is_ctrl_shift_v() {
        assert_eq!(Command::PasteClean.accel(), Some(('V', true, true)));
        assert_eq!(Command::PasteClean.id(), 204);
    }

    /// tools/smoke.ps1 posts WM_COMMAND with these numbers, taken from its
    /// own `$Ids` table. This is the one place the two are held together:
    /// when a command is added or renumbered, change both, and this test
    /// names the table that drifted.
    #[test]
    fn smoke_ids_match_command_ids() {
        let smoke_table: &[(Command, u32)] = &[
            (Command::FileNew, 100),
            (Command::FileOpen, 101),
            (Command::FileSave, 102),
            (Command::Exit, 103),
            (Command::Cut, 200),
            (Command::Copy, 201),
            (Command::Paste, 202),
            (Command::SelectAll, 203),
            (Command::PasteClean, 204),
            (Command::About, 500),
        ];
        for (command, id) in smoke_table {
            assert_eq!(
                command.id(),
                *id,
                "tools/smoke.ps1 $Ids drifted for {command:?}"
            );
        }
        // Every command is in the table, so a new one cannot be forgotten.
        assert_eq!(
            smoke_table.len(),
            Command::ALL.len(),
            "a command is missing from the smoke $Ids table"
        );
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

    // ---- typed errors: Incident -> Notice --------------------------------
    //
    // The app words every message the user reads; the floor only classifies
    // the failure into an Incident and shows what `describe` returns.

    /// Every message has a title (the operation), a message in the user's
    /// terms, and a severity that picks the icon - and never an HRESULT.
    #[test]
    fn describe_words_an_open_failure_without_raw_errors() {
        let e = describe(&Incident::OpenFailed {
            path: r"C:\notes\todo.txt".into(),
            kind: std::io::ErrorKind::NotFound,
        });
        assert_eq!(e.title, "Open");
        assert_eq!(e.severity, Severity::Error);
        assert_eq!(e.question, None);
        assert_eq!(
            e.message,
            "Could not open todo.txt: the file does not exist."
        );
        assert!(
            !e.message.contains("0x"),
            "an HRESULT leaked: {}",
            e.message
        );
    }

    /// The file is named by its file name, not its whole path: the user
    /// knows which folder they were in.
    #[test]
    fn describe_names_the_file_not_the_path() {
        let e = describe(&Incident::SaveFailed {
            path: r"C:\notes\todo.txt".into(),
            kind: std::io::ErrorKind::PermissionDenied,
        });
        assert_eq!(e.title, "Save");
        assert_eq!(
            e.message,
            "Could not save todo.txt: the file is read-only or in use."
        );
    }

    /// NotFound on a SAVE means the folder is gone, not the file.
    #[test]
    fn describe_not_found_on_save_blames_the_folder() {
        let e = describe(&Incident::SaveFailed {
            path: "/tmp/gone/x.txt".into(),
            kind: std::io::ErrorKind::NotFound,
        });
        assert_eq!(
            e.message,
            "Could not save x.txt: the folder does not exist."
        );
    }

    /// A file that is not UTF-8 (a UTF-16 file, Notepad's old default, or
    /// binary) is refused by the floor as InvalidData. The user is told
    /// WHAT is wrong with the file, not "the system reported an error".
    #[test]
    fn describe_says_when_a_file_is_not_text() {
        let e = describe(&Incident::OpenFailed {
            path: r"C:\notes\old.txt".into(),
            kind: std::io::ErrorKind::InvalidData,
        });
        assert_eq!(
            e.message,
            "Could not open old.txt: the file is not UTF-8 text."
        );
    }

    /// The unsaved-changes question is the Notepad triad, and the document
    /// is called by its name (or Untitled).
    #[test]
    fn describe_asks_about_unsaved_changes_with_three_buttons() {
        let e = describe(&Incident::UnsavedChanges {
            name: "todo.txt".into(),
        });
        assert_eq!(e.title, "Unsaved changes");
        assert_eq!(e.message, "Save changes to todo.txt?");
        assert_eq!(e.severity, Severity::Question);
        assert_eq!(e.question, Some(Question::YesNoCancel));
    }

    /// A busy clipboard is the editor's own failure: another process holds
    /// it and did not give it up. It is an error, not a silent no-op.
    #[test]
    fn describe_reports_a_busy_clipboard() {
        let e = describe(&Incident::ClipboardBusy);
        assert_eq!(e.title, "Paste");
        assert_eq!(e.severity, Severity::Error);
        assert!(e.message.contains("clipboard"), "{}", e.message);
        assert!(
            e.message.contains("another"),
            "names the cause: {}",
            e.message
        );
    }

    /// A clipboard failure that is not "busy" is reported under the
    /// operation that hit it, in the user's terms - never as a raw error,
    /// and never misfiled as a file error.
    #[test]
    fn describe_reports_a_generic_clipboard_failure_under_its_operation() {
        let e = describe(&Incident::ClipboardFailed { operation: "Copy" });
        assert_eq!(e.title, "Copy");
        assert_eq!(e.severity, Severity::Error);
        assert_eq!(e.message, "The clipboard could not be used.");
        assert!(
            !e.message.contains("open"),
            "misfiled as a file error: {}",
            e.message
        );
    }

    /// The two constructors are the two severities that only acknowledge:
    /// `error` is a failure, `info` is the About box. Same shape, one field
    /// apart - which is the whole reason one type carries both.
    #[test]
    fn notice_constructors_differ_only_in_severity() {
        let error = Notice::error("Open", "Could not open x.".to_owned());
        let info = Notice::info("About", "Some information.".to_owned());
        assert_eq!(error.severity, Severity::Error);
        assert_eq!(info.severity, Severity::Info);
        assert_eq!(error.question, None);
        assert_eq!(info.question, None);
        assert_eq!(error.title, "Open");
        assert_eq!(info.title, "About");
        assert_eq!(info.message, "Some information.");
    }

    /// The About box is app data: it names the app and the version Cargo
    /// built it from, it is information rather than a question, and it
    /// rides the effects engine like every other message. The floor never
    /// words it.
    #[test]
    fn about_names_the_app_and_the_cargo_version() {
        let a = about();
        assert_eq!(a.title, format!("About {APP_NAME}"));
        assert!(a.message.contains(APP_NAME), "{}", a.message);
        assert!(
            a.message.contains(env!("CARGO_PKG_VERSION")),
            "{}",
            a.message
        );
        assert_eq!(a.severity, Severity::Info);
        assert_eq!(a.question, None, "information, not a question");
        // And it rides the effects engine like every other message.
        let mut s = AppState::default();
        assert_eq!(handle_command(&mut s, Command::About), Effect::Report(a));
    }

    /// A document with no name is "Untitled" in the question.
    #[test]
    fn unsaved_changes_names_an_untitled_document() {
        let e = describe(&Incident::UnsavedChanges {
            name: "Untitled".into(),
        });
        assert_eq!(e.message, "Save changes to Untitled?");
    }

    // ---- the unsaved-changes triad: Pending / Verdict / Consent ----------
    //
    // The app remembers what was interrupted (not the floor), so the
    // answer is matched against the app's own memory, and a second request
    // arriving while the box is up is refused: the FIRST question wins.

    fn dirty_state() -> AppState {
        let mut s = state();
        s.dirty = true;
        s
    }

    /// A clean document: nothing stands in the way, no question.
    #[test]
    fn discard_verdict_proceeds_on_a_clean_document() {
        let mut s = state();
        assert_eq!(discard_verdict(&mut s, Pending::Close), Verdict::Proceed);
        assert_eq!(s.pending, None);
    }

    /// A dirty document: ask, and remember what was interrupted.
    #[test]
    fn discard_verdict_asks_on_a_dirty_document_and_remembers() {
        let mut s = dirty_state();
        let v = discard_verdict(&mut s, Pending::New);
        assert!(matches!(v, Verdict::Ask(e) if e.question == Some(Question::YesNoCancel)));
        assert_eq!(s.pending, Some(Pending::New));
    }

    /// While a question is pending, a second request is refused outright -
    /// no second box. MessageBoxW pumps ([PAIN] #21), so this is reachable
    /// with the first box still on screen.
    #[test]
    fn a_second_request_while_asking_is_refused() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(discard_verdict(&mut s, Pending::New), Verdict::Refused);
        assert_eq!(s.pending, Some(Pending::Close), "the first question wins");
    }

    /// Cancel: do nothing; the document stays dirty and the intent is forgotten.
    #[test]
    fn consent_cancel_keeps_everything() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::New);
        assert_eq!(
            handle_consent(&mut s, Consent::Cancel),
            ConsentOutcome::Cancelled
        );
        assert_eq!(s.pending, None);
        assert!(s.dirty);
    }

    /// No = discard and go ahead.
    #[test]
    fn consent_discard_proceeds() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
    }

    /// Yes on a NAMED document = save first, then go ahead; the floor does
    /// the save and comes back through handle_save_done.
    #[test]
    fn consent_save_proceeds_on_a_named_document() {
        let mut s = dirty_state();
        s.file_name = Some(
            r"C:
otes	odo.txt"
                .into(),
        );
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::SaveAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
    }

    /// Yes on an UNTITLED document is "Save As, then go ahead". The app
    /// authorises it like any other save-first; whether a save actually
    /// HAPPENED is the floor's to verify (the user can back out of the
    /// Save As dialog), so handle_consent only says Proceed.
    #[test]
    fn consent_save_on_untitled_is_authorized() {
        let mut s = dirty_state();
        discard_verdict(&mut s, Pending::Close);
        assert_eq!(
            handle_consent(&mut s, Consent::SaveAndProceed),
            ConsentOutcome::Proceed
        );
        assert_eq!(s.pending, None);
        assert!(s.dirty, "authorising a save is not saving");
    }

    /// An answer with no question pending is stale: nothing happens.
    #[test]
    fn consent_without_a_question_is_stale() {
        let mut s = dirty_state();
        assert_eq!(
            handle_consent(&mut s, Consent::DiscardAndProceed),
            ConsentOutcome::Stale
        );
        assert!(s.dirty, "a stale answer must not discard");
    }

    /// New on a dirty document must ASK, not silently discard (the bug the
    /// smoke test would have caught had it typed before File > New).
    #[test]
    fn new_dirty_asks_and_keeps_the_document() {
        let mut s = doc("keep me", 0);
        s.dirty = true;
        // The app authorises; it does NOT discard - the floor gates.
        assert_eq!(
            handle_command(&mut s, Command::FileNew),
            Effect::NewDocument
        );
        assert_eq!(s.document, "keep me", "nothing may be discarded by the app");
        assert_eq!(
            s.pending, None,
            "the floor runs discard_verdict, not the app"
        );
    }

    /// New on a clean document just resets.
    #[test]
    fn new_clean_resets_without_asking() {
        let mut s = state();
        assert_eq!(
            handle_command(&mut s, Command::FileNew),
            Effect::NewDocument
        );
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

    // ---- theme: the palettes, and the choice between them ----------------

    /// High Contrast wins over the light/dark preference: accessibility
    /// beats preference. And in High Contrast the colors are the USER's
    /// (`system`), not ours; HIGH_CONTRAST is only the fallback.
    #[test]
    fn theme_for_prefers_high_contrast_then_dark_then_light() {
        assert_eq!(theme_for(ThemeChoice::LIGHT), LIGHT);
        assert_eq!(theme_for(ThemeChoice::DARK), DARK);
        let hc = ThemeChoice {
            dark: true,
            high_contrast: true,
            system: None,
        };
        assert_eq!(theme_for(hc), HIGH_CONTRAST);
        let mine = Theme {
            paper: Rgba(1, 2, 3, 255),
            ..HIGH_CONTRAST
        };
        let hc_mine = ThemeChoice {
            dark: true,
            high_contrast: true,
            system: Some(mine),
        };
        assert_eq!(
            theme_for(hc_mine),
            mine,
            "the user's High Contrast colors, not ours"
        );
    }

    /// A palette is readable: ink stands against paper, in every palette
    /// and for every luma threshold in between.
    #[test]
    fn every_palette_has_contrast_between_ink_and_paper() {
        for t in [LIGHT, DARK, HIGH_CONTRAST] {
            let (i, p) = (luma(t.ink), luma(t.paper));
            assert!((i - p).abs() > 0.6, "{t:?}: ink {i:.2} vs paper {p:.2}");
        }
    }

    /// Dark chrome is a property of the PALETTE (dark paper), not of a
    /// message or a probe - so a custom palette gets the right chrome
    /// for free.
    #[test]
    fn wants_dark_chrome_follows_the_paper_not_the_label() {
        assert!(!wants_dark_chrome(LIGHT));
        assert!(wants_dark_chrome(DARK));
        assert!(wants_dark_chrome(HIGH_CONTRAST));
        // A "dark" palette with light paper is a light app as far as the
        // title bar is concerned.
        let light_paper = Theme {
            paper: LIGHT.paper,
            ..DARK
        };
        assert!(!wants_dark_chrome(light_paper));
    }

    /// A settings change re-themes and repaints. The palette is stored
    /// on the state so paint is a pure function of it.
    #[test]
    fn settings_change_re_themes_and_repaints() {
        let mut s = state();
        assert_eq!(s.theme, LIGHT);
        assert_eq!(
            handle_settings_changed(&mut s, ThemeChoice::DARK),
            Effect::Changed
        );
        assert_eq!(s.theme, DARK);
    }

    /// Rgba converts to the renderer's float colour at the boundary.
    #[test]
    fn rgba_converts_to_floats() {
        let (r, g, b, a) = Rgba(255, 128, 0, 255).to_floats();
        assert_eq!(r, 1.0);
        assert!((g - 128.0 / 255.0).abs() < 1e-6);
        assert_eq!(b, 0.0);
        assert_eq!(a, 1.0);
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

    /// Exit on a dirty document no longer quits directly: it goes through
    /// the verdict, so the app's memory is the single source of truth.
    #[test]
    fn exit_dirty_routes_through_the_verdict() {
        let mut s = dirty_state();
        assert_eq!(handle_command(&mut s, Command::Exit), Effect::Quit);
        assert!(matches!(
            discard_verdict(&mut s, Pending::Close),
            Verdict::Ask(_)
        ));
        assert_eq!(s.pending, Some(Pending::Close));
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
