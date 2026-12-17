// src/win/mod.rs
//
// The Win32 floor: class registration, window creation, message pump.

mod airlock;
mod clipboard;
mod d2d;
mod dialog;
mod file;
mod instance;
mod menu;
mod message;
mod theme;

use windows::Win32::{
    Foundation::HMODULE,
    Graphics::Gdi::HBRUSH,
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    },
    UI::WindowsAndMessaging as wm,
    UI::WindowsAndMessaging::{
        HICON, IMAGE_ICON, LR_SHARED, LoadCursorW, LoadImageW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOZORDER, SetWindowPos,
    },
};
use windows::core::{HSTRING, PCWSTR, Result};

use crate::app;

/// Creates the window, installs the menu, and pumps messages until WM_QUIT.
///
/// # Errors
///
/// The window, the menu, or the Direct2D / DirectWrite factory could not
/// be created.
/// The icon's resource ID. Must match `#define IDI_APP` in res/app.rc -
/// the one integer two files must agree on; the .rc's comment says so too.
const IDI_APP: u16 = 1;

/// An icon from this module's resources, at `size` px, square.
///
/// `LoadImageW`'s `name` is a PCWSTR, but for a resource created from an
/// integer ID it is MAKEINTRESOURCE(i): the integer AS the pointer's value,
/// not a string. The .ico has an entry per size, so Windows picks the
/// matching one rather than scaling the 32 down to a blurry 16.
fn load_icon(hinstance: HMODULE, id: u16, size: i32) -> Result<HICON> {
    let name = PCWSTR(id as usize as *const u16);
    // SAFETY: `hinstance` is this process's module; `name` is a
    // MAKEINTRESOURCE integer the resource compiler bound; LR_SHARED makes
    // the handle the system's to keep, so nothing here destroys it.
    let handle = unsafe {
        LoadImageW(
            Some(hinstance.into()),
            name,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }?;
    Ok(HICON(handle.0))
}

pub fn run(
    window_title: &str,
    width: i32,
    height: i32,
    launch: Option<std::path::PathBuf>,
) -> Result<()> {
    // One app, one window (instance.rs). If another instance is already
    // running, this process hands it the launch path and exits without
    // ever making a window. The mutex is held by `first` for the life of
    // this function - i.e. of the process.
    let first = match instance::claim() {
        instance::Claim::First(guard) => Some(guard),
        instance::Claim::Second => {
            // If the handoff cannot find the first instance's window - it
            // is mid-startup and has no window yet, or mid-shutdown and
            // just lost it - the only sane answer is to BE the app: fall
            // through and make a window. A second window beats silently
            // exiting with the user's file unopened. ([PAIN] #44: the
            // bool exists for exactly this, and used to be discarded.)
            if instance::handoff(launch.as_deref()) {
                return Ok(());
            }
            eprintln!("single instance: no window to hand off to; running as the app");
            None
        }
    };
    let _ = first;

    // SAFETY: no preconditions; None means the calling process's module.
    let hinstance = unsafe { GetModuleHandleW(None)? };

    // Per-monitor DPI awareness, BEFORE any window exists. Without this the
    // process is DPI-unaware: Windows bitmap-stretches the window on a
    // scaled monitor (blurry), and GetDpi reports 96 because that is all an
    // unaware process is allowed to see. A manifest can declare the same
    // thing; the call keeps it in source. (`width` x `height` below are
    // DIPs, scaled to pixels once the window exists and its DPI is known.)
    // SAFETY: plain Win32 call; fails harmlessly if already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // Spelled once, here and in the single-instance handoff that finds
    // the window by class ([PAIN] #44: two spellings, one rename).
    let class_name = instance::CLASS;
    let wcex = wm::WNDCLASSEXW {
        cbSize: std::mem::size_of::<wm::WNDCLASSEXW>() as u32,
        style: wm::WNDCLASS_STYLES(wm::CS_HREDRAW.0 | wm::CS_VREDRAW.0 | wm::CS_DBLCLKS.0),
        lpfnWndProc: Some(airlock::wndproc),
        hInstance: hinstance.into(),
        // SAFETY: a shared system cursor with None for the instance; it is
        // a shared resource, not ours to destroy.
        hCursor: unsafe { LoadCursorW(None, wm::IDC_ARROW)? },
        // The icon, from the resource build.rs embedded. Each size is
        // loaded from its own entry in the .ico (LR_SHARED: the system
        // caches and frees it, like the cursor). hIcon is the 32px one
        // (Alt-Tab, taskbar); hIconSm the 16px one (title bar, menu) -
        // which is why the .ico carries a drawing made for 16.
        hIcon: load_icon(hinstance, IDI_APP, 32)?,
        hIconSm: load_icon(hinstance, IDI_APP, 16)?,
        hbrBackground: HBRUSH::default(), // we paint everything
        lpszClassName: class_name,
        ..Default::default()
    };
    // A zero atom is the only failure signal. Checked, because a class
    // that failed to register makes CreateWindowExW fail with a less
    // useful error - or, on a second run in one process, silently reuse
    // whatever is registered under this name.
    // SAFETY: `wcex` is fully initialized, including cbSize.
    if unsafe { wm::RegisterClassExW(&wcex) } == 0 {
        return Err(windows::core::Error::from_thread());
    }

    let bundle = Box::new(airlock::WindowBundle {
        state: app::AppState::default(),
        file_layout: file::Layout::NEW,
        renderer: d2d::D2dRenderer::new()?,
        caret_visible: true,
        focused: false,
        selecting: false,
    });

    let raw_bundle: *mut airlock::WindowBundle = Box::into_raw(bundle);
    // The pointer is reclaimed at WM_NCCREATE, which parks it in
    // GWLP_USERDATA. If creation fails BEFORE that message arrives, the
    // box is still ours and nobody else will free it: take it back.
    // SAFETY: the class was just registered; `class_name`, the title
    // HSTRING and `hinstance` are live for the call; `raw_bundle` is a
    // boxed WindowBundle that WM_NCCREATE will claim, or that we reclaim
    // below on failure.
    let created = unsafe {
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
            Some(raw_bundle.cast()),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(e) => {
            // SAFETY: WM_NCCREATE never ran (creation failed), so the
            // pointer was never parked and this is its only owner.
            drop(unsafe { Box::from_raw(raw_bundle) });
            return Err(e);
        }
    };

    // The window exists, so its monitor's DPI is known: scale the requested
    // size. The caller asked for `width` x `height` DIPs; CreateWindowExW
    // took pixels. An aware window that is not scaled is just a small
    // window on a scaled monitor.
    // SAFETY: a plain query on a valid window.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = dpi as f32 / 96.0;
    let (w, h) = (
        (width as f32 * scale) as i32,
        (height as f32 * scale) as i32,
    );
    // SAFETY: plain Win32 call on a valid window.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .ok();

    // Owned here, in run(), rather than in the bundle: the window reads
    // the bar until it is destroyed, and `menu` drops after the pump
    // returns - i.e. after WM_DESTROY - which is the order Win32 wants.
    // (A `?` failure between build and attach now frees both handles.)
    let menu = menu::Menu::build()?;
    menu.attach(hwnd)?;
    // The palette is the app's decision from what the floor probed; the
    // title bar follows the PALETTE before the window is shown, so the
    // chrome never flashes light. [PAIN] #38: send both values.
    let choice = theme::read();
    let dark_chrome = airlock::bundle(hwnd)
        .with_bundle(|b| {
            app::handle_settings_changed(&mut b.state, choice);
            app::wants_dark_chrome(b.state.theme)
        })
        .unwrap_or(false);
    theme::set_dark_mode(hwnd, dark_chrome);
    // A fresh window must not sit on the bootstrap caption until the first
    // keystroke: the title is a pure function of the state, so publish it.
    airlock::refresh_title(hwnd);
    // "Open with": the file this instance was launched with, opened
    // through the one door that records the file's layout ([PAIN] #40]).
    // No gate: the document is new and clean, nothing to discard.
    if let Some(path) = launch {
        airlock::open_path(hwnd, path);
    }

    // `<= 0`: 0 = WM_QUIT; -1 = error (treating -1 as "keep going" spins hot).
    let mut msg = wm::MSG::default();
    loop {
        // SAFETY: `msg` is a valid, writable MSG; the window filter is
        // "any window of this thread". Returns -1 on error, handled below.
        let r = unsafe { wm::GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        if menu::translate(hwnd, menu.accel(), &msg) {
            continue;
        }
        // SAFETY: `msg` was filled by GetMessageW above.
        let _ = unsafe { wm::TranslateMessage(&msg) };
        // SAFETY: `msg` is a message GetMessageW returned for this thread,
        // so its hwnd is either ours or null (a thread message).
        unsafe { wm::DispatchMessageW(&msg) };
    }
    Ok(())
}
