// ============================================================================
// rusty-notepad -- src/win/menu.rs -- menus from app::MENU data.
// ============================================================================
//
// Walks the declarative menu tree in crate::app and builds the real Win32
// menu bar with CreateMenu/AppendMenuW. The app knows WHAT the menu says;
// this module knows HOW it becomes Win32.

use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, SetMenu, MF_POPUP, MF_SEPARATOR, MF_STRING,
};
use windows::core::{HSTRING, Result, w};

use crate::app;

pub fn install(hwnd: windows::Win32::Foundation::HWND) -> Result<()> {
    let menubar = unsafe { CreateMenu()? };
    for top in app::MENU {
        let dropdown = unsafe { CreateMenu()? };
        for item in top.items {
            match item.command {
                Some(cmd) => unsafe {
                    AppendMenuW(
                        dropdown,
                        MF_STRING,
                        cmd.id() as usize,
                        &HSTRING::from(item.label),
                    )?;
                },
                None => unsafe {
                    AppendMenuW(dropdown, MF_SEPARATOR, 0, w!(""))?;
                },
            }
        }
        unsafe {
            AppendMenuW(menubar, MF_POPUP, dropdown.0 as usize, &HSTRING::from(top.label))?;
        }
    }
    unsafe { SetMenu(hwnd, Some(menubar))? };
    Ok(())
}
