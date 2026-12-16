// src/win/airlock.rs
//
// The WndProc boundary: raw messages come in, safe summaries go to the app
// layer, Effects come back and are executed here. No reference derived from
// the state pointer is held across a call that can reenter this window
// (MessageBoxW pumps); only owned values cross.

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::Input::KeyboardAndMouse::{
        GetKeyState, SetFocus, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT,
        VK_UP,
    },
    Foundation::RECT,
    UI::WindowsAndMessaging::{
        CREATESTRUCTW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, KillTimer, MB_ICONWARNING,
        MB_OK, MB_YESNO, MessageBoxW, PostQuitMessage, SWP_NOZORDER, SetTimer, SetWindowLongPtrW,
        SetWindowPos, SetWindowTextW, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED,
        WM_KILLFOCUS, WM_KEYDOWN, WM_CAPTURECHANGED, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
        WM_SETFOCUS, WM_SIZE, WM_TIMER, IDYES,
    },
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::core::{HSTRING, Result, w};

use super::d2d::{self, D2dRenderer};
use crate::app::{self, byte_offset, AppState, Command, Effect, Move};

pub struct WindowBundle {
    pub state: AppState,
    pub renderer: D2dRenderer,
    /// Presentation-only: whether the caret is drawn this frame.
    pub caret_visible: bool,
    pub focused: bool,
    /// A left-button drag is in progress, extending the selection.
    pub selecting: bool,
}

const CARET_TIMER_ID: usize = 1;
const CARET_BLINK_MS: u32 = 530;

// SAFETY: valid from WM_NCCREATE (park) through WM_NCDESTROY (free). WndProc
// calls for one window arrive on one thread, serialized.
unsafe fn bundle(hwnd: HWND) -> *mut WindowBundle {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowBundle }
}

pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCREATE is the first message; park the pointer smuggled through
    // CreateWindowExW's lpparam. Must fall through to DefWindowProcW.
    if msg == WM_NCCREATE {
        // SAFETY: lparam points to CREATESTRUCTW for this message.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        let bundle_ptr = cs.lpCreateParams.cast::<WindowBundle>();
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, bundle_ptr as isize) };
    }

    // SAFETY: see `bundle`. After WM_NCDESTROY this reads the null written
    // there; the null check in wndproc_inner makes late messages no-ops.
    let bundle_ptr = unsafe { bundle(hwnd) };

    // WM_NCDESTROY is the last message: free, then blind the slot.
    if msg == WM_NCDESTROY && !bundle_ptr.is_null() {
        // SAFETY: one Box::into_raw in run(), never freed elsewhere.
        drop(unsafe { Box::from_raw(bundle_ptr) });
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }

    match wndproc_inner(hwnd, msg, wparam, lparam, bundle_ptr) {
        Ok(lresult) => lresult,
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    bundle_ptr: *mut WindowBundle,
) -> Result<LRESULT> {
    if bundle_ptr.is_null() {
        return Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }

    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32;
            if let Some(command) = Command::from_id(id) {
                // Borrow ends at the semicolon; execute() runs borrow-free.
                let (effect, title) = {
                    let b = unsafe { &mut *bundle_ptr };
                    b.caret_visible = true;
                    dispatch_command(hwnd, b, command)
                };
                execute(hwnd, effect, &title);
            }
            Ok(LRESULT(0))
        }

        WM_CHAR => {
            let unit = (wparam.0 & 0xFFFF) as u16;
            let (effect, title) = {
                let b = unsafe { &mut *bundle_ptr };
                b.caret_visible = true;
                (app::handle_code_unit(&mut b.state, unit), b.state.title())
            };
            execute(hwnd, effect, &title);
            Ok(LRESULT(0))
        }

        WM_KEYDOWN => {
            let key = (wparam.0 & 0xFFFF) as u16;
            // Shift at the moment the key was pressed: selects instead of moves.
            let extend = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let (effect, title) = {
                let b = unsafe { &mut *bundle_ptr };
                b.caret_visible = true;
                let effect = match key {
                    k if k == VK_DELETE.0 => Some(app::handle_delete(&mut b.state)),
                    k if k == VK_LEFT.0 => app::handle_move(&mut b.state, Move::Left, extend),
                    k if k == VK_RIGHT.0 => app::handle_move(&mut b.state, Move::Right, extend),
                    k if k == VK_HOME.0 => app::handle_move(&mut b.state, Move::LineStart, extend),
                    k if k == VK_END.0 => app::handle_move(&mut b.state, Move::LineEnd, extend),
                    k if k == VK_UP.0 => Some(move_vertical(b, true, extend)),
                    k if k == VK_DOWN.0 => Some(move_vertical(b, false, extend)),
                    _ => None,
                };
                let effect = effect.unwrap_or(Effect::Nothing);
                // Moving the caret never changes the title.
                let title = if effect == Effect::Changed { b.state.title() } else { String::new() };
                (effect, title)
            };
            execute(hwnd, effect, &title);
            Ok(LRESULT(0))
        }

        WM_SETFOCUS => {
            let b = unsafe { &mut *bundle_ptr };
            b.focused = true;
            b.caret_visible = true;
            unsafe { SetTimer(Some(hwnd), CARET_TIMER_ID, CARET_BLINK_MS, None) };
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_KILLFOCUS => {
            let b = unsafe { &mut *bundle_ptr };
            b.focused = false;
            let _ = unsafe { KillTimer(Some(hwnd), CARET_TIMER_ID) };
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_TIMER => {
            if wparam.0 == CARET_TIMER_ID {
                let b = unsafe { &mut *bundle_ptr };
                b.caret_visible = !b.caret_visible;
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            Ok(LRESULT(0))
        }

        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // Clicking the client area also takes keyboard focus.
            let _ = unsafe { SetFocus(Some(hwnd)) };
            let extend = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let hit = hit_test(hwnd, bundle_ptr, lparam);
            let b = unsafe { &mut *bundle_ptr };
            if let Some(utf16) = hit {
                // A double-click reports the second press as its own message.
                let index = app::char_index_at(&b.state, utf16 as usize);
                let effect = if msg == WM_LBUTTONDBLCLK {
                    app::handle_double_click(&mut b.state, index)
                } else {
                    app::handle_click(&mut b.state, index, extend)
                };
                finish_caret_move(hwnd, b, effect);
            }
            b.selecting = true;
            // Capture so the drag continues when the pointer leaves the
            // window, and so the matching BUTTONUP reaches us regardless.
            let _ = unsafe { SetCapture(hwnd) };
            Ok(LRESULT(0))
        }

        WM_MOUSEMOVE => {
            let b = unsafe { &mut *bundle_ptr };
            if b.selecting && let Some(utf16) = hit_test(hwnd, bundle_ptr, lparam) {
                let index = app::char_index_at(&b.state, utf16 as usize);
                let effect = app::handle_drag(&mut b.state, index);
                finish_caret_move(hwnd, b, effect);
            }
            Ok(LRESULT(0))
        }

        WM_LBUTTONUP => {
            let b = unsafe { &mut *bundle_ptr };
            if b.selecting {
                b.selecting = false;
                let _ = unsafe { ReleaseCapture() };
            }
            Ok(LRESULT(0))
        }

        WM_CAPTURECHANGED => {
            // Capture was taken away (another window, a menu); end the drag.
            let b = unsafe { &mut *bundle_ptr };
            b.selecting = false;
            Ok(LRESULT(0))
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16; // 120 per notch
            let b = unsafe { &mut *bundle_ptr };
            // Three lines per notch at the current line height.
            let step = -(delta as f32) / 120.0 * 3.0 * b.renderer.line_height();
            let effect = app::scroll_by(&mut b.state, step);
            execute(hwnd, effect, "");
            Ok(LRESULT(0))
        }

        // The window moved to a monitor of a different scale. The geometry
        // is all in DIPs (goal_x, scroll_y, view_height) so only the render
        // target cares: drop it, and the next paint rebuilds at the new DPI.
        // The reflow that follows can move the caret's line, so reveal it.
        WM_DPICHANGED => {
            let b = unsafe { &mut *bundle_ptr };
            b.renderer.dpi_changed();
            b.state.forget_caret();
            // lParam points at Windows' suggested RECT for the new scale.
            // A null lParam is not a RECT - a message posted from outside
            // the process (a test harness, say) cannot carry a pointer that
            // is valid here - so it is ignored rather than dereferenced.
            if lparam.0 != 0 {
                // SAFETY: for a genuine WM_DPICHANGED, lParam points at a
                // RECT owned by the sender, valid for this call.
                let r = unsafe { &*(lparam.0 as *const RECT) };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER,
                    )
                };
            }
            Ok(LRESULT(0))
        }

        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u16 as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u16 as i32;
            let b = unsafe { &mut *bundle_ptr };
            let _ = app::handle_resize(&mut b.state, w, h);
            b.state.forget_caret(); // reflow moves the caret's line
            b.renderer.resize(hwnd, w, h)?;
            // Client height in DIPs, so the app can reason about the view.
            let (dpi_x, dpi_y) = b.renderer.dpi(hwnd);
            b.state.view_height = h as f32 * 96.0 / dpi_y;
            b.state.view_width = w as f32 * 96.0 / dpi_x;
            app::clamp_scroll(&mut b.state);
            Ok(LRESULT(0))
        }

        WM_PAINT => {
            // Owned copy: no state borrow is live inside the renderer.
            let b = unsafe { &mut *bundle_ptr };
            b.state.padding = d2d::MARGIN;
            let wide = b.state.document_utf16();
            b.renderer.layout(hwnd, &wide)?;
            // The layout reflects the current text: clamp to it, and bring
            // the caret into view if it has left, before anything is drawn.
            let b = unsafe { &mut *bundle_ptr };
            b.state.content_height = b.renderer.content_height();
            app::clamp_scroll(&mut b.state);
            if let Some((_, y, h)) = b.renderer.caret_geometry(utf16_pos(&b.state), b.state.scroll_y) {
                app::sync_caret(&mut b.state, y, h);
            }
            let caret = if b.focused && b.caret_visible { Some(utf16_pos(&b.state)) } else { None };
            let scroll_y = b.state.scroll_y;
            // Selection as (UTF-16 start, UTF-16 length) for the renderer.
            let selection = b.state.selection().map(|r| {
                (utf16_at(&b.state, r.start) as u32, (utf16_at(&b.state, r.end) - utf16_at(&b.state, r.start)) as u32)
            });
            b.renderer.draw(hwnd, caret, selection, scroll_y)?;

            Ok(LRESULT(0))
        }

        // The X button, Alt+F4: same question as File > Exit.
        WM_CLOSE => {
            let b = unsafe { &mut *bundle_ptr };
            let (effect, title) =
                (app::handle_command(&mut b.state, Command::Exit), b.state.title());
            execute(hwnd, effect, &title);
            Ok(LRESULT(0))
        }

        WM_DESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), CARET_TIMER_ID) };
            // Only the app posts WM_QUIT; DefWindowProcW never does.
            unsafe { PostQuitMessage(0) };
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        _ => Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
    }
}

/// UTF-16 text position of a char index.
fn utf16_at(s: &AppState, char_index: usize) -> usize {
    s.document[..byte_offset(&s.document, char_index)].encode_utf16().count()
}

/// UTF-16 text position of the caret, in DirectWrite's units.
fn utf16_pos(s: &AppState) -> u32 {
    s.document[..s.caret_offset()].encode_utf16().count() as u32
}

fn move_vertical(b: &mut WindowBundle, up: bool, extend: bool) -> Effect {
    let scroll_y = b.state.scroll_y;
    let from = utf16_pos(&b.state);
    let Some((from_x, _, _)) = b.renderer.caret_geometry(from, scroll_y) else {
        return Effect::Nothing;
    };
    let goal_x = b.state.goal_x.unwrap_or(from_x);
    let Some((landed, landed_y, landed_h)) = b.renderer.line_step(from, up, goal_x, scroll_y)
    else {
        return Effect::Nothing;
    };
    b.state.set_caret_utf16(landed as usize, extend);
    app::vertical_moved(&mut b.state, goal_x, landed_y, landed_h)
}
use super::clipboard;

/// Client-area pixel coordinates of a mouse message, as DIPs.
fn client_dips(hwnd: HWND, bundle_ptr: *mut WindowBundle, lparam: LPARAM) -> (f32, f32) {
    let px = (lparam.0 & 0xFFFF) as u16 as i32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as u16 as i32;
    // SAFETY: `bundle_ptr` is valid for the duration of a WndProc call.
    let (dpi_x, dpi_y) = unsafe { (*bundle_ptr).renderer.dpi(hwnd) };
    (px as f32 * 96.0 / dpi_x, py as f32 * 96.0 / dpi_y)
}

/// The text position under a mouse message, in UTF-16 units.
fn hit_test(hwnd: HWND, bundle_ptr: *mut WindowBundle, lparam: LPARAM) -> Option<u32> {
    let (x, y) = client_dips(hwnd, bundle_ptr, lparam);
    // SAFETY: `bundle_ptr` is valid for the duration of a WndProc call.
    let b = unsafe { &*bundle_ptr };
    b.renderer.hit_test(x, y, b.state.scroll_y)
}

/// Applies a caret/selection move: make the caret visible and repaint.
fn finish_caret_move(hwnd: HWND, b: &mut WindowBundle, effect: Effect) {
    debug_assert!(matches!(effect, Effect::CaretMoved | Effect::Changed));
    b.caret_visible = true;
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn dispatch_command(hwnd: HWND, b: &mut WindowBundle, command: Command) -> (Effect, String) {
    // Paste needs the clipboard's text before the app can act, and
    // clipboard calls can reenter the window procedure, so the borrow
    // ends here and state is re-read after.
    if let Some(clean) = match command {
        Command::Paste => Some(false),
        Command::PasteClean => Some(true),
        _ => None,
    } {
        let Some(text) = clipboard::get_text(hwnd) else {
            return (Effect::Nothing, String::new());
        };
        return (app::handle_paste(&mut b.state, &text, clean), b.state.title());
    }
    let effect = app::handle_command(&mut b.state, command);
    (effect, b.state.title())
}

/// Copies the title out of the state (a pure function of it, `app::title`)
/// and sets it. Owned data; no borrow survives the call. Called once at
/// startup - otherwise the window shows the bootstrap caption until the
/// first Effect::Changed - and the natural home of the boilerplate's
/// unconditional `refresh_title` once that pattern is ported.
pub(super) fn refresh_title(hwnd: HWND) {
    // SAFETY: valid from WM_NCCREATE through WM_NCDESTROY (see `bundle`).
    let b = unsafe { bundle(hwnd) };
    if b.is_null() {
        return;
    }
    // SAFETY: `b` was parked at WM_NCCREATE (before CreateWindowExW returns,
    // which is before this runs) and is freed only at WM_NCDESTROY. Read
    // only; the String is cloned out before SetWindowTextW, which cannot pump.
    let title = unsafe { &*b }.state.title();
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
}

fn execute(hwnd: HWND, effect: Effect, title: &str) {
    match effect {
        Effect::Changed => {
            let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        // Text unchanged: repaint only.
        Effect::CaretMoved => {
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        Effect::Nothing => {}
        Effect::ConfirmDiscard => {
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
        Effect::CopyToClipboard(text) => {
            // The clipboard is shared; a failure here is not worth a dialog.
            let _ = clipboard::set_text(hwnd, &text);
        }
    }
}
