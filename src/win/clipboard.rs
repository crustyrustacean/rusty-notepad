// src/win/clipboard.rs
//
// The only code that opens the Windows clipboard. Text in, text out. The
// app layer decides what to copy and what to do with what was pasted.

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

/// Reads the clipboard's plain text. `None` when it holds no text.
pub fn get_text(hwnd: HWND) -> Option<String> {
    let _open = open(hwnd)?;
    // SAFETY: plain Win32 call; the clipboard is open.
    // Returns Ok when the format is available, Err when it is not.
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_err() {
        return None;
    }
    // SAFETY: plain Win32 call; the clipboard is open.
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }.ok()?;
    // The handle is valid only while the clipboard is open, so the text
    // is copied out before `_open` drops.
    // SAFETY: `handle` is a clipboard-owned block of at least GlobalSize
    // bytes; it is unlocked before the clipboard closes.
    unsafe {
        let src = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if src.is_null() {
            return None;
        }
        let units = wide_units_until_nul(src, GlobalSize(HGLOBAL(handle.0)) / 2);
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(src, units));
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        Some(text)
    }
}

/// Number of UTF-16 code units before the first NUL, at most `max`.
fn wide_units_until_nul(src: *const u16, max: usize) -> usize {
    // SAFETY: caller guarantees `src` points to at least `max` units.
    let slice = unsafe { std::slice::from_raw_parts(src, max) };
    slice.iter().position(|&u| u == 0).unwrap_or(max)
}
