// src/win/menu.rs
//
// Builds the Win32 menu bar from the declarative app::MENU tree.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CreateAcceleratorTableW, CreateMenu, FCONTROL, FSHIFT, FVIRTKEY, HACCEL,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SetMenu, TranslateAcceleratorW,
};
use windows::core::{HSTRING, Result, w};

use crate::app;

pub fn install(hwnd: HWND) -> Result<()> {
    // SAFETY: no preconditions; returns an error on failure.
    let menubar = unsafe { CreateMenu()? };
    for top in app::MENU {
        // SAFETY: no preconditions; returns an error on failure.
        let dropdown = unsafe { CreateMenu()? };
        for item in top.items {
            match item.command {
                Some(cmd) => {
                    let label = match cmd.accel() {
                        Some(shortcut) => format!("{}	{}", item.label, shortcut_text(shortcut)),
                        None => item.label.to_string(),
                    };
                    // SAFETY: `dropdown` is a live menu from CreateMenu;
                    // `label` is a valid HSTRING for the duration of the call.
                    unsafe {
                        AppendMenuW(
                            dropdown,
                            MF_STRING,
                            cmd.id() as usize,
                            &HSTRING::from(label),
                        )?;
                    }
                }
                None => {
                    // SAFETY: `dropdown` is a live menu; a separator takes
                    // no text, and w!("") is a valid empty HSTRING.
                    unsafe { AppendMenuW(dropdown, MF_SEPARATOR, 0, w!(""))? };
                }
            }
        }
        // With MF_POPUP the third argument is the submenu's HMENU, passed
        // as an integer (the C idiom). HMENU has no Drop in this crate (its
        // Free impl only runs inside Owned<T>), so `dropdown` going out of
        // scope does not destroy it: the bar owns the subtree from here.
        // SAFETY: `menubar` and `dropdown` are live menus; `top.label` is
        // a valid HSTRING for the duration of the call.
        unsafe {
            AppendMenuW(
                menubar,
                MF_POPUP,
                dropdown.0 as usize,
                &HSTRING::from(top.label),
            )?
        };
    }
    // SAFETY: `hwnd` is a valid window (its WM_NCCREATE has run); the
    // window takes ownership of `menubar` and destroys it with itself.
    unsafe { SetMenu(hwnd, Some(menubar))? };
    Ok(())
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

/// Translates keyboard shortcuts into WM_COMMAND messages. Returns true
/// when it did, in which case the message is fully handled.
pub fn translate(hwnd: HWND, table: HACCEL, msg: *const MSG) -> bool {
    // SAFETY: `table` is a live accelerator table; `msg` is a valid MSG.
    (unsafe { TranslateAcceleratorW(hwnd, table, msg) }) != 0
}

/// One accelerator per command that has a shortcut.
pub fn build() -> Result<HACCEL> {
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
    // SAFETY: `entries` is a valid slice for the duration of the call; the
    // table copies it.
    unsafe { CreateAcceleratorTableW(&entries) }
}
