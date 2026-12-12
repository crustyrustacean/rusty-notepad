// ============================================================================
// rusty-notepad -- src/win/airlock.rs -- the WndProc boundary.
// ============================================================================
//
// The one place the floor reaches up into app code. Raw (hwnd, msg, wparam,
// lparam) comes in; a SAFE summary (char, command id, client size, document
// text) is extracted and handed to crate::app::; Effects come back and are
// EXECUTED here -- the only place OS calls happen in response to app
// decisions.
//
// THE INVARIANT that keeps the pointer unsafe honest:
//   OWNED DATA CROSSES EVERY BOUNDARY. No reference derived from the raw
//   state pointer is ever held across a call that could reenter this window
//   (MessageBoxW pumps messages). Each handler borrow ends before the next
//   OS call; only owned values (char, Command, Vec<u16>, String) travel.
//
// Message-order contract with the OS:
//   WM_NCCREATE      first message; park the state pointer
//   ...              state must be live and exclusively ours
//   WM_DESTROY       teardown begins; state STILL live (children say
//                    goodbye here) -- but nothing after this may mutate
//   WM_NCDESTROY     the LAST message the window receives; free here,
//                    then null GWLP_USERDATA so a stray late message
//                    finds null, not freed memory
//
// Handlers return Result; failures are logged, then DefWindowProcW runs.

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::WindowsAndMessaging::{
        CREATESTRUCTW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, MB_ICONWARNING, MB_OK,
        MB_YESNO, MessageBoxW, PostQuitMessage, SetWindowLongPtrW, SetWindowTextW, WM_CHAR,
        WM_COMMAND, WM_DESTROY, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SIZE, IDYES,
    },
};
use windows::core::{HSTRING, Result, w};

use crate::app::{self, AppState, Command, Effect};

// Per-window state parked in GWLP_USERDATA (boilerplate [PAIN] #2/#4: parked
// at WM_NCCREATE, so messages arriving DURING creation see real state).
//
// SAFETY: returns a raw pointer only. The pointer is valid from WM_NCCREATE
// (park) through WM_NCDESTROY (free) -- see the message-order contract above.
// Dereferencing it is sound only between those two points, on the thread
// that pumps this window's messages (Windows delivers WndProc calls for one
// window on one thread, serialized -- there is no concurrent accessor).
unsafe fn state(hwnd: HWND) -> *mut AppState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState }
}

// ----------------------------------------------------------------------------
// The WndProc itself: park state at NCCREATE, free it at NCDESTROY, route
// everything through the safe dispatch below.
pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCREATE: first message ever; park the pointer main() smuggled in
    // via CreateWindowExW's lpparam. MUST fall through to DefWindowProcW --
    // an early return fails window creation silently.
    if msg == WM_NCCREATE {
        // SAFETY: lparam is a pointer to CREATESTRUCTW for this message by
        // the Win32 contract (per MSDN); lpCreateParams is the value main()
        // passed to CreateWindowExW -- our Box<AppState>, still owned by the
        // allocation.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        let state_ptr = cs.lpCreateParams.cast::<AppState>();
        // SAFETY: parking the one-time initialization value; GWLP_USERDATA
        // starts null and this message is delivered exactly once.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };
    }

    // SAFETY: see `state` above -- valid WM_NCCREATE..=WM_NCDESTROY. (After
    // WM_NCDESTROY this reads the null we parked there; the null-checks in
    // wndproc_inner turn a stray late message into a no-op, not a crash.)
    let state_ptr = unsafe { state(hwnd) };

    // WM_NCDESTROY is the LAST message: free the box, then blind the slot so
    // nothing -- not even us -- can reach freed memory afterward.
    if msg == WM_NCDESTROY {
        if !state_ptr.is_null() {
            // SAFETY: the pointer was created by exactly one Box::into_raw in
            // run() and has never been freed elsewhere; WM_NCDESTROY runs
            // once, after which the slot is nulled below.
            drop(unsafe { Box::from_raw(state_ptr) });
            // SAFETY: writing null over the parked slot.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        }
        // Fall through to DefWindowProcW: it finishes window teardown.
    }

    // Handlers return Result; failures are logged, then DefWindowProcW runs.
    match wndproc_inner(hwnd, msg, wparam, lparam, state_ptr) {
        Ok(lresult) => lresult,
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

// ----------------------------------------------------------------------------
// Safe dispatch: summarize raw OS values into owned data, ask the app layer,
// execute the resulting Effects. Handler borrows end before any OS call.
fn wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    state_ptr: *mut AppState,
) -> Result<LRESULT> {
    // State-dependent arms are no-ops before park / after free: a message
    // arriving without live state has nothing to act on.
    if state_ptr.is_null() {
        return Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }

    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32; // low 16 bits: the item ID
            if let Some(command) = Command::from_id(id) {
                // Borrow ends at the semicolon: owned Effect crosses on.
                // One short borrow: effect + owned title, gone by the
                // semicolon -- execute() runs borrow-free.
                let (effect, title) = {
                    let s = unsafe { &mut *state_ptr };
                    (app::handle_command(s, command), s.title())
                };
                execute(hwnd, effect, &title)?;
            }
            Ok(LRESULT(0))
        }

        WM_CHAR => {
            let ch = char::from_u32(wparam.0 as u32).unwrap_or('\0');
            let (effect, title) = {
                let s = unsafe { &mut *state_ptr };
                (app::handle_char(s, ch), s.title())
            };
            execute(hwnd, effect, &title)?;
            Ok(LRESULT(0))
        }

        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u16 as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u16 as i32;
            let _ = app::handle_resize(unsafe { &mut *state_ptr }, w, h);
            // CS_HREDRAW|CS_VREDRAW forces the repaint; nothing to execute.
            Ok(LRESULT(0))
        }

        WM_PAINT => {
            // Summarize the document into owned UTF-16 and END the borrow
            // before calling into GDI (BeginPaint can send messages).
            let wide: Vec<u16> = unsafe { (*state_ptr).document_utf16() };
            super::paint::paint(hwnd, &wide)
        }

        WM_DESTROY => {
            // Teardown begins; children say goodbye here. We own no children
            // yet -- nothing to do except let DefWindowProcW run. (The box
            // is freed at WM_NCDESTROY, the LAST message -- see wndproc.)
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        _ => Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
    }
}


// ----------------------------------------------------------------------------
// Effect execution: the ONLY place app intentions become OS calls. Takes
// only owned data (the Effect plus any payloads computed from state before
// this call) -- no reference derived from the state pointer survives into
// this function, so reentrancy (MessageBoxW pumps) can never observe a
// live borrow.
fn execute(hwnd: HWND, effect: Effect, title: &str) -> Result<()> {
    match effect {
        Effect::Changed => {
            // Retitle + repaint together, so the title bar can never
            // visibly lag the document. `title` is owned; no borrow held.
            let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        Effect::Nothing => {}
        Effect::ConfirmDiscard => {
            // MessageBoxW pumps messages: no state reference is held here.
            let answer = unsafe {
                MessageBoxW(
                    Some(hwnd),
                    &HSTRING::from("Discard unsaved changes?"),
                    w!("Rusty NotePad"),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if answer == IDYES {
                unsafe { PostQuitMessage(0) };
            }
            // No: swallow; the document survives.
        }
        Effect::About => {
            unsafe {
                MessageBoxW(
                    Some(hwnd),
                    &HSTRING::from("Rusty NotePad -- built on the win32 floor"),
                    w!("About Rusty NotePad"),
                    MB_OK,
                )
            };
        }
        Effect::Quit => unsafe { PostQuitMessage(0) },
    }
    Ok(())
}
