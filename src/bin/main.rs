// ============================================================================
// rusty-notepad -- src/bin/main.rs -- the bootstrap.
// ============================================================================
//
// The whole binary: instantiate state, hand it to the floor, pump until the
// OS says stop. No Win32 names appear here -- the floor (crate::win) is the
// only tree that touches the OS, and the app layer (crate::app) is the only
// tree that decides anything.

use rusty_notepad::win;

fn main() -> rusty_notepad::Result<()> {
    win::run("Rusty NotePad", 800, 500)
}
