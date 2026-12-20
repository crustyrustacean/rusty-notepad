// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/config.rs
//
// Startup configuration parsed from command-line arguments. Safe, OS-blind
// Rust so it can be unit-tested without a window; `src/bin/main.rs` hands
// `std::env::args_os()` here and passes the result to `win::run`.

use std::ffi::OsString;
use std::path::PathBuf;

pub const DEFAULT_WIDTH: i32 = 800;
pub const DEFAULT_HEIGHT: i32 = 500;
pub const MIN_WIDTH: i32 = 200;
pub const MIN_HEIGHT: i32 = 150;
pub const MAX_WIDTH: i32 = 10_000;
pub const MAX_HEIGHT: i32 = 10_000;

/// Startup configuration for the window and initial document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Initial outer window width in DIPs.
    pub width: i32,
    /// Initial outer window height in DIPs.
    pub height: i32,
    /// Optional file to open on startup (or hand off to an existing instance).
    pub launch: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            launch: None,
        }
    }
}

impl Config {
    /// Parses `argv` (with `argv[0]` as the program name) into a `Config`.
    ///
    /// Supports optional `--width <N>` / `--width=<N>` and `--height <N>` /
    /// `--height=<N>` flags alongside an optional positional file path in any
    /// order. `--` ends flag parsing so paths starting with `-` can be opened.
    /// Because this is a GUI app with no console, invalid or out-of-range
    /// flag values fall back to defaults (or clamp positive sizes) rather than
    /// panicking or exiting with an error.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let mut iter = args.into_iter().map(Into::into);
        // argv[0] is the program name.
        let _program = iter.next();

        let mut cfg = Self::default();
        let mut positional_only = false;

        while let Some(arg) = iter.next() {
            if !positional_only {
                match arg.to_str() {
                    Some("--") => {
                        positional_only = true;
                        continue;
                    }
                    Some("--width") => {
                        if let Some(val) = iter.next()
                            && let Some(w) = parse_dim(val.to_str(), MIN_WIDTH, MAX_WIDTH)
                        {
                            cfg.width = w;
                        }
                        continue;
                    }
                    Some("--height") => {
                        if let Some(val) = iter.next()
                            && let Some(h) = parse_dim(val.to_str(), MIN_HEIGHT, MAX_HEIGHT)
                        {
                            cfg.height = h;
                        }
                        continue;
                    }
                    Some(s) if s.starts_with("--width=") => {
                        if let Some(v) = s.strip_prefix("--width=")
                            && let Some(w) = parse_dim(Some(v), MIN_WIDTH, MAX_WIDTH)
                        {
                            cfg.width = w;
                        }
                        continue;
                    }
                    Some(s) if s.starts_with("--height=") => {
                        if let Some(v) = s.strip_prefix("--height=")
                            && let Some(h) = parse_dim(Some(v), MIN_HEIGHT, MAX_HEIGHT)
                        {
                            cfg.height = h;
                        }
                        continue;
                    }
                    Some(s) if s.starts_with('-') && s.len() > 1 => {
                        continue;
                    }
                    _ => {}
                }
            }

            if cfg.launch.is_none() {
                cfg.launch = Some(PathBuf::from(arg));
            }
        }

        cfg
    }
}

fn parse_dim(raw: Option<&str>, min: i32, max: i32) -> Option<i32> {
    let n: i32 = raw?.parse().ok()?;
    (n > 0).then(|| n.clamp(min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Config {
        Config::from_args(args.iter().copied())
    }

    #[test]
    fn no_args_uses_defaults() {
        assert_eq!(parse(&["rusty-notepad"]), Config::default());
        assert_eq!(parse(&[]), Config::default());
    }

    #[test]
    fn positional_file_only_preserves_open_with() {
        assert_eq!(
            parse(&["rusty-notepad", "notes.txt"]),
            Config {
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
                launch: Some(PathBuf::from("notes.txt")),
            }
        );
    }

    #[test]
    fn width_and_height_separate_flags() {
        assert_eq!(
            parse(&["rusty-notepad", "--width", "1024", "--height", "768"]),
            Config {
                width: 1024,
                height: 768,
                launch: None,
            }
        );
    }

    #[test]
    fn width_and_height_equals_syntax() {
        assert_eq!(
            parse(&["rusty-notepad", "--width=640", "--height=420"]),
            Config {
                width: 640,
                height: 420,
                launch: None,
            }
        );
    }

    #[test]
    fn flags_and_file_in_either_order() {
        let expected = Config {
            width: 900,
            height: 600,
            launch: Some(PathBuf::from("readme.md")),
        };
        assert_eq!(
            parse(&[
                "rusty-notepad",
                "--width",
                "900",
                "--height",
                "600",
                "readme.md"
            ]),
            expected
        );
        assert_eq!(
            parse(&[
                "rusty-notepad",
                "readme.md",
                "--height=600",
                "--width",
                "900"
            ]),
            expected
        );
    }

    #[test]
    fn invalid_and_non_positive_dimensions_fall_back_to_default() {
        assert_eq!(
            parse(&["rusty-notepad", "--width", "abc", "--height", "-50"]),
            Config::default()
        );
        assert_eq!(
            parse(&["rusty-notepad", "--width=0", "--height=0"]),
            Config::default()
        );
        assert_eq!(parse(&["rusty-notepad", "--width"]), Config::default());
    }

    #[test]
    fn positive_dimensions_clamp_to_bounds() {
        assert_eq!(
            parse(&["rusty-notepad", "--width", "50", "--height", "99999"]),
            Config {
                width: MIN_WIDTH,
                height: MAX_HEIGHT,
                launch: None,
            }
        );
    }

    #[test]
    fn unknown_flags_are_ignored_and_double_dash_allows_dash_filename() {
        assert_eq!(
            parse(&["rusty-notepad", "--unknown", "notes.txt"]),
            Config {
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
                launch: Some(PathBuf::from("notes.txt")),
            }
        );
        assert_eq!(
            parse(&["rusty-notepad", "--", "--width"]),
            Config {
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
                launch: Some(PathBuf::from("--width")),
            }
        );
    }

    #[test]
    fn last_valid_flag_wins() {
        assert_eq!(
            parse(&["rusty-notepad", "--width", "900", "--width", "700"]),
            Config {
                width: 700,
                height: DEFAULT_HEIGHT,
                launch: None,
            }
        );
    }

    #[cfg(windows)]
    #[test]
    fn non_utf8_launch_path_does_not_panic() {
        use std::os::windows::ffi::OsStringExt;
        // Unpaired surrogate: valid Windows OsString, invalid UTF-8.
        let weird = OsString::from_wide(&[b'a' as u16, 0xD800, b'.' as u16, b't' as u16]);
        let cfg = Config::from_args([OsString::from("rusty-notepad"), weird.clone()]);
        assert_eq!(cfg.launch, Some(PathBuf::from(weird)));
    }
}
