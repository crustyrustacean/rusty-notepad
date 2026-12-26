// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/win/d2d.rs
//
// SUB-SYSTEM: the renderer. Direct2D/DirectWrite. Factories and the text
// format live for the window's lifetime; the render target (and its
// brushes) are rebuilt when the GPU device is lost. Coordinates are DIPs:
// WM_SIZE gives physical pixels, so paint() converts once via the target's
// DPI.
//
// Public API, in full (D2dRenderer unless named):
//
//   new / resize / dpi_changed   - lifetime: create, follow the window,
//                                  drop the target when the DPI moves
//   layout                       - lay the document AND the status panes out
//                                  for the client size; measures nothing else
//   draw                         - one frame; nothing between BeginDraw and
//                                  EndDraw can fail ([PAIN] #12)
//   selection_rects / caret_rect / caret_geometry - geometry the airlock
//                                  asks for OUTSIDE the draw
//   hit_test                     - click (DIPs) -> UTF-16 text position
//   line_step / line_height      - what one Up/Down moves by
//   layout_size / content_height - the view and the text, in DIPs, for the
//                                  app's scroll arithmetic
//   dpi                          - with a target, the target's; else the window's
//   FONT_FAMILY / MARGIN / STATUS_HEIGHT - the geometry constants
//                                  the airlock and the app reason with

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat, IDWriteTextLayout,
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
/// How many columns a tab advances. The font is monospaced, so "a
/// column" is one character's advance and the tab stop is derived from
/// it at the active font size (`tab_stop`) - a tab lines up with the
/// caret's own column moves. The document still holds a real `\t`.
pub const TAB_COLUMNS: u32 = 4;
/// Left/top inset of the text layout within the client area, in DIPs.
pub const MARGIN: f32 = 8.0;
/// Horizontal padding inside the line-number gutter on each side of the digits, in DIPs.
const GUTTER_PAD: f32 = 8.0;
const CARET_WIDTH: f32 = 2.0;
/// The status strip at the bottom of the window, in DIPs. The text area
/// ends above it; `layout` subtracts it, and `WM_SIZE` must too.
pub const STATUS_HEIGHT: f32 = 22.0;
const STATUS_FONT_SIZE: f32 = 11.5;
/// The palette as the renderer sees it: float colours, converted once
/// per frame from the app's `Theme` at this boundary.
struct Colors {
    paper: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    selection: D2D1_COLOR_F,
    status: D2D1_COLOR_F,
    gutter_ink: D2D1_COLOR_F,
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
            status: f(t.status),
            gutter_ink: f(t.gutter_ink),
        }
    }
}

pub struct D2dRenderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    text_format: IDWriteTextFormat,
    /// Right-aligned, non-wrapping format for line numbers in the gutter.
    gutter_format: IDWriteTextFormat,
    /// The status strip's format: smaller, no wrapping.
    status_format: IDWriteTextFormat,
    /// Single-digit horizontal advance in DIPs, measured from the font.
    digit_advance: f32,
    /// Current gutter width in DIPs (0.0 when line numbers are hidden).
    gutter_width: f32,
    target: Option<Target>,
    /// Layout from the last paint; hit-tests and caret placement use it.
    layout: Option<IDWriteTextLayout>,
    layout_size: (f32, f32),
    /// The status panes from the last paint, one layout each, in draw order.
    status_layouts: Vec<IDWriteTextLayout>,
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

        let (text_format, gutter_format, digit_advance) =
            Self::build_editor_formats(&dwrite, &crate::app::FontSpec::default())?;
        // Empty locale = user default.
        // SAFETY: COM method on a live factory; both HSTRINGs are valid for
        // the call and the format description is all plain values.
        let status_format = unsafe {
            dwrite.CreateTextFormat(
                &windows::core::HSTRING::from(FONT_FAMILY),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                STATUS_FONT_SIZE,
                &windows::core::HSTRING::from(""),
            )?
        };
        // A status pane never wraps. SAFETY: COM method on a live format.
        unsafe { status_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)? }

        Ok(Self {
            factory,
            dwrite,
            text_format,
            gutter_format,
            status_format,
            digit_advance,
            gutter_width: 0.0,
            target: None,
            layout: None,
            layout_size: (0.0, 0.0),
            status_layouts: Vec::new(),
        })
    }

    /// Builds the document format, line-number gutter format, and measured
    /// single-digit advance for `font`. Called at startup and whenever
    /// `Format > Font...` picks a new font.
    fn build_editor_formats(
        dwrite: &IDWriteFactory,
        font: &crate::app::FontSpec,
    ) -> Result<(IDWriteTextFormat, IDWriteTextFormat, f32)> {
        let family = windows::core::HSTRING::from(font.family.as_str());
        let locale = windows::core::HSTRING::from("");
        let weight = DWRITE_FONT_WEIGHT(i32::from(font.weight));
        let style = if font.italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        let size = font.size_dips();

        // Empty locale = user default.
        // SAFETY: COM method on a live factory; both HSTRINGs are valid for
        // the call and the format description is all plain values.
        let text_format = unsafe {
            dwrite.CreateTextFormat(
                &family,
                None,
                weight,
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &locale,
            )?
        };
        // Gutter numbers match the editor's family and size so line heights
        // align, while staying normal weight/style for legibility.
        // SAFETY: as above.
        let gutter_format = unsafe {
            dwrite.CreateTextFormat(
                &family,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &locale,
            )?
        };
        // Gutter numbers are right-aligned and never wrap.
        // SAFETY: COM methods on a live format.
        unsafe {
            gutter_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            gutter_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        }
        // One column's advance, measured from a ten-character run rather
        // than guessed: stays right when the font or size changes. Used for
        // both TAB_COLUMNS and the line-number gutter width.
        // SAFETY: COM methods on a live factory and format; `probe` is a
        // valid UTF-16 slice and `text_format` was created above.
        let digit_advance = unsafe {
            let probe: Vec<u16> = "0123456789".encode_utf16().collect();
            let ten = dwrite.CreateTextLayout(&probe, &text_format, 3000.0, 300.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            ten.GetMetrics(&mut m)?;
            m.widthIncludingTrailingWhitespace / 10.0
        };
        let tab_stop = digit_advance * TAB_COLUMNS as f32;
        // SAFETY: COM method on a live format.
        unsafe { text_format.SetIncrementalTabStop(tab_stop)? }

        Ok((text_format, gutter_format, digit_advance))
    }

    /// Replaces the editor's text and gutter formats with `font`, re-measuring
    /// `digit_advance` and the incremental tab stop. Drops any cached layout
    /// so the next paint lays out with the new format.
    pub fn set_font(&mut self, font: &crate::app::FontSpec) -> Result<()> {
        let (text_format, gutter_format, digit_advance) =
            Self::build_editor_formats(&self.dwrite, font)?;
        self.text_format = text_format;
        self.gutter_format = gutter_format;
        self.digit_advance = digit_advance;
        self.layout = None;
        Ok(())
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
    pub fn layout(
        &mut self,
        hwnd: HWND,
        wide: &[u16],
        status: &[String],
        gutter_digits: Option<usize>,
    ) -> Result<()> {
        let (dpi_x, dpi_y) = self.dpi(hwnd);
        let (cw, ch) = client_px(hwnd)?;

        // First paint can arrive before any WM_SIZE.
        if self.target.is_none() {
            self.create_target(hwnd, cw, ch)?;
        }

        // Rebuilt every paint: correct and simple at notepad sizes.
        let width_dip = cw as f32 * 96.0 / dpi_x;
        let height_dip = ch as f32 * 96.0 / dpi_y;
        self.gutter_width = gutter_digits.map_or(0.0, |d| {
            (d as f32 * self.digit_advance + 2.0 * GUTTER_PAD).ceil()
        });
        let text_w = (width_dip - self.gutter_width - 2.0 * MARGIN).max(0.0);
        let text_h = (height_dip - 2.0 * MARGIN - STATUS_HEIGHT).max(0.0);
        // SAFETY: COM method on a live factory; `wide` is a valid slice of
        // UTF-16 (its length is what DWrite reads, no NUL needed) and
        // `text_format` was created in `new`.
        self.layout = Some(unsafe {
            self.dwrite
                .CreateTextLayout(wide, &self.text_format, text_w, text_h)?
        });
        self.layout_size = (text_w, text_h);

        // The status panes: one layout each, in the strip's height, laid
        // out for the full width (they are short by construction and never
        // wrap; the draw clips what would run past the edge).
        self.status_layouts = status
            .iter()
            .map(|pane| {
                let wide: Vec<u16> = pane.encode_utf16().collect();
                // SAFETY: as above; `wide` is a valid UTF-16 slice.
                unsafe {
                    self.dwrite.CreateTextLayout(
                        &wide,
                        &self.status_format,
                        width_dip.max(0.0),
                        STATUS_HEIGHT,
                    )
                }
            })
            .collect::<Result<Vec<_>>>()?;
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
        let colors = Colors::from(theme);
        if let Err(e) = self.render_once(hwnd, &colors, caret, selection, scroll_y) {
            if e.code() == D2DERR_RECREATE_TARGET {
                // The device is gone; the frame is lost. Rebuild and try ONE
                // more frame rather than recursing: a target that keeps
                // failing must not loop forever inside a WndProc.
                let (cw, ch) = client_px(hwnd)?;
                self.recreate(hwnd, cw, ch)?;
                return self.render_once(hwnd, &colors, caret, selection, scroll_y);
            }
            return Err(e);
        }
        Ok(())
    }

    /// One frame with no retry: shared by `draw`'s normal and device-loss paths.
    fn render_once(
        &self,
        hwnd: HWND,
        colors: &Colors,
        caret: Option<u32>,
        selection: Option<(u32, u32)>,
        scroll_y: f32,
    ) -> Result<()> {
        let (cw, ch) = client_px(hwnd)?;
        let (dpi_x, dpi_y) = self.dpi(hwnd);
        let (frame_w, frame_h) = (cw as f32 * 96.0 / dpi_x, ch as f32 * 96.0 / dpi_y);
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
        let pane_sizes = pane_sizes(&self.status_layouts)?;
        let text_bottom = (frame_h - STATUS_HEIGHT).max(0.0);
        let gutter = self.gutter_entries(scroll_y, text_bottom)?;
        let text_x = self.text_origin_x();

        // From here to EndDraw nothing returns early. ([PAIN] #12.)
        // SAFETY: COM methods on a live target; every argument is owned or
        // lives for the call.
        unsafe {
            paint_frame(
                target,
                layout,
                colors,
                &rects,
                caret_rect.as_ref(),
                &gutter,
                self.gutter_width,
                text_x,
                scroll_y,
                &self.status_layouts,
                &pane_sizes,
                (frame_w, frame_h),
            );

            // Unlike GDI BeginPaint/EndPaint, D2D's BeginDraw/EndDraw do NOT
            // validate the update region; without this, WM_PAINT floods forever.
            let _ = ValidateRect(Some(hwnd), None);
        }

        // EndDraw flushes the frame and reports device loss.
        // SAFETY: COM method on a live target; null out-pointers are allowed.
        unsafe { target.rt.EndDraw(None, None) }
    }

    /// Left origin of the document text layout in client DIPs.
    fn text_origin_x(&self) -> f32 {
        self.gutter_width + MARGIN
    }

    /// Visible line-number labels for the gutter, built before `BeginDraw`
    /// so no fallible COM call runs inside the draw section.
    fn gutter_entries(
        &self,
        scroll_y: f32,
        view_bottom: f32,
    ) -> Result<Vec<(f32, IDWriteTextLayout)>> {
        if self.gutter_width <= 0.0 {
            return Ok(Vec::new());
        }
        let Some(layout) = self.layout.as_ref() else {
            return Ok(Vec::new());
        };
        let mut needed = 0u32;
        // Sizing call: E_NOT_SUFFICIENT_BUFFER writes the line count.
        // SAFETY: out-pointer to an initialized local; `layout` is live.
        let _ = unsafe { layout.GetLineMetrics(None, &mut needed) };
        if needed == 0 {
            return Ok(Vec::new());
        }
        let mut metrics = vec![DWRITE_LINE_METRICS::default(); needed as usize];
        // SAFETY: `metrics` is sized to `needed`, as just reported.
        unsafe { layout.GetLineMetrics(Some(&mut metrics), &mut needed) }?;
        metrics.truncate(needed as usize);

        let pairs: Vec<(u32, u32)> = metrics
            .iter()
            .map(|m| (m.length, m.newlineLength))
            .collect();
        let numbers = crate::app::visual_line_numbers(&pairs);
        let label_w = (self.gutter_width - 2.0 * GUTTER_PAD).max(0.0);

        let mut entries = Vec::new();
        let mut y = MARGIN - scroll_y;
        for (m, num) in metrics.iter().zip(numbers) {
            let line_h = m.height;
            if let Some(n) = num
                && y + line_h >= 0.0
                && y <= view_bottom
            {
                let wide: Vec<u16> = n.to_string().encode_utf16().collect();
                // SAFETY: COM method on a live factory; `wide` is valid UTF-16.
                let label = unsafe {
                    self.dwrite
                        .CreateTextLayout(&wide, &self.gutter_format, label_w, line_h)?
                };
                entries.push((y, label));
            }
            y += line_h;
        }
        Ok(entries)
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
        let (origin_x, origin_y) = (self.text_origin_x(), MARGIN - scroll_y);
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
        Some((self.text_origin_x() + x, MARGIN + y - scroll_y, m.height))
    }

    /// Height of one line of text in DIPs (0 when there is no layout).
    pub fn line_height(&self) -> f32 {
        self.text_metrics()
            .map_or(0.0, |m| m.height / m.lineCount.max(1) as f32)
    }

    /// The text area's size in DIPs from the last `layout`: the client
    /// less the margins and the status strip. This is the view the app's
    /// scroll arithmetic reasons about; it is read back rather than
    /// recomputed from the client size, so the two cannot drift.
    pub fn layout_size(&self) -> (f32, f32) {
        self.layout_size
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
                x - self.text_origin_x(),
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
/// Each status pane's laid-out size, in DIPs. Fallible (GetMetrics), so it
/// runs before `BeginDraw` - never from inside the draw section.
/// ([PAIN] #35 in the boilerplate: it used to `?` from in there.)
fn pane_sizes(panes: &[IDWriteTextLayout]) -> Result<Vec<(f32, f32)>> {
    panes
        .iter()
        .map(|pane| {
            let mut m = DWRITE_TEXT_METRICS::default();
            // SAFETY: out-pointer to an initialized local; `pane` is live.
            unsafe { pane.GetMetrics(&mut m) }?;
            Ok((m.widthIncludingTrailingWhitespace, m.height))
        })
        .collect()
}

/// Draws one frame inside `BeginDraw..EndDraw` without any fallible calls.
///
/// SAFETY: `target`, `layout`, `gutter`, and `status_layouts` are live COM
/// objects for this thread. Caller validates the rect and calls `EndDraw`.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_frame(
    target: &Target,
    layout: &IDWriteTextLayout,
    colors: &Colors,
    rects: &[D2D_RECT_F],
    caret_rect: Option<&D2D_RECT_F>,
    gutter: &[(f32, IDWriteTextLayout)],
    gutter_width: f32,
    text_x: f32,
    scroll_y: f32,
    status_layouts: &[IDWriteTextLayout],
    pane_sizes: &[(f32, f32)],
    frame: (f32, f32),
) {
    let (frame_w, frame_h) = frame;
    let text_bottom = (frame_h - STATUS_HEIGHT).max(0.0);
    // SAFETY: COM methods on live target and brushes; all arguments are owned
    // or live for the call.
    unsafe {
        target.rt.BeginDraw();
        target.rt.Clear(Some(&colors.paper));

        // Clip text and gutter above the status strip so scrolled content
        // never bleeds over the status bar.
        target.rt.PushAxisAlignedClip(
            &D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: frame_w,
                bottom: text_bottom,
            },
            D2D1_ANTIALIAS_MODE_ALIASED,
        );

        // Selection first, so the text is drawn on top of its highlight.
        target.highlight.SetColor(&colors.selection);
        for rect in rects {
            target.rt.FillRectangle(rect, &target.highlight);
        }

        target.ink.SetColor(&colors.ink);
        target.rt.DrawTextLayout(
            Vector2 {
                x: text_x,
                y: MARGIN - scroll_y,
            },
            layout,
            &target.ink,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );

        // Shown only while the window has focus.
        if let Some(rect) = caret_rect {
            target.rt.FillRectangle(rect, &target.ink);
        }

        // Line-number gutter on the left, when enabled.
        if gutter_width > 0.0 {
            target.highlight.SetColor(&colors.status);
            target.rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: gutter_width,
                    bottom: text_bottom,
                },
                &target.highlight,
            );
            target.ink.SetColor(&colors.gutter_ink);
            for (y, label) in gutter {
                target.rt.DrawTextLayout(
                    Vector2 {
                        x: GUTTER_PAD,
                        y: *y,
                    },
                    label,
                    &target.ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            target.ink.SetColor(&colors.ink);
            target.highlight.SetColor(&colors.selection);
        }

        target.rt.PopAxisAlignedClip();

        draw_status(
            target,
            colors,
            status_layouts,
            pane_sizes,
            (frame_w, frame_h),
        );
    }
}

/// The status strip: its background, a one-DIP rule on top, and the panes
/// left to right with a margin's gap. A pane that would run past the edge
/// is simply not drawn - a status bar never wraps. The background borrows
/// the highlight brush (recoloured here, restored after) so no third
/// brush is needed; the ink brush draws the rule, faded by the strip's
/// contrast with it.
///
/// Caller holds the draw section open: nothing here can fail.
fn draw_status(
    target: &Target,
    colors: &Colors,
    panes: &[IDWriteTextLayout],
    sizes: &[(f32, f32)],
    frame: (f32, f32),
) {
    let (frame_w, frame_h) = frame;
    let (rt, fill, ink) = (&target.rt, &target.highlight, &target.ink);
    let top = frame_h - STATUS_HEIGHT;
    // SAFETY: COM methods on live brushes and the target; the colours are
    // values. The selection colour is restored from `colors.selection`
    // rather than read back (GetColor) - it is already known this frame.
    unsafe {
        fill.SetColor(&colors.status);
        // Bounded by the frame, not f32::MAX: an edge that large is
        // outside D2D's rasterizer range and the whole rectangle is
        // silently dropped (the panes drew; the fill behind them did not).
        rt.FillRectangle(
            &D2D_RECT_F {
                left: 0.0,
                top,
                right: frame_w,
                bottom: frame_h,
            },
            fill,
        );
        fill.SetColor(&colors.selection);
        // Panes left to right, a margin's gap between them. A pane that
        // would run past the edge is not drawn: a status bar never wraps.
        let mut x = MARGIN;
        for (pane, (w, h)) in panes.iter().zip(sizes) {
            if x + w > frame_w - MARGIN {
                break;
            }
            rt.DrawTextLayout(
                Vector2 {
                    x,
                    y: top + ((STATUS_HEIGHT - h) / 2.0).max(0.0),
                },
                pane,
                ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            x += w + MARGIN;
        }
    }
}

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

    /// A tab advances exactly TAB_COLUMNS columns - the font's own
    /// advance, measured, not a number guessed at - so a tab-indented
    /// block lines up with the columns the caret moves in. Without the
    /// call DirectWrite tabbed 64 DIPs - 7.3 columns, measured - which is
    /// the "Tab jumps ten spaces" a user sees.
    #[test]
    fn a_tab_advances_four_columns() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        // One column: the width of a ten-character run, divided by ten.
        let wide: Vec<u16> = "0123456789".encode_utf16().collect();
        // SAFETY: as above.
        let ten = unsafe {
            r.dwrite
                .CreateTextLayout(&wide, &r.text_format, 3000.0, 300.0)
        }
        .expect("text layout");
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: out-pointer to an initialized local; `ten` is live.
        unsafe { ten.GetMetrics(&mut m) }.expect("metrics");
        let column = m.widthIncludingTrailingWhitespace / 10.0;

        // Where does the character after a tab start?
        let wide: Vec<u16> = "\tX".encode_utf16().collect();
        // SAFETY: as above.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 3000.0, 300.0)
            }
            .expect("text layout"),
        );
        let (x_of_x, _, _) = r.caret_geometry(1, 0.0).expect("the X has a position");
        let want = MARGIN + TAB_COLUMNS as f32 * column;
        assert!(
            (x_of_x - want).abs() < 0.05,
            "X after a tab is at {x_of_x:.2}, want {want:.2} (tab = {} columns of {column:.2})",
            TAB_COLUMNS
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

    /// With a non-zero gutter, caret geometry, selection rectangles, and
    /// hit-testing all shift right by `gutter_width` and round-trip cleanly.
    #[test]
    fn gutter_shifts_caret_selection_and_hit_test() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        let wide: Vec<u16> = "abcdef".encode_utf16().collect();
        // SAFETY: COM method on a live factory; `wide` is valid UTF-16.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 300.0, 300.0)
            }
            .expect("text layout"),
        );

        let (x_no_gutter, y, h) = r.caret_geometry(2, 0.0).expect("caret at index 2");
        r.gutter_width = 40.0;
        let (x_with_gutter, _, _) = r.caret_geometry(2, 0.0).expect("caret with gutter");
        assert!(
            ((x_with_gutter - x_no_gutter) - 40.0).abs() < 0.01,
            "caret shifted by {}, want 40.0",
            x_with_gutter - x_no_gutter
        );

        let rects = r.selection_rects(0, 3, 0.0);
        assert_eq!(rects.len(), 1);
        assert!(
            (rects[0].left - (40.0 + MARGIN)).abs() < 0.01,
            "selection left at {}, want {}",
            rects[0].left,
            40.0 + MARGIN
        );

        let hit = r.hit_test(x_with_gutter + 1.0, y + h / 2.0, 0.0);
        assert_eq!(
            hit,
            Some(2),
            "clicking at shifted caret x must hit char 2, not a gutter-skewed index"
        );
    }

    /// Wrapped continuation rows get no gutter entry: a 2-logical-line
    /// document whose first line wraps produces exactly 2 gutter labels,
    /// with the second label positioned below the wrapped rows.
    #[test]
    fn gutter_entries_skips_wrapped_continuations() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        r.gutter_width = 36.0;
        let wide: Vec<u16> = "the quick brown fox jumps\nsecond".encode_utf16().collect();
        // Narrow enough (18 columns) that the first line wraps onto 2 visual rows.
        // SAFETY: COM method on a live factory; `wide` is valid UTF-16.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 18.0 * r.digit_advance, 300.0)
            }
            .expect("text layout"),
        );

        let entries = r.gutter_entries(0.0, 300.0).expect("gutter entries");
        assert_eq!(
            entries.len(),
            2,
            "2 logical lines (even with wrap) produce 2 gutter labels"
        );
        let line_h = r.line_height();
        let gap = entries[1].0 - entries[0].0;
        assert!(
            gap > line_h * 1.5,
            "line 2 label should be below both wrapped rows of line 1: gap={gap:.2}, line_h={line_h:.2}"
        );
    }

    /// Changing the editor font via `set_font` updates `digit_advance` and
    /// clears any stale layout; subsequent layouts reflect the new size.
    #[test]
    fn set_font_updates_line_height_and_digit_advance() {
        let mut r = D2dRenderer::new().expect("D2D and DWrite factories");
        let advance_12 = r.digit_advance;
        let wide: Vec<u16> = "Hg".encode_utf16().collect();
        // SAFETY: COM method on a live factory; `wide` is valid UTF-16.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 300.0, 300.0)
            }
            .expect("text layout at 12 pt"),
        );
        let h_12 = r.line_height();

        let big = crate::app::FontSpec::new("Consolas", 240, 700, true);
        r.set_font(&big).expect("set_font to 24 pt bold italic");
        assert!(r.layout.is_none(), "set_font drops stale layout");
        assert!(
            r.digit_advance > advance_12 * 1.8,
            "24 pt digit_advance {} should be ~2x 12 pt {}",
            r.digit_advance,
            advance_12
        );

        // SAFETY: as above.
        r.layout = Some(
            unsafe {
                r.dwrite
                    .CreateTextLayout(&wide, &r.text_format, 300.0, 300.0)
            }
            .expect("text layout at 24 pt"),
        );
        let h_24 = r.line_height();
        assert!(
            h_24 > h_12 * 1.8,
            "24 pt line_height {h_24:.2} should be ~2x 12 pt {h_12:.2}"
        );
    }
}
