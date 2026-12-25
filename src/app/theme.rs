// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/theme.rs
//
// Theme
//
// A theme is a decision the app makes; the OS only reports what the user
// prefers (win/theme.rs probes, this module decides). Colors are u8 RGBA so
// palettes compare with `==` in tests and convert to floats at the
// boundary - owned data crossing, as everywhere else in this crate.

use super::{AppState, Effect, Effects};

/// A color: red, green, blue, alpha, 0-255 each.
///
/// Not a Win32 type on purpose. GDI's COLORREF was BGR with no note in the
/// type (boilerplate [PAIN] #5); this one is RGBA, documented, and `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    /// The colour as straight floats, 0.0-1.0, in (r, g, b, a) order.
    /// The renderer turns this into its own colour struct at the boundary.
    pub fn to_floats(self) -> (f32, f32, f32, f32) {
        (
            self.0 as f32 / 255.0,
            self.1 as f32 / 255.0,
            self.2 as f32 / 255.0,
            self.3 as f32 / 255.0,
        )
    }
}

/// A named palette: every color the window draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// The window's background, the "paper".
    pub paper: Rgba,
    /// Text and the caret, drawn on the paper.
    pub ink: Rgba,
    /// The band behind a selection. The text stays `ink` on top of it.
    pub selection: Rgba,
    /// The status strip at the bottom: chrome, a shade off the paper so
    /// the text area reads as the page. The line-number gutter shares it.
    pub status: Rgba,
    /// Line numbers in the left gutter: muted against `status` in Light
    /// and Dark, full ink in High Contrast so accessibility contrast is
    /// never reduced.
    pub gutter_ink: Rgba,
}

/// The default is the light palette - an explicit decision, not a
/// `#[derive(Default)]` that would silently pick black.
impl Default for Theme {
    fn default() -> Self {
        LIGHT
    }
}

/// The classic Windows light palette: white paper, black ink, the
/// Explorer selection blue.
pub const LIGHT: Theme = Theme {
    paper: Rgba(255, 255, 255, 255),
    ink: Rgba(0, 0, 0, 255),
    selection: Rgba(153, 194, 237, 255),
    status: Rgba(240, 240, 240, 255),
    gutter_ink: Rgba(110, 110, 110, 255),
};

/// The dark palette, for the user's `AppsUseLightTheme = 0`.
pub const DARK: Theme = Theme {
    paper: Rgba(32, 32, 32, 255),
    ink: Rgba(240, 240, 240, 255),
    selection: Rgba(38, 79, 120, 255),
    status: Rgba(24, 24, 24, 255),
    gutter_ink: Rgba(140, 140, 140, 255),
};

/// The High Contrast palette of LAST RESORT: what to use when High
/// Contrast is on and the user's system colors could not be read. The
/// real colors come from `GetSysColor` via [`ThemeChoice::system`].
pub const HIGH_CONTRAST: Theme = Theme {
    paper: Rgba(0, 0, 0, 255),
    ink: Rgba(255, 255, 255, 255),
    selection: Rgba(0, 0, 255, 255),
    status: Rgba(0, 0, 0, 255),
    gutter_ink: Rgba(255, 255, 255, 255),
};

/// What the floor learned from the user's settings. Plain data: `app`
/// cannot name the registry, and the floor cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeChoice {
    /// The user asked for dark apps (registry `AppsUseLightTheme = 0`).
    pub dark: bool,
    /// High Contrast mode is on (`SPI_GETHIGHCONTRAST`).
    pub high_contrast: bool,
    /// In High Contrast: the user's own system colors (`GetSysColor`),
    /// as a palette. `None` otherwise, or if the floor could not read
    /// them - then the fallback is ours.
    pub system: Option<Theme>,
}

impl ThemeChoice {
    /// Light, no High Contrast, no system palette.
    pub const LIGHT: ThemeChoice = ThemeChoice {
        dark: false,
        high_contrast: false,
        system: None,
    };

    /// Dark, no High Contrast, no system palette.
    pub const DARK: ThemeChoice = ThemeChoice {
        dark: true,
        high_contrast: false,
        system: None,
    };
}

/// The palette for a [`ThemeChoice`]. High Contrast wins: accessibility
/// beats preference. And in High Contrast the colors are the USER's, not
/// ours - they chose them in Windows settings, often to a specific need
/// (a yellow-on-black reader, say) - so `system` is used when the floor
/// could read it, and [`HIGH_CONTRAST`] is only the fallback.
pub fn theme_for(choice: ThemeChoice) -> Theme {
    if choice.high_contrast {
        choice.system.unwrap_or(HIGH_CONTRAST)
    } else if choice.dark {
        DARK
    } else {
        LIGHT
    }
}

/// Rec.709 luma of a color, 0.0-1.0. The entire color-science budget this
/// app needs: enough to tell a dark palette from a light one.
pub fn luma(c: Rgba) -> f32 {
    (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0
}

/// Whether this palette calls for dark window chrome (title bar).
///
/// A property of the PALETTE, decided here - "dark paper is a dark app" -
/// not of a message or a probe. The floor (`win/theme.rs`) owns the
/// mechanism (`DwmSetWindowAttribute`); the system's High Contrast
/// handling overrides the hint regardless, so no special case is made.
///
/// Derived from the paper's luma rather than `theme == DARK` so a future
/// custom palette gets the right chrome for free: no new decision, no
/// second policy to drift away from `theme_for`.
pub fn wants_dark_chrome(theme: Theme) -> bool {
    luma(theme.paper) < 0.5
}

/// The user's theme preference changed (WM_SETTINGCHANGE). Re-theme and
/// repaint; the floor also updates the chrome from `wants_dark_chrome`.
pub fn handle_settings_changed(s: &mut AppState, choice: ThemeChoice) -> Effects {
    s.theme = theme_for(choice);
    Effects::one(Effect::Changed)
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::testing::state;

    // ---- theme: the palettes, and the choice between them ----------------

    /// High Contrast wins over the light/dark preference: accessibility
    /// beats preference. And in High Contrast the colors are the USER's
    /// (`system`), not ours; HIGH_CONTRAST is only the fallback.
    #[test]
    fn theme_for_prefers_high_contrast_then_dark_then_light() {
        assert_eq!(theme_for(ThemeChoice::LIGHT), LIGHT);
        assert_eq!(theme_for(ThemeChoice::DARK), DARK);
        let hc = ThemeChoice {
            dark: true,
            high_contrast: true,
            system: None,
        };
        assert_eq!(theme_for(hc), HIGH_CONTRAST);
        let mine = Theme {
            paper: Rgba(1, 2, 3, 255),
            ..HIGH_CONTRAST
        };
        let hc_mine = ThemeChoice {
            dark: true,
            high_contrast: true,
            system: Some(mine),
        };
        assert_eq!(
            theme_for(hc_mine),
            mine,
            "the user's High Contrast colors, not ours"
        );
    }

    /// A palette is readable: ink stands against paper, in every palette
    /// and for every luma threshold in between.
    #[test]
    fn every_palette_has_contrast_between_ink_and_paper() {
        for t in [LIGHT, DARK, HIGH_CONTRAST] {
            let (i, p) = (luma(t.ink), luma(t.paper));
            assert!((i - p).abs() > 0.6, "{t:?}: ink {i:.2} vs paper {p:.2}");
            let (g, s) = (luma(t.gutter_ink), luma(t.status));
            assert!(
                (g - s).abs() > 0.4,
                "{t:?}: gutter_ink {g:.2} vs status {s:.2}"
            );
        }
    }

    /// Dark chrome is a property of the PALETTE (dark paper), not of a
    /// message or a probe - so a custom palette gets the right chrome
    /// for free.
    #[test]
    fn wants_dark_chrome_follows_the_paper_not_the_label() {
        assert!(!wants_dark_chrome(LIGHT));
        assert!(wants_dark_chrome(DARK));
        assert!(wants_dark_chrome(HIGH_CONTRAST));
        // A "dark" palette with light paper is a light app as far as the
        // title bar is concerned.
        let light_paper = Theme {
            paper: LIGHT.paper,
            ..DARK
        };
        assert!(!wants_dark_chrome(light_paper));
    }

    /// A settings change re-themes and repaints. The palette is stored
    /// on the state so paint is a pure function of it.
    #[test]
    fn settings_change_re_themes_and_repaints() {
        let mut s = state();
        assert_eq!(s.theme, LIGHT);
        assert_eq!(
            handle_settings_changed(&mut s, ThemeChoice::DARK),
            Effects::one(Effect::Changed)
        );
        assert_eq!(s.theme, DARK);
    }

    /// Rgba converts to the renderer's float colour at the boundary.
    #[test]
    fn rgba_converts_to_floats() {
        let (r, g, b, a) = Rgba(255, 128, 0, 255).to_floats();
        assert_eq!(r, 1.0);
        assert!((g - 128.0 / 255.0).abs() < 1e-6);
        assert_eq!(b, 0.0);
        assert_eq!(a, 1.0);
    }
}
