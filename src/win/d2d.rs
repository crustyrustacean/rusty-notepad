// src/win/d2d.rs
//
// Direct2D/DirectWrite renderer. Factories and the text format live for the
// window's lifetime; the render target (and its brushes) are rebuilt when
// the GPU device is lost. Coordinates are DIPs: WM_SIZE gives physical
// pixels, so paint() converts once via the target's DPI.

use windows::core::{HRESULT, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
// Not exported by the crate's feature graph; well-known value.
const D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899000C_u32 as _);
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_MEASURING_MODE_NATURAL,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

pub const FONT_FAMILY: &str = "Consolas";
pub const FONT_SIZE: f32 = 16.0;

pub struct D2dRenderer {
    factory: ID2D1Factory,
    // For IDWriteTextLayout (hit-testing) in the caret work.
    #[allow(dead_code)]
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    target: Option<Target>,
}

// Brushes are created from the target and die with it.
struct Target {
    rt: ID2D1HwndRenderTarget,
    ink: ID2D1SolidColorBrush,
}

impl D2dRenderer {
    pub fn new() -> Result<Self> {
        // SAFETY: COM factory creation; single-threaded UI.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        // Empty locale = user default.
        let text_format = unsafe {
            dwrite.CreateTextFormat(
                &windows::core::HSTRING::from(FONT_FAMILY),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                FONT_SIZE,
                &windows::core::HSTRING::from(""),
            )?
        };

        Ok(Self { factory, dwrite, text_format, target: None })
    }

    pub fn resize(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        if width_px <= 0 || height_px <= 0 {
            return Ok(()); // minimized
        }
        match &self.target {
            Some(t) => {
                // SAFETY: pixel size straight from WM_SIZE.
                unsafe {
                    t.rt.Resize(&D2D_SIZE_U { width: width_px as u32, height: height_px as u32 })?
                };
                Ok(())
            }
            None => self.create_target(hwnd, width_px, height_px),
        }
    }

    fn recreate(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        self.target = None;
        self.create_target(hwnd, width_px, height_px)
    }

    fn create_target(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        // dpiX/dpiY = 0.0 adopts the system DPI; DIP<->pixel mapping is then
        // handled by the target.
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE, // opaque window
            },
            dpiX: 0.0,
            dpiY: 0.0,
            usage: Default::default(),
            minLevel: Default::default(),
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: width_px as u32, height: height_px as u32 },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: documented creation path.
        let rt = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props)? };
        let ink =
            unsafe { rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)? };

        self.target = Some(Target { rt, ink });
        Ok(())
    }

    pub fn paint(&mut self, hwnd: HWND, wide: &[u16]) -> Result<()> {
        let (dpi_x, dpi_y) = self.dpi();
        let width_dip = self.client_px(hwnd)?.0 as f32 * 96.0 / dpi_x;
        let height_dip = self.client_px(hwnd)?.1 as f32 * 96.0 / dpi_y;

        // First paint can arrive before any WM_SIZE.
        if self.target.is_none() {
            let (w, h) = self.client_px(hwnd)?;
            self.create_target(hwnd, w, h)?;
        }
        let target = self.target.as_ref().expect("target exists");

        unsafe { target.rt.BeginDraw() };
        unsafe { target.rt.Clear(Some(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })) };

        if !wide.is_empty() {
            let layout = D2D_RECT_F {
                left: 8.0,
                top: 8.0,
                right: width_dip - 8.0,
                bottom: height_dip - 8.0,
            };
            unsafe {
                target.rt.DrawText(
                    wide,
                    &self.text_format,
                    &layout,
                    &target.ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // Unlike GDI BeginPaint/EndPaint, D2D's BeginDraw/EndDraw do NOT
        // validate the update region; without this, WM_PAINT floods forever.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };

        // EndDraw flushes the frame and reports device loss.
        if let Err(e) = unsafe { target.rt.EndDraw(None, None) } {
            if e.code() == D2DERR_RECREATE_TARGET {
                let (w, h) = self.client_px(hwnd)?;
                self.recreate(hwnd, w, h)?;
                return self.paint(hwnd, wide);
            }
            return Err(e);
        }
        Ok(())
    }

    fn dpi(&self) -> (f32, f32) {
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        match &self.target {
            Some(t) => unsafe { t.rt.GetDpi(&mut x, &mut y) },
            None => unsafe { self.factory.GetDesktopDpi(&mut x, &mut y) },
        }
        (x, y)
    }

    fn client_px(&self, hwnd: HWND) -> Result<(i32, i32)> {
        let mut rc = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rc)? };
        Ok((rc.right - rc.left, rc.bottom - rc.top))
    }
}
