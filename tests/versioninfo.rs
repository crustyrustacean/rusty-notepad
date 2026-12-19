// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! The license, read back off the binary. `build.rs` writes a
//! VERSIONINFO resource; Explorer's Properties > Details is what a user
//! sees of it, and `LegalCopyright` is the one line that says who owns
//! the file and under what terms. This reads the embedded resource the
//! way Explorer does - `GetFileVersionInfoW` + `VerQueryValueW` - so the
//! claim "the exe carries the license" is made against the exe, not
//! against the string in `build.rs`.
//!
//! It runs under plain `cargo test`: the build step has already
//! embedded the resource into `target/debug/rusty-notepad.exe` by the
//! time tests run. No window, no desktop.
#![cfg(windows)]

use windows::core::PCWSTR;
// Filed under Storage::FileSystem, not System::Diagnostics::Debug as the
// SDK header (winver.h) would suggest - the crate's module paths are
// the header groups, the same surprise as [PAIN] #53.
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

/// The exe under test: `CARGO_BIN_EXE_<name>` is set by cargo for
/// integration tests, and points at the debug build.
fn exe() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_rusty-notepad"))
}

/// A string from the VERSIONINFO's StringFileInfo block, by name - what
/// `VerQueryValueW(L"\StringFileInfo\040904b0\LegalCopyright")` returns.
/// `040904b0` is the one translation `build.rs` writes: US English,
/// Unicode.
fn version_string(exe: &std::path::Path, key: &str) -> Option<String> {
    let path: Vec<u16> = exe.to_string_lossy().encode_utf16().chain([0]).collect();
    // SAFETY: reads the version resource off a file path; no
    // precondition beyond the path being NUL-terminated, which it is.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u16; size.div_ceil(2) as usize];
    // SAFETY: `data` is sized from the size call just above; the
    // function writes at most that many bytes into it.
    unsafe { GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .ok()?;
    // Raw string: the backslashes are the sub-block path, not escapes
    // ([PAIN] #58, the same family). The NUL is appended in UTF-16.
    let sub: Vec<u16> = format!(r"\StringFileInfo\040904b0\{key}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut ptr = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is what GetFileVersionInfoW filled; VerQueryValueW
    // hands back a pointer INTO it, which `data` keeps alive below.
    unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub.as_ptr()),
            &mut ptr,
            &mut len,
        )
        .ok()
        .ok()?;
    }
    if ptr.is_null() {
        return None;
    }
    // SAFETY: on success VerQueryValueW has set `ptr` into `data` and
    // `len` to the string's length in UTF-16 units, NUL included.
    let wide = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize) };
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    Some(String::from_utf16_lossy(&wide[..end]))
}

/// The path the tests get exists - so a None below is the resource's
/// fault and not the file's.
#[test]
fn the_exe_exists() {
    assert!(exe().exists(), "{} is missing", exe().display());
}

#[test]
fn the_binary_carries_its_copyright() {
    let Some(copyright) = version_string(&exe(), "LegalCopyright") else {
        panic!("the exe has a VERSIONINFO, but no LegalCopyright string")
    };
    assert!(
        copyright.contains("Mozilla Public License"),
        "LegalCopyright does not name the license: {copyright:?}"
    );
    assert!(
        copyright.contains("2026"),
        "LegalCopyright does not name the year: {copyright:?}"
    );
    assert!(
        copyright.contains("Jeff Mitchell"),
        "LegalCopyright does not name the holder: {copyright:?}"
    );
}

#[test]
fn the_binary_carries_its_version() {
    let Some(v) = version_string(&exe(), "FileVersion") else {
        panic!("the exe has a VERSIONINFO, but no FileVersion string")
    };
    assert_eq!(
        v,
        format!("{}.0", env!("CARGO_PKG_VERSION")),
        "FileVersion should be the package version with a .0 build part"
    );
}
