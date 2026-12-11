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
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DRAW_TEXT_FORMAT, DT_NOPREFIX, DT_WORDBREAK,
            DeleteObject, DrawTextW, EndPaint, FillRect, HBRUSH, InvalidateRect, PAINTSTRUCT,
            SetBkMode, SetTextColor, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            AppendMenuW, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateMenu,
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetClientRect,
            GetMessageW, GetWindowLongPtrW, IDC_ARROW, IDYES, LoadCursorW, MB_ICONWARNING, MB_OK,
            MB_YESNO, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, MessageBoxW, PostQuitMessage,
            RegisterClassExW, SW_SHOW, SetMenu, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
            TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_COMMAND, WM_DESTROY,
            WM_NCCREATE, WM_PAINT, WM_SIZE, WNDCLASS_STYLES, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
            WS_VISIBLE,
        },
    },
    core::{Error, HSTRING, Result, w},
};

// ----------------------------------------------------------------------------
// Per-window state (parked in GWLP_USERDATA via WM_NCCREATE — see boilerplate
// [PAIN] #2/#4 for the full story of why this dance exists).
struct AppState {
    document: String,
    file_name: Option<String>, // None = Untitled
    dirty: bool,               // unsaved changes exist
    width: i32,                // client size, kept current by WM_SIZE
    height: i32,
}

unsafe fn state(hwnd: HWND) -> *mut AppState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState }
}

// The title is a pure function of state: show it, keep it honest.
unsafe fn update_title(hwnd: HWND, s: &AppState) {
    let file = s.file_name.as_deref().unwrap_or("Untitled");
    let star = if s.dirty { "*" } else { "" };
    let title = format!("{star}{file} \u{2014} Rusty NotePad");
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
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
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
        // --- COMMANDS: WM_COMMAND carries a menu-item ID in wparam's low half ----
        WM_COMMAND => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let id = (wparam.0 & 0xFFFF) as u32; // mask-and-shift: low 16 bits
            match id {
                100 => {
                    let state = unsafe { &mut *state_ptr };
                    state.document.clear();
                    state.file_name = None;
                    state.dirty = false;
                    unsafe { update_title(hwnd, &state) };
                }
                101 => {
                    let state = unsafe { &mut *state_ptr };
                    state.document = std::fs::read_to_string("rusty-notes.txt").unwrap_or_default();
                    state.file_name = Some("rusty-notes.txt".to_string());
                    state.dirty = false;
                    unsafe { update_title(hwnd, &state) };
                }
                102 => {
                    let state = unsafe { &mut *state_ptr };
                    let _ = std::fs::write("rusty-notes.txt", &state.document);
                    state.file_name = Some("rusty-notes.txt".to_string());
                    state.dirty = false;
                    unsafe { update_title(hwnd, &state) };
                }
                103 => {
                    let state = unsafe { &mut *state_ptr };
                    if state.dirty {
                        // The ask: Exit only proceeds on a clean document.
                        let answer = unsafe {
                            MessageBoxW(
                                Some(hwnd),
                                &HSTRING::from("Discard unsaved changes?"),
                                w!("Rusty NotePad"),
                                MB_YESNO | MB_ICONWARNING,
                            )
                        };
                        if answer != IDYES {
                            return Ok(LRESULT(0)); // user said no: swallow the command
                        }
                    }
                    unsafe { PostQuitMessage(0) };
                }
                500 => {
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            &HSTRING::from("Rusty NotePad — built on the win32 floor"),
                            w!("About Rusty NotePad"),
                            MB_OK,
                        )
                    };
                }
                _ => {}
            }
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_PAINT => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };

            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            unsafe { GetClientRect(hwnd, &mut rc)? };

            // Paper: fill the client area, draw the document over it
            let paper = AutoBrush::solid(COLORREF(0x00FFFFFF))?;
            unsafe { FillRect(hdc, &rc, paper.0) };

            unsafe { SetTextColor(hdc, COLORREF(0x00000000)) };
            unsafe { SetBkMode(hdc, TRANSPARENT) };

            let mut wide: Vec<u16> = state.document.encode_utf16().collect();
            if !wide.is_empty() {
                unsafe {
                    DrawTextW(
                        hdc,
                        &mut wide,
                        &mut rc,
                        DRAW_TEXT_FORMAT(DT_WORDBREAK.0 | DT_NOPREFIX.0),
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

        // Typing: WM_CHAR carries one typed character in wparam
        WM_CHAR => {
            if state_ptr.is_null() {
                return Ok(LRESULT(0));
            }
            let state = unsafe { &mut *state_ptr };
            let ch = char::from_u32(wparam.0 as u32).unwrap_or('\0');
            match ch {
                '\u{8}' => {
                    state.document.pop();
                }
                '\r' => state.document.push('\n'),
                '\0' | '\u{7}' | '\u{1b}' => {}
                _ => state.document.push(ch),
            }
            state.dirty = true;
            unsafe { update_title(hwnd, &state) };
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
            document: String::new(),
            file_name: None,
            dirty: false,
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

        let menu = CreateMenu()?;
        let file = CreateMenu()?;
        let edit = CreateMenu()?;
        let format = CreateMenu()?;
        let view = CreateMenu()?;
        let help = CreateMenu()?;

        AppendMenuW(menu, MF_POPUP, file.0 as usize, w!("File"))?;
        AppendMenuW(file, MF_STRING, 100, w!("New"))?;
        AppendMenuW(file, MF_STRING, 101, w!("Open"))?;
        AppendMenuW(file, MF_STRING, 102, w!("Save"))?;
        AppendMenuW(file, MF_SEPARATOR, 0, w!(""))?;
        AppendMenuW(file, MF_STRING, 103, w!("Exit"))?;
        AppendMenuW(menu, MF_POPUP, edit.0 as usize, w!("Edit"))?;
        AppendMenuW(menu, MF_POPUP, format.0 as usize, w!("Format"))?;
        AppendMenuW(menu, MF_POPUP, view.0 as usize, w!("View"))?;
        AppendMenuW(menu, MF_POPUP, help.0 as usize, w!("Help"))?;
        AppendMenuW(help, MF_STRING, 500, w!("About"))?;
        SetMenu(hwnd, Some(menu))?;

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
