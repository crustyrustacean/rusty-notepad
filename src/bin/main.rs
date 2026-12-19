// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/bin/main.rs
//
// The binary entry point. All the real work lives in the library:
// `win::run` registers the window class, creates the window (parking the
// app state + D2D renderer for the WndProc), installs the menu, and pumps
// messages until WM_QUIT. Returning `rusty_notepad::Result` from `main`
// makes any setup error print via `Debug` and set a nonzero exit code.

// A Windows GUI app, not a console app: no terminal window beside it. Only
// in release, so error output still has somewhere to go during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rusty_notepad::win;

fn main() -> rusty_notepad::Result<()> {
    // A path on the command line is a file to open ("Open with", a
    // shortcut). Everything after the program's name, if anything.
    let launch = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    win::run(rusty_notepad::app::APP_NAME, 800, 500, launch)
}
