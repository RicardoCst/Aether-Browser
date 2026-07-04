//! Text metrics — real per-glyph advance widths instead of the old uniform
//! `font_size × 0.52` guess.
//!
//! The proportional table is the standard Helvetica/Arial AFM width table
//! (metric-compatible with Liberation Sans, the default `sans-serif` on most
//! systems), in 1/1000 em units. Monospace families use the Courier constant
//! 600/1000 em. Non-ASCII falls back to an average width, with East-Asian
//! fullwidth ranges counted as 1 em.
//!
//! This is deliberately *metrics without shaping*: no kerning, ligatures, or
//! bidi. Upgrading to `cosmic-text` later only has to replace `char_advance` /
//! `measure_str`; every consumer already goes through this module.

use crate::toy_engine::css::{Unit, Value};
use crate::toy_engine::style::StyledNode;

/// Helvetica/Arial ascent above the baseline, in em.
pub const ASCENT_EM: f32 = 0.905;
/// Default `line-height: normal` multiplier.
pub const NORMAL_LINE_HEIGHT: f32 = 1.2;

/// Advance widths for ASCII 0x20..=0x7E in 1/1000 em (Helvetica/Arial AFM).
#[rustfmt::skip]
const ASCII_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, // ' ' ! " # $ % & ' ( )
    389, 584, 278, 333, 278, 278, 556, 556, 556, 556, // * + , - . / 0 1 2 3
    556, 556, 556, 556, 556, 556, 278, 278, 584, 584, // 4 5 6 7 8 9 : ; < =
    584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, // > ? @ A B C D E F G
    722, 278, 500, 667, 556, 833, 722, 778, 667, 778, // H I J K L M N O P Q
    722, 667, 611, 722, 667, 944, 667, 667, 611, 278, // R S T U V W X Y Z [
    278, 278, 469, 556, 333, 556, 556, 500, 556, 556, // \ ] ^ _ ` a b c d e
    278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // f g h i j k l m n o
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, // p q r s t u v w x y
    500, 334, 260, 334, 584,                          // z { | } ~
];

/// Advance widths for ASCII 0x20..=0x7E in 1/1000 em (Helvetica-Bold AFM).
/// Bold glyphs are wider; measuring bold runs with the regular table makes
/// following words overlap the rendered glyphs.
#[rustfmt::skip]
const ASCII_WIDTHS_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, // ' ' ! " # $ % & ' ( )
    389, 584, 278, 333, 278, 278, 556, 556, 556, 556, // * + , - . / 0 1 2 3
    556, 556, 556, 556, 556, 556, 333, 333, 584, 584, // 4 5 6 7 8 9 : ; < =
    584, 611, 975, 722, 722, 722, 722, 667, 611, 778, // > ? @ A B C D E F G
    722, 278, 556, 722, 611, 833, 722, 778, 667, 778, // H I J K L M N O P Q
    722, 667, 611, 722, 667, 944, 667, 667, 611, 333, // R S T U V W X Y Z [
    278, 333, 584, 556, 333, 556, 611, 556, 611, 556, // \ ] ^ _ ` a b c d e
    333, 611, 611, 278, 278, 556, 278, 889, 611, 611, // f g h i j k l m n o
    611, 611, 389, 556, 333, 611, 556, 778, 556, 556, // p q r s t u v w x y
    500, 389, 280, 389, 584,                          // z { | } ~
];

/// Monospace (Courier) advance in 1/1000 em.
const MONO_WIDTH: f32 = 0.6;
/// Average fallback for non-ASCII, non-fullwidth characters.
const AVERAGE_WIDTH: f32 = 0.56;
/// Average fallback for non-ASCII bold characters.
const AVERAGE_WIDTH_BOLD: f32 = 0.6;

/// True when the character occupies a full em cell (CJK and fullwidth forms).
fn is_fullwidth(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F      // Hangul Jamo
        | 0x2E80..=0x303E    // CJK Radicals .. CJK Symbols
        | 0x3041..=0x33FF    // Kana, CJK compat
        | 0x3400..=0x4DBF    // CJK Ext A
        | 0x4E00..=0x9FFF    // CJK Unified
        | 0xA000..=0xA4CF    // Yi
        | 0xAC00..=0xD7A3    // Hangul syllables
        | 0xF900..=0xFAFF    // CJK compat ideographs
        | 0xFE30..=0xFE4F    // CJK compat forms
        | 0xFF00..=0xFF60    // Fullwidth forms
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD)
}

/// Font selection for measurement: proportional regular/bold, or monospace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FontStyle {
    pub monospace: bool,
    pub bold: bool,
}

/// Advance width of one character, in em units.
pub fn char_advance(c: char, font: FontStyle) -> f32 {
    if font.monospace {
        return MONO_WIDTH;
    }
    let code = c as u32;
    if (0x20..=0x7E).contains(&code) {
        let table = if font.bold {
            &ASCII_WIDTHS_BOLD
        } else {
            &ASCII_WIDTHS
        };
        table[(code - 0x20) as usize] as f32 / 1000.0
    } else if is_fullwidth(c) {
        1.0
    } else if font.bold {
        AVERAGE_WIDTH_BOLD
    } else {
        AVERAGE_WIDTH
    }
}

/// Measured width of a string at `font_size` px.
pub fn measure_str(text: &str, font_size: f32, font: FontStyle) -> f32 {
    text.chars().map(|c| char_advance(c, font)).sum::<f32>() * font_size
}

/// True when the computed `font-family` names a monospace face.
pub fn is_monospace_family(styled: &StyledNode) -> bool {
    match styled.value("font-family") {
        Some(Value::Keyword(family)) => {
            let f = family.to_ascii_lowercase();
            f.contains("monospace")
                || f.contains("courier")
                || f.contains("consolas")
                || f.contains("menlo")
                || f.contains("monaco")
        }
        _ => false,
    }
}

/// True when the computed `font-weight` is bold (keyword or numeric ≥ 700).
pub fn is_bold_weight(styled: &StyledNode) -> bool {
    match styled.value("font-weight") {
        Some(Value::Keyword(w)) => {
            let w = w.to_ascii_lowercase();
            w == "bold" || w == "bolder"
        }
        Some(Value::Length(n, _)) => n >= 600.0,
        _ => false,
    }
}

/// The measurement font for a styled node (weight + family class).
pub fn font_style_of(styled: &StyledNode) -> FontStyle {
    FontStyle {
        monospace: is_monospace_family(styled),
        bold: is_bold_weight(styled),
    }
}

/// Resolve the element's line-height to px. `normal`, absent, or unresolvable
/// values use the 1.2 default. Unitless numbers parse as `em` upstream, so the
/// computed-style pass has already turned them into px by the time layout asks.
pub fn line_height_px(styled: &StyledNode, font_size: f32) -> f32 {
    match styled.value("line-height") {
        Some(Value::Length(px, Unit::Px)) if px > 0.0 => px,
        Some(Value::Length(pct, Unit::Percent)) => font_size * pct / 100.0,
        Some(Value::Keyword(number)) => number
            .parse::<f32>()
            .ok()
            .filter(|value| *value > 0.0)
            .map(|value| value * font_size)
            .unwrap_or(font_size * NORMAL_LINE_HEIGHT),
        _ => font_size * NORMAL_LINE_HEIGHT,
    }
}

/// Baseline offset from the top of a line box of height `line_height`:
/// half-leading above the font box, then the ascent.
pub fn baseline_offset(font_size: f32, line_height: f32) -> f32 {
    (line_height - font_size).max(0.0) / 2.0 + ASCENT_EM * font_size
}

/// Word-wrap `text` by measured width so no line exceeds `max_width` px.
/// Words longer than the line are split at the last fitting character.
pub fn wrap_text_measured(
    text: &str,
    max_width: f32,
    font_size: f32,
    font: FontStyle,
) -> Vec<String> {
    if max_width <= 0.0 || font_size <= 0.0 {
        return vec![text.to_string()];
    }
    let space = char_advance(' ', font) * font_size;
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.0_f32;

    let push_word = |word: &str,
                     width: f32,
                     lines: &mut Vec<String>,
                     current: &mut String,
                     current_width: &mut f32| {
        if current.is_empty() {
            current.push_str(word);
            *current_width = width;
        } else if *current_width + space + width <= max_width {
            current.push(' ');
            current.push_str(word);
            *current_width += space + width;
        } else {
            lines.push(std::mem::take(current));
            current.push_str(word);
            *current_width = width;
        }
    };

    for word in text.split_whitespace() {
        let width = measure_str(word, font_size, font);
        if width > max_width {
            // Split an overlong word into chunks that each fit the line.
            let mut chunk = String::new();
            let mut chunk_width = 0.0_f32;
            for c in word.chars() {
                let advance = char_advance(c, font) * font_size;
                if !chunk.is_empty() && chunk_width + advance > max_width {
                    push_word(
                        &chunk,
                        chunk_width,
                        &mut lines,
                        &mut current,
                        &mut current_width,
                    );
                    chunk.clear();
                    chunk_width = 0.0;
                }
                chunk.push(c);
                chunk_width += advance;
            }
            if !chunk.is_empty() {
                push_word(
                    &chunk,
                    chunk_width,
                    &mut lines,
                    &mut current,
                    &mut current_width,
                );
            }
        } else {
            push_word(word, width, &mut lines, &mut current, &mut current_width);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advances_distinguish_narrow_and_wide_glyphs() {
        // 'i' (222) vs 'm' (833) vs 'W' (944) — the uniform 0.52 model could not.
        assert!(char_advance('i', FontStyle::default()) < 0.3);
        assert!(char_advance('m', FontStyle::default()) > 0.8);
        assert!(char_advance('W', FontStyle::default()) > 0.9);
        // Monospace flattens them.
        let mono = FontStyle {
            monospace: true,
            bold: false,
        };
        assert_eq!(char_advance('i', mono), char_advance('W', mono));
        // Bold glyphs are wider than regular ones.
        let bold = FontStyle {
            monospace: false,
            bold: true,
        };
        assert!(char_advance('l', bold) > char_advance('l', FontStyle::default()));
        // CJK is a full em.
        assert_eq!(char_advance('漢', FontStyle::default()), 1.0);
    }

    #[test]
    fn measured_wrapping_fits_each_line() {
        let lines = wrap_text_measured("iiii mmmm WWWW iiii", 40.0, 14.0, FontStyle::default());
        for line in &lines {
            assert!(
                measure_str(line, 14.0, FontStyle::default()) <= 40.0 + 0.01,
                "line `{line}` overflows"
            );
        }
        // An overlong unbroken word is split rather than emitted overflowing.
        let long = wrap_text_measured("mmmmmmmmmmmmmmmm", 40.0, 14.0, FontStyle::default());
        assert!(long.len() > 1);
    }
}
