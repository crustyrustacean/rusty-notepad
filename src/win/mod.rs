// src/win/mod.rs
//
// The Win32 floor: class registration, window creation, message pump.

mod airlock;
mod clipboard;
mod d2d;
mod menu;

use windows::core::{w, HSTRING, Result};
use windows::Win32::{
    Graphics::Gdi::HBRUSH,
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext},
    UI::WindowsAndMessaging::{LoadCursorW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos},
    UI::WindowsAndMessaging as wm,
};

use crate::app;

/// Creates the window, installs the menu, and pumps messages until WM_QUIT.
///
/// # Errors
///
/// The window or the menu could not be created.
///
/// # Panics
///
/// The Direct2D or DirectWrite factory could not be created (no GPU stack).
pub fn run(window_title: &str, width: i32, height: i32) -> Result<()> {
    let hinstance = unsafe { GetModuleHandleW(None)? };

    // Per-monitor DPI awareness, BEFORE any window exists. Without this the
    // process is DPI-unaware: Windows bitmap-stretches the window on a
    // scaled monitor (blurry), and GetDpi reports 96 because that is all an
    // unaware process is allowed to see. A manifest can declare the same
    // thing; the call keeps it in source. (`width` x `height` below are
    // DIPs, scaled to pixels once the window exists and its DPI is known.)
    // SAFETY: plain Win32 call; fails harmlessly if already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let class_name = w!("RustyNotePad");
    let wcex = wm::WNDCLASSEXW {
        cbSize: std::mem::size_of::<wm::WNDCLASSEXW>() as u32,
        style: wm::WNDCLASS_STYLES(wm::CS_HREDRAW.0 | wm::CS_VREDRAW.0 | wm::CS_DBLCLKS.0),
        lpfnWndProc: Some(airlock::wndproc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, wm::IDC_ARROW)? },
        hbrBackground: HBRUSH::default(), // we paint everything
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { wm::RegisterClassExW(&wcex) };

    let bundle = Box::new(airlock::WindowBundle {
        state: app::AppState::default(),
        renderer: d2d::D2dRenderer::new().expect("D2D factories"),
        caret_visible: true,
        focused: false,
        selecting: false,
    });

    let hwnd = unsafe {
        wm::CreateWindowExW(
            wm::WINDOW_EX_STYLE(0),
            class_name,
            &HSTRING::from(window_title),
            wm::WINDOW_STYLE(wm::WS_OVERLAPPEDWINDOW.0 | wm::WS_VISIBLE.0),
            wm::CW_USEDEFAULT,
            wm::CW_USEDEFAULT,
            width,
            height,
            None,
            None,
            Some(hinstance.into()),
            // Reclaimed at WM_NCCREATE, which parks it in GWLP_USERDATA.
            Some(Box::into_raw(bundle).cast()),
        )?
    };

    // The window exists, so its monitor's DPI is known: scale the requested
    // size. The caller asked for `width` x `height` DIPs; CreateWindowExW
    // took pixels. An aware window that is not scaled is just a small
    // window on a scaled monitor.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = dpi as f32 / 96.0;
    let (w, h) = ((width as f32 * scale) as i32, (height as f32 * scale) as i32);
    // SAFETY: plain Win32 call on a valid window.
    unsafe { SetWindowPos(hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) }
        .ok();

    menu::install(hwnd)?;
    let accelerators = menu::build()?;
    // A fresh window must not sit on the bootstrap caption until the first
    // keystroke: the title is a pure function of the state, so publish it.
    airlock::refresh_title(hwnd);

    // `<= 0`: 0 = WM_QUIT; -1 = error (treating -1 as "keep going" spins hot).
    let mut msg = wm::MSG::default();
    loop {
        let r = unsafe { wm::GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        if menu::translate(hwnd, accelerators, &msg) {
            continue;
        }
        let _ = unsafe { wm::TranslateMessage(&msg) };
        unsafe { wm::DispatchMessageW(&msg) };
    }
    Ok(())
}
