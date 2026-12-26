// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/win/airlock.rs
//
// The airlock: the WndProc boundary. Not a sub-system but the seam every
// sub-system's floor half is called from. Raw messages come in, safe
// summaries go to the app layer, Effects come back and are executed here.
// No reference derived from the state pointer is held across a call that
// can reenter this window (MessageBoxW pumps); only owned values cross.

use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::{
    Foundation::RECT,
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::Input::KeyboardAndMouse::{
        GetKeyState, SetFocus, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT,
        VK_UP,
    },
    UI::WindowsAndMessaging::{
        CREATESTRUCTW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, KillTimer,
        PostQuitMessage, SWP_NOZORDER, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
        WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_DPICHANGED,
        WM_INITMENUPOPUP, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS,
        WM_SETTINGCHANGE, WM_SIZE, WM_TIMER,
    },
};
use windows::core::{HSTRING, Result};

use super::d2d::{self, D2dRenderer};
use super::message::Answer;
use crate::app::{self, AppState, Command, Effect, Effects, Move, byte_offset};

pub struct WindowBundle {
    pub state: AppState,
    /// How the file on disk was laid out (line endings, BOM), remembered
    /// from the read so saving puts it back. A fact about bytes, so the
    /// app never sees it. Set in `open_path` and reset to `Layout::NEW` in
    /// `reset_document` ([PAIN] #40).
    pub file_layout: super::file::Layout,
    /// The high half of a UTF-16 surrogate pair, held between one WM_CHAR
    /// and the next until the low half arrives ([`decode_char`]). A fact
    /// about encoding, not about meaning - so it is the floor's, beside
    /// the file layout, and not in `AppState`.
    pub pending_surrogate: Option<u16>,
    pub renderer: D2dRenderer,
    /// Presentation-only: whether the caret is drawn this frame.
    pub caret_visible: bool,
    pub focused: bool,
}

impl WindowBundle {
    /// A new, empty document: the app's `reset()` (document, caret,
    /// view), the floor's remembered file layout back to `Layout::NEW`
    /// ([PAIN] #40), and the parked surrogate half, which belonged to
    /// the document that is gone. "D83D, New, a" types "a", not U+FFFD.
    pub(super) fn reset_document(&mut self) {
        self.state.reset();
        self.file_layout = super::file::Layout::NEW;
        self.pending_surrogate = None;
    }

    /// The bundle, built without a window: the renderer's factories and
    /// formats need no HWND (only a render target does). Tests only.
    #[cfg(test)]
    #[allow(clippy::expect_used)] // a unit test may unwrap: that is its job
    fn for_test() -> Self {
        Self {
            state: AppState::default(),
            file_layout: super::file::Layout::NEW,
            pending_surrogate: None,
            renderer: D2dRenderer::new().expect("D2D factories in a unit test"),
            caret_visible: true,
            focused: false,
        }
    }
}

const CARET_TIMER_ID: usize = 1;
const CARET_BLINK_MS: u32 = 530;

/// The boxed `WindowBundle`, as parked in the window's GWLP_USERDATA slot.
///
/// Not `Copy`, and never held across a call that pumps messages ([PAIN]
/// #32): a `MessageBoxW` or a file dialog can deliver `WM_NCDESTROY`,
/// which frees the bundle and nulls the slot - a stale copy would pass
/// its own null check and use freed memory. Every access is a fresh
/// `bundle(hwnd)` at the point of use.
pub(super) struct BundlePtr(*mut WindowBundle);

pub(super) fn bundle(hwnd: HWND) -> BundlePtr {
    BundlePtr::get(hwnd)
}

impl BundlePtr {
    /// Reads the slot. An isize claims to be a pointer and nothing verifies
    /// it ([PAIN] #4): the only proof is the park/unpark discipline below.
    fn get(hwnd: HWND) -> Self {
        // SAFETY: plain Win32 call; the slot is ours from WM_NCCREATE on.
        Self(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowBundle)
    }

    fn park(self, hwnd: HWND) {
        // SAFETY: plain Win32 call; the pointer is a live Box::into_raw.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.0 as isize) };
    }

    fn unpark(hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }

    fn is_parked(&self) -> bool {
        !self.0.is_null()
    }

    /// Runs `f` with the whole bundle if it is parked. The one checked
    /// door to the raw pointer; `R` must not borrow from the bundle.
    pub(super) fn with_bundle<R>(&self, f: impl FnOnce(&mut WindowBundle) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null, and valid from WM_NCCREATE (park) to
        // WM_NCDESTROY (free) - and this type is never held across a pump,
        // so "valid" holds for the whole call. WndProc calls for one window
        // arrive on one thread, serialized, so the &mut is unaliased.
        Some(f(unsafe { &mut *self.0 }))
    }

    /// Runs `f` with the state if it is parked. `R` must not borrow from it.
    /// Unused until the typed-errors port replaces the `&str` titles with
    /// state reads; kept because it is the door every state-only handler
    /// in the boilerplate goes through.
    #[allow(dead_code)]
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&mut b.state))
    }

    /// As `with`, but read-only: for taking a snapshot.
    pub(super) fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&b.state))
    }

    /// Teardown: frees the boxed bundle, if parked. The one place the
    /// pointer is consumed; called once, at `WM_NCDESTROY`, then `unpark`
    /// so a late message finds null rather than freed memory.
    fn free(self) {
        if !self.0.is_null() {
            // SAFETY: from `Box::into_raw` in `run`; freed once, because the
            // caller unparks the slot immediately after; not aliased, because
            // nothing holds a `BundlePtr` across a message.
            drop(unsafe { Box::from_raw(self.0) });
        }
    }
}

/// The window procedure: a trampoline around a `Result`-returning body, so
/// handler code can use `?`.
///
/// SAFETY: must be the WndProc of a window created with a `*mut WindowBundle`
/// from `Box::into_raw` as lpParam.
pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCREATE is the first message; park the pointer smuggled through
    // CreateWindowExW's lpParam. Must fall through to DefWindowProcW, which
    // is why this returns nothing and the match below handles every message.
    if msg == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE, lParam points at a CREATESTRUCTW owned
        // by CreateWindowExW, valid for this call.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        BundlePtr(cs.lpCreateParams.cast::<WindowBundle>()).park(hwnd);
    }

    // WM_NCDESTROY is the last message: free, then blind the slot so any
    // message that still arrives finds null, not freed memory.
    if msg == WM_NCDESTROY {
        bundle(hwnd).free();
        BundlePtr::unpark(hwnd);
    }

    // A fresh read at the point of use: after WM_NCDESTROY this is null and
    // every `with` below is a no-op that falls through to DefWindowProcW.
    match wndproc_inner(hwnd, msg, wparam, lparam, &bundle(hwnd)) {
        Ok(lresult) => lresult,
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            // SAFETY: the default action for any message is always sound.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn wndproc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    b: &BundlePtr,
) -> Result<LRESULT> {
    if !b.is_parked() {
        // SAFETY: the default action for any message is always sound.
        return Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }

    match msg {
        WM_INITMENUPOPUP => {
            if let Some(checked) = b.read(|s| s.show_line_numbers) {
                super::menu::set_checked(hwnd, Command::ViewLineNumbers, checked);
            }
            Ok(LRESULT(0))
        }

        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32;
            if let Some(command) = Command::from_id(id) {
                // The borrow is the closure; act() runs after it, borrow-
                // free, because execute may pump (the clipboard, a
                // MessageBox). The title follows the state (act), so the
                // arm contributes only the effects. caret_visible is floor
                // state, so this is with_bundle, not decide's with.
                act(
                    hwnd,
                    b.with_bundle(|b| {
                        b.caret_visible = true;
                        app::handle_command(&mut b.state, command)
                    })
                    .unwrap_or_else(Effects::none),
                );
            }
            Ok(LRESULT(0))
        }

        WM_CHAR => {
            let unit = (wparam.0 & 0xFFFF) as u16;
            // with_bundle, not decide: the pending surrogate half is the
            // floor's state, so the closure needs the whole bundle. The
            // floor decodes the unit; the app gets a whole character.
            act(
                hwnd,
                b.with_bundle(|b| {
                    b.caret_visible = true;
                    match decode_char(unit, &mut b.pending_surrogate) {
                        Some(ch) => app::handle_char(&mut b.state, ch),
                        None => Effects::none(),
                    }
                })
                .unwrap_or_else(Effects::none),
            );
            Ok(LRESULT(0))
        }

        WM_KEYDOWN => {
            let key = (wparam.0 & 0xFFFF) as u16;
            // Shift at the moment the key was pressed: selects instead of moves.
            // SAFETY: plain Win32 query with a documented virtual-key code.
            let extend = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            act(
                hwnd,
                b.with_bundle(|b| {
                    b.caret_visible = true;
                    match key {
                        k if k == VK_DELETE.0 => Some(app::handle_delete(&mut b.state)),
                        k if k == VK_LEFT.0 => app::handle_move(&mut b.state, Move::Left, extend),
                        k if k == VK_RIGHT.0 => app::handle_move(&mut b.state, Move::Right, extend),
                        k if k == VK_HOME.0 => {
                            app::handle_move(&mut b.state, Move::LineStart, extend)
                        }
                        k if k == VK_END.0 => app::handle_move(&mut b.state, Move::LineEnd, extend),
                        k if k == VK_UP.0 => Some(move_vertical(b, true, extend)),
                        k if k == VK_DOWN.0 => Some(move_vertical(b, false, extend)),
                        _ => None,
                    }
                    .unwrap_or_else(Effects::none)
                })
                .unwrap_or_else(Effects::none),
            );
            Ok(LRESULT(0))
        }

        WM_SETFOCUS => {
            b.with_bundle(|b| {
                b.focused = true;
                b.caret_visible = true;
            });
            // SAFETY: `hwnd` is valid; the timer is ours and killed on blur.
            unsafe { SetTimer(Some(hwnd), CARET_TIMER_ID, CARET_BLINK_MS, None) };
            // SAFETY: `hwnd` is valid; a null rect means the whole client.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_KILLFOCUS => {
            b.with_bundle(|b| b.focused = false);
            // SAFETY: `hwnd` is valid; a timer that is not set is a no-op.
            let _ = unsafe { KillTimer(Some(hwnd), CARET_TIMER_ID) };
            // SAFETY: `hwnd` is valid; a null rect means the whole client.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            Ok(LRESULT(0))
        }

        WM_TIMER => {
            if wparam.0 == CARET_TIMER_ID {
                b.with_bundle(|b| b.caret_visible = !b.caret_visible);
                // SAFETY: `hwnd` is valid; a null rect means the whole client.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            Ok(LRESULT(0))
        }

        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // Clicking the client area also takes keyboard focus.
            // SAFETY: `hwnd` is a valid window of this thread.
            let _ = unsafe { SetFocus(Some(hwnd)) };
            // SAFETY: plain Win32 query with a documented virtual-key code.
            let extend = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let hit = hit_test(hwnd, b, lparam);
            b.with_bundle(|b| {
                if let Some(utf16) = hit {
                    // A double-click reports the second press as its own message.
                    let index = app::char_index_at(&b.state, utf16 as usize);
                    let effect = if msg == WM_LBUTTONDBLCLK {
                        app::handle_double_click(&mut b.state, index)
                    } else {
                        // A plain press starts a drag; its effect asks
                        // for the capture.
                        app::handle_click(&mut b.state, index, extend)
                    };
                    finish_caret_move(hwnd, b, effect);
                }
            });
            Ok(LRESULT(0))
        }

        WM_MOUSEMOVE => {
            let dragging = b.with_bundle(|b| b.state.dragging).unwrap_or(false);
            if dragging && let Some(utf16) = hit_test(hwnd, b, lparam) {
                b.with_bundle(|b| {
                    let index = app::char_index_at(&b.state, utf16 as usize);
                    let effect = app::handle_drag(&mut b.state, index);
                    finish_caret_move(hwnd, b, effect);
                });
            }
            Ok(LRESULT(0))
        }

        WM_LBUTTONUP => {
            decide(hwnd, app::handle_drag_end);
            Ok(LRESULT(0))
        }

        WM_CAPTURECHANGED => {
            // Capture was taken away (another window, a menu); the app
            // ends the drag on its own terms.
            decide(hwnd, app::handle_capture_lost);
            Ok(LRESULT(0))
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16; // 120 per notch
            // The effect is computed inside the borrow and executed after:
            // execute() is the one thing here that could pump.
            act(
                hwnd,
                b.with_bundle(|b| {
                    // Three lines per notch at the current line height.
                    let step = -(delta as f32) / 120.0 * 3.0 * b.renderer.line_height();
                    app::scroll_by(&mut b.state, step)
                })
                .unwrap_or_else(Effects::none),
            );
            Ok(LRESULT(0))
        }

        // The window moved to a monitor of a different scale. The geometry
        // is all in DIPs (goal_x, scroll_y, view_height) so only the render
        // target cares: drop it, and the next paint rebuilds at the new DPI.
        // The reflow that follows can move the caret's line, so reveal it.
        WM_DPICHANGED => {
            b.with_bundle(|b| {
                b.renderer.dpi_changed();
                b.state.forget_caret();
            });
            // lParam points at Windows' suggested RECT for the new scale.
            // A null lParam is not a RECT - a message posted from outside
            // the process (a test harness, say) cannot carry a pointer that
            // is valid here - so it is ignored rather than dereferenced.
            if lparam.0 != 0 {
                // SAFETY: for a genuine WM_DPICHANGED, lParam points at a
                // RECT owned by the sender, valid for this call.
                let r = unsafe { &*(lparam.0 as *const RECT) };
                // SAFETY: `hwnd` is valid; the RECT is a plain struct.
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
            b.with_bundle(|b| -> Result<()> {
                let _ = app::handle_resize(&mut b.state, w, h);
                b.state.forget_caret(); // reflow moves the caret's line
                b.renderer.resize(hwnd, w, h)?;
                // Client size in DIPs, so the app can reason about the view.
                let (dpi_x, dpi_y) = b.renderer.dpi(hwnd);
                // The margins are NOT subtracted from the view: the app
                // accounts for its own padding (clamp_scroll, reveal_caret).
                // The status strip is: the text can never use it. The
                // next paint refines this from the layout itself.
                b.state.view_height = h as f32 * 96.0 / dpi_y - d2d::STATUS_HEIGHT;
                b.state.view_width = w as f32 * 96.0 / dpi_x;
                app::clamp_scroll(&mut b.state);
                Ok(())
            })
            .unwrap_or(Ok(()))?;
            Ok(LRESULT(0))
        }

        WM_COPYDATA => {
            // [PAIN] #34: WM_COPYDATA can be sent by ANY process on the
            // desktop, and every field arrives untrusted. The struct
            // pointer, the payload pointer, the length and the type tag
            // are all the sender's word. Windows marshals the payload for
            // this call - so, for once, the pointer in lParam IS valid -
            // but "valid" means "readable", not "sane".
            let Some(path) = copydata_path(lparam) else {
                return Ok(LRESULT(0)); // not ours, malformed, or hostile
            };
            if may_discard(hwnd, app::Pending::Open) {
                open_path(hwnd, path);
            }
            Ok(LRESULT(1))
        }

        WM_SETTINGCHANGE => {
            // Two settings mean a palette change: the light/dark flip
            // ("ImmersiveColorSet") and the High Contrast toggle (which
            // Windows announces as "Accessibility" on some builds and
            // "HighContrast" on others). [PAIN] #15: lParam is a pointer
            // masquerading as an integer - it names the setting that
            // changed.
            let setting = decode_setting_name(lparam);
            if matches!(
                setting.as_deref(),
                Some("ImmersiveColorSet" | "Accessibility" | "HighContrast")
            ) {
                let choice = super::theme::read();
                let result = b.with_bundle(|b| {
                    let effects = app::handle_settings_changed(&mut b.state, choice);
                    let dark = app::wants_dark_chrome(b.state.theme);
                    (effects, dark)
                });
                if let Some((effects, dark)) = result {
                    // The chrome follows the PALETTE, and the palette is
                    // the app's: the policy is app::wants_dark_chrome, the
                    // mechanism is here. Read the resolved palette back
                    // out of the state, never the raw probe. [PAIN] #38:
                    // send BOTH values - once only `true` was sent, so a
                    // dark -> light flip left the title bar dark.
                    super::theme::set_dark_mode(hwnd, dark);
                    // act, not execute: the title follows the palette too
                    // ([PAIN] #38's second half), and act owns that now.
                    act(hwnd, effects);
                }
            }
            // SAFETY: the default action for any message is always sound.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        WM_PAINT => {
            // Everything the renderer needs is copied out of the state first;
            // no borrow is live inside the renderer.
            b.with_bundle(|b| -> Result<()> {
                b.state.padding = d2d::MARGIN;
                let wide = b.state.document_utf16();
                let status = app::status_text(&b.state);
                let gutter_digits = b
                    .state
                    .show_line_numbers
                    .then(|| app::gutter_digits(app::line_count(&b.state.document)));
                b.renderer.layout(hwnd, &wide, &status, gutter_digits)?;
                // The view, from the layout: client less margins and strip.
                // (WM_PAINT can precede WM_SIZE, so this is where the
                // app first learns the view - and it is always current.)
                let (_, view_h) = b.renderer.layout_size();
                b.state.view_height = view_h + 2.0 * b.state.padding;
                let (dpi_x, _) = b.renderer.dpi(hwnd);
                b.state.dpi = Some(dpi_x);
                // The layout reflects the current text: clamp to it, and
                // bring the caret into view if it has left, before drawing.
                b.state.content_height = b.renderer.content_height();
                app::clamp_scroll(&mut b.state);
                if let Some((_, y, h)) = b
                    .renderer
                    .caret_geometry(utf16_pos(&b.state), b.state.scroll_y)
                {
                    app::sync_caret(&mut b.state, y, h);
                }
                let caret = if b.focused && b.caret_visible {
                    Some(utf16_pos(&b.state))
                } else {
                    None
                };
                let scroll_y = b.state.scroll_y;
                // Selection as (UTF-16 start, UTF-16 length) for the renderer.
                let selection = b.state.selection().map(|r| {
                    (
                        utf16_at(&b.state, r.start) as u32,
                        (utf16_at(&b.state, r.end) - utf16_at(&b.state, r.start)) as u32,
                    )
                });
                b.renderer
                    .draw(hwnd, b.state.theme, caret, selection, scroll_y)
            })
            .unwrap_or(Ok(()))?;
            Ok(LRESULT(0))
        }

        // The X button, Alt+F4: same question as File > Exit.
        WM_CLOSE => {
            decide(hwnd, |s| app::handle_command(s, Command::Exit));
            Ok(LRESULT(0))
        }

        WM_DESTROY => {
            // SAFETY: `hwnd` is valid; a timer that is not set is a no-op.
            let _ = unsafe { KillTimer(Some(hwnd), CARET_TIMER_ID) };
            // Only the app posts WM_QUIT; DefWindowProcW never does.
            // SAFETY: no preconditions.
            unsafe { PostQuitMessage(0) };
            // SAFETY: the default action for any message is always sound.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }

        _ => {
            // SAFETY: the default action for any message is always sound.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
    }
}

/// File > New: gate, then reset. The gate is the whole point - the app
/// never discards a document on its own.
fn new_file(hwnd: HWND) {
    if may_discard(hwnd, app::Pending::New) {
        act(
            hwnd,
            bundle(hwnd)
                .with_bundle(|b| {
                    b.reset_document();
                    Effects::one(Effect::Changed)
                })
                .unwrap_or_else(Effects::none),
        );
    }
}

/// File > Open: gate, then the platform work. The read is the floor's
/// (win/file.rs); the app only records the result.
fn open_file(hwnd: HWND) {
    if !may_discard(hwnd, app::Pending::Open) {
        return;
    }
    // Owned copy; the borrow ends here. [PAIN] #20: the dialog is modal
    // and pumps, so WndProc re-enters while it is up - nothing borrowed
    // from the bundle may be live across `choose`.
    let current = bundle(hwnd)
        .with_bundle(|b| b.state.save_target())
        .flatten();
    let current = current.as_deref().map(std::path::Path::new);
    // PUMPS. Fresh fetches afterwards.
    let Some(path) = super::dialog::choose(hwnd, super::dialog::Which::Open, current) else {
        return; // cancelled, or failed (already logged)
    };
    open_path(hwnd, path);
}

/// Reads `path` and installs it. [PAIN] #40: this is THE door through
/// which text becomes the document from a file, so the floor's record of
/// the file's layout is set here and nowhere else - New must not inherit
/// the previous file's BOM or line endings.
pub(super) fn open_path(hwnd: HWND, path: std::path::PathBuf) {
    let effects = bundle(hwnd)
        .with_bundle(|b| match super::file::read(&path) {
            Ok(file) => {
                b.file_layout = file.layout;
                app::handle_open_done(&mut b.state, file.text, path.to_string_lossy().into_owned())
            }
            Err(kind) => app::handle_open_failed(
                &mut b.state,
                &app::Incident::OpenFailed {
                    path: path.clone(),
                    kind,
                },
            ),
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// Format > Font...: show the native ChooseFontW dialog with the current
/// font. On OK, rebuild the renderer's formats and notify the app layer.
/// No bundle borrow is live across the modal dialog ([PAIN] #20).
fn choose_font(hwnd: HWND) {
    let Some(current) = bundle(hwnd).read(|s| s.font.clone()) else {
        return;
    };
    // PUMPS. Fresh fetches afterwards.
    let Some(chosen) = super::dialog::choose_font(hwnd, &current) else {
        return;
    };
    let effects = bundle(hwnd)
        .with_bundle(|b| match b.renderer.set_font(&chosen) {
            Ok(()) => app::handle_font_chosen(&mut b.state, chosen),
            Err(e) => {
                eprintln!("set_font failed: {e}");
                Effects::none()
            }
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// File > Save As: ALWAYS the GetSaveFileNameW box, even when the
/// document has a name - that is the whole feature. On OK, the
/// document is written to the chosen path and becomes that file: the
/// app's `handle_save_as_done` renames it, so the title follows and the
/// next plain Save goes to the new file. On Cancel, nothing was written
/// and nothing changed.
fn save_file_as(hwnd: HWND) {
    // Owned copies; the borrow ends here.
    let (suggestion, text, layout) = bundle(hwnd)
        .with_bundle(|b| {
            (
                b.state.save_as_suggestion(),
                b.state.document.clone(),
                b.file_layout,
            )
        })
        .unwrap_or((None, String::new(), super::file::Layout::NEW));
    let current = suggestion.as_deref().map(std::path::Path::new);
    // PUMPS. Nothing below uses a pointer from above ([PAIN] #20).
    let Some(path) = super::dialog::choose(hwnd, super::dialog::Which::Save, current) else {
        return; // cancelled, or failed: nothing was written
    };
    let doc = super::file::Text { text, layout };
    let effects = bundle(hwnd)
        .with_bundle(|b| match super::file::write(&path, &doc) {
            Ok(()) => app::handle_save_as_done(&mut b.state, path.to_string_lossy().into_owned()),
            Err(kind) => app::handle_save_as_failed(
                &mut b.state,
                &app::Incident::SaveFailed {
                    path: path.clone(),
                    kind,
                },
            ),
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// File > Save: write to the document's file (or ask for a name when it
/// has none), and tell the app how it went. A failed write keeps the
/// document dirty - handle_save_done is only called after a real write.
fn save_file(hwnd: HWND) {
    // Owned copies; the borrow ends here.
    let (target, text, layout) = bundle(hwnd)
        .with_bundle(|b| {
            (
                b.state.save_target(),
                b.state.document.clone(),
                b.file_layout,
            )
        })
        .unwrap_or((None, String::new(), super::file::Layout::NEW));
    let path = match target {
        Some(path) => std::path::PathBuf::from(path),
        None => {
            // Unnamed: this is "Save As" by another name (File > Save As
            // itself is `save_file_as`, which asks every time). PUMPS;
            // nothing below uses a pointer from above ([PAIN] #20).
            let Some(path) = super::dialog::choose(hwnd, super::dialog::Which::Save, None) else {
                return; // cancelled, or failed: nothing was written, and
            }; // the document is still dirty
            path
        }
    };
    let doc = super::file::Text { text, layout };
    let effects = bundle(hwnd)
        .with_bundle(|b| match super::file::write(&path, &doc) {
            Ok(()) => app::handle_save_done(&mut b.state, path.to_string_lossy().into_owned()),
            Err(kind) => app::handle_save_failed(
                &mut b.state,
                &app::Incident::SaveFailed {
                    path: path.clone(),
                    kind,
                },
            ),
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// The WM_COPYDATA type tag that means "open this path". The receiver
/// checks it: any process on the desktop can send this message.
const COPYDATA_OPEN_PATH: usize = 1;
/// The largest path the receiver will read, in bytes. Windows' own limit
/// is 32K UTF-16 units; a payload larger than this is not a path.
const COPYDATA_MAX: usize = 32 * 1024;

/// WM_COPYDATA's lParam -> the path to open, or None. Every check is
/// before the read: the struct pointer, the tag, the length (non-zero,
/// bounded), the payload pointer. Then `decode_copydata` checks what the
/// bytes say.
fn copydata_path(lparam: LPARAM) -> Option<std::path::PathBuf> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: non-null, and for WM_COPYDATA Windows guarantees a
    // COPYDATASTRUCT at lParam for the duration of the call.
    let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    if data.dwData != COPYDATA_OPEN_PATH || data.cbData == 0 || data.cbData as usize > COPYDATA_MAX
    {
        return None;
    }
    if data.lpData.is_null() {
        return None;
    }
    // SAFETY: `lpData` non-null and `cbData` bytes readable - both
    // checked above, and Windows marshals exactly `cbData` bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    decode_copydata(bytes)
}

/// The bytes of a WM_COPYDATA payload -> the path, or None. Pure.
///
/// [PAIN] #34: every field of a COPYDATASTRUCT is the sender's word. The
/// length and the tag are checked by the caller before the bytes are
/// read; this checks what the bytes SAY. A path with an embedded NUL is
/// not a path - and would be silently truncated by the Win32 call that
/// opens it, which is exactly the trick an attacker would want.
fn decode_copydata(bytes: &[u8]) -> Option<std::path::PathBuf> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_end_matches('\0');
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    Some(std::path::PathBuf::from(text))
}

/// The gate every discarding request passes through. Returns true when
/// the caller may go ahead.
///
/// [PAIN] #21: the box PUMPS. The window may be gone when it returns, so
/// every access below is a fresh `bundle(hwnd)`, never a copy from above.
fn may_discard(hwnd: HWND, intent: app::Pending) -> bool {
    let verdict = bundle(hwnd)
        .with_bundle(|b| app::discard_verdict(&mut b.state, intent))
        .unwrap_or(app::Verdict::Refused);
    match verdict {
        app::Verdict::Proceed => true,
        app::Verdict::Refused => false,
        app::Verdict::Ask(question) => {
            let consent = match super::message::ask(hwnd, &question) {
                Answer::Yes => app::Consent::SaveAndProceed,
                Answer::No => app::Consent::DiscardAndProceed,
                Answer::Cancel => app::Consent::Cancel,
            };
            // If the window died under the box, `with_bundle` is None ->
            // Stale -> the caller does nothing to a freed window.
            let outcome = bundle(hwnd)
                .with_bundle(|b| app::handle_consent(&mut b.state, consent))
                .unwrap_or(app::ConsentOutcome::Stale);
            if !matches!(outcome, app::ConsentOutcome::Proceed) {
                return false;
            }
            // Yes = save first. If the save fails - or the user backs out
            // of the Save As box an untitled document raises - the whole
            // request is off: the document is still on screen, still dirty.
            if matches!(consent, app::Consent::SaveAndProceed) {
                // Yes = save first. save_file is the same path as File >
                // Save: for an unnamed document it asks for a name (Save
                // As), and if the user backs out of THAT, nothing was
                // saved - so the whole request is off, the way Windows' own
                // apps behave. The document is still on screen, still
                // dirty. Proceed only if it is now clean.
                save_file(hwnd);
                return bundle(hwnd)
                    .with_bundle(|b| !b.state.dirty)
                    .unwrap_or(false);
            }
            true
        }
    }
}

/// The X button, Alt+F4, File > Exit: gate, then destroy the window.
/// DestroyWindow is what makes WM_DESTROY post the quit and WM_NCDESTROY
/// free the bundle - PostQuitMessage alone skipped both (fix-list B).
fn close(hwnd: HWND) {
    if may_discard(hwnd, app::Pending::Close) {
        // SAFETY: plain Win32 call; the handle is valid for this WndProc.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// UTF-16 text position of a char index.
fn utf16_at(s: &AppState, char_index: usize) -> usize {
    s.document[..byte_offset(&s.document, char_index)]
        .encode_utf16()
        .count()
}

/// UTF-16 text position of the caret, in DirectWrite's units.
fn utf16_pos(s: &AppState) -> u32 {
    s.document[..s.caret_offset()].encode_utf16().count() as u32
}

fn move_vertical(b: &mut WindowBundle, up: bool, extend: bool) -> Effects {
    let scroll_y = b.state.scroll_y;
    let from = utf16_pos(&b.state);
    let Some((from_x, _, _)) = b.renderer.caret_geometry(from, scroll_y) else {
        return Effects::none();
    };
    let goal_x = b.state.goal_x.unwrap_or(from_x);
    let Some((landed, landed_y, landed_h)) = b.renderer.line_step(from, up, goal_x, scroll_y)
    else {
        return Effects::none();
    };
    b.state.set_caret_utf16(landed as usize, extend);
    app::vertical_moved(&mut b.state, goal_x, landed_y, landed_h)
}
use super::clipboard;

/// Unpacks signed 16-bit client coordinates from a mouse message's `lparam`
/// (`GET_X_LPARAM` / `GET_Y_LPARAM`). Mouse capture delivers negative
/// coordinates when dragging above or left of the client area.
fn mouse_px(lparam: LPARAM) -> (i32, i32) {
    let px = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (px, py)
}

/// Client-area pixel coordinates of a mouse message, as DIPs.
fn client_dips(hwnd: HWND, b: &BundlePtr, lparam: LPARAM) -> (f32, f32) {
    let (px, py) = mouse_px(lparam);
    // The window's DPI: the renderer's if it has a target, else the window's.
    let dpi = b
        .with_bundle(|b| b.renderer.dpi(hwnd))
        .unwrap_or((96.0, 96.0));
    (px as f32 * 96.0 / dpi.0, py as f32 * 96.0 / dpi.1)
}

/// The text position under a mouse message, in UTF-16 units.
fn hit_test(hwnd: HWND, b: &BundlePtr, lparam: LPARAM) -> Option<u32> {
    let (x, y) = client_dips(hwnd, b, lparam);
    b.with_bundle(|b| b.renderer.hit_test(x, y, b.state.scroll_y))
        .flatten()
}

/// The name of the setting that changed, from WM_SETTINGCHANGE's lParam.
/// [PAIN] #15: at 0x001A, lParam points at UTF-16 text naming the setting.
/// A bounded read: up to 256 units, stopping at the terminator. Null (a
/// posted message with no payload) is `None`.
fn decode_setting_name(lparam: LPARAM) -> Option<String> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: per the broadcast contract, lParam points at UTF-16 data
    // owned by the sender for the duration of the call.
    let wide = unsafe {
        let ptr = lparam.0 as *const u16;
        (0..256)
            .map(|i| *ptr.add(i))
            .take_while(|&u| u != 0)
            .collect::<Vec<u16>>()
    };
    String::from_utf16(&wide).ok()
}

/// Applies a caret/selection move: make the caret visible and repaint.
/// Called from inside a `with_bundle` closure; `InvalidateRect` does not pump.
fn finish_caret_move(hwnd: HWND, b: &mut WindowBundle, effects: Effects) {
    debug_assert!(matches!(
        effects.as_slice(),
        [Effect::CaretMoved] | [Effect::Changed]
    ));
    b.caret_visible = true;
    // SAFETY: `hwnd` is valid; a null rect means the whole client area.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// Edit > Paste / Paste Clean: reads the clipboard with NO bundle borrow
/// live (clipboard calls can pump/re-enter WndProc), then fetches a fresh
/// `bundle(hwnd)` to apply the text or report a clipboard error.
fn paste_clipboard(hwnd: HWND, clean: bool) {
    let read = clipboard::get_text(hwnd);
    let effects = match read {
        // Open, but no text: nothing to paste, not an error.
        Ok(None) => return,
        Ok(Some(text)) => bundle(hwnd)
            .with_bundle(|b| app::handle_paste(&mut b.state, &text, clean))
            .unwrap_or_else(Effects::none),
        // Busy: the user should know why Paste did nothing.
        Err(e) => {
            let incident = match clipboard::classify(&e) {
                Some(clipboard::ClipboardError::Busy) => app::Incident::ClipboardBusy,
                None => app::Incident::ClipboardFailed { operation: "Paste" },
            };
            Effects::one(Effect::Report(app::describe(&incident)))
        }
    };
    act(hwnd, effects);
}

/// One WM_CHAR unit, decoded. Only the encoding is decided here: a
/// character outside the BMP arrives as a surrogate pair across two
/// messages, so the high half is held in `pending` until a low half
/// completes it, and an orphaned half is dropped rather than passed on
/// as garbage. Whether a decoded unit is text is the app's question
/// (`handle_char` treats `\r` as newline and `\u{8}` as Backspace), so
/// no control character is filtered here.
fn decode_char(unit: u16, pending: &mut Option<u16>) -> Option<char> {
    // A held high surrogate, now completed by a low one: the pair.
    if let Some(high) = pending.take()
        && (0xDC00..=0xDFFF).contains(&unit)
    {
        let high_part = u32::from(high - 0xD800) << 10;
        let code = 0x1_0000 + high_part + u32::from(unit - 0xDC00);
        return char::from_u32(code);
    }
    match unit {
        // A high surrogate: hold it for the next unit.
        0xD800..=0xDBFF => {
            *pending = Some(unit);
            None
        }
        // A low surrogate with nothing held to join: not a character.
        0xDC00..=0xDFFF => None,
        _ => char::from_u32(u32::from(unit)),
    }
}

/// Copies the title out of the state (a pure function of it, `app::title`)
/// and sets it. Owned data; no borrow survives the call. Called once at
/// startup and from `act` after every handler.
pub(super) fn refresh_title(hwnd: HWND) {
    let title = bundle(hwnd).read(app::AppState::title);
    if let Some(title) = title {
        // SAFETY: `hwnd` is valid; the HSTRING lives for the call, which
        // cannot pump.
        let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
    }
}

/// Acts on a handler's effects, then brings the window's title back in
/// line with the state. Every arm that runs an app handler goes through
/// here (`decide`, or `with_bundle` + this), so the title (the document,
/// dirty, busy - what the taskbar and Alt+Tab show) is current after
/// every handler. The arms that do not - focus, the caret timer, size,
/// DPI, paint - change nothing the title reads. Nothing derived from the
/// bundle is alive across this: ``execute`` may pump (a MessageBox, the
/// clipboard). [PAIN] #27, #32.
fn act(hwnd: HWND, effects: Effects) {
    execute(hwnd, effects);
    refresh_title(hwnd);
}

/// Asks the app to decide, then acts: the body of a message arm whose
/// only job is to hand the app something and do what it says. The state
/// is borrowed for the decision and released before ``act`` runs (the
/// reentrancy rule). A window with no bundle yet (between
/// ``CreateWindowExW`` and its first message) is not asked, so it is
/// not acted on either.
fn decide(hwnd: HWND, ask: impl FnOnce(&mut AppState) -> Effects) {
    if let Some(effects) = bundle(hwnd).with(ask) {
        act(hwnd, effects);
    }
}

/// The only place an [`Effect`] becomes a Win32 call.
///
/// Executes the list in order, one call per effect - and nothing else.
/// The title is NOT set here: ``act`` refreshes it once, after the list,
/// from the state - a handler that changed the document need not have
/// remembered to say so.
///
/// Takes only owned data and never touches the bundle: `MessageBoxW`
/// PUMPS messages, so by the time it returns the bundle may have been
/// freed behind it (the user closed the window under the box). Nothing
/// derived from the bundle may be alive across this function ([PAIN]
/// #27, #32).
fn execute(hwnd: HWND, effects: Effects) {
    for effect in effects.into_iter() {
        execute_one(hwnd, effect);
    }
}

/// One effect -> one Win32 call.
fn execute_one(hwnd: HWND, effect: Effect) {
    match effect {
        // The title follows the state (``act``); a repaint is all this
        // effect itself means.
        Effect::Changed | Effect::CaretMoved => {
            // SAFETY: `hwnd` is valid; a null rect means the whole client.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        Effect::Report(error) => {
            // The app decided the wording (app::describe); this only shows
            // it. One button, so the answer is not interesting.
            super::message::show(hwnd, &error);
        }
        Effect::NewDocument => new_file(hwnd),
        Effect::OpenDocument => open_file(hwnd),
        Effect::SaveDocument => save_file(hwnd),
        Effect::SaveDocumentAs => save_file_as(hwnd),
        Effect::ChooseFont => choose_font(hwnd),
        Effect::Paste { clean } => paste_clipboard(hwnd, clean),
        Effect::Quit => close(hwnd),
        Effect::Capture(take) => {
            // Mouse capture, for a drag that leaves the client area: with
            // it, the window keeps receiving WM_MOUSEMOVE and the matching
            // WM_LBUTTONUP wherever the pointer is. Released when the app
            // says the drag is over; WM_CAPTURECHANGED tells the app if
            // Windows took it back first (so drag state cannot stick).
            if take {
                // SAFETY: plain Win32 call; any window of this thread may
                // take the capture. Fails harmlessly if it is not ours to take.
                let _ = unsafe { SetCapture(hwnd) };
            } else {
                // SAFETY: only the window holding the capture releases it;
                // a window without capture is a no-op.
                let _ = unsafe { ReleaseCapture() };
            }
        }
        Effect::CopyToClipboard(text) => {
            // The clipboard is shared; a failure here is not worth a dialog.
            // (The typed-errors item gives this a Report instead of `let _`.)
            // A failed copy must not be silent: the user chose Copy and
            // nothing happened. The app words it (ClipboardBusy is the
            // only failure `set_text` classifies as such).
            if let Err(e) = clipboard::set_text(hwnd, &text) {
                let incident = match clipboard::classify(&e) {
                    Some(clipboard::ClipboardError::Busy) => app::Incident::ClipboardBusy,
                    None => app::Incident::ClipboardFailed { operation: "Copy" },
                };
                let error = app::describe(&incident);
                super::message::show(hwnd, &error);
            }
        }
    }
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::{WindowBundle, decode_char, decode_copydata, mouse_px};
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::LPARAM;

    /// `a` / `b` / `c` joined with the platform separator - no escape
    /// sequences in this file at all.
    fn win(a: &str, b: &str, c: &str) -> String {
        [a, b, c].join(std::path::MAIN_SEPARATOR_STR)
    }

    /// The protocol: UTF-8, NUL-terminated, the path is what is left.
    #[test]
    fn copydata_decodes_a_terminated_path() {
        let p = win("C:", "notes", "a.txt");
        let mut bytes = p.as_bytes().to_vec();
        bytes.push(0);
        assert_eq!(decode_copydata(&bytes), Some(PathBuf::from(&p)));
        // Termination is a courtesy, not a requirement: the length is
        // authoritative and a sender may omit the NUL.
        assert_eq!(decode_copydata(p.as_bytes()), Some(PathBuf::from(&p)));
    }

    // ---- WM_CHAR: one UTF-16 unit in, at most one char out ----------------

    /// A character in the Basic Multilingual Plane is one unit: straight
    /// through, control characters included - `\r` and `\u{8}` are the
    /// app's to interpret (`handle_char`), not the encoder's.
    #[test]
    fn a_bmp_char_decodes_to_itself() {
        let mut pending = None;
        assert_eq!(decode_char(0x0061, &mut pending), Some('a'));
        assert_eq!(decode_char(0x00E9, &mut pending), Some('é'));
        assert_eq!(decode_char(0x000D, &mut pending), Some('\r'));
        assert_eq!(pending, None);
    }

    /// A character outside the BMP (an emoji, the rarer CJK ideographs)
    /// is a SURROGATE PAIR: a high unit then a low one, in two WM_CHAR
    /// messages. The first is held; the second completes it.
    #[test]
    fn a_surrogate_pair_is_joined_into_one_char() {
        let mut pending = None;
        // U+1F600 GRINNING FACE = D83D DE00
        assert_eq!(decode_char(0xD83D, &mut pending), None);
        assert_eq!(pending, Some(0xD83D));
        assert_eq!(decode_char(0xDE00, &mut pending), Some('\u{1F600}'));
        assert_eq!(pending, None);
    }

    /// A high surrogate with no low to follow is dropped, and does not
    /// swallow the character that came after it.
    #[test]
    fn an_orphan_high_surrogate_is_dropped() {
        let mut pending = Some(0xD83D);
        assert_eq!(decode_char(0x0061, &mut pending), Some('a'));
        assert_eq!(pending, None);
    }

    /// A low surrogate that arrives alone has nothing to join.
    /// A new document starts with no half of a surrogate pair parked, so
    /// "D83D, New, a" types "a" - not U+FFFD.
    #[test]
    fn a_new_document_forgets_a_parked_surrogate_half() {
        let mut b = WindowBundle::for_test();
        b.pending_surrogate = Some(0xD83D);
        b.reset_document();
        assert_eq!(b.pending_surrogate, None);
        assert_eq!(b.state.document, "");
        // And the very next unit is judged on its own.
        assert_eq!(decode_char(0x0061, &mut b.pending_surrogate), Some('a'));
    }

    /// [PAIN] #40: File > New must not inherit the previous file's BOM
    /// or line endings; a new document always starts with `Layout::NEW`.
    #[test]
    fn a_new_document_resets_file_layout() {
        let mut b = WindowBundle::for_test();
        b.file_layout = crate::win::file::Layout {
            line_endings: crate::win::file::LineEndings::Lf,
            bom: true,
        };
        b.reset_document();
        assert_eq!(b.file_layout, crate::win::file::Layout::NEW);
    }

    #[test]
    fn a_lone_low_surrogate_is_dropped() {
        let mut pending = None;
        assert_eq!(decode_char(0xDE00, &mut pending), None);
        assert_eq!(pending, None);
    }

    /// [PAIN] #34: the payload is hostile until proven otherwise.
    #[test]
    fn copydata_refuses_what_is_not_a_path() {
        assert_eq!(decode_copydata(b""), None, "empty");
        assert_eq!(decode_copydata(&[0]), None, "only a terminator");
        // An embedded NUL: Win32 would open "a" and the sender chose the rest.
        assert_eq!(decode_copydata(b"a\0b"), None, "an embedded NUL");
        assert_eq!(decode_copydata(&[0xFF, 0xFE, b'a']), None, "not UTF-8");
    }

    /// Non-ASCII survives the trip: a path the user can type is a path.
    #[test]
    fn copydata_keeps_non_ascii_paths() {
        let p =
            win("C:", "Users", "\u{00E9}l\u{00E8}ve") + std::path::MAIN_SEPARATOR_STR + "notes.txt";
        let mut bytes = p.as_bytes().to_vec();
        bytes.push(0);
        assert_eq!(decode_copydata(&bytes).as_deref(), Some(Path::new(&p)));
    }

    /// Mouse capture delivers negative 16-bit client coordinates when dragging
    /// above or left of the client area; unpacking must sign-extend them.
    #[test]
    fn mouse_px_sign_extends_negative_coordinates() {
        let pack =
            |x: i16, y: i16| LPARAM((((y as u16 as usize) << 16) | (x as u16 as usize)) as isize);
        assert_eq!(mouse_px(pack(120, 45)), (120, 45));
        assert_eq!(mouse_px(pack(-1, -20)), (-1, -20));
        assert_eq!(mouse_px(pack(-300, 15)), (-300, 15));
        assert_eq!(mouse_px(pack(0, -1)), (0, -1));
    }
}
