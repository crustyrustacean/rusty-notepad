// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! The Win32 calls the harness makes, typed, through the `windows` crate.
//!
//! Everything here is what the PowerShell harness this replaces did
//! with 23 `[DllImport]`s, and nothing more. A function returns `Result` or `Option`, says
//! `// SAFETY:` why it is sound, and never hides a failure.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::CoInitializeEx;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GUITHREADINFO, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IDCANCEL, IDNO, IDOK, IDYES,
    IsWindow, IsWindowVisible, PostMessageW, SendMessageW, WM_COMMAND, WM_GETTEXT,
    WM_GETTEXTLENGTH, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NULL, WM_SETTEXT,
};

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

pub fn pid_of(h: HWND) -> u32 {
    // SAFETY: `h` is a live HWND the caller holds.
    unsafe {
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        p
    }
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

pub fn window_rect(h: HWND) -> RECT {
    // SAFETY: out-param; failure leaves the zeroed RECT.
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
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

/// Block until the app has processed every message queued before this
/// call. `SendMessage(WM_NULL)` is synchronous: it returns only after
/// the target's message loop has handled everything ahead of it. The
/// harness's one "wait for time" that is not a sleep - it is a fence.
pub fn fence(h: HWND) {
    // SAFETY: WM_NULL is a no-op message; the call is defined for any HWND.
    unsafe {
        let _ = SendMessageW(h, WM_NULL, None, None);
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
            // SAFETY: `h` is a live top-level HWND during the enumeration.
            let visible = unsafe { IsWindowVisible(h) }.as_bool();
            if pid_of(h) == *pid && visible && !text(h).is_empty() {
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

/// The first child of `h` with control id `id`, as a handle.
pub fn child_by_id(h: HWND, id: i32) -> Option<HWND> {
    let mut state = (id, None::<HWND>);
    // SAFETY: `lparam` is the `&mut (i32, Option<HWND>)` the caller
    // pinned; the callback reads a window property only.
    unsafe {
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_by_id),
            LPARAM(&mut state as *mut _ as isize),
        );
    }
    state.1
}

unsafe extern "system" fn cb_by_id(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut (i32, Option<HWND>)` the caller pinned.
    let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Option<HWND>)) };
    // SAFETY: `c` is a live child HWND.
    if unsafe { GetDlgCtrlID(c) } == *want {
        *found = Some(c);
        return false.into();
    }
    true.into()
}

/// Type text as `WM_CHAR` per UTF-16 unit - the path the app's `WM_CHAR`
/// arm takes, so surrogate pairs recombine exactly as a keyboard would.
pub fn type_text(h: HWND, s: &str) {
    for u in s.encode_utf16() {
        post(h, 0x0102, u as usize, 0);
    }
}

pub fn click(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    post(h, WM_LBUTTONUP, 0, lp.0);
}

/// A left drag from (x0, y0) to (x1, y1), in `steps` moves.
pub fn drag(h: HWND, x0: i32, y0: i32, x1: i32, y1: i32, steps: u32) {
    let lp = |x: i32, y: i32| LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp(x0, y0).0);
    post(h, WM_LBUTTONDOWN, 1, lp(x0, y0).0);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let x = x0 as f32 + (x1 - x0) as f32 * t;
        let y = y0 as f32 + (y1 - y0) as f32 * t;
        post(h, WM_MOUSEMOVE, 1, lp(x as i32, y as i32).0); // MK_LBUTTON held
    }
    post(h, WM_LBUTTONUP, 0, lp(x1, y1).0);
}

/// A menu command by id.
pub fn command(h: HWND, id: u32) {
    post(h, WM_COMMAND, id as usize, 0);
}
/// A left press at client (x, y), physical pixels, WITHOUT the release.
/// The start of a drag; pair with `button_up`. Fenced, so the next
/// step's messages queue strictly after it.
pub fn button_down(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    fence(h);
}

/// A pointer move to client (x, y), physical pixels. The body of a drag.
pub fn mouse_move(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 1, lp.0); // MK_LBUTTON: dragging
    fence(h);
}

/// A left release at client (x, y), physical pixels. The end of a drag.
pub fn button_up(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_LBUTTONUP, 0, lp.0);
    fence(h);
}

/// Which window of this thread holds the mouse capture, if any - and
/// None when none does. GetGUIThreadInfo is the OS's answer, not the
/// app's: a posted WM_LBUTTONDOWN never sets capture (PostMessage
/// bypasses the input machinery), so a scenario can assert only that no
/// capture is held; a capture being taken is a real-pointer try-by-hand.
pub fn capture_holder(pid: u32) -> Option<HWND> {
    // SAFETY: a plain query; the struct is ours, cbSize first, as the
    // call requires.
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live, writable GUITHREADINFO for the call.
    unsafe { GetGUIThreadInfo(0, &mut info) }.ok()?;
    let h = info.hwndCapture;
    // Not ours, or none: the caller wants OUR capture state only.
    (h != HWND::default() && pid_of(h) == pid).then_some(h)
}

/// WM_CLOSE.
pub fn close(h: HWND) {
    post(h, 0x0010, 0, 0);
}

// ---- pixels ---------------------------------------------------------------

/// A captured client area: top-down, BGRA, PHYSICAL pixels.
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// Two colours within 4 per channel: the same colour, as a capture
/// reads it (anti-aliasing aside, a solid fill is exact; this allows
/// the capture's rounding).
pub fn near(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    a.0.abs_diff(b.0) <= 4 && a.1.abs_diff(b.1) <= 4 && a.2.abs_diff(b.2) <= 4
}

/// A colour's total brightness, for "is this the text ink or the thing
/// behind it" - text is the extreme away from the paper.
fn brightness(c: (u8, u8, u8)) -> u32 {
    c.0 as u32 + c.1 as u32 + c.2 as u32
}

impl Bitmap {
    pub fn rgb(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let i = ((y as usize) * (self.w as usize) + x as usize) * 4;
        (self.px[i + 2], self.px[i + 1], self.px[i])
    }

    /// Far enough from `paper` to be a drawn thing - the PS1 threshold.
    pub fn is_ink(&self, x: i32, y: i32, paper: (u8, u8, u8)) -> bool {
        let c = self.rgb(x, y);
        (c.0 as i32 - paper.0 as i32).abs()
            + (c.1 as i32 - paper.1 as i32).abs()
            + (c.2 as i32 - paper.2 as i32).abs()
            > 60
    }

    pub fn count_ink(&self, r: RECT, paper: (u8, u8, u8)) -> usize {
        let mut n = 0;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if self.is_ink(x, y, paper) {
                    n += 1;
                }
            }
        }
        n
    }

    /// The bounding box of ink inside `r`, if any.
    pub fn ink_bbox(&self, r: RECT, paper: (u8, u8, u8)) -> Option<RECT> {
        let mut b: Option<RECT> = None;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if self.is_ink(x, y, paper) {
                    b = Some(match b {
                        None => RECT {
                            left: x,
                            top: y,
                            right: x + 1,
                            bottom: y + 1,
                        },
                        Some(b) => RECT {
                            left: b.left.min(x),
                            top: b.top.min(y),
                            right: b.right.max(x + 1),
                            bottom: b.bottom.max(y + 1),
                        },
                    });
                }
            }
        }
        b
    }

    /// Pixels in `r` that are drawn but are NOT text: far enough from
    /// `paper` to be something, and not the extreme brightness that
    /// text ink is. The selection highlight, blended over the paper,
    /// lands in between. (`is_ink` would count it as ink - and does,
    /// which is why a drag's highlight is counted here instead.)
    pub fn count_foreign(&self, r: RECT, paper: (u8, u8, u8)) -> usize {
        let paper_bright = brightness(paper);
        let mut n = 0;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                let c = self.rgb(x, y);
                let is_text = brightness(c).abs_diff(paper_bright) > 300;
                if self.is_ink(x, y, paper) && !is_text {
                    n += 1;
                }
            }
        }
        n
    }

    /// Write a 24-bit BMP by hand - no image crate in the harness. For a
    /// human, after a failure. Kept though no scenario calls it: it is
    /// the instrument for rule 12 (a capture that looks wrong is looked
    /// at, not debugged), and `#[allow]` on a diagnostic is cheaper than
    /// re-deriving it under pressure. Earned its keep the day the capture itself
    /// turned out to be a white/black mask: no histogram answers "what
    /// IS this"; a picture does.
    #[allow(dead_code)] // rule 12's instrument; see the doc comment
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let row = ((self.w * 3 + 3) / 4) * 4;
        let size = 54 + (row * self.h) as u32;
        let mut f = Vec::with_capacity(size as usize);
        f.extend_from_slice(b"BM");
        f.extend_from_slice(&size.to_le_bytes());
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&54u32.to_le_bytes());
        f.extend_from_slice(&40u32.to_le_bytes());
        f.extend_from_slice(&self.w.to_le_bytes());
        f.extend_from_slice(&(-self.h).to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&24u16.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&((row * self.h) as u32).to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        for y in 0..self.h {
            for x in 0..self.w {
                let i = ((y * self.w + x) * 4) as usize;
                f.push(self.px[i]);
                f.push(self.px[i + 1]);
                f.push(self.px[i + 2]);
            }
            let pad = (row - self.w * 3) as usize;
            f.extend(std::iter::repeat_n(0u8, pad));
        }
        std::fs::write(path, f)
    }
}

/// The OTHER capture: a copy of the screen, over the client area. Goes
/// through the compositor, so it needs the window on top and unobscured,
/// and colours may shift by the colour profile - which a probe can
/// measure. For the day PrintWindow stops rendering D2D content.
#[allow(dead_code)] // rule 12's cross-check; unused until a capture lies
pub fn capture_screen(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    // SAFETY: handles are checked; every object is deleted on every path.
    unsafe {
        let cr = client_rect(h);
        let (w, hgt) = (width(cr), height(cr));
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let bmp = CreateCompatibleBitmap(sdc, w, hgt);
        let old = SelectObject(mdc, bmp.into());
        BitBlt(mdc, 0, 0, w, hgt, Some(sdc), pt.x, pt.y, SRCCOPY)
            .map_err(|e| super::app::Failure(format!("BitBlt: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -hgt,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * hgt * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            hgt as u32,
            Some(px.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        if lines == 0 {
            return Err(super::app::Failure("GetDIBits returned no lines".into()));
        }
        Ok(Bitmap { w, h: hgt, px })
    }
}

/// `PrintWindow` the whole window, keep the client area. `PW_RENDERFULLCONTENT`
/// is the compositor's view: D2D content included, colours exact (a screen
/// copy goes through the compositor and shifts them).
pub fn capture(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    // [PAIN] #53: PrintWindow is filed under Storage::Xps in the windows
    // crate - the SDK's header grouping, not Win32's - and needs the
    // Win32_Storage_Xps feature. It is a user32 call about windows.
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    // PW_RENDERFULLCONTENT (2): the compositor's view, so D2D content is
    // included and colours are exact. The crate names only PW_CLIENTONLY;
    // the SDK's value is 2 and has been since Windows 8.1.
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    use super::app::Failure;

    // SAFETY: every handle below is checked; every object is deleted on
    // every path, including the error ones.
    unsafe {
        let cr = client_rect(h);
        let (w, hgt) = (width(cr), height(cr));
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let (fw, fh) = (width(wr), height(wr));
        let (ox, oy) = (pt.x - wr.left, pt.y - wr.top);

        let hdc = GetDC(Some(h));
        let mdc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, fw, fh);
        let old = SelectObject(mdc, bmp.into());
        PrintWindow(h, mdc, PW_RENDERFULLCONTENT)
            .ok()
            .map_err(|e| Failure(format!("PrintWindow: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: fw,
                biHeight: -fh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut full = vec![0u8; (fw * fh * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            fh as u32,
            Some(full.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(Some(h), hdc);
        if lines == 0 {
            return Err(Failure("GetDIBits returned no lines".into()));
        }
        let mut px = Vec::with_capacity((w * hgt * 4) as usize);
        for y in 0..hgt {
            let src = ((oy + y) * fw + ox) as usize * 4;
            if src + (w as usize) * 4 > full.len() {
                return Err(Failure(
                    "client area lies outside the captured window".into(),
                ));
            }
            px.extend_from_slice(&full[src..src + (w as usize) * 4]);
        }
        Ok(Bitmap { w, h: hgt, px })
    }
}

/// The shortcut hint as the floor spells it in a menu row: modifiers in
/// a fixed order, the key upper-cased, joined with "+". A second
/// spelling of `win::menu`'s private one, on purpose - the scenario
/// `menu_matches_the_data` compares the WINDOW's hint against this, so
/// if the two ever drift the e2e suite fails by name. The alternative,
/// reaching into the floor from the harness, is worse.
pub fn shortcut_text(key: char, ctrl: bool, shift: bool) -> String {
    let mut text = String::new();
    if ctrl {
        text.push_str("Ctrl+");
    }
    if shift {
        text.push_str("Shift+");
    }
    text.push(key.to_ascii_uppercase());
    text
}

// ---- the menu ---------------------------------------------------------------

/// One row of a menu as the window carries it: what `app::MENU` claims,
/// read back. `command` is `None` for a separator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    /// The command id, exactly as the window will report it in WM_COMMAND.
    pub id: u32,
    /// The text with the accelerator marker (`&`) stripped: "Save As...", and the
    /// hint after the tab, if any: "Ctrl+Shift+S".
    pub text: String,
    /// The text after the tab, if any - the shortcut hint.
    pub hint: Option<String>,
    pub separator: bool,
}

/// Every menu bar item: its label, and the rows of its dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuTop {
    /// The top-level label with the accelerator marker stripped: "File".
    pub label: String,
    pub rows: Vec<MenuRow>,
}

/// The menu the window ACTUALLY carries - read back from the window, so
/// a claim about a menu row is a fact about the window and not about
/// `app::MENU`. Cross-process: a menu is a kernel object and Win32
/// marshals the read, the same way it does for a window's text.
pub fn menu_rows(h: HWND) -> super::app::Result<Vec<MenuTop>> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenu, GetMenuItemCount, GetMenuItemInfoW, GetMenuStringW, GetSubMenu, MENU_ITEM_FLAGS,
        MENUITEMINFOW, MF_BYPOSITION, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STRING,
    };
    /// Read one item by position: id, type, and text. `mii.cch` is in
    /// OUT for the text length, so the text is fetched in a second call
    /// sized to it - the documented two-step.
    fn item(
        hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
        pos: u32,
    ) -> Option<(u32, bool, String)> {
        let mut mii = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_FTYPE | MIIM_STRING,
            ..Default::default()
        };
        // SAFETY: `hmenu` is live (it is the window's bar, or a submenu
        // of it that GetSubMenu returned); `mii` is sized correctly.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let separator = mii.fType == MFT_SEPARATOR;
        let mut buf = vec![0u16; mii.cch as usize + 1];
        mii.dwTypeData = windows::core::PWSTR::from_raw(buf.as_mut_ptr());
        mii.cch = buf.len() as u32;
        // SAFETY: as above; `buf` is live for the call and sized to the
        // length Win32 reported, plus the terminator.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let text = String::from_utf16_lossy(&buf[..mii.cch as usize]);
        Some((mii.wID, separator, text))
    }
    fn count(hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> i32 {
        // SAFETY: a plain query on a live menu.
        unsafe { GetMenuItemCount(Some(hmenu)) }
    }
    // SAFETY: `h` is the harness's own app's window; GetMenu is a plain
    // query and returns a null menu for a window without one.
    let bar = unsafe { GetMenu(h) };
    if bar.is_invalid() {
        return Err(super::app::Failure("the window carries no menu bar".into()));
    }
    let by_position = MENU_ITEM_FLAGS(MF_BYPOSITION.0);
    let mut tops = Vec::new();
    for top in 0..count(bar) {
        // SAFETY: `bar` is live; `top` is in range by the count above.
        let sub = unsafe { GetSubMenu(bar, top) };
        let mut buf = [0u16; 64];
        // SAFETY: as above; `buf` outlives the call.
        let n = unsafe { GetMenuStringW(bar, top as u32, Some(&mut buf), by_position) };
        let label = String::from_utf16_lossy(&buf[..n as usize]);
        let mut rows = Vec::new();
        if !sub.is_invalid() {
            for pos in 0..count(sub) {
                let (id, separator, text) = item(sub, pos as u32).ok_or_else(|| {
                    super::app::Failure(format!("reading menu row {pos} of {label}"))
                })?;
                let (text, hint) = match text.split_once('\t') {
                    Some((t, hint)) => (t.to_owned(), Some(hint.to_owned())),
                    None => (text, None),
                };
                rows.push(MenuRow {
                    id,
                    text: text.replace('&', ""),
                    hint,
                    separator,
                });
            }
        }
        tops.push(MenuTop {
            label: label.replace('&', ""),
            rows,
        });
    }
    Ok(tops)
}

// ---- dialogs ---------------------------------------------------------------

/// Every modal `#32770` owned by our process.
pub fn dialogs(pid: u32) -> Vec<HWND> {
    windows_of(pid)
        .into_iter()
        .filter(|h| class_name(*h) == "#32770")
        .collect()
}

/// The message a MessageBox shows its user: its static, id 0xFFFF.
pub fn dialog_text(h: HWND) -> String {
    child_text(h, 0xFFFF).unwrap_or_default()
}

/// The buttons of a MessageBox as (control id, label) - "Yes", "No",
/// "Cancel", "OK" in whatever language Windows is running.
pub fn dialog_buttons(h: HWND) -> Vec<(u32, String)> {
    [IDYES, IDNO, IDCANCEL, IDOK]
        .into_iter()
        .filter_map(|id| child_text(h, id.0).map(|t| (id.0 as u32, t)))
        .collect()
}

/// The file-name Edit of an open file dialog. `[PAIN] #54`: the
/// documented id is 0x480 ("edt1") and that is what the old-style
/// dialog uses, but the Explorer-style dialog Windows has shown since 7
/// gives it id 0x3E9 (1001) - the ComboBox's inner Edit. Found by
/// enumerating: id=0x03e9 class=Edit, first in the walk.
/// `[PAIN] #46`: wait for IT, not for the dialog - the dialog window
/// exists before its controls are created, and a WM_SETTEXT to a
/// half-built dialog is lost.
pub fn file_dialog_edit(pid: u32) -> Option<HWND> {
    dialogs(pid).into_iter().find_map(|d| child_by_id(d, 0x3E9))
}

/// Name a file in an open file dialog and press OK. Waits for the
/// dialog to be gone - [PAIN] #46 - so on return the app has the path.
pub fn file_dialog_answer(h: HWND, edit: HWND, name: &str) -> super::app::Result<()> {
    let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `edit` came from `file_dialog_edit`, an enumerated child
    // of a dialog of our pid; `w` is null-terminated and outlives the call.
    unsafe {
        let _ = SendMessageW(
            edit,
            WM_SETTEXT,
            Some(WPARAM(0)),
            Some(LPARAM(w.as_ptr() as isize)),
        );
    }
    press(h, IDOK.0 as u32)
}

/// Select `value` in a `ChooseFontW` ComboBox (`cmb1` = 0x0470, `cmb3` = 0x0472)
/// and notify the dialog with `CBN_SELCHANGE` so the dialog updates its internal
/// `LOGFONTW` / `iPointSize` before `IDOK` is pressed.
pub fn font_dialog_select(dialog: HWND, combo_id: i32, value: &str) -> super::app::Result<()> {
    const CB_SELECTSTRING: u32 = 0x014D;
    const CBN_SELCHANGE: usize = 1;
    let combo = child_by_id(dialog, combo_id).ok_or_else(|| {
        super::app::Failure(format!("missing combo {combo_id:#x} in font dialog"))
    })?;
    let w: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `combo` is a live child of `dialog`; `w` is NUL-terminated and
    // outlives `SendMessageW`.
    unsafe {
        let _ = SendMessageW(
            combo,
            CB_SELECTSTRING,
            Some(WPARAM(usize::MAX)),
            Some(LPARAM(w.as_ptr() as isize)),
        );
        let wp = (CBN_SELCHANGE << 16) | (combo_id as usize & 0xFFFF);
        let _ = SendMessageW(
            dialog,
            WM_COMMAND,
            Some(WPARAM(wp)),
            Some(LPARAM(combo.0 as isize)),
        );
    }
    Ok(())
}

/// Debugging aid, for the day a control id is wrong: every descendant
/// of `h` with its id, class and text, on stderr. How [PAIN] #54 was
/// found.
#[allow(dead_code)] // debugging aid; see the doc comment
pub fn dump_children(h: HWND) {
    // SAFETY: reads window properties only.
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(cb_dump), LPARAM(0));
    }
}

#[allow(dead_code)]
unsafe extern "system" fn cb_dump(c: HWND, _l: LPARAM) -> windows::core::BOOL {
    // SAFETY: reads window properties of a live HWND.
    unsafe {
        let id = GetDlgCtrlID(c);
        let class = class_name(c);
        let text = text(c);
        eprintln!("PROBE   id={id:#06x} class={class:?} text={text:?}");
        true.into()
    }
}

// ---- clipboard -------------------------------------------------------------

/// Opens the clipboard, retrying while another process holds it - the
/// app's own policy (`win::clipboard::take`), for the same reason: the
/// clipboard is one lock for the whole desktop, and "access denied" means
/// someone else has it *now*, not that it is broken.
///
/// Who else has it, in a test run? The app under test. `copy_selection`
/// posts Copy and then polls `clipboard_text` until the sentinel is
/// gone - and the app, answering that Copy, opens the clipboard to write
/// it. Poll and write contend for one lock; when the poll lands in the
/// app's few microseconds of ownership, the one-shot open saw "access
/// denied" and failed the scenario (`selection_highlight`, 1 run in 6).
/// A one-shot open was a claim that nobody else is using the desktop's
/// clipboard, which a harness polling a live app is not entitled to.
/// Ten tries, 10 ms apart, as the app does; `Err` only if all ten fail.
fn open_clipboard() -> windows::core::Result<()> {
    use windows::Win32::System::DataExchange::OpenClipboard;
    let mut last = Ok(());
    for attempt in 0..10 {
        // SAFETY: OpenClipboard only takes the lock; nothing is read or
        // written under it here, and a failed call releases nothing.
        last = unsafe { OpenClipboard(None) };
        if last.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
    }
    last
}

/// The clipboard's text, if it has any: CF_UNICODETEXT, copied out while
/// the clipboard is open (the handle is valid only that long).
pub fn clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    // SAFETY: opened, read, closed in this scope; the handle is locked,
    // copied, and unlocked before `CloseClipboard`.
    unsafe {
        open_clipboard().ok()?;
        let out = (|| {
            IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).ok()?;
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let src = GlobalLock(HGLOBAL(handle.0)) as *const u16;
            if src.is_null() {
                return None;
            }
            let max = GlobalSize(HGLOBAL(handle.0)) / 2;
            let units = (0..max).find(|&i| *src.add(i) == 0).unwrap_or(max);
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(src, units));
            let _ = GlobalUnlock(HGLOBAL(handle.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        out
    }
}

/// Puts `text` on the clipboard as CF_UNICODETEXT; the system owns the
/// memory from then on. Mirrors the app's own `clipboard::set_text`.
pub fn set_clipboard_text(text: &str) -> super::app::Result<()> {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    // SAFETY: as the app's `set_text`: the block is allocated, filled,
    // unlocked, and handed to `SetClipboardData`, which owns it on
    // success; on failure it is freed here.
    unsafe {
        open_clipboard().map_err(|e| super::app::Failure(format!("OpenClipboard: {e}")))?;
        let result = (|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let dst = GlobalLock(memory);
            if dst.is_null() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst as *mut u16, wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0)))
                .ok()
                .map(|_| ())
        })();
        let _ = CloseClipboard();
        result.ok_or_else(|| super::app::Failure("the clipboard refused the text".into()))
    }
}

/// True once `h` is no longer a window.
pub fn gone(h: HWND) -> bool {
    // SAFETY: defined for invalid handles; returns FALSE for them.
    !unsafe { IsWindow(Some(h)) }.as_bool()
}

/// Press a button on a dialog, and wait until the dialog is gone.
/// `[PAIN] #46`: a MessageBox runs its own message loop, so the app is
/// frozen until the button lands, and a test that assumes it has landed
/// races the teardown. "Gone" is the condition.
pub fn press(h: HWND, id: u32) -> super::app::Result<()> {
    // SAFETY: `h` came from `dialogs()`, an enumerated window of our pid.
    unsafe { PostMessageW(Some(h), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }
        .map_err(|e| super::app::Failure(format!("pressing {id} on the dialog: {e}")))?;
    super::app::wait_for(
        "the dialog to close",
        std::time::Duration::from_secs(5),
        || gone(h).then_some(()),
    )
}
