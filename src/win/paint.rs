// ============================================================================
// rusty-notepad -- src/win/paint.rs -- WM_PAINT.
// ============================================================================
//
// Renders purely from the document text: paper fill, then the document via
// DrawTextW with word-wrap. No handler ever draws in response to input --
// handlers mutate state and invalidate; this is the only drawing there is.
//
// unsafe discipline (audit follow-up):
//   * ZERO pointer derefs here. The airlock summarizes the document into an
//     owned Vec<u16> and this module never sees the raw state pointer.
//   * Every fallible step happens BEFORE BeginPaint -- there is no `?`
//     between BeginPaint and EndPaint, so an early return can never skip
//     EndPaint and leave the update region unvalidated (which would make
//     Windows repaint us forever).

use windows::Win32::Foundation::{COLORREF, HWND, LRESULT, RECT};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, PAINTSTRUCT, SetBkMode, SetTextColor,
    DT_NOPREFIX, DT_WORDBREAK, DRAW_TEXT_FORMAT, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::Result;

use super::wrappers::AutoBrush;

/// Paints the client area from an owned UTF-16 copy of the document.
/// Called from the airlock's WM_PAINT arm with the state borrow already
/// ended -- the invariant keeps this reentrancy-safe.
pub fn paint(hwnd: HWND, wide: &[u16]) -> Result<LRESULT> {
    // Everything fallible happens before BeginPaint: get the client rect,
    // build the paper brush. If any of it fails, we return without ever
    // touching the paint lifecycle.
    let mut rc = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rc)? };
    let paper = AutoBrush::solid(COLORREF(0x00FFFFFF))?;

    // From here to EndPaint: infallible GDI calls only. BeginPaint/EndPaint
    // are a bracket; no `?` may appear inside it.
    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    // Paper: fill the client area, draw the document over it.
    unsafe { FillRect(hdc, &rc, paper.handle()) };
    unsafe { SetTextColor(hdc, COLORREF(0x00000000)) };
    unsafe { SetBkMode(hdc, TRANSPARENT) };

    // The empty-buffer guard: DrawTextW faults inside GDI on zero UTF-16
    // units with DT_WORDBREAK -- a notepad's first automatic paint always
    // has an empty document. (Native crash, no Rust panic: silence from the
    // hook IS the diagnosis.)
    if !wide.is_empty() {
        let mut text = wide.to_vec();
        let mut rc_text = rc;
        unsafe {
            DrawTextW(hdc, &mut text, &mut rc_text, DRAW_TEXT_FORMAT(DT_WORDBREAK.0 | DT_NOPREFIX.0));
        }
    }

    let _ = unsafe { EndPaint(hwnd, &ps) };
    Ok(LRESULT(0))
}
