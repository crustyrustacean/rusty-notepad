// rusty-notepad -- src/lib.rs -- library root.
//
// Two module trees, one rule:
//   - `app` -- the document/view state machine. Safe Rust under
//     #![forbid(unsafe_code)]; it never names windows::Win32, so the OS is
//     unreachable from it. The window is a pure function of AppState.
//   - `win` -- the floor. The ONLY module tree allowed to name
//     windows::Win32: the WndProc airlock, paint, menus, RAII wrappers, and
//     the message pump.
//
// bin/main.rs sits on top of both: make state, make window, pump messages.
// (windows::core -- HSTRING, Result, w! -- is the support layer, not the
// Win32 floor; it appears only in `win` and in the re-export below.)

pub mod app;
pub mod win;

// The floor's error type, re-exported so the binary never names `windows`.
pub use windows::core::Result;
