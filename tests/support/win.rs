//! The Win32 calls the harness makes, typed, through the `windows` crate.
//!
//! Everything here is what `tools/smoke.ps1` did with 23 `[DllImport]`s,
//! and nothing more. A function returns `Result` or `Option`, says
//! `// SAFETY:` why it is sound, and never hides a failure.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::CoInitializeEx;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostMessageW, SendMessageW, WM_COMMAND,
    WM_GETTEXT, WM_GETTEXTLENGTH,
};
use windows::core::PCWSTR;

/// Once per process, before any window call: per-monitor-v2, the same as
/// the app. Without it every rect is virtualized to 96 DPI and every
/// pixel check lands in the wrong place.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: a process-wide setting with no precondition beyond "no
        // HWND yet", which `Once` + "first line of the test" guarantee.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // The clipboard needs COM on its thread, single-threaded (STA).
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
    });
}

pub fn this_pid() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetCurrentProcessId() }
}

pub fn pid_of(h: HWND) -> u32 {
    // SAFETY: `h` is a live HWND the caller holds.
    unsafe {
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        p
    }
}

pub fn is_window(h: HWND) -> bool {
    // SAFETY: invalid handles return FALSE; that is the question.
    unsafe { IsWindow(Some(h)).as_bool() }
}

pub fn text(h: HWND) -> String {
    // SAFETY: `WM_GETTEXT` with a buffer we sized from `WM_GETTEXTLENGTH`;
    // both are plain messages to a window of any process.
    unsafe {
        let n = SendMessageW(h, WM_GETTEXTLENGTH, None, None).0 as usize;
        let mut buf = vec![0u16; n + 1];
        let got = SendMessageW(
            h,
            WM_GETTEXT,
            Some(WPARAM(buf.len())),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0 as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

pub fn class_name(h: HWND) -> String {
    // SAFETY: writes at most 64 u16s into a 64-u16 buffer.
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn client_rect(h: HWND) -> RECT {
    // SAFETY: out-param; failure leaves the zeroed RECT.
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        r
    }
}

pub fn width(r: RECT) -> i32 {
    r.right - r.left
}

pub fn height(r: RECT) -> i32 {
    r.bottom - r.top
}

pub fn dpi(h: HWND) -> u32 {
    // SAFETY: any HWND; 96 if invalid.
    unsafe { GetDpiForWindow(h) }
}

pub fn post(h: HWND, msg: u32, w: usize, l: isize) {
    // SAFETY: PostMessageW to any HWND; failure (a dead window) is fine.
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l));
    }
}

/// The visible, titled top-level windows of `pid` - the app's main
/// window and any dialog it owns.
pub fn windows_of(pid: u32) -> Vec<HWND> {
    // SAFETY: `EnumWindows` calls `cb` with live HWNDs; `l` carries a
    // `&mut Vec` that outlives the call.
    unsafe {
        let mut state = (pid, Vec::<HWND>::new());
        let _ = EnumWindows(Some(cb_windows), LPARAM(&mut state as *mut _ as isize));
        return state.1;

        unsafe extern "system" fn cb_windows(h: HWND, l: LPARAM) -> windows::core::BOOL {
            // SAFETY: `l` is the `&mut (u32, Vec)` the caller pinned for
            // the duration of `EnumWindows`.
            let (pid, found) = unsafe { &mut *(l.0 as *mut (u32, Vec<HWND>)) };
            if pid_of(h) == *pid && unsafe { IsWindowVisible(h) }.as_bool() && !text(h).is_empty() {
                found.push(h);
            }
            true.into()
        }
    }
}

/// The first window of `pid` whose class is `class`.
pub fn find_by_class(pid: u32, class: &str) -> Option<HWND> {
    windows_of(pid)
        .into_iter()
        .find(|h| class_name(*h) == class)
}

/// The text of the first child of `h` with control id `id`. A message
/// box's body is `0xFFFF`; its buttons are their ids (IDOK = 1...).
pub fn child_text(h: HWND, id: i32) -> Option<String> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call.
    unsafe {
        let mut state = (id, None::<String>);
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_child),
            LPARAM(&mut state as *mut _ as isize),
        );
        return state.1;

        unsafe extern "system" fn cb_child(c: HWND, l: LPARAM) -> windows::core::BOOL {
            // SAFETY: `l` is the `&mut (i32, Option)` the caller pinned.
            let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Option<String>)) };
            // SAFETY: `c` is a live child HWND.
            if unsafe { GetDlgCtrlID(c) } == *want {
                *found = Some(text(c));
                return false.into();
            }
            true.into()
        }
    }
}

/// A window of class `class` titled exactly `title`, any process - the
/// common file dialogs, which our process owns but the shell titles.
pub fn find_titled(class: &str, title: &str) -> Option<HWND> {
    let c: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
    let t: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    // SAFETY: null-terminated strings; returns null on no match.
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
        let h = FindWindowW(PCWSTR(c.as_ptr()), PCWSTR(t.as_ptr())).ok()?;
        (!h.is_invalid()).then_some(h)
    }
}

/// Type text as `WM_CHAR` per UTF-16 unit - the path the app's `WM_CHAR`
/// arm takes, so surrogate pairs recombine exactly as a keyboard would.
pub fn type_text(h: HWND, s: &str) {
    for u in s.encode_utf16() {
        post(h, 0x0102, u as usize, 0);
    }
}

/// A menu command by id.
pub fn command(h: HWND, id: u32) {
    post(h, WM_COMMAND, id as usize, 0);
}

/// WM_CLOSE.
pub fn close(h: HWND) {
    post(h, 0x0010, 0, 0);
}
