// src/bin/main.rs
//
// The binary entry point. All the real work lives in the library:
// `win::run` registers the window class, creates the window (parking the
// app state + D2D renderer for the WndProc), installs the menu, and pumps
// messages until WM_QUIT. Returning `rusty_notepad::Result` from `main`
// makes any setup error print via `Debug` and set a nonzero exit code.

use rusty_notepad::win;

fn main() -> rusty_notepad::Result<()> {
    win::run("Rusty NotePad", 800, 500)
}
