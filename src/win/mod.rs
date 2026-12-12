// ============================================================================
// rusty-notepad -- src/win/mod.rs -- the floor.
// ============================================================================
//
// The ONLY module tree allowed to name windows::Win32. Everything above --
// bin/main.rs and the app layer -- is safe Rust by construction.
//
// Modules:
//   airlock  -- the WndProc: unsafe boundary + safe per-message dispatch
//   d2d      -- the Direct2D/DirectWrite renderer -- THE rendering floor.
//               (Declared 0.3.0: no lower than D2D/DWrite for pixels; GDI
//               survives only as the windowing model underneath -- WM_PAINT,
//               update regions, ValidateRect -- which no HWND app escapes.)
//   menu     -- renders app::MENU (a declarative tree) with AppendMenuW
//
// The airlock pattern (full commentary in win32-boilerplate): WndProc is the
// one place the floor reaches up into app code. Handlers return Result;
// failures are logged, then DefWindowProcW runs. Never hold a state reference
// across a call that might pump messages (MessageBoxW does!).

mod airlock;
mod d2d;
mod menu;

use windows::core::{w, HSTRING, Result};
use windows::Win32::{
    Graphics::Gdi::HBRUSH,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::LoadCursorW,
    UI::WindowsAndMessaging as wm,
};

use crate::app;

// ----------------------------------------------------------------------------
// Class registration + window creation + the pump. This is what main() calls.
pub fn run(window_title: &str, width: i32, height: i32) -> Result<()> {
    let hinstance = unsafe { GetModuleHandleW(None)? };

    let class_name = w!("RustyNotePad");
    let wcex = wm::WNDCLASSEXW {
        cbSize: std::mem::size_of::<wm::WNDCLASSEXW>() as u32,
        style: wm::WNDCLASS_STYLES(wm::CS_HREDRAW.0 | wm::CS_VREDRAW.0),
        lpfnWndProc: Some(airlock::wndproc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, wm::IDC_ARROW)? },
        hbrBackground: HBRUSH::default(), // we paint everything
        lpszClassName: class_name,        // 'static because w! makes &'static str
        ..Default::default()
    };
    unsafe { wm::RegisterClassExW(&wcex) };

    // App state (safe, in app.rs) and the D2D renderer (floor) travel
    // together in one box, smuggled through CreateWindowExW's lpparam and
    // parked at WM_NCCREATE. The renderer is floor-owned platform state;
    // the app layer never sees it.
    let bundle = Box::new(airlock::WindowBundle {
        state: app::AppState::default(),
        renderer: d2d::D2dRenderer::new().expect("D2D factories"),
    });

    let hwnd = unsafe {
        wm::CreateWindowExW(
            wm::WINDOW_EX_STYLE(0),
            class_name,
            &HSTRING::from(window_title),
            wm::WINDOW_STYLE(wm::WS_OVERLAPPEDWINDOW.0 | wm::WS_VISIBLE.0),
            wm::CW_USEDEFAULT, wm::CW_USEDEFAULT, width, height,
            None, None,
            Some(hinstance.into()),
            Some(Box::into_raw(bundle).cast()), // smuggled to WM_NCCREATE
        )?
    };

    menu::install(hwnd)?;

    // Message loop. `<= 0` matters: GetMessageW returns -1 on error, and
    // treating -1 as "keep going" spins the loop hot forever.
    let mut msg = wm::MSG::default();
    loop {
        let r = unsafe { wm::GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // 0 = WM_QUIT (clean); -1 = error (never spin)
        }
        let _ = unsafe { wm::TranslateMessage(&msg) };
        unsafe { wm::DispatchMessageW(&msg) };
    }
    Ok(())
}
