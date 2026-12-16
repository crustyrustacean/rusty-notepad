// src/win/d2d.rs
//
// Direct2D/DirectWrite renderer. Factories and the text format live for the
// window's lifetime; the render target (and its brushes) are rebuilt when
// the GPU device is lost. Coordinates are DIPs: WM_SIZE gives physical
// pixels, so paint() converts once via the target's DPI.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{HRESULT, Result};
use windows_numerics::Vector2;

// Not exported by the crate's feature graph; well-known value.
const D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000C_u32 as i32); // high bit = failure
/// "Call sequence was wrong": draw() before layout(), or without a target.
const E_UNEXPECTED: HRESULT = HRESULT(0x8000_FFFF_u32 as i32);
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

pub const FONT_FAMILY: &str = "Consolas";
pub const FONT_SIZE: f32 = 16.0;
/// Left/top inset of the text layout within the client area, in DIPs.
pub const MARGIN: f32 = 8.0;
const CARET_WIDTH: f32 = 2.0;
/// The palette as the renderer sees it: three float colours, converted
/// once per frame from the app's `Theme` at this boundary.
struct Colors {
    paper: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    selection: D2D1_COLOR_F,
}

impl From<crate::app::Theme> for Colors {
    fn from(t: crate::app::Theme) -> Self {
        fn f(c: crate::app::Rgba) -> D2D1_COLOR_F {
            let (r, g, b, a) = c.to_floats();
            D2D1_COLOR_F { r, g, b, a }
        }
        Colors {
            paper: f(t.paper),
            ink: f(t.ink),
            selection: f(t.selection),
        }
    }
}

pub struct D2dRenderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    target: Option<Target>,
    /// Layout from the last paint; hit-tests and caret placement use it.
    layout: Option<IDWriteTextLayout>,
    layout_size: (f32, f32),
}

// Brushes are created from the target and die with it.
struct Target {
    rt: ID2D1HwndRenderTarget,
    ink: ID2D1SolidColorBrush,
    highlight: ID2D1SolidColorBrush,
}

impl D2dRenderer {
    pub fn new() -> Result<Self> {
        // SAFETY: COM factory creation, no preconditions; returns an error
        // rather than failing. Single-threaded factory: this is the UI thread.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: as above; a shared factory is safe to create from any thread.
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        // Empty locale = user default.
        // SAFETY: COM method on a live factory; both HSTRINGs are valid for
        // the call and the format description is all plain values.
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

        Ok(Self {
            factory,
            dwrite,
            text_format,
            target: None,
            layout: None,
            layout_size: (0.0, 0.0),
        })
    }

    pub fn resize(&mut self, hwnd: HWND, width_px: i32, height_px: i32) -> Result<()> {
        if width_px <= 0 || height_px <= 0 {
            return Ok(()); // minimized
        }
        match &self.target {
            // SAFETY: pixel size straight from WM_SIZE.
            Some(t) => unsafe {
                t.rt.Resize(&D2D_SIZE_U {
                    width: width_px as u32,
                    height: height_px as u32,
                })
            },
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
            pixelSize: D2D_SIZE_U {
                width: width_px as u32,
                height: height_px as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: COM method on a live factory; `hwnd` is a valid window of
        // this thread and both property structs are fully initialized.
        let rt = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props)? };
        // SAFETY: COM methods on the target just created; a null brush
        // properties pointer means defaults.
        // The brushes start black; `draw` recolours them from the palette
        // every frame (SetColor), so a theme change needs no recreation.
        let black = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        // SAFETY: as above.
        let ink = unsafe { rt.CreateSolidColorBrush(&black, None)? };
        // SAFETY: as above.
        let highlight = unsafe { rt.CreateSolidColorBrush(&black, None)? };

        self.target = Some(Target { rt, ink, highlight });
        Ok(())
    }

    /// Lays the text out for the current client size. Nothing is drawn; the
    /// app clamps and reveals against the fresh measurements in between, and
    /// `draw` then paints at whatever scroll offset it settled on.
    pub fn layout(&mut self, hwnd: HWND, wide: &[u16]) -> Result<()> {
        let (dpi_x, dpi_y) = self.dpi(hwnd);
        let (cw, ch) = client_px(hwnd)?;

        // First paint can arrive before any WM_SIZE.
        if self.target.is_none() {
            self.create_target(hwnd, cw, ch)?;
        }

        // Rebuilt every paint: correct and simple at notepad sizes.
        let width_dip = cw as f32 * 96.0 / dpi_x;
        let height_dip = ch as f32 * 96.0 / dpi_y;
        let text_w = (width_dip - 2.0 * MARGIN).max(0.0);
        let text_h = (height_dip - 2.0 * MARGIN).max(0.0);
        // SAFETY: COM method on a live factory; `wide` is a valid slice of
        // UTF-16 (its length is what DWrite reads, no NUL needed) and
        // `text_format` was created in `new`.
        self.layout = Some(unsafe {
            self.dwrite
                .CreateTextLayout(wide, &self.text_format, text_w, text_h)?
        });
        self.layout_size = (text_w, text_h);
        Ok(())
    }

    /// Presents one frame. `scroll_y` is how far the text is scrolled up, in
    /// DIPs; `caret` is drawn only while the window has focus.
    ///
    /// Every fallible call runs before `BeginDraw`: once drawing starts, the
    /// frame must reach `ValidateRect` and `EndDraw`, because an early return
    /// between them skips the validation and `WM_PAINT` floods forever (the
    /// bug this app already had once). A `None` layout or target is not an
    /// error - it means `layout()` was not called first - and is returned as
    /// an error to the WndProc rather than panicking it.
    pub fn draw(
        &mut self,
        hwnd: HWND,
        theme: crate::app::Theme,
        caret: Option<u32>,
        selection: Option<(u32, u32)>,
        scroll_y: f32,
    ) -> Result<()> {
        let (cw, ch) = client_px(hwnd)?;
        let layout = self
            .layout
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(E_UNEXPECTED))?;
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(E_UNEXPECTED))?;

        // Fallible geometry, resolved into owned data before drawing starts.
        let rects = match selection {
            Some((from, len)) => self.selection_rects(from, len, scroll_y),
            None => Vec::new(),
        };
        let caret_rect = caret.and_then(|pos| self.caret_rect(pos, scroll_y));
        let colors = Colors::from(theme);

        // From here to EndDraw nothing returns early. ([PAIN] #12.)
        // SAFETY: COM methods on a live target; every argument is owned or
        // lives for the call.
        unsafe {
            target.rt.BeginDraw();
            // SAFETY: COM methods on live brushes; the colour is a value.
            target.ink.SetColor(&colors.ink);
            target.highlight.SetColor(&colors.selection);
            target.rt.Clear(Some(&colors.paper));

            // Selection first, so the text is drawn on top of its highlight.
            for rect in &rects {
                target.rt.FillRectangle(rect, &target.highlight);
            }

            target.rt.DrawTextLayout(
                Vector2 {
                    x: MARGIN,
                    y: MARGIN - scroll_y,
                },
                layout,
                &target.ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );

            // Shown only while the window has focus.
            if let Some(rect) = &caret_rect {
                target.rt.FillRectangle(rect, &target.ink);
            }

            // Unlike GDI BeginPaint/EndPaint, D2D's BeginDraw/EndDraw do NOT
            // validate the update region; without this, WM_PAINT floods forever.
            let _ = ValidateRect(Some(hwnd), None);
        }

        // EndDraw flushes the frame and reports device loss.
        // SAFETY: COM method on a live target; null out-pointers are allowed.
        if let Err(e) = unsafe { target.rt.EndDraw(None, None) } {
            if e.code() == D2DERR_RECREATE_TARGET {
                // The device is gone; the frame is lost. Rebuild and try ONE
                // more frame rather than recursing: a target that keeps
                // failing must not loop forever inside a WndProc.
                self.recreate(hwnd, cw, ch)?;
                return self.draw_once(hwnd, colors, caret, selection, scroll_y);
            }
            return Err(e);
        }
        Ok(())
    }

    /// One frame with no retry: the second half of `draw`'s device-loss path.
    fn draw_once(
        &mut self,
        hwnd: HWND,
        colors: Colors,
        caret: Option<u32>,
        selection: Option<(u32, u32)>,
        scroll_y: f32,
    ) -> Result<()> {
        let layout = self
            .layout
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(E_UNEXPECTED))?;
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(E_UNEXPECTED))?;
        let rects = match selection {
            Some((from, len)) => self.selection_rects(from, len, scroll_y),
            None => Vec::new(),
        };
        let caret_rect = caret.and_then(|pos| self.caret_rect(pos, scroll_y));
        // SAFETY: as in `draw`.
        unsafe {
            target.rt.BeginDraw();
            // SAFETY: as above; the brushes are fresh after a recreate.
            target.ink.SetColor(&colors.ink);
            target.highlight.SetColor(&colors.selection);
            target.rt.Clear(Some(&colors.paper));
            for rect in &rects {
                target.rt.FillRectangle(rect, &target.highlight);
            }
            target.rt.DrawTextLayout(
                Vector2 {
                    x: MARGIN,
                    y: MARGIN - scroll_y,
                },
                layout,
                &target.ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            if let Some(rect) = &caret_rect {
                target.rt.FillRectangle(rect, &target.ink);
            }
            let _ = ValidateRect(Some(hwnd), None);
        }
        // SAFETY: as in `draw`.
        unsafe { target.rt.EndDraw(None, None) }
    }

    /// Rectangles covering the selected text, in client-area DIPs. A
    /// selection that wraps spans several lines, so there is one rect per
    /// line fragment. Empty when the range selects nothing.
    pub fn selection_rects(&self, from: u32, len: u32, scroll_y: f32) -> Vec<D2D_RECT_F> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        if len == 0 {
            return Vec::new();
        }
        let (origin_x, origin_y) = (MARGIN, MARGIN - scroll_y);
        let mut needed = 0u32;
        // Sizing call. With no buffer this always returns E_INSUFFICIENT_BUFFER
        // and writes the count needed, so the Result is not checked here.
        // SAFETY: out-pointer to an initialized local; `layout` is live.
        let _ =
            unsafe { layout.HitTestTextRange(from, len, origin_x, origin_y, None, &mut needed) };
        if needed == 0 {
            return Vec::new();
        }
        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
        // SAFETY: the slice has `needed` elements, as just reported.
        let ok = unsafe {
            layout.HitTestTextRange(
                from,
                len,
                origin_x,
                origin_y,
                Some(&mut metrics),
                &mut needed,
            )
        }
        .is_ok();
        if !ok {
            return Vec::new();
        }
        metrics.truncate(needed as usize);
        metrics
            .into_iter()
            .filter(|m| m.isText.as_bool() || m.width > 0.0)
            .map(|m| D2D_RECT_F {
                left: m.left,
                top: m.top,
                right: m.left + m.width,
                bottom: m.top + m.height,
            })
            .collect()
    }

    /// Caret rectangle for a UTF-16 text position, in client-area DIPs.
    pub fn caret_rect(&self, utf16_pos: u32, scroll_y: f32) -> Option<D2D_RECT_F> {
        let (x, y, h) = self.caret_geometry(utf16_pos, scroll_y)?;
        Some(D2D_RECT_F {
            left: x,
            top: y,
            right: x + CARET_WIDTH,
            bottom: y + h,
        })
    }

    /// UTF-16 text position for a client-area point in DIPs: click-to-place.
    pub fn hit_test(&self, x: f32, y: f32, scroll_y: f32) -> Option<u32> {
        self.hit_test_scrolled(x, y, scroll_y)
    }

    /// Vertical caret move: one visual line up or down from `from`, aiming at
    /// `goal_x` (a client-area x in DIPs). Returns the new text position and
    /// the y and height of its line. `None` when there is no line in that
    /// direction.
    pub fn line_step(
        &self,
        from: u32,
        up: bool,
        goal_x: f32,
        scroll_y: f32,
    ) -> Option<(u32, f32, f32)> {
        let (_, y, h) = self.caret_geometry(from, scroll_y)?;
        // Aim half a line beyond the current one: lands in the adjacent line
        // whatever its height, and nowhere else.
        let target_y = if up { y - h / 2.0 } else { y + h * 1.5 };
        let pos = self.hit_test_scrolled(goal_x, target_y, scroll_y)?;
        let (_, y, h) = self.caret_geometry(pos, scroll_y)?;
        Some((pos, y, h))
    }

    /// Caret geometry for a text position: (x, y, line height) in client DIPs.
    pub fn caret_geometry(&self, utf16_pos: u32, scroll_y: f32) -> Option<(f32, f32, f32)> {
        let layout = self.layout.as_ref()?;
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-pointers to initialized locals; `layout` is live.
        unsafe { layout.HitTestTextPosition(utf16_pos, false, &mut x, &mut y, &mut m) }.ok()?;
        Some((MARGIN + x, MARGIN + y - scroll_y, m.height))
    }

    /// Height of one line of text in DIPs (0 when there is no layout).
    pub fn line_height(&self) -> f32 {
        self.text_metrics()
            .map_or(0.0, |m| m.height / m.lineCount.max(1) as f32)
    }

    /// Height of the laid-out text in DIPs (0 when there is no layout).
    pub fn content_height(&self) -> f32 {
        self.text_metrics().map_or(0.0, |m| m.height)
    }

    fn hit_test_scrolled(&self, x: f32, y: f32, scroll_y: f32) -> Option<u32> {
        let layout = self.layout.as_ref()?;
        let mut trailing = windows::core::BOOL::default();
        let mut inside = windows::core::BOOL::default();
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-pointers to initialized locals; `layout` is live.
        unsafe {
            layout.HitTestPoint(
                x - MARGIN,
                y - MARGIN + scroll_y,
                &mut trailing,
                &mut inside,
                &mut m,
            )
        }
        .ok()?;
        // Trailing means the point was past the middle of the hit character:
        // the caret belongs after it.
        Some(m.textPosition + if trailing.as_bool() { m.length } else { 0 })
    }

    /// DIPs per inch. With a target, the target's. Without one - which is
    /// the case on the FIRST frame, because `layout` runs before `draw`
    /// creates the target - the WINDOW's, from `GetDpiForWindow`.
    ///
    /// Falling back to a flat 96 here (what this did before the DPI port)
    /// is wrong by the scale factor on any scaled monitor: the first frame
    /// lays out at 96 and draws at the real DPI, so text is wrong-sized for
    /// one paint and snaps on the next. Invisible in a screenshot taken
    /// after the second paint; very visible as a flicker at 150% or 200%.
    pub fn dpi(&self, hwnd: HWND) -> (f32, f32) {
        match &self.target {
            Some(t) => {
                let (mut x, mut y) = (0.0f32, 0.0f32);
                // SAFETY: out-pointers to initialized locals; `t` is live.
                unsafe { t.rt.GetDpi(&mut x, &mut y) };
                (x, y)
            }
            None => {
                // SAFETY: plain Win32 query. Returns 0 for a null hwnd - not
                // 96 - and 0 would divide by zero downstream.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let dpi = if dpi == 0 { 96 } else { dpi };
                (dpi as f32, dpi as f32)
            }
        }
    }

    /// The window moved to a monitor of a different scale (WM_DPICHANGED):
    /// drop the target so the next paint rebuilds it at the new DPI.
    pub fn dpi_changed(&mut self) {
        self.target = None;
    }

    /// Overall metrics of the current layout, or `None` without one.
    fn text_metrics(&self) -> Option<DWRITE_TEXT_METRICS> {
        let layout = self.layout.as_ref()?;
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local; `layout` is live.
        unsafe { layout.GetMetrics(&mut m) }.ok()?;
        Some(m)
    }
}

/// Client-area size in physical pixels.
fn client_px(hwnd: HWND) -> Result<(i32, i32)> {
    let mut rc = RECT::default();
    // SAFETY: a plain query on a valid window; `rc` is a writable RECT.
    unsafe { GetClientRect(hwnd, &mut rc)? };
    Ok((rc.right - rc.left, rc.bottom - rc.top))
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// A selection must produce at least one rectangle. The sizing call to
    /// HitTestTextRange returns E_INSUFFICIENT_BUFFER by design; treating
    /// that as an error made every selection invisible.
    #[test]
    fn a_selection_has_rectangles() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        let wide: Vec<u16> = "hello".encode_utf16().collect();
        // A layout needs no target or window.
        // SAFETY: COM method on a live factory; `wide` is a valid UTF-16
        // slice and `text_format` was created in `new`.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 300.0, 300.0)
            }
            .expect("text layout"),
        );
        let rects = r.selection_rects(1, 3, 0.0);
        assert_eq!(rects.len(), 1, "one line, one rect: {rects:?}");
        let rect = rects[0];
        assert!(
            (rect.right - rect.left - 3.0 * 8.80).abs() < 0.05,
            "three columns wide: {rect:?}"
        );
        assert!(rect.top >= MARGIN);
        assert!(
            r.selection_rects(1, 0, 0.0).is_empty(),
            "an empty range selects nothing"
        );
    }

    /// A selection that runs past a wrap covers a rectangle on each line.
    #[test]
    fn a_wrapped_selection_has_a_rectangle_per_line() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        let wide: Vec<u16> = "the quick brown fox jumps".encode_utf16().collect();
        // 20 columns of 8.80 DIPs: 25 chars must wrap.
        // SAFETY: as above.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 20.0 * 8.80, 300.0)
            }
            .expect("text layout"),
        );
        let rects = r.selection_rects(0, 25, 0.0);
        assert_eq!(rects.len(), 2, "{rects:?}");
        assert!(
            rects[1].top > rects[0].top,
            "second rect is on the next line: {rects:?}"
        );
    }
}
