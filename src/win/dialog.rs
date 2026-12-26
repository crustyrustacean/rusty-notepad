// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/win/dialog.rs
//
// SUB-SYSTEM: the file dialogs. The floor's half of "which file?": the
// common dialogs' Open and Save boxes, returning a path as plain data.
//
// Public API, in full:
//
//   Which            Open or Save
//   choose(hwnd, which, current) -> Option<PathBuf>
//                    None when the user cancels; the dialog's own errors
//                    are logged and treated as a cancel
//   encode_filters  pure: the app's FILE_FILTERS as the buffer Win32 wants
//
// [PAIN] #19: the filter is ONE string with a double null terminator -
// "Text\0*.txt\0All files\0*.*\0\0" - pairs of (description, pattern). A
// single-null-terminated string silently truncates the list; `w!` cannot
// express the embedded nulls, so the buffer is built by walking the app's
// FILE_FILTERS (`encode_filters`) - the floor never names a file type. And
// `lStructSize` must be exactly size_of::<OPENFILENAMEW>(): the dialog
// versions by it, and a wrong size fails with no visible symptom.
//
// [PAIN] #20: the dialog is MODAL and pumps messages, so WndProc re-enters
// while it is up - the most concrete case of [PAIN] #3. No borrow of the
// bundle may be live across `choose`; the caller (airlock.rs) snapshots
// what it needs as owned data first. Everything here is owned or copied.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    DEFAULT_CHARSET, GetDC, GetDeviceCaps, LF_FACESIZE, LOGFONTW, LOGPIXELSY, ReleaseDC,
};
use windows::Win32::UI::Controls::Dialogs::{
    CF_INITTOLOGFONTSTRUCT, CF_NOVERTFONTS, CF_SCREENFONTS, CHOOSEFONTW, ChooseFontW,
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::app;

/// Which common dialog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// Open an existing file.
    Open,
    /// Save, prompting before an overwrite.
    Save,
}

/// The file buffer the dialog writes into. Wide characters; generous,
/// because the dialog fails outright if the path does not fit.
const MAX_PATH_UNITS: usize = 32 * 1024;

/// The dialog's filter list as the buffer Win32 wants ([PAIN] #19):
/// each (label, pattern) pair NUL-terminated, then one more NUL to end
/// the list. Built by walking the app's data; nothing here names a file
/// type.
fn encode_filters(filters: &[app::FileFilter]) -> Vec<u16> {
    let mut out = Vec::new();
    for f in filters {
        out.extend(f.label.encode_utf16());
        out.push(0);
        out.extend(f.pattern.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

/// Shows the dialog. `current` pre-fills the file box (Save) and sets the
/// starting directory; `None` starts wherever the user last was.
pub(super) fn choose(
    hwnd: HWND,
    which: Which,
    current: Option<&std::path::Path>,
) -> Option<PathBuf> {
    // The filter list and the default extension: the app's data ([PAIN]
    // #19 for the encoding). Both are owned here, so they outlive the
    // pointers the dialog borrows.
    let filter = encode_filters(app::FILE_FILTERS);
    let def_ext = HSTRING::from(app::DEFAULT_EXT);

    // The file box: pre-filled with the current name, if any.
    let mut file = vec![0u16; MAX_PATH_UNITS];
    if let Some(name) = current.and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
    }

    let mut ofn = OPENFILENAMEW {
        // [PAIN] #19: the dialog versions by this size.
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR::from_raw(filter.as_ptr()),
        lpstrFile: PWSTR::from_raw(file.as_mut_ptr()),
        nMaxFile: MAX_PATH_UNITS as u32,
        // The default extension when the user types a bare name on Save.
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: match which {
            Which::Open => OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            Which::Save => OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        },
        ..Default::default()
    };

    // SAFETY: `ofn` is fully initialized, sized correctly, and every
    // pointer in it outlives the call. The dialog pumps messages
    // ([PAIN] #20); nothing is borrowed across it.
    let ok = unsafe {
        match which {
            Which::Open => GetOpenFileNameW(&mut ofn),
            Which::Save => GetSaveFileNameW(&mut ofn),
        }
    };
    if !ok.as_bool() {
        // FALSE is both "cancelled" and "failed". Tell them apart, so a
        // broken dialog is not mistaken for a change of mind.
        // SAFETY: plain query, no arguments.
        let err = unsafe { windows::Win32::UI::Controls::Dialogs::CommDlgExtendedError() };
        if err.0 != 0 {
            eprintln!("file dialog failed: CommDlgExtendedError = {:#x}", err.0);
        }
        return None;
    }

    // The dialog wrote a null-terminated path into `file`.
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

/// Converts an OS-blind `FontSpec` into a Win32 `LOGFONTW` at `dpi`
/// (`LOGPIXELSY`), leaving room for the trailing NUL in `lfFaceName`.
fn to_logfont(spec: &app::FontSpec, dpi: u32) -> LOGFONTW {
    let mut lf = LOGFONTW {
        lfHeight: spec.lf_height(dpi),
        lfWeight: i32::from(spec.weight),
        lfItalic: u8::from(spec.italic),
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    // Reserve the final slot for the NUL terminator.
    let max_units = (LF_FACESIZE as usize).saturating_sub(1);
    for (slot, unit) in lf
        .lfFaceName
        .iter_mut()
        .take(max_units)
        .zip(spec.family.encode_utf16())
    {
        *slot = unit;
    }
    lf
}

/// Extracts an OS-blind `FontSpec` from `ChooseFontW`'s output (`LOGFONTW`
/// and `CHOOSEFONTW::iPointSize`, which is always in tenths of a point).
fn from_logfont(lf: &LOGFONTW, point_size_tenths: i32) -> app::FontSpec {
    let len = lf
        .lfFaceName
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(lf.lfFaceName.len());
    let family = String::from_utf16_lossy(&lf.lfFaceName[..len]);
    let size_tenths = if point_size_tenths > 0 {
        u16::try_from(point_size_tenths).unwrap_or(u16::MAX)
    } else {
        app::DEFAULT_FONT_TENTHS_PT
    };
    let weight = u16::try_from(lf.lfWeight.max(0)).unwrap_or(app::DEFAULT_FONT_WEIGHT);
    app::FontSpec::new(family, size_tenths, weight, lf.lfItalic != 0)
}

/// Shows the native Win32 Font dialog (`ChooseFontW`) pre-filled with
/// `current`. Returns `None` on Cancel (or dialog failure, logged).
/// Modal: pumps messages ([PAIN] #20), so nothing from the bundle may be
/// borrowed across this call.
pub(super) fn choose_font(hwnd: HWND, current: &app::FontSpec) -> Option<app::FontSpec> {
    // `ChooseFontW` converts `lfHeight` to point size using the screen DC's
    // `LOGPIXELSY`. Query it so the pre-filled point size matches at any DPI.
    // SAFETY: `GetDC(None)` returns the screen DC; released immediately after.
    let dpi = unsafe {
        let hdc = GetDC(None);
        if hdc.is_invalid() {
            96
        } else {
            let y = GetDeviceCaps(Some(hdc), LOGPIXELSY);
            let _ = ReleaseDC(None, hdc);
            if y > 0 { y as u32 } else { 96 }
        }
    };

    let mut lf = to_logfont(current, dpi);
    let mut cf = CHOOSEFONTW {
        lStructSize: std::mem::size_of::<CHOOSEFONTW>() as u32,
        hwndOwner: hwnd,
        lpLogFont: &mut lf,
        Flags: CF_INITTOLOGFONTSTRUCT | CF_SCREENFONTS | CF_NOVERTFONTS,
        ..Default::default()
    };

    // SAFETY: `cf` is sized with `size_of::<CHOOSEFONTW>()` and `lf` outlives
    // the call. Modal dialog pumps messages ([PAIN] #20).
    let ok = unsafe { ChooseFontW(&mut cf) };
    if !ok.as_bool() {
        // SAFETY: plain query, no arguments.
        let err = unsafe { windows::Win32::UI::Controls::Dialogs::CommDlgExtendedError() };
        if err.0 != 0 {
            eprintln!("font dialog failed: CommDlgExtendedError = {:#x}", err.0);
        }
        return None;
    }
    Some(from_logfont(&lf, cf.iPointSize))
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::encode_filters;
    use crate::app::{FILE_FILTERS, FileFilter};

    /// The unit of the encoding: a label, a pattern, each NUL-terminated,
    /// then the list's own terminating NUL.
    #[test]
    fn one_filter_is_two_terminated_strings_and_the_end() {
        let got = encode_filters(&[FileFilter {
            label: "Text",
            pattern: "*.txt",
        }]);
        let want: Vec<u16> = "Text\0*.txt\0\0".encode_utf16().collect();
        assert_eq!(got, want);
    }

    /// Two filters: the pairs are walked in order, and the list ends
    /// with a double NUL - the last pattern's, then the list's own. The
    /// mistake this guards is a single terminator where the list needs
    /// two, which silently truncates the "Save as type" list
    /// ([PAIN] #19).
    #[test]
    fn two_filters_are_walked_in_order() {
        let got = encode_filters(&[
            FileFilter {
                label: "Text files",
                pattern: "*.txt",
            },
            FileFilter {
                label: "All files",
                pattern: "*.*",
            },
        ]);
        let want: Vec<u16> = "Text files\0*.txt\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(got, want);
    }

    /// The list is always terminated, even when it is empty. Unreachable
    /// from notepad, honest anyway.
    #[test]
    fn no_filters_is_just_the_terminator() {
        assert_eq!(encode_filters(&[]), vec![0]);
    }

    /// The app's data, through the floor's encoder, is exactly the buffer
    /// the dialog is documented to take. A change to FILE_FILTERS that is
    /// not deliberate fails here.
    #[test]
    fn notepads_filters_encode_to_the_documented_string() {
        let got = encode_filters(FILE_FILTERS);
        let want: Vec<u16> = "Text files\0*.txt\0All files\0*.*\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn font_spec_round_trips_through_logfont() {
        let spec = crate::app::FontSpec::new("Cascadia Mono", 140, 700, true);
        let lf = super::to_logfont(&spec, 96);
        assert_eq!(lf.lfHeight, -19); // -(14.0 * 96 / 72).round()
        assert_eq!(lf.lfWeight, 700);
        assert_eq!(lf.lfItalic, 1);
        let back = super::from_logfont(&lf, 140);
        assert_eq!(back, spec);
    }

    #[test]
    fn long_font_family_truncates_with_nul() {
        let long = "A".repeat(64);
        let spec = crate::app::FontSpec::new(long, 120, 400, false);
        let lf = super::to_logfont(&spec, 96);
        assert_eq!(lf.lfFaceName[lf.lfFaceName.len() - 1], 0);
        let back = super::from_logfont(&lf, 120);
        assert_eq!(back.family.len(), lf.lfFaceName.len() - 1);
    }
}
