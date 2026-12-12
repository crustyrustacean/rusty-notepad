// ============================================================================
// rusty-notepad -- src/win/wrappers.rs -- RAII types over floor handles.
// ============================================================================
//
// Wrapper layer: owning types that uphold invariants the raw floor violates
// (GDI convention: NULL on failure, objects leak without DeleteObject).

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH};
use windows::core::{Error, Result};

pub struct AutoBrush(HBRUSH);

impl AutoBrush {
    pub fn handle(&self) -> HBRUSH {
        self.0
    }

    pub fn solid(color: COLORREF) -> Result<Self> {
        // GDI convention: NULL on failure, not an Err. Surface it anyway.
        let brush = unsafe { CreateSolidBrush(color) };
        if brush.0.is_null() {
            return Err(Error::empty());
        }
        Ok(Self(brush))
    }
}

impl Drop for AutoBrush {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}
