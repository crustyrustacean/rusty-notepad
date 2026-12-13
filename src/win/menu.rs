// src/win/menu.rs
//
// Builds the Win32 menu bar from the declarative app::MENU tree.

use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateAcceleratorTableW, CreateMenu, SetMenu, TranslateAcceleratorW, ACCEL,
    FCONTROL, FSHIFT, FVIRTKEY, HACCEL, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG,
};
use windows::core::{HSTRING, Result, w};
use windows::Win32::Foundation::HWND;

use crate::app;

pub fn install(hwnd: HWND) -> Result<()> {
    let menubar = unsafe { CreateMenu()? };
    for top in app::MENU {
        let dropdown = unsafe { CreateMenu()? };
        for item in top.items {
            match item.command {
                Some(cmd) => {
                    let label = match cmd.accel() {
                        Some(shortcut) => format!("{}	{}", item.label, shortcut_text(shortcut)),
                        None => item.label.to_string(),
                    };
                    unsafe {
                        AppendMenuW(dropdown, MF_STRING, cmd.id() as usize, &HSTRING::from(label))?;
                    }
                }
                None => unsafe {
                    AppendMenuW(dropdown, MF_SEPARATOR, 0, w!(""))?;
                },
            }
        }
        unsafe { AppendMenuW(menubar, MF_POPUP, dropdown.0 as usize, &HSTRING::from(top.label))? };
    }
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
            entries.push(ACCEL { fVirt: flags, key: key.to_ascii_uppercase() as u16, cmd: command.id() as u16 });
        }
    }
    // SAFETY: `entries` is a valid slice for the duration of the call; the
    // table copies it.
    unsafe { CreateAcceleratorTableW(&entries) }
}
