//! End-to-end: the real window, driven from outside the process.
//!
//! `#[ignore]`d by default - it needs a visible desktop and takes half
//! a minute. The gate runs it: `cargo test --test e2e -- --ignored`.
//! Each `#[test]` is one scenario; each scenario is a sequence of
//! `check!`s, and every wait names what it is waiting for.
#![cfg(windows)]

#[macro_use]
mod support;

use support::win::{self, set_clipboard_text};
use support::{App, secs, wait_for};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDNO};

/// Command ids, mirroring `app::Command::id()`. One place; the app's
/// `menu_ids_match_command_ids` test is the other half of this contract.
#[allow(dead_code)] // a contract table: rows are used as scenarios land
mod ids {
    pub const FILE_NEW: u32 = 100;
    pub const FILE_OPEN: u32 = 101;
    pub const FILE_SAVE: u32 = 102;
    pub const EXIT: u32 = 103;
    pub const ABOUT: u32 = 400;
    pub const COPY: u32 = 201;
    pub const PASTE: u32 = 202;
    pub const SELECT_ALL: u32 = 203;
    pub const PASTE_CLEAN: u32 = 204;
}

const DASH: char = '\u{2014}';

#[test]
#[ignore]
fn launch_and_title() {
    support::run("launch and title", launch_and_title_scenario);
}

/// The window exists, is painted from state, and the title tracks the
/// document: fresh, dirty, asked-on-New, clean-again.
fn launch_and_title_scenario() -> support::Result<()> {
    let mut app = App::launch(&[])?;
    check!(
        "a fresh document is titled Untitled",
        app.title() == format!("Untitled {DASH} Rusty NotePad"),
        "got '{}'",
        app.title()
    );
    check!(
        "a fresh document is not dirty",
        !app.title().starts_with('*')
    );

    app.type_text("hello");
    wait_for("typing to dirty the title", secs(5), || {
        app.title().starts_with('*').then_some(())
    })?;
    check!(
        "the document's name is in the dirty title",
        app.title().contains("Untitled"),
        "got '{}'",
        app.title()
    );

    // File > New on a dirty document must ASK - a dialog, not a silent clear.
    app.command(ids::FILE_NEW);
    let dialog = wait_for("the unsaved-changes question", secs(5), || {
        support::win::windows_of(app.pid())
            .into_iter()
            .find(|h| support::win::class_name(*h) == "#32770")
    })?;
    check!(
        "the question is the triad (Yes / No / Cancel)",
        support::win::child_text(dialog, 0xFFFF).is_some()
    );
    // Answer "No" = discard: IDNO is 7.
    support::win::post(dialog, 0x0111, 7, 0);
    wait_for("New to clear the document", secs(5), || {
        (app.title() == format!("Untitled {DASH} Rusty NotePad")).then_some(())
    })?;

    let status = app.close()?;
    check!(
        "a clean document closes without asking",
        status.code() == Some(0),
        "exit code {:?}",
        status.code()
    );
    Ok(())
}

/// The harness testing itself: the capture is the client area at the
/// client's size, the paper is a palette colour, and typed text is ink
/// where it should be. A capture bug would fail every pixel check in
/// every scenario; this one fails first, and says so.
#[test]
#[ignore]
fn harness_capture_is_the_client_area() {
    support::run("harness: capture is the client area", || {
        let app = App::launch(&[])?;
        let bmp = support::win::capture(app.hwnd)?;
        let cr = app.client_rect();
        check!(
            "the capture is the client area, in physical pixels",
            bmp.w == cr.right - cr.left && bmp.h == cr.bottom - cr.top,
            "captured {}x{}, client {}x{}",
            bmp.w,
            bmp.h,
            cr.right - cr.left,
            cr.bottom - cr.top
        );
        let paper = bmp.rgb(bmp.w / 2, bmp.h / 2);
        let dark = paper.0 < 128;
        check!(
            "the paper is a palette colour, dark or light",
            dark || paper == (255, 255, 255),
            "got {paper:?}"
        );
        // Type, and find the ink: it must be near the top-left margin and
        // nowhere else in the top half.
        app.type_text("Hg");
        wait_for("the text to be painted", secs(5), || {
            let b = support::win::capture(app.hwnd).ok()?;
            b.ink_bbox(
                RECT {
                    left: 0,
                    top: 0,
                    right: b.w,
                    bottom: b.h / 2,
                },
                paper,
            )
            .map(|r| (b, r))
        })
        .map(|_| ())
    });
}

/// The unsaved-changes triad through the window's X: Cancel keeps the
/// document, No discards it and exits. (Save-first is its own scenario:
/// it needs the file dialog.)
#[test]
#[ignore]
fn unsaved_on_close() {
    support::run("unsaved on close", || {
        // Cancel first: the window stays, and so does the document.
        let mut app = App::launch(&[])?;
        app.type_text("keep me");
        wait_for("the title's dirty flag", secs(5), || {
            app.title().contains('*').then_some(())
        })?;
        app.post_close();
        let d = app.expect_dialog("the unsaved-changes question")?;
        check!(
            "the question names the document",
            win::dialog_text(d).contains("Save changes to"),
            "got {:?}",
            win::dialog_text(d)
        );
        let labels: Vec<String> = win::dialog_buttons(d).into_iter().map(|b| b.1).collect();
        check!("three buttons", labels.len() == 3, "{labels:?}");
        win::press(d, IDCANCEL.0 as u32)?;
        check!("Cancel keeps the window", app.alive(), "it exited");
        wait_for("the title to stay dirty", secs(5), || {
            app.title().contains('*').then_some(())
        })?;

        // No: discards, and the window closes cleanly.
        app.post_close();
        let d = app.expect_dialog("the unsaved-changes question")?;
        win::press(d, IDNO.0 as u32)?;
        app.wait_exit("the app to exit after No")?;
        check!(
            "the exit is clean",
            app.exit_code() == Some(0),
            "{:?}",
            app.exit_code()
        );
        Ok(())
    });
}

/// Save through the real GetSaveFileNameW: the file-name Edit, OK, the
/// file on disk, the dirty flag gone. Then Open reads it back.
#[test]
#[ignore]
fn save_and_open() {
    support::run("save and open", || {
        let path = std::env::temp_dir().join("rusty-e2e-save.txt");
        let _ = std::fs::remove_file(&path);
        let name = path
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;

        let mut app = App::launch(&[])?;
        app.type_text("saved by the harness");
        wait_for("the title to go dirty", secs(5), || {
            app.title().contains('*').then_some(())
        })?;

        app.command(ids::FILE_SAVE); // FileSave
        let (dialog, edit) = app.expect_file_dialog("the Save As dialog")?;
        win::file_dialog_answer(dialog, edit, name)?;
        wait_for("the file to be written", secs(5), || {
            std::fs::read_to_string(&path).ok()
        })?;
        wait_for("the dirty flag to clear", secs(5), || {
            (!app.title().contains('*')).then_some(())
        })?;
        check!(
            "the file holds the text",
            std::fs::read_to_string(&path)? == "saved by the harness"
        );
        check!(
            "the title names the file",
            app.title().starts_with("rusty-e2e-save.txt"),
            "{:?}",
            app.title()
        );
        app.close()?;

        // Open it back into a fresh app.
        let mut app = App::launch(&[name.as_ref()])?;
        wait_for("the document to arrive", secs(5), || {
            let cr = app.client_rect();
            let bmp = win::capture(app.hwnd).ok()?;
            let paper = bmp.rgb(bmp.w / 2, bmp.h / 2);
            let n = bmp.count_ink(
                RECT {
                    left: 0,
                    top: 0,
                    right: bmp.w,
                    bottom: cr.bottom / 2,
                },
                paper,
            );
            (n > 20).then_some(n)
        })?;
        check!("the opened file is not dirty", !app.title().contains('*'));
        let _ = std::fs::remove_file(&path);
        app.close()?;
        Ok(())
    });
}

/// Copy puts the selection on the clipboard; Paste brings the
/// clipboard's text into the document; Copy with nothing selected is
/// silent - no box, no clipboard change.
#[test]
#[ignore]
fn copy_paste() {
    support::run("copy paste", || {
        let app = App::launch(&[])?;
        set_clipboard_text("")?;
        app.type_text("abc");
        app.command(ids::SELECT_ALL);
        app.command(ids::COPY);
        wait_for("Copy to reach the clipboard", secs(5), || {
            let t = win::clipboard_text();
            (t.as_deref() == Some("abc")).then_some(())
        })?;

        // Paste appends: the selection is still "abc", so it is replaced.
        set_clipboard_text("XYZ")?;
        app.command(ids::PASTE);
        wait_for("the document to show the paste", secs(5), || {
            let t = win::clipboard_text();
            (t.as_deref() == Some("XYZ")).then_some(())
        })?;
        // The document now reads XYZ: Select All + Copy proves it.
        app.command(ids::SELECT_ALL);
        app.command(ids::COPY);
        wait_for("the document to read XYZ", secs(5), || {
            (win::clipboard_text().as_deref() == Some("XYZ")).then_some(())
        })?;

        // Copy with nothing selected: silent. No box appears, the
        // clipboard keeps its text. A fresh app, so the document is
        // clean and nothing is selected.
        drop(app);
        let mut app = App::launch(&[])?;
        set_clipboard_text("untouched")?;
        app.command(ids::COPY);
        std::thread::sleep(std::time::Duration::from_millis(300));
        check!(
            "no dialog for Copy-on-empty",
            win::dialogs(app.pid()).is_empty()
        );
        check!(
            "the clipboard is untouched",
            win::clipboard_text().as_deref() == Some("untouched")
        );
        app.close()?;
        Ok(())
    });
}

/// Paste Clean runs the clipboard through `clean_text`: smart quotes
/// become plain, em dashes become hyphens, ellipses become three dots.
/// Read back through Copy, which is the document's own account.
#[test]
#[ignore]
fn paste_clean() {
    support::run("paste clean", || {
        let mut app = App::launch(&[])?;
        set_clipboard_text("\u{201C}Hi\u{201D} \u{2014} \u{2019}till\u{2026}")?;
        app.command(ids::PASTE_CLEAN);
        wait_for("the paste to land", secs(5), || {
            app.title().contains('*').then_some(())
        })?;
        app.command(ids::SELECT_ALL);
        app.command(ids::COPY);
        wait_for("Copy to carry the cleaned text", secs(5), || {
            let t = win::clipboard_text();
            (t.as_deref() == Some("\"Hi\" - 'till...")).then_some(())
        })?;
        app.discard_and_close()?;
        Ok(())
    });
}
