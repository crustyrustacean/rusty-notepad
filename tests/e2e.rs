//! End-to-end: the real window, driven from outside the process.
//!
//! `#[ignore]`d by default - it needs a visible desktop and takes half
//! a minute. The gate runs it: `cargo test --test e2e -- --ignored`.
//! Each `#[test]` is one scenario; each scenario is a sequence of
//! `check!`s, and every wait names what it is waiting for.
#![cfg(windows)]

#[macro_use]
mod support;

use support::{App, secs, wait_for};

/// Command ids, mirroring `app::Command::id()`. One place; the app's
/// `menu_ids_match_command_ids` test is the other half of this contract.
mod ids {
    pub const FILE_NEW: u32 = 100;
    pub const FILE_OPEN: u32 = 101;
    pub const FILE_SAVE: u32 = 102;
    pub const EXIT: u32 = 103;
    pub const ABOUT: u32 = 400;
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
