// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/notice.rs
//
// Errors
//
// The app words every message the user reads; the floor only classifies a
// failure into an `Incident` - plain data, no std::io::Error or HRESULT
// crosses - and `describe` turns that into a `Notice`, a pure function
// with tests. The floor's `win/message.rs` shows the result and never
// invents a word.

use super::APP_NAME;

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

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::{AppState, Command, Effect, Effects, handle_command};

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
        assert_eq!(
            handle_command(&mut s, Command::About),
            Effects::one(Effect::Report(a))
        );
    }

    /// A document with no name is "Untitled" in the question.
    #[test]
    fn unsaved_changes_names_an_untitled_document() {
        let e = describe(&Incident::UnsavedChanges {
            name: "Untitled".into(),
        });
        assert_eq!(e.message, "Save changes to Untitled?");
    }
}
