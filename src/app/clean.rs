// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
// src/app/clean.rs
//
// Clean paste: the rules that turn text copied from elsewhere into plain
// text. Pure, and knows nothing of AppState.

/// The rules `clean_text` applies, in order:
///
/// 1. Every line ending becomes LF.
/// 2. C0 control characters are removed, except tab and newline.
/// 3. Invisible format characters are removed.
/// 4. Exotic spaces become raw spaces.
/// 5. Curly quotes, dashes and ellipsis become ASCII.
/// 6. Trailing spaces are trimmed from each line.
/// 7. Three or more consecutive blank lines collapse to two.
///
/// A document that breaks none of these rules comes back unchanged.
pub fn clean_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' | '\n' => out.push(c),
            c if c.is_control() => {}
            c if is_format_char(c) => {}
            '\u{00A0}' | '\u{2007}' | '\u{202F}' => out.push(' '),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            '\u{2019}' => out.push('\''),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            _ => out.push(c),
        }
    }
    collapse_blank_lines(&trim_trailing_spaces(&out))
}

/// True for characters that are invisible and carry formatting rather
/// than content. Rule 3.
fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}'
    )
}

/// Rule 6.
fn trim_trailing_spaces(text: &str) -> String {
    text.lines()
        .map(|line| line.trim_end_matches(' '))
        .collect::<Vec<_>>()
        .join("\n")
        + if text.ends_with('\n') { "\n" } else { "" }
}

/// Rule 7.
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0;
    for line in text.split_inclusive('\n') {
        if line == "\n" {
            blank_run += 1;
            if blank_run > 2 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line);
    }
    out
}

// Tests unwrap: that is what tests are for.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- clean paste -------------------------------------------------------

    /// Rule 1: every line ending becomes LF.
    #[test]
    fn clean_normalises_line_endings() {
        assert_eq!(clean_text("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    /// Rule 2: C0 control characters go, except tab and newline.
    #[test]
    fn clean_strips_control_characters() {
        assert_eq!(clean_text("a\u{0}b\u{7}c\u{1B}d\u{7F}e"), "abcde");
        assert_eq!(clean_text("x\ty"), "x\ty");
    }

    /// Rule 3: invisible format characters go.
    #[test]
    fn clean_strips_invisible_format_characters() {
        assert_eq!(clean_text("a\u{200B}b\u{FEFF}c\u{202E}d"), "abcd");
    }

    /// Rule 4: exotic spaces become plain spaces.
    #[test]
    fn clean_normalises_spaces() {
        assert_eq!(clean_text("a\u{00A0}b\u{2007}c\u{202F}d"), "a b c d");
    }

    /// Rule 5: curly quotes and dashes become ASCII.
    #[test]
    fn clean_normalises_punctuation() {
        assert_eq!(
            clean_text("\u{201C}hi\u{201D} it\u{2019}s \u{2013} \u{2014} \u{2026}"),
            "\"hi\" it's - - ..."
        );
    }

    /// Rule 6: trailing spaces per line are removed. Tabs are left alone.
    #[test]
    fn clean_trims_trailing_spaces() {
        assert_eq!(clean_text("a  \n  b\t\n"), "a\n  b\t\n");
    }

    /// Rule 7: three or more blank lines collapse to two.
    #[test]
    fn clean_collapses_blank_lines() {
        assert_eq!(clean_text("a\n\n\n\n\nb"), "a\n\n\nb");
        assert_eq!(clean_text("a\n\nb"), "a\n\nb");
    }

    /// A document that is already clean comes back byte-identical. This
    /// is the guard against over-eager cleaning.
    #[test]
    fn clean_leaves_ordinary_text_alone() {
        let text = "fn main() {\n    println!(\"hello\");\n}\n\n// done\n";
        assert_eq!(clean_text(text), text);
    }

    /// Rules compose, in order: the BOM goes, the ellipsis becomes "...",
    /// the trailing NBSP becomes a space that rule 6 then trims. Only
    /// two blank lines separate "Hi..." from "bye", so rule 7 leaves them.
    #[test]
    fn clean_combines_rules() {
        assert_eq!(
            clean_text("\u{FEFF}Hi\u{2026}\r\n\r\n\r\n\tbye\u{00A0}\n"),
            "Hi...\n\n\n\tbye\n"
        );
    }
}
