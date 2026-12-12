// ============================================================================
// rusty-notepad -- src/win/d2d.rs -- the Direct2D/DirectWrite renderer.
// ============================================================================
//
// Replaces the GDI arm of WM_PAINT (paint.rs kept for reference; the airlock
// now routes here). Rendering is GPU-accelerated, DPI-aware, and shaped by
// DirectWrite instead of GDI's single-font-at-a-time DrawTextW.
//
// HOW THE PIECES FIT (the whole story in one place):
//
//   ID2D1Factory          the D2D object that makes other D2D objects;
//                         created once per process (SINGLE_THREADED: our
//                         whole UI is one thread anyway)
//   IDWriteFactory        ditto for text: makes text formats and (later)
//                         text layouts for hit-testing
//   IDWriteTextFormat     a description of a font ("Consolas, 16pt, regular")
//                         -- the *style*, not laid-out text. Created once.
//   ID2D1HwndRenderTarget the drawing surface bound to our HWND. THE key
//                         object; owns a D3D device under the hood. Created
//                         once, RESIZED on WM_SIZE (no rebuild needed --
//                         that's what HwndRenderTarget is FOR), and --
//                         crucially -- DESTROYED AND REBUILT when the GPU
//                         device is lost (driver reset, resolution change on
//                         some setups). That last part is the "device loss"
//                         dance; see `recreate` below.
//
//   Everything lives for the window's lifetime except the render target,
//   which lives until the device dies. Factory/format vs. target is the
//   cheap-vs-expensive split Direct2D is built around.
//
// COORDINATES AND DPI: D2D works in DIPs (device-independent pixels, 1/96
// inch). An HWND render target created with dpiX/dpiY = 0 defaults to the
// SYSTEM DPI, and the HwndRenderTarget maps DIPs to physical pixels for us.
// WM_SIZE gives us PHYSICAL pixels, so Resize() is handed raw size -- and
// GetClientRect numbers must go through one /96-scaled conversion (see
// paint). This is roadmap item 6 collapsing into the renderer, mostly for
// free.

use windows::core::Result;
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
use windows::core::HRESULT;
// (HRESULT lives in windows::core in this crate generation; the constant is
// defined in Foundation by feature-gated code paths, so pin it here with a
// comment and the well-known value.)
const D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899000C_u32 as _);
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_MEASURING_MODE_NATURAL,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

// The editor look, in one place. Monospace: the caret math in roadmap item 5
// is vastly kinder on a grid font; Consolas ships with Windows.
pub const FONT_FAMILY: &str = "Consolas";
pub const FONT_SIZE: f32 = 16.0;

// ----------------------------------------------------------------------------
// The renderer itself. Owns everything D2D; exposes two operations:
//   resize()   -- WM_SIZE: keep the surface the right pixel size
//   paint()    -- WM_PAINT: draw the document
// Both infallible from the airlock's perspective: device loss is handled
// internally by rebuilding the target once and retrying.
pub struct D2dRenderer {
    factory: ID2D1Factory,
    // Held (not yet read): roadmap item 5 creates IDWriteTextLayout from
    // this factory for hit-testing (click -> caret index). Keeping the
    // factory here now keeps the renderer self-contained.
    #[allow(dead_code)]
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    // None until first paint (or after device loss): the target needs an
    // HWND, and it's cheap to create lazily on first draw.
    target: Option<Target>,
}

// The per-HWND surface + the brushes drawn with it. Brushes live with the
// target because they are created FROM it -- when the target dies, its
// brushes are device-dependent resources and must be recreated too.
struct Target {
    rt: ID2D1HwndRenderTarget,
    ink: ID2D1SolidColorBrush, // black text; paper is Clear()'s color
}

impl D2dRenderer {
    /// One-time setup: factories + the text format. Never touches the HWND.
    pub fn new() -> Result<Self> {
        // SAFETY: standard COM factory creation; SINGLE_THREADED is correct
        // because this process's entire UI lives on one thread.
        let factory: ID2D1Factory = unsafe {
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?
        };
        // SAFETY: same shape, dwrite.dll instead of d2d1.dll. SHARED is the
        // conventional singleton choice for a process's text stack.
        let dwrite: IDWriteFactory = unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?
        };

        // The font style. DirectWrite resolves "Consolas" against the system
        // font collection; the empty locale means "user default".
        // SAFETY: plain COM object construction; None = system font collection.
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

    /// WM_SIZE: tell the surface its new physical pixel size. Cheap; no
    /// device involvement, no brush loss. Creates the target on first call.
    pub fn resize(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        if width_px <= 0 || height_px <= 0 {
            return Ok(()); // minimized: nothing to size yet
        }
        let target = match &self.target {
            Some(t) => t,
            None => return self.create_target(hwnd, width_px, height_px),
        };
        // SAFETY: raw pixel size straight from WM_SIZE's lparam.
        unsafe { target.rt.Resize(&D2D_SIZE_U { width: width_px as u32, height: height_px as u32 })? };
        Ok(())
    }

    /// The device-loss path: throw the target away, build a new one at the
    /// current client size. Brushes are recreated with it (they live in
    /// Target). Called when EndDraw reports D2DERR_RECREATE_TARGET.
    fn recreate(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        self.target = None; // Drop releases the old COM references.
        self.create_target(hwnd, width_px, height_px)
    }

    /// Build surface + brushes. All fallible steps in one place.
    fn create_target(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        // Pixels -> DIPs happens inside HwndRenderTarget via the system DPI
        // it adopts at creation (dpiX/dpiY = 0.0 means "system default").
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, // hardware if available
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM, // the BGRA8 the DWM composites
                alphaMode: D2D1_ALPHA_MODE_IGNORE,  // window is opaque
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
        // SAFETY: documented creation path; takes the props by pointer.
        let rt = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props)? };

        // SAFETY: brush bound to this render target; None = default props.
        let ink = unsafe {
            rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)?
        };

        self.target = Some(Target { rt, ink });
        Ok(())
    }

    /// WM_PAINT: clear to paper white, draw the document black.
    ///
    /// Reentrancy note: EndDraw can flush the device and (via Present) allow
    /// messages to be dispatched -- but this method receives only OWNED data
    /// (the UTF-16 slice is a copy owned by the airlock's call), so the
    /// airlock's "owned data crosses every boundary" invariant holds: no
    /// state borrow is live while we draw.
    pub fn paint(&mut self, hwnd: HWND, wide: &[u16]) -> Result<()> {
        // Client area in PHYSICAL pixels. DIP math happens against the
        // target's own DPI via RenderTarget::GetDpi -- but for the layout
        // rect we can simply work in pixels-as-DIPs because HwndRenderTarget
        // renders 1 DIP = 1 pixel at creation DPI... EXCEPT when the system
        // DPI differs from 96, where DIPs are larger. The rect below is in
        // DIPs; convert the pixel size once.
        let (dpi_x, dpi_y) = self.dpi();
        let width_dip = self.client_px(hwnd)?.0 as f32 * 96.0 / dpi_x;
        let height_dip = self.client_px(hwnd)?.1 as f32 * 96.0 / dpi_y;

        // First paint may arrive before any WM_SIZE -- create on demand.
        if self.target.is_none() {
            let (w, h) = self.client_px(hwnd)?;
            self.create_target(hwnd, w, h)?;
        }
        let target = self.target.as_ref().expect("target exists after create");

        // THE DRAW. BeginDraw/EndDraw bracket a frame; EndDraw flushes and
        // reports device loss. All drawing calls are infallible by design
        // (they log silently and the EndDraw error carries the failure).
        unsafe { target.rt.BeginDraw() };
        // SAFETY: None = no clear color array; the color is paper white.
        unsafe { target.rt.Clear(Some(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })) };

        if !wide.is_empty() {
            let layout = D2D_RECT_F {
                left: 8.0, top: 8.0, // small margin, like Notepad's
                right: width_dip - 8.0,
                bottom: height_dip - 8.0,
            };
            // SAFETY: DrawTextW on the D2D target; format + brush live as
            // long as this call (borrowed for the duration only).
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

        // VALIDATE THE WIN32 UPDATE REGION. This is the line the whole
        // infinite-repaint bug hinged on: unlike GDI's BeginPaint/EndPaint
        // (which validate as a side effect), D2D's BeginDraw/EndDraw leave
        // the region dirty, so Windows keeps handing us WM_PAINT forever --
        // ~90/sec storm that starves everything else (modal dialogs
        // included). ValidateRect tells Windows "this window is clean now."
        // (Alternative: GDI BeginPaint/EndPaint around the D2D draw; the
        // explicit ValidateRect is the smaller, clearer tool here.)
        let _ = unsafe { ValidateRect(Some(hwnd), None) }; // BOOL; failure is harmless here

        // EndDraw: flush the frame; THE device-loss report arrives here.
        if let Err(e) = unsafe { target.rt.EndDraw(None, None) } {
            if e.code() == D2DERR_RECREATE_TARGET {
                // Device lost: rebuild once at the current size and retry
                // the whole frame. If THIS fails, propagate -- a dead GPU
                // twice in a row is a real error, not a recoverable one.
                let (w, h) = self.client_px(hwnd)?;
                self.recreate(hwnd, w, h)?;
                return self.paint(hwnd, wide);
            }
            return Err(e);
        }
        Ok(())
    }

    /// The target's DPI (the system DPI it adopted at creation).
    fn dpi(&self) -> (f32, f32) {
        match &self.target {
            // SAFETY: plain property read.
            Some(t) => unsafe {
                let mut x = 0.0f32;
                let mut y = 0.0f32;
                t.rt.GetDpi(&mut x, &mut y);
                (x, y)
            },
            // No target yet: assume the system default via the factory.
            None => unsafe {
                let mut x = 0.0f32;
                let mut y = 0.0f32;
                self.factory.GetDesktopDpi(&mut x, &mut y);
                (x, y)
            },
        }
    }

    /// Client area in physical pixels (client rect, not window rect).
    fn client_px(&self, hwnd: HWND) -> Result<(i32, i32)> {
        let mut rc = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rc)? };
        Ok((rc.right - rc.left, rc.bottom - rc.top))
    }
}
