// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/win/clipboard.rs
//
// SUB-SYSTEM: the clipboard. The only code that opens the Windows
// clipboard. Text in, text out. The app layer decides what to copy and
// what to do with what was pasted; this module only moves it.
//
// Public API, in full:
//
//   set_text    - put text on the clipboard (CF_UNICODETEXT only)
//   get_text    - read it back; None when the clipboard is EMPTY (which is
//                 not the same as busy - that is an Err)
//   classify    - a Win32 error -> the ClipboardError the app can name

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{Error, HRESULT, Result};

/// We could not take the clipboard after retrying.
const E_CLIPBOARD_BUSY: HRESULT = HRESULT(0x800700AA_u32 as i32);
/// GlobalLock failed on a block we just allocated.
const E_OUTOFMEMORY: HRESULT = HRESULT(0x8007000A_u32 as i32);

/// Closes the clipboard when dropped, however the scope ends.
struct ClipboardOpen;

/// Opens the clipboard, retrying while another process holds it.
fn open(hwnd: HWND) -> Option<ClipboardOpen> {
    for attempt in 0..10 {
        // SAFETY: plain Win32 calls with checked arguments.
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return Some(ClipboardOpen);
        }
        std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
    }
    None
}

impl Drop for ClipboardOpen {
    fn drop(&mut self) {
        // SAFETY: an open clipboard is held for this guard's lifetime.
        unsafe { CloseClipboard() }.ok();
    }
}

/// Puts `text` on the clipboard. Only the plain-text format is offered.
pub fn set_text(hwnd: HWND, text: &str) -> Result<()> {
    let _open = open(hwnd).ok_or(Error::from(E_CLIPBOARD_BUSY))?;
    // Drop whatever formats were there before: only plain text is offered.
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() }?;

    // UTF-16 with a terminating NUL, as CF_UNICODETEXT requires.
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let bytes = wide.len() * 2;
    // SAFETY: the size is computed from `wide`.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }?;
    // SAFETY: `memory` is a fresh GlobalAlloc block of `bytes` bytes.
    // SAFETY: `memory` was just allocated with `bytes` bytes.
    unsafe {
        let dst = GlobalLock(memory);
        if dst.is_null() {
            // SAFETY: `memory` was allocated and is not on the clipboard.
            let _ = GlobalFree(Some(memory));
            return Err(Error::from(E_OUTOFMEMORY));
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst as *mut u16, wide.len());
        let _ = GlobalUnlock(memory);
    }
    // The system takes ownership of the memory on success.
    // SAFETY: `memory` is a locked-then-unlocked movable block with the right size.
    if let Err(e) = unsafe { SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))) } {
        // SAFETY: the system did not take it, so it is still ours to free.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return Err(e);
    }
    Result::Ok(())
}

/// Reads the clipboard's plain text.
///
/// `Ok(None)` means the clipboard is open and holds no text - nothing to
/// paste, which is not an error. `Err` means the clipboard could not be
/// opened at all: another process is holding it, and `classify` says so in
/// plain terms so the app never sees an HRESULT.
pub fn get_text(hwnd: HWND) -> Result<Option<String>> {
    let Some(_open) = open(hwnd) else {
        return Err(Error::from(E_CLIPBOARD_BUSY));
    };
    // SAFETY: plain Win32 call; the clipboard is open.
    // Returns Ok when the format is available, Err when it is not.
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_err() {
        return Ok(None);
    }
    // SAFETY: plain Win32 call; the clipboard is open.
    let Some(handle) = (unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }).ok() else {
        return Ok(None);
    };
    // The handle is valid only while the clipboard is open, so the text
    // is copied out before `_open` drops.
    // SAFETY: `handle` is a clipboard-owned block of at least GlobalSize
    // bytes; it is unlocked before the clipboard closes.
    unsafe {
        let src = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if src.is_null() {
            return Ok(None);
        }
        let units = wide_units_until_nul(src, GlobalSize(HGLOBAL(handle.0)) / 2);
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(src, units));
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        Ok(Some(text))
    }
}

/// Classifies a clipboard failure in plain terms. `None` for a failure
/// that is not "busy" - the caller reports it generically rather than
/// telling the user to retry something that will not help.
pub fn classify(e: &Error) -> Option<ClipboardError> {
    (e.code() == E_CLIPBOARD_BUSY).then_some(ClipboardError::Busy)
}

/// Number of UTF-16 code units before the first NUL, at most `max`.
fn wide_units_until_nul(src: *const u16, max: usize) -> usize {
    // SAFETY: caller guarantees `src` points to at least `max` units.
    let slice = unsafe { std::slice::from_raw_parts(src, max) };
    slice.iter().position(|&u| u == 0).unwrap_or(max)
}

// ---------------------------------------------------------------------------
// Why a read failed, in plain terms. The airlock maps this to an
// app::Incident; no HRESULT crosses into the app.
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardError {
    /// Another process holds the clipboard and did not give it up during
    /// the retries. Nothing can be read or written until it does.
    Busy,
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::E_FAIL;

    /// The error a busy clipboard produces, as the airlock should classify
    /// it: E_CLIPBOARD_BUSY and nothing else.
    #[test]
    fn busy_is_the_only_error_the_reader_produces() {
        let e = Error::from(E_CLIPBOARD_BUSY);
        assert_eq!(classify(&e), Some(ClipboardError::Busy));
        // A generic failure is not "busy" - it is not something the user
        // can retry, so it must not be reported as such.
        assert_eq!(classify(&Error::from(E_FAIL)), None);
    }

    /// `wide_units_until_nul` stops at the first NUL and never runs past
    /// `max`: a clipboard block is exactly as long as GlobalSize says.
    #[test]
    fn wide_units_stops_at_nul_and_at_max() {
        let with_nul = [0x61u16, 0x62, 0, 0x63];
        assert_eq!(wide_units_until_nul(with_nul.as_ptr(), 4), 2);
        let no_nul = [0x61u16, 0x62, 0x63];
        assert_eq!(wide_units_until_nul(no_nul.as_ptr(), 3), 3);
    }

    /// The round trip the smoke test exercises end to end: what goes in
    /// as UTF-8 comes back out as UTF-8, including a surrogate pair.
    #[test]
    fn utf16_round_trips_through_the_block() {
        let text = "curly \u{201C}quotes\u{201D} and \u{1F600}";
        let wide: Vec<u16> = text.encode_utf16().collect();
        let back = String::from_utf16_lossy(&wide);
        assert_eq!(back, text);
    }
}
