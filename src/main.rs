// ============================================================================
// rusty-notepad — the flagship learning vehicle.
// ============================================================================
//
// A Notepad project built on native Win32 in Rust. This file is ALIGNED with
// the `win32-boilerplate` project (sibling directory): same skeleton, same
// patterns, same [PAIN] numbering. The boilerplate is the maintained,
// periodically-revisited starter; this repo is where actual app development
// happens. When the boilerplate learns something, this file should be brought
// up to date with it (and vice versa: lessons learned here flow back).
//
// HISTORY / DESIGN DECISIONS:
//   • This project originally hand-rolled a software renderer: a
//     CreateDIBSection backbuffer written pixel-by-pixel, with a homemade
//     5x7 bitmap font. That was a valuable exercise (and it taught the
//     Result-handler and message-loop lessons that the boilerplate absorbed)
//     but as a *foundation* it held the app hostage: every feature would
//     first require rebuilding text layout, clipping, fonts, scrolling...
//     Decision: use GDI (the practical floor). The handmade approach remains
//     an option for specific surfaces later — an owner-drawn custom control —
//     without being the whole strategy.
//   • Bugs fixed during alignment:
//       - state used to be parked AFTER CreateWindowExW returned; messages
//         that arrive DURING creation saw a null GWLP_USERDATA. Parking now
//         happens in WM_NCCREATE (the boilerplate pattern).
//       - the Box<AppState> and all GDI objects used to leak on close.
//         WM_DESTROY now frees the box; AutoBrush (RAII) frees brushes.
//
// Build:  cargo build --release
// Run:    cargo run --release

use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
            InvalidateRect, SetBkMode, SetTextColor, DT_NOPREFIX, DT_SINGLELINE,
            DRAW_TEXT_FORMAT, HBRUSH, PAINTSTRUCT, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
            GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassExW,
            SetWindowLongPtrW, ShowWindow, TranslateMessage, CREATESTRUCTW, CS_HREDRAW,
            CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW, MSG, SW_SHOW,
            WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY, WM_LBUTTONDOWN, WM_NCCREATE, WM_PAINT,
            WM_SIZE, WNDCLASSEXW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

// ----------------------------------------------------------------------------
// Per-window state (parked in GWLP_USERDATA via WM_NCCREATE — see boilerplate
// [PAIN] #2/#4 for the full story of why this dance exists).
struct AppState {
    clicks: u32,
    last_click: (i32, i32),
    width: i32,  // client size, kept current by WM_SIZE
    height: i32,
}

unsafe fn state(hwnd: HWND) -> *mut AppState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState }
}

// ----------------------------------------------------------------------------
// RAII wrapper (aligned with boilerplate): brushes free themselves on drop.
struct AutoBrush(HBRUSH);

impl AutoBrush {
    fn solid(color: COLORREF) -> Result<Self> {
        // GDI convention: NULL on failure, not an Err. Surface it anyway.
        let brush = unsafe { CreateSolidBrush(color) };
        if brush.0.is_null() {
            return Err(Error::empty());
        }
        Ok(Self(brush))
    }
}

impl Drop for AutoBrush {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

// ----------------------------------------------------------------------------
// The WndProc: unsafe airlock + safe dispatch, per the boilerplate.
// (Full reentrancy commentary lives in win32-boilerplate; the short form:
// never hold a state reference across a call that might pump messages.)
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCREATE: first message ever; park the state pointer that main()
    // smuggled through CreateWindowExW's lpparam. MUST fall through to
    // DefWindowProcW — an early return fails window creation silently.
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        let state_ptr = cs.lpCreateParams.cast::<AppState>();
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };
    }

    let state_ptr = unsafe { state(hwnd) };

    // Handlers return Result; failures are logged, then DefWindowProcW runs.
    match wndproc_inner(hwnd, msg, wparam, lparam, state_ptr) {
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
    state_ptr: *mut AppState,
) -> Result<LRESULT> {
    match msg {
        WM_PAINT => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };

            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            unsafe { GetClientRect(hwnd, &mut rc)? };

            // Notepad's body: warm paper tone. (Rust-orange header kept from
            // the original software-rendered version — BGR byte order.)
            let paper = AutoBrush::solid(COLORREF(0x00F5F0E8))?;
            unsafe { FillRect(hdc, &rc, paper.0) };

            let header_brush = AutoBrush::solid(COLORREF(0x000E41B7))?; // #B7410E rust
            unsafe { FillRect(hdc, &RECT { bottom: 60, ..rc }, header_brush.0) };

            unsafe { SetTextColor(hdc, COLORREF(0x00FFFFFF)) };
            unsafe { SetBkMode(hdc, TRANSPARENT) };
            let mut wide: Vec<u16> =
                format!("Rusty Notepad — clicks: {} — client {}x{}", state.clicks, state.width, state.height)
                    .encode_utf16()
                    .collect();
            let mut header_text = RECT {
                left: 16,
                top: 14,
                right: rc.right,
                bottom: 50,
            };
            unsafe {
                DrawTextW(
                    hdc,
                    &mut wide,
                    &mut header_text,
                    DRAW_TEXT_FORMAT(DT_SINGLELINE.0 | DT_NOPREFIX.0),
                )
            };

            // Click marker (ink blue) at last click.
            let (x, y) = state.last_click;
            if x > 0 {
                let marker = AutoBrush::solid(COLORREF(0x00B76840))?;
                let r = 12;
                unsafe {
                    FillRect(
                        hdc,
                        &RECT {
                            left: x - r,
                            top: y - r,
                            right: x + r,
                            bottom: y + r,
                        },
                        marker.0,
                    )
                };
            }

            let _ = unsafe { EndPaint(hwnd, &ps) };
            Ok(LRESULT(0))
        }

        WM_SIZE => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };
            state.width = (lparam.0 & 0xFFFF) as u16 as i32;
            state.height = ((lparam.0 >> 16) & 0xFFFF) as u16 as i32;
            // CS_HREDRAW|CS_VREDRAW on the class forces the full repaint; no
            // InvalidateRect needed here. (The old software renderer had to
            // reallocate its whole DIB backbuffer on every resize — one of
            // the quiet costs of the handmade approach.)
            Ok(LRESULT(0))
        }

        WM_LBUTTONDOWN => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };
            state.clicks += 1;
            state.last_click = (
                (lparam.0 & 0xFFFF) as u16 as i16 as i32,         // x (signed!)
                ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32, // y (signed!)
            );
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_DESTROY => {
            let ptr = unsafe { state(hwnd) };
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
            unsafe { PostQuitMessage(0) };
            Ok(LRESULT(0))
        }

        _ => Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
    }
}

fn main() -> Result<()> {
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("RustyNotePad");

        let wcex = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(std::ptr::null_mut()), // we paint everything
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wcex);

        let state = Box::new(AppState {
            clicks: 0,
            last_click: (0, 0),
            width: 0,
            height: 0,
        });

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("Rusty NotePad"),
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            500,
            None,
            None,
            Some(hinstance.into()),
            Some(Box::into_raw(state).cast()), // → WM_NCCREATE
        )?;

        let _ = ShowWindow(hwnd, SW_SHOW);

        // Message loop. `<= 0` matters: GetMessageW returns -1 on error, and
        // treating -1 as "keep going" spins the loop hot forever.
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break; // 0 = WM_QUIT (clean); -1 = error (never spin)
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
