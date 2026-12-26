// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/font.rs
//
// The editor's font specification, as plain OS-blind data. The app owns
// what font is active (a view preference on `AppState`); the floor maps
// it to Win32 `LOGFONTW` (for `ChooseFontW`) and DirectWrite
// `IDWriteTextFormat` (for rendering).

/// Default editor font family.
pub const DEFAULT_FONT_FAMILY: &str = "Consolas";
/// Default editor font size in tenths of a point (120 = 12.0 pt = 16.0 DIPs).
pub const DEFAULT_FONT_TENTHS_PT: u16 = 120;
/// Default editor font weight (400 = Normal, matching DirectWrite & Win32).
pub const DEFAULT_FONT_WEIGHT: u16 = 400;

/// Minimum allowed font size in tenths of a point (6.0 pt).
const MIN_TENTHS_PT: u16 = 60;
/// Maximum allowed font size in tenths of a point (720.0 pt).
const MAX_TENTHS_PT: u16 = 7200;

/// Everything about the editor's font that the app needs to remember.
///
/// Size is stored in tenths of a point (`120` = 12.0 pt) so `FontSpec`
/// derives `Eq` and maps losslessly to Win32's `CHOOSEFONTW::iPointSize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSpec {
    pub family: String,
    pub size_tenths_pt: u16,
    pub weight: u16,
    pub italic: bool,
}

impl Default for FontSpec {
    fn default() -> Self {
        Self {
            family: DEFAULT_FONT_FAMILY.to_owned(),
            size_tenths_pt: DEFAULT_FONT_TENTHS_PT,
            weight: DEFAULT_FONT_WEIGHT,
            italic: false,
        }
    }
}

impl FontSpec {
    /// Constructs a sanitized `FontSpec`: a blank family falls back to
    /// `DEFAULT_FONT_FAMILY`, size is clamped to 6..=720 pt, and a zero
    /// weight falls back to `DEFAULT_FONT_WEIGHT` (else clamped 100..=900).
    pub fn new(family: impl Into<String>, size_tenths_pt: u16, weight: u16, italic: bool) -> Self {
        let raw = family.into();
        let trimmed = raw.trim();
        let family = if trimmed.is_empty() {
            DEFAULT_FONT_FAMILY.to_owned()
        } else {
            trimmed.to_owned()
        };
        let size_tenths_pt = size_tenths_pt.clamp(MIN_TENTHS_PT, MAX_TENTHS_PT);
        let weight = if weight == 0 {
            DEFAULT_FONT_WEIGHT
        } else {
            weight.clamp(100, 900)
        };
        Self {
            family,
            size_tenths_pt,
            weight,
            italic,
        }
    }

    /// Point size (1 pt = 1/72 inch).
    pub fn size_pt(&self) -> f32 {
        f32::from(self.size_tenths_pt) / 10.0
    }

    /// Size in DirectWrite DIPs (1 DIP = 1/96 inch, so DIPs = pt * 96 / 72).
    pub fn size_dips(&self) -> f32 {
        self.size_pt() * (96.0 / 72.0)
    }

    /// Negative character height for Win32 `LOGFONTW::lfHeight` at `dpi`
    /// (`LOGPIXELSY`). Falls back to 96 DPI if `dpi` is 0.
    pub fn lf_height(&self, dpi: u32) -> i32 {
        let dpi = if dpi == 0 { 96 } else { dpi };
        -((self.size_pt() * dpi as f32) / 72.0).round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_font_is_consolas_12pt_16dips() {
        let f = FontSpec::default();
        assert_eq!(f.family, "Consolas");
        assert_eq!(f.size_tenths_pt, 120);
        assert_eq!(f.weight, 400);
        assert!(!f.italic);
        assert!((f.size_pt() - 12.0).abs() < 0.001);
        assert!((f.size_dips() - 16.0).abs() < 0.001);
    }

    #[test]
    fn new_sanitizes_family_size_and_weight() {
        let f = FontSpec::new("   ", 10, 0, true);
        assert_eq!(f.family, DEFAULT_FONT_FAMILY);
        assert_eq!(f.size_tenths_pt, MIN_TENTHS_PT);
        assert_eq!(f.weight, DEFAULT_FONT_WEIGHT);
        assert!(f.italic);

        let huge = FontSpec::new("  Cascadia Mono  ", 9999, 1200, false);
        assert_eq!(huge.family, "Cascadia Mono");
        assert_eq!(huge.size_tenths_pt, MAX_TENTHS_PT);
        assert_eq!(huge.weight, 900);
    }

    #[test]
    fn lf_height_scales_with_dpi() {
        let f = FontSpec::default(); // 12 pt
        assert_eq!(f.lf_height(96), -16);
        assert_eq!(f.lf_height(144), -24);
        assert_eq!(f.lf_height(192), -32);
        assert_eq!(f.lf_height(0), -16);
    }
}
