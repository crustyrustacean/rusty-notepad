// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! End-to-end: the real window, driven from outside the process.
//!
//! `#[ignore]`d by default - it needs a visible, UNLOCKED desktop (a
//! locked one composites nothing; every pixel check reads black). The
//! gate runs it: `cargo test --test e2e -- --ignored`. Twenty-one scenarios.
//! Update this count when adding or removing a scenario. Each `#[test]`
//! is one scenario; each scenario is a sequence of
//! `check!`s, and every wait names what it is waiting for.
//!
//! The plumbing is `support/`: `app` (one `App` per scenario, and
//! `wait_for`), `win` (the typed Win32 calls, and `Bitmap`'s pixel
//! vocabulary), `theme` (the registry, and the guard that restores it).
//! Every scenario here was written red-first against a sabotaged app.
//! The rules a change trips over are in `AGENTS.md` ("Harness, in one
//! screen"); the build plan with all thirteen, untracked, is
//! `.plans/rust-harness/plan.md` where it was built.
//!
//! `RUSTY_REPEAT=N` runs every scenario N times and reports each
//! attempt - a timing claim is N of N, written down.
#![cfg(windows)]

#[macro_use]
mod support;

use rusty_notepad::app::Command;
use support::win::{self, set_clipboard_text};
use support::{App, secs, wait_for};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_END, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDNO};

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
    app.wait_dirty()?;
    check!(
        "the document's name is in the dirty title",
        app.title().contains("Untitled"),
        "got '{}'",
        app.title()
    );

    // File > New on a dirty document must ASK - a dialog, not a silent clear.
    app.command(Command::FileNew.id());
    let dialog = app.expect_dialog("New on a dirty document to ask")?;
    check!(
        "the question is the triad (Yes / No / Cancel)",
        win::dialog_buttons(dialog).len() == 3,
        "{:?}",
        win::dialog_buttons(dialog)
    );
    win::press(dialog, IDNO.0 as u32)?;
    app.wait_clean()?;
    check!(
        "New cleared the document",
        app.title() == format!("Untitled {DASH} Rusty NotePad"),
        "got '{}'",
        app.title()
    );

    let status = app.close()?;
    check!(
        "a clean document closes without asking",
        status.code() == Some(0),
        "exit code {:?}",
        status.code()
    );
    Ok(())
}

/// The menu the window CARRIES is the menu `app::MENU` declares, read
/// back row for row - id, order, label, separator, and the shortcut
/// hint after the tab - for every top-level menu. This is the claim a
/// posted `WM_COMMAND` can never make: posting an id proves the
/// handler works, not that a user could ever reach it. And one rule
/// the data does not state, so the window is asked to: **ids follow
/// menu order**, which puts Exit last.
#[test]
#[ignore]
fn menu_matches_the_data() {
    support::run("menu matches the data", || {
        let mut app = App::launch(&[])?;
        let carried = win::menu_rows(app.hwnd)?;
        let declared = rusty_notepad::app::MENU;
        check!(
            "every top-level menu is carried, in order",
            carried
                .iter()
                .map(|t| t.label.as_str())
                .eq(declared.iter().map(|m| m.label.replace('&', ""))),
            "carried {:?}, declared {:?}",
            carried.iter().map(|t| &t.label).collect::<Vec<_>>(),
            declared
                .iter()
                .map(|m| m.label.replace('&', ""))
                .collect::<Vec<_>>()
        );
        for (top, want) in carried.iter().zip(declared) {
            check!(
                "every declared row is carried, in order",
                top.rows.len() == want.items.len(),
                "{}: carried {} rows, declared {}",
                top.label,
                top.rows.len(),
                want.items.len()
            );
            for (row, item) in top.rows.iter().zip(want.items) {
                match item.command {
                    None => check!(
                        "a separator is carried where declared",
                        row.separator,
                        "{} > {}",
                        top.label,
                        item.label
                    ),
                    Some(command) => {
                        check!(
                            "the row carries its command's id",
                            !row.separator && row.id == command.id(),
                            "{} > {}: carried id {}{}, declared {}",
                            top.label,
                            row.text,
                            row.id,
                            if row.separator { ", a separator" } else { "" },
                            command.id()
                        );
                        check!(
                            "the row carries its label",
                            row.text == item.label.replace('&', ""),
                            "{} > {:?}: carried {:?}, declared {:?}",
                            top.label,
                            row.text,
                            row.text,
                            item.label
                        );
                        // The hint is the floor's spelling of the shortcut
                        // the app declares - "Ctrl+Shift+S", or none.
                        let want_hint =
                            command.accel().map(|(k, c, s)| win::shortcut_text(k, c, s));
                        check!(
                            "the row carries its shortcut hint",
                            row.hint == want_hint,
                            "{} > {}: carried {:?}, declared {:?}",
                            top.label,
                            row.text,
                            row.hint,
                            want_hint
                        );
                    }
                }
            }
        }

        // The rule the data cannot state about itself: within a menu,
        // command ids ascend with position. A row inserted "where there
        // was a gap" breaks this - Save As took 104 because Exit had
        // 103, and the File menu read 100, 101, 102, 104, 103. (Edit
        // had the same inversion, Paste Clean 204 before Select All
        // 203, long before that - nothing had ever read it back.)
        for top in &carried {
            let ids: Vec<u32> = top
                .rows
                .iter()
                .filter(|r| !r.separator)
                .map(|r| r.id)
                .collect();
            for pair in ids.windows(2) {
                check!(
                    "ids ascend with position",
                    pair[0] < pair[1],
                    "{}: {ids:?}",
                    top.label
                );
            }
        }
        app.close()?;
        Ok(())
    })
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
        let bmp = win::capture(app.hwnd)?;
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
        // EXACTLY the two papers the app's palettes define - imported,
        // not spelled. "Anything dark" passed on a LOCKED desktop, whose
        // captures are black - rule 12. A capture that is neither
        // palette is not a capture of this app.
        check!(
            "the paper is a palette colour",
            app.palette()?.is_some(),
            "got {paper:?}, which is neither LIGHT's nor DARK's paper"
        );
        // Type, and find the ink: it must be in the document area (past
        // the gutter) in the top half.
        app.type_text("Hg");
        wait_for("the text to be painted", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            let left = App::text_left(&b, paper);
            b.ink_bbox(
                RECT {
                    left,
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
        app.wait_dirty()?;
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
        app.wait_dirty()?;

        // No: discards, and the window closes cleanly.
        app.post_close();
        app.answer_unsaved(IDNO.0 as u32)?;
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
        let scratch = support::Scratch::new("save")?;
        let path = scratch.path("rusty-e2e-save.txt");
        let name = path
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;

        let mut app = App::launch(&[])?;
        app.type_text("saved by the harness");
        app.wait_dirty()?;

        app.command(Command::FileSave.id()); // FileSave
        let (dialog, edit) = app.expect_file_dialog("the Save As dialog")?;
        win::file_dialog_answer(dialog, edit, name)?;
        wait_for("the file to be written", secs(5), || {
            std::fs::read_to_string(&path).ok()
        })?;
        app.wait_clean()?;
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
            let left = App::text_left(&bmp, paper);
            let n = bmp.count_ink(
                RECT {
                    left,
                    top: 0,
                    right: bmp.w,
                    bottom: cr.bottom / 2,
                },
                paper,
            );
            (n > 20).then_some(n)
        })?;
        check!("the opened file is not dirty", !app.title().contains('*'));
        app.close()?;
        Ok(())
    });
}

/// Save As on an ALREADY-NAMED document: File > Save would write
/// silently to the current path; Save As must put the real
/// GetSaveFileNameW up every time. The new file gets the text, the old
/// one is untouched, and the title follows the new name - clean.
#[test]
#[ignore]
fn save_as_renames() {
    support::run("save as renames", || {
        let scratch = support::Scratch::new("save-as")?;
        let old = scratch.path("rusty-e2e-old.txt");
        let new = scratch.path("rusty-e2e-new.txt");
        let old_name = old
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;
        let new_name = new
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;

        // A NAMED, clean document: launch on a file, exactly as Explorer's
        // "Open with" would. This is the state Save As exists for.
        std::fs::write(&old, "first home")?;
        let mut app = App::launch(&[old_name.as_ref()])?;
        check!(
            "the document is named after the file it launched on",
            app.title() == format!("rusty-e2e-old.txt {DASH} Rusty NotePad"),
            "got {:?}",
            app.title()
        );

        app.command(Command::FileSaveAs.id());
        let (dialog, edit) = app.expect_file_dialog("the Save As dialog on a named document")?;
        check!(
            "the file box offers the current name, not a blank",
            win::text(edit).contains("rusty-e2e-old.txt"),
            "got {:?}",
            win::text(edit)
        );
        win::file_dialog_answer(dialog, edit, new_name)?;
        wait_for("the new file to be written", secs(5), || {
            std::fs::read_to_string(&new).ok()
        })?;
        app.wait_clean()?;
        check!(
            "the new file holds the text",
            std::fs::read_to_string(&new)? == "first home"
        );
        check!(
            "the old file is untouched",
            std::fs::read_to_string(&old)? == "first home"
        );
        check!(
            "the title follows the new name",
            app.title() == format!("rusty-e2e-new.txt {DASH} Rusty NotePad"),
            "got {:?}",
            app.title()
        );

        // And a plain Save now goes to the NEW file: the document lives
        // there. The old file must not see the edit. (A freshly opened
        // document has its caret at the start, so the edit lands there.)
        app.type_text("!");
        app.wait_dirty()?;
        app.command(Command::FileSave.id());
        app.wait_clean()?;
        wait_for("the edit to reach the new file", secs(5), || {
            (std::fs::read_to_string(&new).ok().as_deref() == Some("!first home")).then_some(())
        })?;
        check!(
            "the old file did not get the edit",
            std::fs::read_to_string(&old)? == "first home"
        );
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
        app.type_text("abc");
        let copied = app.copy_all()?;
        check!("Copy carries the selection", copied == "abc", "{copied:?}");

        // Paste appends: the selection is still "abc", so it is replaced.
        set_clipboard_text("XYZ")?;
        app.command(Command::Paste.id());
        app.sync(); // the paste has read the clipboard; the document is XYZ
        let doc = app.copy_all()?;
        check!(
            "Paste replaced the selection with the clipboard's text",
            doc == "XYZ",
            "{doc:?}"
        );

        // Copy with nothing selected: silent. No box appears, the
        // clipboard keeps its text. A fresh app, so the document is
        // clean and nothing is selected.
        drop(app);
        let mut app = App::launch(&[])?;
        set_clipboard_text("untouched")?;
        // [PAIN] #55: "no dialog" cannot be fenced. sync() returns the
        // moment the handler is CALLED, and a handler that opens a
        // MessageBox calls back into the message loop - so the fence
        // returns from inside the box, before it is visible. A negative
        // needs time; this is the one sleep in the harness that is
        // ABOUT time, not standing in for a condition.
        app.command(Command::Copy.id());
        app.sync();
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
        app.command(Command::PasteClean.id());
        app.wait_dirty()?;
        let doc = app.copy_all()?;
        check!(
            "Paste Clean ran the text through clean_text",
            doc == "\"Hi\" - 'till...",
            "{doc:?}"
        );
        app.discard_and_close()?;
        Ok(())
    });
}

/// Plain Paste (Ctrl+V) of Windows CRLF clipboard text normalizes to LF in
/// memory, so saving a new CRLF file writes single CRLF line endings rather
/// than corrupted `\r\r\n`.
#[test]
#[ignore]
fn paste_crlf_saves_cleanly() {
    support::run("paste crlf saves cleanly", || {
        let scratch = support::Scratch::new("paste-crlf")?;
        let path = scratch.path("rusty-e2e-paste-crlf.txt");
        let name = path
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;

        let mut app = App::launch(&[])?;
        set_clipboard_text("one\r\ntwo\r\nthree")?;
        app.command(Command::Paste.id());
        app.wait_dirty()?;

        let doc = app.copy_all()?;
        check!(
            "plain Paste normalized CRLF to LF in memory",
            doc == "one\ntwo\nthree",
            "{doc:?}"
        );

        app.command(Command::FileSave.id());
        let (dialog, edit) = app.expect_file_dialog("the Save As dialog after pasting CRLF")?;
        win::file_dialog_answer(dialog, edit, name)?;
        let bytes = wait_for("the saved file to be written", secs(5), || {
            std::fs::read(&path).ok()
        })?;
        app.wait_clean()?;
        check!(
            "saving a pasted CRLF document writes single CRLF, not \\r\\r\\n",
            bytes == b"one\r\ntwo\r\nthree",
            "{:?}",
            String::from_utf8_lossy(&bytes)
        );
        app.close()?;
        Ok(())
    });
}

/// A drag selects: the highlight is drawn, and Copy carries the
/// selected prefix of the line.
#[test]
#[ignore]
fn selection_highlight() {
    support::run("selection highlight", || {
        let mut app = App::launch(&[])?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        app.type_text("the quick brown fox jumps over the lazy dog");
        app.text_bbox()?;

        // Drag along the first line from the left margin to the middle
        // of the window. Line 1's centre is roughly margin + half a line.
        let y = ((8.0 + 10.0) * scale) as i32;
        let x0 = (8.0 * scale) as i32;
        let cr = app.client_rect();
        let x1 = ((cr.right - cr.left) / 3).max(x0 + 40);
        win::drag(app.hwnd, x0, y, x1, y, 8);

        wait_for("the selection highlight to be painted", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            let paper = b.rgb(b.w / 2, b.h / 2);
            // The app blends the highlight over the paper (alpha), so the
            // painted colour is NOT GetSysColor's; assert a large region
            // that is neither paper nor text-ink appeared on the first line.
            let n = b.count_foreign(
                RECT {
                    left: 0,
                    top: 0,
                    right: b.w,
                    bottom: (30.0 * scale) as i32,
                },
                paper,
            );
            (n > 500).then_some(n)
        })?;

        // The selection is whatever Copy carries - and it must be a
        // strict prefix of the line, which is the predicate; the wait
        // ends only when it is, and the value is worth printing.
        let line = "the quick brown fox jumps over the lazy dog";
        let sel = app.copy_selection(|t| line.starts_with(t) && t.len() < line.len())?;
        check!("the drag selected something", !sel.is_empty(), "{sel:?}");

        // Dragging LEFT past the client edge (negative x under SetCapture)
        // must select back to the start of the line, not wrap to 65535 and
        // select to the end.
        set_clipboard_text("")?;
        win::drag(app.hwnd, x1, y, -20, y, 4);
        let left_sel = app.copy_selection(|t| !t.is_empty())?;
        check!(
            "dragging past the left edge selects to the start, not the end",
            line.starts_with(&left_sel) && left_sel.len() < line.len(),
            "got {left_sel:?}"
        );

        app.discard_and_close()?;
        Ok(())
    });
}

/// A tab advances exactly `TAB_COLUMNS` columns - as a user sees it:
/// where the glyph after a tab lands, in pixels, against a column
/// measured from the same screen. Both numbers are read from ink, so
/// the claim is about what was painted. Before the tab stop was set,
/// the glyph landed 7.3 columns in ("Tab jumps ten spaces").
#[test]
#[ignore]
fn tab_advances_four_columns() {
    support::run("tab advances four columns", || {
        let mut app = App::launch(&[])?;

        // One column: the span of thirty glyphs, divided by thirty.
        // (Thirty, not ten: `text_bbox` waits for a run wider than 100
        // px, and ten columns are fewer than that at 100% scale.)
        app.type_text("012345678901234567890123456789");
        let run = app.text_bbox()?;
        let column = (run.right - run.left) as f32 / 30.0;

        // The glyph after a tab: replace the document with "\tX", then
        // the ink that is painted IS the X, so its left edge is where
        // the tab put it.
        app.command(Command::SelectAll.id());
        app.type_text("\tX");
        app.sync();
        let x_at = wait_for("the tabbed line to be painted", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            let paper = b.rgb(b.w / 2, b.h / 2);
            let left = App::text_left(&b, paper).max(1);
            // Ink anywhere in the top half, right of the gutter.
            let r = b.ink_bbox(
                RECT {
                    left,
                    top: 0,
                    right: b.w,
                    bottom: b.h / 2,
                },
                paper,
            )?;
            (r.right - r.left > 0 && r.right - r.left < column as i32 * 2).then_some(r.left)
        })?;

        let advanced = (x_at - run.left) as f32 / column;
        let want = rusty_notepad::win::TAB_COLUMNS as f32;
        // Within a tenth of a column - a pixel is a fraction of one, so
        // a tighter claim would be about the capture, not the tab. As an
        // integer BEFORE the `check!`: its `!$cond` on a float comparison
        // trips clippy's `negated-partial-comparison`.
        let off_by_tenths = ((advanced - want).abs() * 10.0).ceil() as i32;
        check!(
            "a tab advances TAB_COLUMNS columns",
            off_by_tenths <= 1,
            "X after a tab is {advanced:.2} columns in; want {}",
            rusty_notepad::win::TAB_COLUMNS
        );
        app.discard_and_close()?;
        Ok(())
    });
}

/// A click places the caret: a character typed afterwards lands where
/// the click was - inside the line, not at either end.
#[test]
#[ignore]
fn click_places_caret() {
    support::run("click places caret", || {
        let mut app = App::launch(&[])?;
        let line = "abcdefghij0123456789ABCDEFGHIJ";
        app.type_text(line);
        // The text's bounding box, from a capture: where the glyphs are.
        let bbox = app.text_bbox()?;

        // Click the horizontal centre of the glyphs, on the line's centre.
        let cx = (bbox.left + bbox.right) / 2;
        let cy = (bbox.top + bbox.bottom) / 2;
        win::click(app.hwnd, cx, cy);
        app.type_text("|");

        let doc = app.copy_all()?;
        let at = doc.find('|').unwrap_or(usize::MAX);
        check!(
            "the caret landed inside the line",
            at > 2 && at + 2 < doc.len(),
            "{doc:?}"
        );
        check!(
            "the rest of the line is intact",
            doc.replace('|', "") == line,
            "{doc:?}"
        );
        app.discard_and_close()?;
        Ok(())
    });
}

/// The palette follows the system setting, live, while the app runs -
/// and the chrome follows the palette. Flips the registry the way
/// Settings does, announces it the way Windows does, and reads back
/// what the app CONTROLS: the paper it paints, and the dark-mode
/// attribute it sends DWM. Rule 12: if the paper never changes, look
/// at the desktop before the code.
#[test]
#[ignore]
fn theme_follows_system() {
    support::run("theme follows system", theme_follows_system_scenario);
}
/// The selection drag's lifecycle on the real window: a press starts it,
/// moves carry it, the release ends it - and after the release, a move
/// with no button does NOT extend it. That last claim is the one only a
/// real sequence can make: a drag flag stuck after Up would turn every
/// later mouse move into a selection. Capture itself cannot be proven
/// here: PostMessage bypasses the input machinery, so the capture the
/// press takes is never observed by `capture_holder` - the probe is
/// asserted only for the negative (no capture when idle). A real
/// pointer drag across the window edge is a try-by-hand.
#[test]
#[ignore]
fn selection_drag_lifecycle() {
    support::run("selection drag lifecycle", || {
        let mut app = App::launch(&[])?;
        let line = "alpha bravo charlie delta echo";
        app.type_text(line);
        let bbox = app.text_bbox()?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        let y = (bbox.top + bbox.bottom) / 2;
        let x0 = bbox.left + 2;

        // No capture before anything is pressed.
        check!(
            "no capture while idle",
            app.capture_holder().is_none(),
            "found {:?}",
            app.capture_holder()
        );

        // Press on the line's first glyph, drag right, release INSIDE.
        app.button_down(x0, y);
        app.mouse_move(bbox.left + (60.0 * scale) as i32, y);
        app.button_up(bbox.left + (60.0 * scale) as i32, y);
        let sel = app.copy_selection(|t| line.starts_with(t))?;
        check!(
            "the drag selected a prefix of the line",
            !sel.is_empty() && line.starts_with(&sel),
            "{sel:?}"
        );

        // After the release, a move with no button must not extend.
        // Copy first: if the move DID extend, the clipboard changes.
        set_clipboard_text("")?;
        app.mouse_move(bbox.left + (120.0 * scale) as i32, y);
        app.sync();
        let still = win::clipboard_text().unwrap_or_default();
        check!(
            "a move after the release does not extend the selection",
            still.is_empty(),
            "got {still:?} - selecting stuck"
        );

        // Drag out through the LEFT edge and back: the selection must
        // end at the line's start, never wrap (the captured drag posts
        // negative client coordinates, which must sign-extend, and the
        // released drag must leave the selection as it was).
        app.button_down(bbox.left + (60.0 * scale) as i32, y);
        app.mouse_move(-20, y);
        app.mouse_move(x0, y);
        app.button_up(x0, y);
        let edge_sel = app.copy_selection(|t| !t.is_empty())?;
        check!(
            "the out-and-back drag selects from the very start",
            line.starts_with(&edge_sel) && edge_sel.len() < line.len(),
            "{edge_sel:?}"
        );

        app.discard_and_close()?;
        Ok(())
    });
}

fn theme_follows_system_scenario() -> support::Result<()> {
    let _guard = support::theme::AppModeGuard::capture();
    // The scenario cannot run without a value to flip and restore.
    let Some(original_light) = _guard.original() else {
        eprintln!("SKIP: AppsUseLightTheme is not set");
        return Ok(());
    };
    let app = App::launch(&[])?;
    let want_dark = !original_light;
    let title_before = app.title();
    let paper_before = app.paper()?;
    let chrome_before = app.chrome_dark();
    check!(
        "the app starts in the system's mode",
        chrome_before == Some(want_dark),
        "registry says light={original_light}, chrome_dark={chrome_before:?}"
    );

    support::theme::set_app_mode_light(!original_light)?;
    support::theme::broadcast_change();

    let (paper, chrome) = wait_for("the palette to flip", secs(5), || {
        let paper = app.paper().ok()?;
        let chrome = app.chrome_dark()?;
        (chrome == !want_dark && paper != paper_before).then_some((paper, chrome))
    })?;
    check!(
        "the paper is the other palette's",
        paper != paper_before,
        "before {paper_before:?}, after {paper:?}"
    );
    check!(
        "the chrome followed the palette",
        chrome == !want_dark,
        "wanted {}, got {chrome}",
        !want_dark
    );
    check!(
        "the title survives a theme change",
        app.title() == title_before,
        "before {title_before:?}, after {:?}",
        app.title()
    );
    Ok(())
}

/// The status strip is drawn at the bottom in the chrome colour, the
/// text area ends above it in paper, the panes have ink - and the pane
/// repaints when the caret moves. The PS1 harness's last flaky
/// scenario: it read the strip before the window had finished being
/// sized. Here, `launch` has waited for the window to be painted from
/// state, and the strip's height is read from the app's own constant.
#[test]
#[ignore]
fn status_bar() {
    support::run("status bar", || {
        let mut app = App::launch(&[])?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        app.type_text("abc\ndef");
        let strip_px = (22.0 * scale).round() as i32;
        let cr = app.client_rect();
        let (cw, ch) = (cr.right - cr.left, cr.bottom - cr.top);

        // The strip's colour and the paper's, from what the app paints.
        let palette = app.require_palette()?;
        let paper = (palette.paper.0, palette.paper.1, palette.paper.2);
        let strip = (palette.status.0, palette.status.1, palette.status.2);
        use win::near;

        // Ink in the strip's left third: the panes are drawn. Counted,
        // not read: the pane text is not pixel-readable, so this is the
        // honest assertion - "something ink-coloured is here".
        // "Ink" is anything that is not the strip's chrome or its
        // one-pixel top edge. The panes are drawn in several colours -
        // the histogram of a real strip showed four - so counting one
        // assumed ink colour found nothing. Not-chrome is the honest
        // definition, and it is the one that survives a palette change.
        let ink_in_strip = |b: &win::Bitmap| -> usize {
            (4..cw / 3)
                .flat_map(|x| (ch - strip_px + 2..ch - 2).map(move |y| (x, y)))
                .filter(|&(x, y)| {
                    let c = b.rgb(x, y);
                    !near(c, strip) && !near(c, (28, 28, 28)) && !near(c, (235, 235, 235))
                })
                .count()
        };

        // The two colour checks are assertions about a painted state,
        // and `launch` has already waited for paint - so they are plain
        // checks, not waits. The ink count is waited for: it is the one
        // thing that must be re-read until the panes have drawn.
        let b = win::capture(app.hwnd)?;
        let mid = b.rgb(cw / 2, ch - strip_px / 2);
        let above = b.rgb(cw / 2, ch - strip_px - 4);
        check!(
            "the strip is the chrome colour at the bottom",
            near(mid, strip),
            "found {mid:?} at y={}, wanted {strip:?}",
            ch - strip_px / 2
        );
        check!(
            "the text area ends above the strip",
            near(above, paper),
            "found {above:?}, wanted paper {paper:?}"
        );
        let lit = wait_for("ink in the status panes", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            let lit = ink_in_strip(&b);
            (lit > 40).then_some(lit)
        })?;
        eprintln!("  strip: {lit} ink pixels before the caret moved");

        // The pane "repainted" is asserted on its CONTENT, not its ink
        // count: "Ln 1, Col 8" and "Ln 2, Col 4" differ by four pixels,
        // and a count that close is a predicate waiting to flake. The
        // strip's bytes, before and after, must simply differ.
        let strip_bytes = |b: &win::Bitmap| -> Vec<u8> {
            (ch - strip_px..ch)
                .flat_map(|y| (0..cw / 3).flat_map(move |x| b.rgb(x, y).0.to_le_bytes()))
                .collect()
        };
        let before = strip_bytes(&win::capture(app.hwnd)?);
        // End, Up: line 2, column 4 - a different pane layout.
        app.key(VK_END);
        app.key(VK_UP);
        wait_for(
            "the status pane to repaint on a caret move",
            secs(5),
            || {
                let b = win::capture(app.hwnd).ok()?;
                (strip_bytes(&b) != before).then_some(())
            },
        )?;
        let lit_after = ink_in_strip(&win::capture(app.hwnd)?);
        eprintln!("  strip: {lit} -> {lit_after} ink pixels; the pane's content changed");
        app.discard_and_close()?;
        Ok(())
    });
}

/// One app, one window. A second launch hands its path to the first and
/// exits without making a window; the first opens it. A second launch
/// with no path just exits. And the handoff is gated like any Open: a
/// dirty document is asked about, not discarded.
#[test]
#[ignore]
fn single_instance() {
    support::run("single instance", || {
        let scratch = support::Scratch::new("single")?;
        let path = scratch.path("handoff.txt");
        let path2 = scratch.path("handoff2.txt");
        std::fs::write(&path, "handed off")?;
        std::fs::write(&path2, "second file")?;
        let a = path.as_os_str();
        let b = path2.as_os_str();

        // 1. The launch path: a FIRST launched with a file opens it.
        let mut first = App::launch(&[a])?;
        check!(
            "a first launch with a path opens it",
            first.title() == format!("handoff.txt {DASH} Rusty NotePad"),
            "got {:?}",
            first.title()
        );

        // 2. A SECOND with a path: exits at once, makes no window; the
        //    first opens it.
        let mut second = first.second_instance(&[b])?;
        wait_for("a second launch with a path to exit", secs(10), || {
            second.exited().then_some(())
        })?;
        check!(
            "the second launch made no window",
            win::find_by_class(second.id(), support::app::CLASS).is_none(),
            "a window was made"
        );
        wait_for("the first to open the handed-off file", secs(5), || {
            (first.title() == format!("handoff2.txt {DASH} Rusty NotePad")).then_some(())
        })?;
        let doc = first.copy_all()?;
        check!(
            "the document is the handed-off file's text",
            doc == "second file",
            "got {doc:?}"
        );

        // 3. A SECOND with no path: exits, changes nothing.
        let mut third = first.second_instance(&[])?;
        wait_for("a second launch with no path to exit", secs(10), || {
            third.exited().then_some(())
        })?;
        check!(
            "and it leaves the first's document alone",
            first.title() == format!("handoff2.txt {DASH} Rusty NotePad"),
            "got {:?}",
            first.title()
        );

        // 4. The gate: a DIRTY first, handed a path, is asked - not
        //    discarded. Cancel keeps the dirty document; "No" would
        //    DISCARD it, which is why Cancel is the answer here.
        first.type_text(" dirty");
        first.wait_dirty()?;
        std::fs::write(&path, "should not appear")?;
        let mut fourth = first.second_instance(&[a])?;
        let dialog = first.expect_dialog("a dirty first to be asked before the handoff opens")?;
        check!(
            "the question is the unsaved-changes one",
            win::child_text(dialog, 0xFFFF).is_some_and(|t| t.contains("Save changes")),
            "got {:?}",
            win::child_text(dialog, 0xFFFF)
        );
        first.answer_unsaved(IDCANCEL.0 as u32)?;
        first.wait_dirty()?;
        wait_for("the fourth launch to exit too", secs(10), || {
            fourth.exited().then_some(())
        })?;

        first.discard_and_close()?;
        Ok(())
    });
}

/// Optional CLI flags (`--width`, `--height`, and `--key=value`) size the
/// window in DIPs (scaled by its monitor's DPI) while still letting a
/// positional path open a file.
#[test]
#[ignore]
fn cli_window_size_and_file() {
    support::run("cli window size and file", || {
        let scratch = support::Scratch::new("cli-size")?;
        let path = scratch.path("sized.txt");
        std::fs::write(&path, "hello sized")?;

        // 1. Separate flags + positional file path.
        let mut app = App::launch(&[
            std::ffi::OsStr::new("--width"),
            std::ffi::OsStr::new("640"),
            std::ffi::OsStr::new("--height"),
            std::ffi::OsStr::new("420"),
            path.as_os_str(),
        ])?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        let expected_w = (640.0 * scale) as i32;
        let expected_h = (420.0 * scale) as i32;
        let rect = win::window_rect(app.hwnd);
        check!(
            "--width 640 sizes the window width to 640 DIPs",
            win::width(rect) == expected_w,
            "got {}, expected {expected_w} (dpi scale {scale})",
            win::width(rect)
        );
        check!(
            "--height 420 sizes the window height to 420 DIPs",
            win::height(rect) == expected_h,
            "got {}, expected {expected_h} (dpi scale {scale})",
            win::height(rect)
        );
        check!(
            "the positional file path still opens alongside flags",
            app.title() == format!("sized.txt {DASH} Rusty NotePad"),
            "got {:?}",
            app.title()
        );
        let doc = app.copy_all()?;
        check!(
            "the opened file's text is loaded",
            doc == "hello sized",
            "got {doc:?}"
        );
        app.close()?;

        // 2. `--width=N` / `--height=N` form with no file.
        let mut app = App::launch(&[
            std::ffi::OsStr::new("--width=520"),
            std::ffi::OsStr::new("--height=360"),
        ])?;
        let scale = win::dpi(app.hwnd) as f32 / 96.0;
        let expected_w = (520.0 * scale) as i32;
        let expected_h = (360.0 * scale) as i32;
        let rect = win::window_rect(app.hwnd);
        check!(
            "--width=520 sizes the window width to 520 DIPs",
            win::width(rect) == expected_w,
            "got {}, expected {expected_w} (dpi scale {scale})",
            win::width(rect)
        );
        check!(
            "--height=360 sizes the window height to 360 DIPs",
            win::height(rect) == expected_h,
            "got {}, expected {expected_h} (dpi scale {scale})",
            win::height(rect)
        );
        check!(
            "with no file, the document is Untitled",
            app.title() == format!("Untitled {DASH} Rusty NotePad"),
            "got {:?}",
            app.title()
        );
        app.close()?;
        Ok(())
    });
}

#[test]
#[ignore]
fn undo_redo_restores_selection_and_saved_title() {
    support::run("undo and redo", || {
        let mut app = App::launch(&[])?;
        let menus = win::menu_rows(app.hwnd)?;
        let command = |name: &str| {
            menus
                .iter()
                .find(|m| m.label == "Edit")
                .and_then(|m| m.rows.iter().find(|row| row.text == name))
                .map(|row| row.id)
        };
        let (Some(undo), Some(redo)) = (command("Undo"), command("Redo")) else {
            return support::fail("expected Edit > Undo and Redo");
        };
        app.type_text("original");
        app.wait_dirty()?;
        app.command(undo);
        app.wait_clean()?;
        app.command(redo);
        app.wait_dirty()?;
        app.command(Command::SelectAll.id());
        app.type_text("new");
        app.command(undo);
        check!(
            "Undo restores the selected text",
            app.copy_selection(|_| true)? == "original"
        );
        app.command(redo);
        check!("Redo restores the replacement", app.copy_all()? == "new");
        app.discard_and_close()?;
        Ok(())
    });
}

/// Line numbers appear in a left-hand gutter by default, can be toggled
/// off and back on via View > Line Numbers, and clicking into the text
/// area while the gutter is visible still places the caret inside the
/// text (hit-testing accounts for the gutter offset).
#[test]
#[ignore]
fn line_numbers_gutter() {
    support::run("line numbers gutter", || {
        let mut app = App::launch(&[])?;
        let menus = win::menu_rows(app.hwnd)?;
        let toggle = menus
            .iter()
            .find(|m| m.label == "View")
            .and_then(|m| m.rows.iter().find(|row| row.text == "Line Numbers"))
            .map(|row| row.id);
        let Some(toggle_id) = toggle else {
            return support::fail("expected View > Line Numbers menu item");
        };

        // By default, the gutter is visible on the left: at mid-height
        // (well below line 1, above the status bar), pixel (2, h/2) is
        // the gutter chrome (`theme.status`), NOT `theme.paper`.
        let palette = app
            .palette()?
            .ok_or_else(|| support::Failure("window paper is not a known palette".into()))?;
        let paper = (palette.paper.0, palette.paper.1, palette.paper.2);
        let status = (palette.status.0, palette.status.1, palette.status.2);

        let bmp = win::capture(app.hwnd)?;
        let mid_y = bmp.h / 2;
        check!(
            "gutter background is painted on the left by default",
            bmp.rgb(2, mid_y) == status,
            "at (2, {mid_y}) got {:?}, expected gutter chrome {:?}",
            bmp.rgb(2, mid_y),
            status
        );

        // And line 1's number has ink in the top of the gutter even on an
        // empty Untitled document.
        let gutter_right = (0..bmp.w)
            .find(|&x| bmp.rgb(x, mid_y) == paper)
            .unwrap_or(0);
        check!(
            "the gutter has a positive width before the paper begins",
            gutter_right > 10,
            "paper started at x={gutter_right}"
        );
        let gutter_ink = bmp.count_ink(
            RECT {
                left: 0,
                top: 0,
                right: gutter_right.saturating_sub(2),
                bottom: bmp.h / 4,
            },
            status,
        );
        check!(
            "line 1 is drawn in the gutter on a fresh document",
            gutter_ink > 0,
            "found {gutter_ink} ink pixels in gutter 0..{gutter_right}"
        );

        // Click into the text area while the gutter is visible: typing
        // afterwards lands inside the line, proving hit_test accounts for
        // the gutter offset.
        let line = "abcdefghij0123456789ABCDEFGHIJ";
        app.type_text(line);
        let text_bbox = wait_for("text painted to the right of the gutter", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            let r = b.ink_bbox(
                RECT {
                    left: gutter_right + 1,
                    top: 0,
                    right: b.w,
                    bottom: b.h / 2,
                },
                paper,
            )?;
            (r.right - r.left > 100).then_some(r)
        })?;
        let cx = (text_bbox.left + text_bbox.right) / 2;
        let cy = (text_bbox.top + text_bbox.bottom) / 2;
        win::click(app.hwnd, cx, cy);
        app.type_text("|");
        let doc = app.copy_all()?;
        let at = doc.find('|').unwrap_or(usize::MAX);
        check!(
            "clicking with the gutter visible places the caret inside the line",
            at > 2 && at + 2 < doc.len(),
            "{doc:?}"
        );

        // Toggle View > Line Numbers OFF: the left edge reverts to paper.
        app.command(toggle_id);
        wait_for("gutter to disappear when toggled off", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            (b.rgb(2, b.h / 2) == paper).then_some(())
        })?;

        // Toggle View > Line Numbers back ON: the gutter returns.
        app.command(toggle_id);
        wait_for("gutter to return when toggled on", secs(5), || {
            let b = win::capture(app.hwnd).ok()?;
            (b.rgb(2, b.h / 2) == status).then_some(())
        })?;

        app.discard_and_close()?;

        // Opening a 120-line file widens the gutter from 2 digits to 3.
        let scratch = support::Scratch::new("line-numbers")?;
        let path = scratch.path("hundred-plus.txt");
        let body: String = (1..=120).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, &body)?;
        let mut long_app = App::launch(&[path.as_os_str()])?;
        let wide_gutter = wait_for("gutter to widen for 3-digit line numbers", secs(5), || {
            let b = win::capture(long_app.hwnd).ok()?;
            let right = App::text_left(&b, paper);
            (right > gutter_right).then_some(right)
        })?;
        check!(
            "a 120-line file widens the gutter beyond the 2-digit width",
            wide_gutter > gutter_right,
            "120-line gutter ended at x={wide_gutter}, 1-line gutter ended at x={gutter_right}"
        );
        long_app.close()?;
        Ok(())
    });
}

/// File > New must reset the remembered file layout (BOM and line endings)
/// back to `Layout::NEW` (CRLF, no BOM), rather than leaking the previous
/// file's encoding onto a newly created document.
#[test]
#[ignore]
fn file_new_resets_file_layout() {
    support::run("file new resets file layout", || {
        let scratch = support::Scratch::new("new-layout")?;
        let bom_lf = scratch.path("bom-lf.txt");
        let fresh = scratch.path("fresh.txt");
        let fresh_name = fresh
            .to_str()
            .ok_or_else(|| support::Failure("temp path is not UTF-8".into()))?;

        // Open a file that carries both a UTF-8 BOM and LF line endings.
        std::fs::write(&bom_lf, b"\xEF\xBB\xBFalpha\nbeta")?;
        let mut app = App::launch(&[bom_lf.as_os_str()])?;
        check!(
            "the BOM/LF file opened cleanly",
            app.title() == format!("bom-lf.txt {DASH} Rusty NotePad"),
            "got {:?}",
            app.title()
        );

        // File > New starts a fresh document, which must not inherit BOM/LF.
        app.command(Command::FileNew.id());
        wait_for("File > New to reset the title to Untitled", secs(5), || {
            (app.title() == format!("Untitled {DASH} Rusty NotePad")).then_some(())
        })?;

        app.type_text("one\ntwo");
        app.wait_dirty()?;

        app.command(Command::FileSave.id());
        let (dialog, edit) = app.expect_file_dialog("the Save As dialog after File > New")?;
        win::file_dialog_answer(dialog, edit, fresh_name)?;
        let bytes = wait_for("the new file to be written", secs(5), || {
            std::fs::read(&fresh).ok()
        })?;
        app.wait_clean()?;
        check!(
            "the new file is saved as CRLF with no BOM (Layout::NEW)",
            bytes == b"one\r\ntwo",
            "got {:?}",
            bytes
        );

        app.close()?;
        Ok(())
    });
}

/// Format > Font... opens the native ChooseFontW dialog pre-filled with the
/// current font (Consolas 12), Cancel leaves the rendered size unchanged,
/// choosing a larger size (28 pt) visibly grows the rendered text, and
/// reopening the dialog remembers the new size.
#[test]
#[ignore]
fn format_font_changes_rendered_size() {
    support::run("format font changes rendered size", || {
        // Standard Win32 ChooseFontW combo control IDs (dlgs.h):
        // cmb1 = Font family, cmb3 = Font size.
        const CMB_FAMILY: i32 = 0x0470;
        const CMB_SIZE: i32 = 0x0472;

        let mut app = App::launch(&[])?;
        let menus = win::menu_rows(app.hwnd)?;
        let font_id = menus
            .iter()
            .find(|m| m.label == "Format")
            .and_then(|m| m.rows.iter().find(|row| row.text == "Font..."))
            .map(|row| row.id);
        let Some(font_id) = font_id else {
            return support::fail("expected Format > Font... menu item");
        };

        // Measure initial glyph height at the default 12 pt font.
        app.type_text("HgHgHgHgHgHgHgHgHgHg");
        let bbox_before = app.text_bbox()?;
        let h_before = bbox_before.bottom - bbox_before.top;
        check!(
            "initial text has a measurable height",
            h_before > 4,
            "got h_before={h_before}"
        );

        // Open Format > Font..., verify pre-filled values, then Cancel.
        app.command(font_id);
        let dialog = wait_for(
            "the Font dialog to appear with its controls",
            secs(5),
            || {
                win::dialogs(app.pid())
                    .into_iter()
                    .find(|&d| win::child_by_id(d, CMB_SIZE).is_some())
            },
        )?;
        let family = win::child_text(dialog, CMB_FAMILY).unwrap_or_default();
        let size = win::child_text(dialog, CMB_SIZE).unwrap_or_default();
        check!(
            "the Font dialog is pre-filled with Consolas",
            family.eq_ignore_ascii_case("Consolas"),
            "got {family:?}"
        );
        check!(
            "the Font dialog is pre-filled with size 12",
            size == "12",
            "got {size:?}"
        );
        win::press(dialog, IDCANCEL.0 as u32)?;

        // Open again, pick size 28, press OK, and verify glyphs grow.
        app.command(font_id);
        let dialog = wait_for("the Font dialog to reappear", secs(5), || {
            win::dialogs(app.pid())
                .into_iter()
                .find(|&d| win::child_by_id(d, CMB_SIZE).is_some())
        })?;
        win::font_dialog_select(dialog, CMB_SIZE, "28")?;
        win::press(
            dialog,
            windows::Win32::UI::WindowsAndMessaging::IDOK.0 as u32,
        )?;

        let h_after = wait_for(
            "the rendered text height to grow after changing font size",
            secs(5),
            || {
                let b = app.text_bbox().ok()?;
                let h = b.bottom - b.top;
                (h > h_before * 3 / 2).then_some(h)
            },
        )?;
        check!(
            "28 pt text is noticeably taller than 12 pt text",
            h_after > h_before * 3 / 2,
            "before={h_before}, after={h_after}"
        );

        // Re-open Format > Font... and confirm it remembers size 28.
        app.command(font_id);
        let dialog = wait_for("the Font dialog to open a third time", secs(5), || {
            win::dialogs(app.pid())
                .into_iter()
                .find(|&d| win::child_by_id(d, CMB_SIZE).is_some())
        })?;
        let remembered = win::child_text(dialog, CMB_SIZE).unwrap_or_default();
        check!(
            "reopening Format > Font... remembers the new size (28)",
            remembered == "28",
            "got {remembered:?}"
        );
        win::press(dialog, IDCANCEL.0 as u32)?;

        app.discard_and_close()?;
        Ok(())
    });
}
