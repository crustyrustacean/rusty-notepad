// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/win/menu.rs
//
// SUB-SYSTEM: the menu. Builds the Win32 menu bar and accelerator table
// from the declarative app::MENU tree (so labels, ids and shortcuts cannot
// drift), and OWNS both handles.
//
// Public API, in full:
//
//   Menu::build  - the bar and the table, from app::MENU; fails whole
//   Menu::attach - set the bar on the window (does NOT transfer ownership)
//   Menu::accel  - the table, for the pump's TranslateAcceleratorW
//   set_checked  - sync a toggleable menu item's checkmark with state
//   translate    - one message through the table; true if it was a shortcut

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CheckMenuItem, CreateAcceleratorTableW, CreateMenu,
    DestroyAcceleratorTable, DestroyMenu, FCONTROL, FSHIFT, FVIRTKEY, GetMenu, HACCEL, HMENU,
    MF_BYCOMMAND, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SetMenu,
    TranslateAcceleratorW,
};
use windows::core::{HSTRING, Result, w};

use crate::app;

/// A built menu bar and its accelerator table. Lives in the bundle, so
/// both are freed at WM_NCDESTROY - after the window, which is the order
/// Win32 requires (the window reads the bar until it is destroyed).
pub struct Menu {
    bar: AutoMenu,
    accel: AutoAccel,
}

/// An owned HMENU. DestroyMenu frees the whole tree on drop, once.
struct AutoMenu(HMENU);

/// An owned HACCEL. DestroyAcceleratorTable runs on drop, once.
struct AutoAccel(HACCEL);

impl Drop for AutoMenu {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMenu / CreateMenu in `build`;
        // DestroyMenu on an already-destroyed menu is a harmless no-op.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

impl Drop for AutoAccel {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateAcceleratorTableW in `build`.
        let _ = unsafe { DestroyAcceleratorTable(self.0) };
    }
}

impl Menu {
    /// Builds the bar and the table. A failure part-way leaks nothing:
    /// every handle created so far is already inside an owner whose Drop
    /// runs as `?` unwinds.
    pub fn build() -> Result<Self> {
        // SAFETY: every call is a plain Win32 call; every handle is either
        // stored in an owner below or destroyed on the error path by `?`.
        let bar = AutoMenu(unsafe { CreateMenu()? });
        for top in app::MENU {
            // SAFETY: no preconditions; the handle is owned on return.
            let dropdown = AutoMenu(unsafe { CreateMenu()? });
            for item in top.items {
                match item.command {
                    Some(cmd) => {
                        let label = match cmd.accel() {
                            Some(shortcut) => {
                                format!("{}\t{}", item.label, shortcut_text(shortcut))
                            }
                            None => item.label.to_string(),
                        };
                        // SAFETY: `dropdown` is a live menu; `label` is a
                        // valid HSTRING for the duration of the call.
                        unsafe {
                            AppendMenuW(
                                dropdown.0,
                                MF_STRING,
                                cmd.id() as usize,
                                &HSTRING::from(label),
                            )?;
                        }
                    }
                    None => {
                        // SAFETY: `dropdown` is a live menu; a separator
                        // takes no text, and w!("") is a valid empty HSTRING.
                        unsafe { AppendMenuW(dropdown.0, MF_SEPARATOR, 0, w!(""))? };
                    }
                }
            }
            // With MF_POPUP the third argument is the submenu's HMENU, as
            // an integer (the C idiom). [PAIN] #18: the handle rides in the
            // usize slot; the label is the last argument.
            // SAFETY: `bar` and `dropdown` are live menus; `top.label` is
            // a valid HSTRING for the duration of the call.
            unsafe {
                AppendMenuW(
                    bar.0,
                    MF_POPUP,
                    dropdown.0.0 as usize,
                    &HSTRING::from(top.label),
                )?;
            }
            // Ownership transferred: the bar now owns the popup. Forget
            // the local owner or Drop would destroy the bar's subtree.
            std::mem::forget(dropdown);
        }

        // One accelerator per command that has a shortcut.
        let mut entries: Vec<ACCEL> = Vec::new();
        for command in app::Command::ALL {
            if let Some((key, ctrl, shift)) = command.accel() {
                let mut flags = FVIRTKEY;
                if ctrl {
                    flags |= FCONTROL;
                }
                if shift {
                    flags |= FSHIFT;
                }
                entries.push(ACCEL {
                    fVirt: flags,
                    key: key.to_ascii_uppercase() as u16,
                    cmd: command.id() as u16,
                });
            }
        }
        // SAFETY: `entries` is a valid slice for the duration of the call;
        // the table copies it.
        let accel = AutoAccel(unsafe { CreateAcceleratorTableW(&entries)? });
        Ok(Self { bar, accel })
    }

    /// Puts the bar on the window. The window does not own the HMENU:
    /// `Menu` does, and outlives the window (it lives in the bundle).
    pub fn attach(&self, hwnd: HWND) -> Result<()> {
        // SAFETY: `hwnd` is valid (its WM_NCCREATE has run); the bar
        // handle is live.
        unsafe { SetMenu(hwnd, Some(self.bar.0)) }
    }

    /// The table for `TranslateAcceleratorW` in the message pump.
    pub fn accel(&self) -> HACCEL {
        self.accel.0
    }
}

/// Sets or clears the checkmark on a toggleable menu item.
pub fn set_checked(hwnd: HWND, command: app::Command, checked: bool) {
    // SAFETY: plain Win32 query on a valid window.
    let bar = unsafe { GetMenu(hwnd) };
    if bar.is_invalid() {
        return;
    }
    let flags = MF_BYCOMMAND | if checked { MF_CHECKED } else { MF_UNCHECKED };
    // SAFETY: `bar` is a live HMENU attached to `hwnd`.
    unsafe {
        let _ = CheckMenuItem(bar, command.id(), flags.0);
    }
}

/// Translates keyboard shortcuts into WM_COMMAND messages. Returns true
/// when it did, in which case the message is fully handled.
pub fn translate(hwnd: HWND, table: HACCEL, msg: *const MSG) -> bool {
    // SAFETY: `table` is a live accelerator table; `msg` is a valid MSG.
    (unsafe { TranslateAcceleratorW(hwnd, table, msg) }) != 0
}

/// "Ctrl+C", "Ctrl+Shift+V", as shown after a tab in the menu label.
fn shortcut_text((key, ctrl, shift): (char, bool, bool)) -> String {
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

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::CopyAcceleratorTableW;

    /// The hint is the floor's format: modifiers in a fixed order, the
    /// key upper-cased, joined with "+". The app owns the words, this owns
    /// the shape.
    #[test]
    fn shortcut_text_is_modifiers_then_uppercase_key() {
        assert_eq!(shortcut_text(('c', true, false)), "Ctrl+C");
        assert_eq!(shortcut_text(('v', true, true)), "Ctrl+Shift+V");
        assert_eq!(shortcut_text(('f', false, true)), "Shift+F");
        assert_eq!(shortcut_text(('x', false, false)), "X");
    }

    /// The table, read back with CopyAcceleratorTableW and checked
    /// ENTRY BY ENTRY: every command with a shortcut is in it exactly
    /// once, under that command's own id, with the key and modifiers
    /// `accel()` says. The table and the menu are built from the same
    /// data, so they cannot drift - and this is the test that proves it,
    /// rather than counting entries (which passes with every entry
    /// wrong).
    #[test]
    fn every_shortcut_is_in_the_table_under_its_own_id() {
        let menu = Menu::build().unwrap();
        let table = read_back(menu.accel());
        for command in app::Command::ALL {
            let key = command.accel();
            let mine: Vec<&ACCEL> = table
                .iter()
                .filter(|a| a.cmd == command.id() as u16)
                .collect();
            match key {
                Some((key, ctrl, shift)) => {
                    assert_eq!(
                        mine.len(),
                        1,
                        "{command:?} should be in the table exactly once; found {}",
                        mine.len()
                    );
                    let a = mine[0];
                    assert_eq!(a.key, key.to_ascii_uppercase() as u16, "{command:?} key");
                    assert!(a.fVirt.contains(FVIRTKEY), "{command:?} FVIRTKEY");
                    assert_eq!(a.fVirt.contains(FCONTROL), ctrl, "{command:?} Ctrl");
                    assert_eq!(a.fVirt.contains(FSHIFT), shift, "{command:?} Shift");
                }
                None => assert!(
                    mine.is_empty(),
                    "{command:?} has no shortcut but is in the table: {:?}",
                    mine
                ),
            }
        }
        // And nothing is in the table that is not a command's shortcut.
        assert_eq!(
            table.len(),
            app::Command::ALL
                .iter()
                .filter(|c| c.accel().is_some())
                .count(),
            "the table holds an entry that belongs to no command"
        );
    }

    /// The accelerator table as Win32 built it, read back.
    fn read_back(table: HACCEL) -> Vec<ACCEL> {
        // First call with no buffer: returns the entry count.
        // SAFETY: `table` is a live accelerator table from `Menu::build`;
        // a null buffer is the documented way to ask for the count.
        let n = unsafe { CopyAcceleratorTableW(table, None) };
        assert!(n > 0, "the table is empty");
        let mut entries: Vec<ACCEL> = vec![ACCEL::default(); n as usize];
        // SAFETY: `entries` is sized to the count Win32 just reported, and
        // lives for the call; the call writes at most that many.
        let copied = unsafe { CopyAcceleratorTableW(table, Some(&mut entries)) };
        assert_eq!(copied, n, "the table changed size between the two calls");
        entries
    }
}
