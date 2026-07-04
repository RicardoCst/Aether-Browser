//! CSS Parser — selectors, properties, and values.
//!
//! Enhancements over the original:
//! - Percentage unit support (`width: 100%`)
//! - CSS shorthand expansion (`margin: 10px 20px` → individual sides)
//! - `rgb()` / `rgba()` color function parsing
//! - `parse_inline_style()` for `style="..."` attributes
//! - Named color recognition in value parsing

use std::{cell::Cell, cmp::Reverse, collections::HashMap};

thread_local! {
    /// Viewport used to evaluate `@media` feature queries during parsing.
    /// Set once per render (same thread as `parse_css`) via `set_media_viewport`.
    static MEDIA_VIEWPORT: Cell<(f32, f32)> = const { Cell::new((800.0, 600.0)) };
    static MEDIA_PREFERS_DARK: Cell<bool> = const { Cell::new(false) };
}

/// Set the viewport `@media` queries are evaluated against. Call before
/// `parse_css` on the same thread (the render worker does this).
pub fn set_media_viewport(width: f32, height: f32) {
    MEDIA_VIEWPORT.with(|v| v.set((width.max(1.0), height.max(1.0))));
}

pub fn set_media_prefers_dark(prefers_dark: bool) {
    MEDIA_PREFERS_DARK.with(|value| value.set(prefers_dark));
}

// ============================================================================
// CSS Types
// ============================================================================

#[derive(Debug, Clone)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Cascade layer rank. `None` = unlayered (wins over any layer). Among
    /// `Some(rank)`, a higher rank wins — layer order beats specificity.
    pub layer: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selector {
    /// Compounds from left to right. `div.card > span.title` has two parts.
    pub parts: Vec<SimpleSelector>,
    /// Combinator between each adjacent pair of parts.
    pub combinators: Vec<Combinator>,
    /// A generated box may only appear at the terminal end of a selector.
    pub pseudo_element: Option<PseudoElement>,
    /// Unsupported selector syntax is retained as a non-matching selector,
    /// never weakened into a broader selector.
    pub supported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Combinator {
    Descendant,
    Child,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct SimpleSelector {
    pub tag_name: Option<String>,
    pub id: Option<String>,
    pub class: Vec<String>,
    pub attributes: Vec<(String, Option<String>)>,
    pub root_only: bool,
    pub negations: Vec<SimpleSelector>,
    /// `:first-child` — element is the first element among its siblings.
    pub first_child: bool,
    /// `:last-child` — element is the last element among its siblings.
    pub last_child: bool,
    /// `:nth-child(an+b)` stored as `(a, b)`; matches 1-based sibling index `i`
    /// where `(i - b)` is a non-negative multiple of `a` (or `i == b` when `a == 0`).
    pub nth_child: Option<(i64, i64)>,
    pub unsupported: bool,
}

#[derive(Debug, Clone)]
pub struct Declaration {
    pub name: String,
    pub value: Value,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Keyword(String),
    Length(f32, Unit),
    ColorValue(Color),
    /// A reduced `calc()` mixing a percentage with an absolute length, kept
    /// unresolved until the containing-block size is known at layout time.
    /// Represents `percent% + px` (e.g. `calc(100% - 20px)` → `{100, -20}`).
    Calc {
        percent: f32,
        px: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Unit {
    Px,
    Pt,
    Percent,
    Vw,
    Vh,
    /// Relative to the element's own computed font-size. Resolved to `Px`
    /// during the computed-style pass; layout should never see it.
    Em,
    /// Relative to the root font-size. Resolved to `Px` during the
    /// computed-style pass; layout should never see it.
    Rem,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

pub type Specificity = (usize, usize, usize);

impl Selector {
    pub fn specificity(&self) -> Specificity {
        let mut specificity = self.parts.iter().fold((0, 0, 0), |(a, b, c), simple| {
            (
                a + simple.id.iter().count(),
                b + simple.class.len()
                    + simple.attributes.len()
                    + usize::from(simple.root_only)
                    + simple.negations.len()
                    + usize::from(simple.first_child)
                    + usize::from(simple.last_child)
                    + usize::from(simple.nth_child.is_some()),
                c + simple.tag_name.iter().count(),
            )
        });
        specificity.2 += usize::from(self.pseudo_element.is_some());
        specificity
    }
}

// ============================================================================
// Standalone Value Parsing (used by shorthand expansion and inline styles)
// ============================================================================

/// Parse a single CSS value token from a raw string fragment.
fn parse_value_token(raw: &str) -> Value {
    let s = raw.trim();
    if s.is_empty() {
        return Value::Keyword(String::new());
    }

    // Hex color: #RGB, #RRGGBB, #RRGGBBAA
    if let Some(hex) = s.strip_prefix('#') {
        if matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return parse_hex_color_str(hex);
        }
        return Value::Keyword(s.to_string());
    }

    // rgb() / rgba() color functions
    let lower = s.to_lowercase();
    if lower.contains("var(") || lower.starts_with("calc(") {
        return Value::Keyword(s.to_string());
    }
    if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
        return parse_rgb_color_str(s);
    }

    // Number / length / percentage
    if s.as_bytes()[0].is_ascii_digit() || s.as_bytes()[0] == b'-' || s.as_bytes()[0] == b'.' {
        return parse_length_str(s);
    }

    // Check named colors
    if let Some(color) = named_color_value(s) {
        return color;
    }

    Value::Keyword(s.to_string())
}

/// Parse a length/percentage from a string like "10px", "50%", "1.5em".
fn parse_length_str(s: &str) -> Value {
    // Handle leading minus sign
    let (sign, rest) = if let Some(stripped) = s.strip_prefix('-') {
        (-1.0_f32, stripped)
    } else {
        (1.0_f32, s)
    };
    let num_end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let num: f32 = rest[..num_end].parse().unwrap_or(0.0) * sign;
    let unit_str = rest[num_end..].trim().to_lowercase();
    match unit_str.as_str() {
        "%" => Value::Length(num, Unit::Percent),
        "pt" => Value::Length(num, Unit::Pt),
        // Kept relative; the computed-style pass resolves them against the
        // element's inherited font-size (em) or the root font-size (rem).
        "rem" => Value::Length(num, Unit::Rem),
        "em" => Value::Length(num, Unit::Em),
        "vw" => Value::Length(num, Unit::Vw),
        "vh" => Value::Length(num, Unit::Vh),
        "px" | "" => Value::Length(num, Unit::Px),
        _ => Value::Keyword(s.to_string()),
    }
}

/// Parse a hex color string (without the leading `#`).
fn parse_hex_color_str(hex: &str) -> Value {
    let color = match hex.len() {
        3 => {
            let expand = |i: usize| {
                let nibble = u8::from_str_radix(&hex[i..i + 1], 16).unwrap_or(0);
                nibble << 4 | nibble
            };
            Color {
                r: expand(0),
                g: expand(1),
                b: expand(2),
                a: 255,
            }
        }
        6 => Color {
            r: u8::from_str_radix(&hex[0..2], 16).unwrap_or(0),
            g: u8::from_str_radix(&hex[2..4], 16).unwrap_or(0),
            b: u8::from_str_radix(&hex[4..6], 16).unwrap_or(0),
            a: 255,
        },
        8 => Color {
            r: u8::from_str_radix(&hex[0..2], 16).unwrap_or(0),
            g: u8::from_str_radix(&hex[2..4], 16).unwrap_or(0),
            b: u8::from_str_radix(&hex[4..6], 16).unwrap_or(0),
            a: u8::from_str_radix(&hex[6..8], 16).unwrap_or(255),
        },
        _ => Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
    };
    Value::ColorValue(color)
}

/// Parse `rgb(r, g, b)` or `rgba(r, g, b, a)` into a Color value.
fn parse_rgb_color_str(s: &str) -> Value {
    let lower = s.to_lowercase();
    let inner = if lower.starts_with("rgba(") {
        &s[5..]
    } else {
        &s[4..]
    };
    let inner = inner.trim_end_matches(')').trim();

    // Support both comma-separated and space-separated (modern) syntax
    let normalized = inner.replace('/', " ");
    let parts: Vec<&str> = if normalized.contains(',') {
        normalized.split(',').map(str::trim).collect()
    } else {
        normalized.split_whitespace().collect()
    };

    let parse_channel = |idx: usize| -> u8 {
        parts
            .get(idx)
            .map(|value| value.trim())
            .and_then(|value| {
                value
                    .strip_suffix('%')
                    .and_then(|number| number.parse::<f32>().ok())
                    .map(|number| number * 2.55)
                    .or_else(|| value.parse::<f32>().ok())
            })
            .unwrap_or(0.0)
            .clamp(0.0, 255.0) as u8
    };

    let r = parse_channel(0);
    let g = parse_channel(1);
    let b = parse_channel(2);

    let a = parts
        .get(3)
        .and_then(|v| {
            let trimmed = v.trim();
            if let Some(percent) = trimmed.strip_suffix('%') {
                return percent
                    .parse::<f32>()
                    .ok()
                    .map(|value| (value.clamp(0.0, 100.0) * 2.55) as u8);
            }
            let val = trimmed.parse::<f32>().ok()?;
            // alpha ≤ 1.0 is fractional, > 1.0 is direct byte
            if val <= 1.0 {
                Some((val * 255.0) as u8)
            } else {
                Some(val as u8)
            }
        })
        .unwrap_or(255);

    Value::ColorValue(Color { r, g, b, a })
}

/// Convert a CSS named color keyword to a Color value (if recognised).
fn named_color_value(name: &str) -> Option<Value> {
    let (r, g, b) = match name.trim().to_lowercase().as_str() {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "navy" => (0, 0, 128),
        "teal" => (0, 128, 128),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "aqua" | "cyan" => (0, 255, 255),
        "fuchsia" | "magenta" => (255, 0, 255),
        "lime" => (0, 255, 0),
        "coral" => (255, 127, 80),
        "tomato" => (255, 99, 71),
        "gold" => (255, 215, 0),
        "indigo" => (75, 0, 130),
        "violet" => (238, 130, 238),
        "pink" => (255, 192, 203),
        "brown" => (165, 42, 42),
        "beige" => (245, 245, 220),
        "ivory" => (255, 255, 240),
        "khaki" => (240, 230, 140),
        "lavender" => (230, 230, 250),
        "linen" => (250, 240, 230),
        "wheat" => (245, 222, 179),
        "crimson" => (220, 20, 60),
        "darkblue" => (0, 0, 139),
        "darkgreen" => (0, 100, 0),
        "darkred" => (139, 0, 0),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "lightblue" => (173, 216, 230),
        "lightyellow" => (255, 255, 224),
        "lightgreen" => (144, 238, 144),
        "whitesmoke" => (245, 245, 245),
        "snow" => (255, 250, 250),
        "ghostwhite" => (248, 248, 255),
        "aliceblue" => (240, 248, 255),
        "floralwhite" => (255, 250, 240),
        "transparent" => {
            return Some(Value::ColorValue(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            }))
        }
        _ => return None,
    };
    Some(Value::ColorValue(Color { r, g, b, a: 255 }))
}

// ============================================================================
// Shorthand Expansion
// ============================================================================

/// Expand a CSS property + raw value into one or more concrete declarations.
/// Handles `margin`, `padding`, `border-width`, `background`, `border`.
fn expand_declarations(name: &str, raw_value: &str) -> Vec<Declaration> {
    let mut raw = raw_value.trim();
    // Strip !important (case-insensitive)
    let important = if let Some(idx) = raw.to_lowercase().rfind("!important") {
        raw = raw[..idx].trim();
        true
    } else {
        false
    };

    let mut declarations = if name.starts_with("--") {
        vec![Declaration {
            name: name.into(),
            value: Value::Keyword(raw.to_string()),
            important: false,
        }]
    } else {
        match name {
            "margin" => expand_box_shorthand("margin", raw),
            "padding" => expand_box_shorthand("padding", raw),
            "border-width" => expand_edge_shorthand(
                raw,
                "border-top-width",
                "border-right-width",
                "border-bottom-width",
                "border-left-width",
            ),
            "background" => {
                // Simple heuristic: if the whole value is a color, map to background-color
                let val = parse_value_token(raw);
                match &val {
                    Value::ColorValue(_) => {
                        vec![Declaration {
                            name: "background-color".into(),
                            value: val,
                            important: false,
                        }]
                    }
                    _ => vec![Declaration {
                        name: name.into(),
                        value: val,
                        important: false,
                    }],
                }
            }
            "border" => expand_border_shorthand(raw),
            "flex" => {
                // flex: 1 → flex-grow: 1 (very simplified)
                let val = parse_value_token(raw);
                vec![Declaration {
                    name: "flex-grow".into(),
                    value: val,
                    important: false,
                }]
            }
            // Unitless line-height is inherited as a multiplier, not as the
            // parent's computed pixel length. Keep the number as a keyword so
            // each descendant resolves it against its own font size.
            "line-height" if raw.parse::<f32>().is_ok() => {
                vec![Declaration {
                    name: name.into(),
                    value: Value::Keyword(raw.to_string()),
                    important: false,
                }]
            }
            _ => vec![Declaration {
                name: name.into(),
                value: parse_value_token(raw),
                important: false,
            }],
        }
    };
    for declaration in &mut declarations {
        declaration.important = important;
    }
    declarations
}

/// Resolve custom-property references and reducible `calc()` expressions
/// without changing the compact value model consumed by layout and paint.
pub fn resolve_css_value(
    value: &Value,
    custom_properties: &HashMap<String, Value>,
) -> Option<Value> {
    fn custom_text(value: &Value) -> String {
        match value {
            Value::Keyword(text) => text.clone(),
            Value::Length(number, unit) => {
                let suffix = match unit {
                    Unit::Px => "px",
                    Unit::Pt => "pt",
                    Unit::Percent => "%",
                    Unit::Vw => "vw",
                    Unit::Vh => "vh",
                    Unit::Em => "em",
                    Unit::Rem => "rem",
                };
                format!("{number}{suffix}")
            }
            Value::ColorValue(color) => format!(
                "rgba({}, {}, {}, {})",
                color.r,
                color.g,
                color.b,
                color.a as f32 / 255.0
            ),
            Value::Calc { percent, px } => format!("calc({percent}% + {px}px)"),
        }
    }

    fn split_var_arguments(input: &str) -> (&str, Option<&str>) {
        let mut depth = 0usize;
        for (index, character) in input.char_indices() {
            match character {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return (&input[..index], Some(&input[index + 1..])),
                _ => {}
            }
        }
        (input, None)
    }

    fn substitute_vars(
        input: &str,
        custom_properties: &HashMap<String, Value>,
        stack: &mut Vec<String>,
    ) -> Option<String> {
        if stack.len() >= 32 {
            return None;
        }
        let lower = input.to_ascii_lowercase();
        let Some(start) = lower.find("var(") else {
            return Some(input.to_string());
        };
        let argument_start = start + 4;
        let mut depth = 1usize;
        let mut end = None;
        for (offset, character) in input[argument_start..].char_indices() {
            match character {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(argument_start + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let (name, fallback) = split_var_arguments(&input[argument_start..end]);
        let name = name.trim();
        if !name.starts_with("--") || stack.iter().any(|entry| entry == name) {
            return fallback
                .and_then(|fallback| substitute_vars(fallback.trim(), custom_properties, stack));
        }
        stack.push(name.to_string());
        let replacement = custom_properties
            .get(name)
            .map(custom_text)
            .and_then(|text| substitute_vars(&text, custom_properties, stack))
            .or_else(|| {
                fallback
                    .and_then(|fallback| substitute_vars(fallback.trim(), custom_properties, stack))
            });
        stack.pop();
        let replacement = replacement?;
        let rebuilt = format!("{}{}{}", &input[..start], replacement, &input[end + 1..]);
        substitute_vars(&rebuilt, custom_properties, stack)
    }

    fn parse_calc(input: &str) -> Option<Value> {
        let inner = input
            .trim()
            .strip_prefix("calc(")?
            .strip_suffix(')')?
            .trim();
        let tokens: Vec<&str> = inner.split_whitespace().collect();
        if tokens.len() < 3 || tokens.len().is_multiple_of(2) {
            return None;
        }
        let parse_length = |token: &str| match parse_length_str(token) {
            Value::Length(number, unit) => Some((number, unit)),
            _ => None,
        };
        // Split every term into a percentage part and an absolute-px part, so a
        // mixed expression like `calc(100% - 20px)` is retained as `Calc`.
        let (viewport_w, viewport_h) = MEDIA_VIEWPORT.with(|v| v.get());
        let to_parts = |number: f32, unit: &Unit| -> (f32, f32) {
            match unit {
                Unit::Percent => (number, 0.0),
                Unit::Px => (0.0, number),
                Unit::Pt => (0.0, number * 1.333),
                Unit::Vw => (0.0, viewport_w * number / 100.0),
                Unit::Vh => (0.0, viewport_h * number / 100.0),
                // calc() reduces before element context exists, so em/rem fall
                // back to the 16px default root size here.
                Unit::Em | Unit::Rem => (0.0, number * 16.0),
            }
        };
        let (first_num, first_unit) = parse_length(tokens[0])?;
        let (mut percent, mut px) = to_parts(first_num, &first_unit);
        for pair in tokens[1..].chunks_exact(2) {
            let (number, unit) = parse_length(pair[1])?;
            let (dp, dx) = to_parts(number, &unit);
            let sign = match pair[0] {
                "+" => 1.0,
                "-" => -1.0,
                _ => return None,
            };
            percent += sign * dp;
            px += sign * dx;
        }
        if percent == 0.0 {
            Some(Value::Length(px, Unit::Px))
        } else if px == 0.0 {
            Some(Value::Length(percent, Unit::Percent))
        } else {
            Some(Value::Calc { percent, px })
        }
    }

    let Value::Keyword(raw) = value else {
        return Some(value.clone());
    };
    let raw_lower = raw.trim().to_ascii_lowercase();
    if !raw_lower.contains("var(") && !raw_lower.starts_with("calc(") {
        return Some(value.clone());
    }
    let resolved = substitute_vars(raw, custom_properties, &mut Vec::new())?;
    if resolved.trim().to_ascii_lowercase().starts_with("calc(") {
        parse_calc(resolved.trim())
    } else {
        Some(parse_value_token(&resolved))
    }
}

/// Expand `margin` or `padding` shorthand: 1–4 value syntax.
fn expand_box_shorthand(prefix: &str, raw: &str) -> Vec<Declaration> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return vec![];
    }
    let values: Vec<Value> = tokens.iter().map(|t| parse_value_token(t)).collect();

    let (top, right, bottom, left) = match values.len() {
        1 => (
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
        ),
        2 => (
            values[0].clone(),
            values[1].clone(),
            values[0].clone(),
            values[1].clone(),
        ),
        3 => (
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[1].clone(),
        ),
        _ => (
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[3].clone(),
        ),
    };

    vec![
        Declaration {
            name: format!("{}-top", prefix),
            value: top,
            important: false,
        },
        Declaration {
            name: format!("{}-right", prefix),
            value: right,
            important: false,
        },
        Declaration {
            name: format!("{}-bottom", prefix),
            value: bottom,
            important: false,
        },
        Declaration {
            name: format!("{}-left", prefix),
            value: left,
            important: false,
        },
    ]
}

/// Generic 4-side expansion with custom property names.
fn expand_edge_shorthand(raw: &str, t: &str, r: &str, b: &str, l: &str) -> Vec<Declaration> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return vec![];
    }
    let values: Vec<Value> = tokens.iter().map(|tok| parse_value_token(tok)).collect();

    let (tv, rv, bv, lv) = match values.len() {
        1 => (
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
        ),
        2 => (
            values[0].clone(),
            values[1].clone(),
            values[0].clone(),
            values[1].clone(),
        ),
        3 => (
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[1].clone(),
        ),
        _ => (
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[3].clone(),
        ),
    };

    vec![
        Declaration {
            name: t.into(),
            value: tv,
            important: false,
        },
        Declaration {
            name: r.into(),
            value: rv,
            important: false,
        },
        Declaration {
            name: b.into(),
            value: bv,
            important: false,
        },
        Declaration {
            name: l.into(),
            value: lv,
            important: false,
        },
    ]
}

/// Expand `border: 1px solid #000` → width + color declarations.
fn expand_border_shorthand(raw: &str) -> Vec<Declaration> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut decls = Vec::new();
    for token in &tokens {
        let val = parse_value_token(token);
        match &val {
            Value::Length(_, _) => {
                for side in &[
                    "border-top-width",
                    "border-right-width",
                    "border-bottom-width",
                    "border-left-width",
                ] {
                    decls.push(Declaration {
                        name: side.to_string(),
                        value: val.clone(),
                        important: false,
                    });
                }
            }
            Value::ColorValue(_) => {
                decls.push(Declaration {
                    name: "border-color".into(),
                    value: val,
                    important: false,
                });
            }
            Value::Keyword(style)
                if matches!(
                    style.as_str(),
                    "solid" | "dashed" | "dotted" | "double" | "none"
                ) =>
            {
                decls.push(Declaration {
                    name: "border-style".into(),
                    value: val,
                    important: false,
                });
            }
            _ => {}
        }
    }
    if decls.is_empty() {
        vec![Declaration {
            name: "border".into(),
            value: parse_value_token(raw),
            important: false,
        }]
    } else {
        decls
    }
}

// ============================================================================
// CSS Parser
// ============================================================================

pub struct CssParser {
    pos: usize,
    input: String,
}

impl CssParser {
    fn next_char(&self) -> char {
        self.input[self.pos..].chars().next().unwrap()
    }

    fn eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn consume_char(&mut self) -> char {
        let mut iter = self.input[self.pos..].char_indices();
        let (_, c) = iter.next().unwrap();
        let (next_pos, _) = iter.next().unwrap_or((self.input.len() - self.pos, ' '));
        self.pos += next_pos;
        c
    }

    fn consume_while<F>(&mut self, test: F) -> String
    where
        F: Fn(char) -> bool,
    {
        let mut result = String::new();
        while !self.eof() && test(self.next_char()) {
            result.push(self.consume_char());
        }
        result
    }

    fn consume_whitespace(&mut self) {
        self.consume_while(|c| c.is_whitespace());
    }

    fn consume_declaration_value(&mut self) -> String {
        let mut result = String::new();
        let mut quote = None;
        let mut escaped = false;
        let mut parentheses = 0usize;
        while !self.eof() {
            let character = self.next_char();
            if escaped {
                result.push(self.consume_char());
                escaped = false;
                continue;
            }
            if character == '\\' {
                result.push(self.consume_char());
                escaped = true;
                continue;
            }
            if let Some(active_quote) = quote {
                result.push(self.consume_char());
                if character == active_quote {
                    quote = None;
                }
                continue;
            }
            match character {
                '\'' | '"' => {
                    quote = Some(character);
                    result.push(self.consume_char());
                }
                '(' => {
                    parentheses += 1;
                    result.push(self.consume_char());
                }
                ')' => {
                    parentheses = parentheses.saturating_sub(1);
                    result.push(self.consume_char());
                }
                ';' | '}' if parentheses == 0 => break,
                _ => result.push(self.consume_char()),
            }
        }
        result
    }

    fn valid_identifier_char(c: char) -> bool {
        matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_')
    }

    fn parse_identifier(&mut self) -> String {
        self.consume_while(Self::valid_identifier_char)
    }

    fn parse_simple_selector(&mut self) -> SimpleSelector {
        let mut selector = SimpleSelector::default();
        while !self.eof() {
            match self.next_char() {
                '#' => {
                    self.consume_char();
                    selector.id = Some(self.parse_identifier());
                }
                '.' => {
                    self.consume_char();
                    selector.class.push(self.parse_identifier());
                }
                '*' => {
                    self.consume_char();
                }
                // Attribute existence and exact-value selectors.
                '[' => {
                    self.consume_char();
                    let raw = self.consume_while(|c| c != ']');
                    if !self.eof() {
                        self.consume_char();
                    }
                    let mut pieces = raw.splitn(2, '=');
                    let name = pieces
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase();
                    let value = pieces
                        .next()
                        .map(|value| value.trim().trim_matches(['\'', '"']).to_string());
                    if !name.is_empty() {
                        selector.attributes.push((name, value));
                    }
                }
                // Support the structural pseudos that can be evaluated from
                // the element/ancestor context. Never broaden unknown pseudos.
                ':' => {
                    self.consume_char();
                    if !self.eof() && self.next_char() == ':' {
                        self.consume_char();
                        selector.unsupported = true;
                    }
                    let pseudo = self
                        .consume_while(Self::valid_identifier_char)
                        .to_ascii_lowercase();
                    match pseudo.as_str() {
                        "root" => selector.root_only = true,
                        "first-child" => selector.first_child = true,
                        "last-child" => selector.last_child = true,
                        // `not` and `nth-child` are resolved from their argument below.
                        "not" | "nth-child" => {}
                        _ => selector.unsupported = true,
                    }
                    if !self.eof() && self.next_char() == '(' {
                        self.consume_char();
                        let mut depth = 1;
                        let mut argument = String::new();
                        while !self.eof() && depth > 0 {
                            let c = self.consume_char();
                            if c == '(' {
                                depth += 1;
                            } else if c == ')' {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            argument.push(c);
                        }
                        if pseudo == "not" && depth == 0 && !argument.contains(',') {
                            let mut parser = CssParser {
                                pos: 0,
                                input: argument.trim().to_string(),
                            };
                            let negation = parser.parse_simple_selector();
                            if !negation.unsupported && parser.eof() {
                                selector.negations.push(negation);
                            } else {
                                selector.unsupported = true;
                            }
                        } else if pseudo == "nth-child" && depth == 0 {
                            match parse_nth(&argument) {
                                Some(nth) => selector.nth_child = Some(nth),
                                None => selector.unsupported = true,
                            }
                        } else {
                            selector.unsupported = true;
                        }
                    } else if pseudo == "nth-child" {
                        // `:nth-child` with no argument is invalid.
                        selector.unsupported = true;
                    }
                }
                c if Self::valid_identifier_char(c) => {
                    selector.tag_name = Some(self.parse_identifier());
                }
                _ => break,
            }
        }
        selector
    }

    pub fn parse_rules(&mut self) -> Vec<Rule> {
        let mut rules = Vec::new();
        // Cascade-layer registry, shared across every `@layer` at this level.
        let mut layer_names: HashMap<String, u32> = HashMap::new();
        let mut next_layer_rank: u32 = 0;
        loop {
            self.consume_whitespace();
            if self.eof() {
                break;
            }
            // Parse conditional rule blocks. The engine has one screen media
            // target, so screen/all queries participate and print is skipped.
            if self.next_char() == '@' {
                self.consume_char();
                let name = self.parse_identifier().to_ascii_lowercase();
                let prelude = self.consume_while(|c| c != '{' && c != ';');
                if self.eof() || self.next_char() == ';' {
                    // Statement form. `@layer a, b, c;` only declares layer order.
                    if name == "layer" {
                        for declared in prelude.split(',') {
                            let declared = declared.trim();
                            if !declared.is_empty() {
                                layer_rank(declared, &mut layer_names, &mut next_layer_rank);
                            }
                        }
                    }
                    if !self.eof() {
                        self.consume_char();
                    }
                    continue;
                }
                self.consume_char();
                let start = self.pos;
                let mut depth = 1usize;
                while !self.eof() && depth > 0 {
                    match self.consume_char() {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                let end = self.pos.saturating_sub(1);
                let applies = match name.as_str() {
                    "media" => media_query_applies(&prelude),
                    "supports" => supports_query(&prelude),
                    "layer" => true,
                    _ => false,
                };
                if applies && end >= start {
                    let mut inner = parse_css(self.input[start..end].to_string()).rules;
                    // Tag `@layer name { … }` rules with their layer rank. Only
                    // untagged rules are stamped, so nested layers keep theirs.
                    if name == "layer" {
                        let rank =
                            layer_rank(prelude.trim(), &mut layer_names, &mut next_layer_rank);
                        for rule in &mut inner {
                            if rule.layer.is_none() {
                                rule.layer = Some(rank);
                            }
                        }
                    }
                    rules.extend(inner);
                }
                continue;
            }
            rules.push(self.parse_rule());
        }
        rules
    }

    fn parse_rule(&mut self) -> Rule {
        Rule {
            selectors: self.parse_selectors(),
            declarations: self.parse_declarations(),
            layer: None,
        }
    }

    fn parse_selectors(&mut self) -> Vec<Selector> {
        let raw = self.consume_while(|c| c != '{');
        let mut selectors: Vec<Selector> = raw.split(',').map(parse_selector_text).collect();
        selectors.sort_by_key(|b| Reverse(b.specificity()));
        selectors
    }

    fn parse_declarations(&mut self) -> Vec<Declaration> {
        if !self.eof() && self.next_char() == '{' {
            self.consume_char();
        }
        let mut declarations = Vec::new();
        loop {
            self.consume_whitespace();
            if self.eof() || self.next_char() == '}' {
                if !self.eof() {
                    self.consume_char();
                }
                break;
            }
            declarations.extend(self.parse_declaration());
        }
        declarations
    }

    /// Parse one declaration, expanding shorthands into multiple declarations.
    fn parse_declaration(&mut self) -> Vec<Declaration> {
        let mut property_name = self.parse_identifier();
        if !property_name.starts_with("--") {
            property_name.make_ascii_lowercase();
        }
        if property_name.is_empty() {
            // Recovery: skip to next ';' or '}'
            self.consume_while(|c| c != ';' && c != '}');
            if !self.eof() && self.next_char() == ';' {
                self.consume_char();
            }
            return vec![];
        }
        self.consume_whitespace();
        if self.eof() || self.next_char() != ':' {
            self.consume_while(|c| c != ';' && c != '}');
            if !self.eof() && self.next_char() == ';' {
                self.consume_char();
            }
            return vec![];
        }
        self.consume_char(); // ':'
        self.consume_whitespace();

        // Capture the FULL raw value string (everything until ';' or '}')
        let raw_value = self.consume_declaration_value();
        let raw_value = raw_value.trim().to_string();

        self.consume_whitespace();
        if !self.eof() && self.next_char() == ';' {
            self.consume_char();
        }

        expand_declarations(&property_name, &raw_value)
    }
}

fn supports_query(prelude: &str) -> bool {
    let query = prelude.trim().to_ascii_lowercase();
    if let Some(inner) = query.strip_prefix("not ") {
        return !supports_query(inner.trim());
    }
    if query.contains(" and ") || query.contains(" or ") || query.starts_with("selector(") {
        return false;
    }
    let condition = query
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'))
        .unwrap_or(&query);
    let Some((property, value)) = condition.split_once(':') else {
        return false;
    };
    let property = property.trim();
    let value = value.trim();
    match property {
        "display" => matches!(
            value,
            "block" | "inline" | "none" | "flex" | "inline-flex" | "grid" | "inline-grid"
        ),
        "color" | "background" | "background-color" | "opacity" | "visibility" | "font-size"
        | "font-style" | "font-weight" | "text-align" | "text-decoration" | "width" | "height"
        | "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left"
        | "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
        | "border" | "border-width" | "border-style" | "border-color" | "position" | "top"
        | "right" | "bottom" | "left" | "flex-direction" | "flex-wrap" | "gap" => true,
        _ => false,
    }
}

/// Evaluate a comma-separated `@media` query list against the current viewport.
/// A comma is a logical OR, so the block applies if *any* query matches.
fn media_query_applies(prelude: &str) -> bool {
    let (vw, vh) = MEDIA_VIEWPORT.with(|v| v.get());
    prelude
        .split(',')
        .any(|query| media_query_matches(query, vw, vh))
}

/// Evaluate a single media query (space/`and`-joined type + feature list).
/// All parts must match; a leading `not` inverts the result.
fn media_query_matches(query: &str, vw: f32, vh: f32) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    let negate = lower.starts_with("not ") || lower == "not";
    let bytes = lower.as_bytes();
    let mut all_match = true;
    let mut i = 0;
    // Tokenize into `(feature)` groups and bare words. Handles both spaced and
    // minified (`(a)and(b)`) forms because `(` always starts a feature group.
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c == '(' {
            let start = i + 1;
            let mut depth = 1usize;
            i += 1;
            while i < bytes.len() && depth > 0 {
                match bytes[i] as char {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            let feature = lower[start..i.saturating_sub(1)].trim();
            if !media_feature_matches(feature, vw, vh) {
                all_match = false;
            }
        } else if c.is_whitespace() {
            i += 1;
        } else {
            let start = i;
            while i < bytes.len() {
                let ch = bytes[i] as char;
                if ch.is_whitespace() || ch == '(' {
                    break;
                }
                i += 1;
            }
            match &lower[start..i] {
                // Modifiers / joiners and screen-ish types: ignore or accept.
                "and" | "only" | "not" | "screen" | "all" => {}
                // Non-screen output types do not apply to our on-screen render.
                "print" | "speech" | "tty" | "tv" | "projection" | "handheld" | "braille"
                | "embossed" | "aural" => all_match = false,
                // Unknown media type — be permissive rather than drop content.
                _ => {}
            }
        }
    }
    all_match ^ negate
}

/// Evaluate one media feature such as `min-width: 768px` or `orientation: landscape`.
/// Width/height/orientation are evaluated precisely (these drive responsive
/// breakpoint contradictions); `prefers-color-scheme: dark` is false on our
/// light surface; other exotic features are permissive so width-gated compound
/// queries are not dropped over an unsupported feature.
fn media_feature_matches(feature: &str, vw: f32, vh: f32) -> bool {
    let mut parts = feature.splitn(2, ':');
    let name = parts.next().unwrap_or("").trim();
    let value = parts.next().unwrap_or("").trim();
    match name {
        "min-width" | "min-device-width" => vw >= parse_media_length(value),
        "max-width" | "max-device-width" => vw <= parse_media_length(value),
        "width" | "device-width" => (vw - parse_media_length(value)).abs() < 0.5,
        "min-height" | "min-device-height" => vh >= parse_media_length(value),
        "max-height" | "max-device-height" => vh <= parse_media_length(value),
        "height" | "device-height" => (vh - parse_media_length(value)).abs() < 0.5,
        "orientation" => {
            if value == "portrait" {
                vh >= vw
            } else {
                vw >= vh
            }
        }
        "prefers-color-scheme" => {
            let dark = MEDIA_PREFERS_DARK.with(Cell::get);
            (value == "dark" && dark) || (value == "light" && !dark)
        }
        _ => true,
    }
}

/// Parse a media-feature length (`768px`, `48rem`, `40em`, bare number) to px.
fn parse_media_length(value: &str) -> f32 {
    let value = value.trim();
    let (num, mult) = if let Some(n) = value.strip_suffix("px") {
        (n, 1.0)
    } else if let Some(n) = value.strip_suffix("rem") {
        (n, 16.0)
    } else if let Some(n) = value.strip_suffix("em") {
        (n, 16.0)
    } else {
        (value, 1.0)
    };
    num.trim().parse::<f32>().unwrap_or(0.0) * mult
}

/// Parse an `:nth-child()` argument (`odd`, `even`, `3`, `2n`, `2n+1`, `-n+3`)
/// into `(a, b)` for the `an + b` form. Returns `None` for unsupported syntax.
fn parse_nth(argument: &str) -> Option<(i64, i64)> {
    let arg = argument.trim().to_ascii_lowercase();
    match arg.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let arg: String = arg.chars().filter(|c| !c.is_whitespace()).collect();
    if arg.is_empty() {
        return None;
    }
    if let Some(n_pos) = arg.find('n') {
        let a = match &arg[..n_pos] {
            "" | "+" => 1,
            "-" => -1,
            other => other.parse::<i64>().ok()?,
        };
        let b_str = &arg[n_pos + 1..];
        let b = if b_str.is_empty() {
            0
        } else {
            b_str.parse::<i64>().ok()?
        };
        Some((a, b))
    } else {
        Some((0, arg.parse::<i64>().ok()?))
    }
}

/// Resolve a cascade-layer name to its rank, registering it (in declaration
/// order) if new. An empty name is an anonymous layer and always gets a fresh
/// rank. Later-declared layers get higher ranks (and therefore win).
fn layer_rank(name: &str, names: &mut HashMap<String, u32>, next: &mut u32) -> u32 {
    if name.is_empty() {
        let rank = *next;
        *next += 1;
        return rank;
    }
    if let Some(&rank) = names.get(name) {
        return rank;
    }
    let rank = *next;
    *next += 1;
    names.insert(name.to_string(), rank);
    rank
}

/// True when 1-based sibling `index` satisfies the `an + b` pattern `(a, b)`.
pub fn nth_matches((a, b): (i64, i64), index: i64) -> bool {
    if a == 0 {
        index == b
    } else {
        let offset = index - b;
        offset % a == 0 && offset / a >= 0
    }
}

// ============================================================================
// Public API
// ============================================================================

fn parse_selector_text(raw: &str) -> Selector {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let (raw, pseudo_element) = if lower.ends_with("::before") {
        (
            &trimmed[..trimmed.len() - "::before".len()],
            Some(PseudoElement::Before),
        )
    } else if lower.ends_with("::after") {
        (
            &trimmed[..trimmed.len() - "::after".len()],
            Some(PseudoElement::After),
        )
    } else if lower.ends_with(":before") {
        (
            &trimmed[..trimmed.len() - ":before".len()],
            Some(PseudoElement::Before),
        )
    } else if lower.ends_with(":after") {
        (
            &trimmed[..trimmed.len() - ":after".len()],
            Some(PseudoElement::After),
        )
    } else {
        (trimmed, None)
    };
    // Until these selector families are implemented, rejecting them is much
    // safer than broadening `[disabled]` into `*` or `:hover` into its base.
    if raw.chars().any(|c| matches!(c, '+' | '~')) {
        return Selector {
            parts: Vec::new(),
            combinators: Vec::new(),
            pseudo_element,
            supported: false,
        };
    }

    let mut parts = Vec::new();
    let mut combinators = Vec::new();
    let mut current = String::new();
    let mut pending = Combinator::Descendant;

    let push_current = |current: &mut String,
                        parts: &mut Vec<SimpleSelector>,
                        combinators: &mut Vec<Combinator>,
                        pending: Combinator| {
        if current.trim().is_empty() {
            return;
        }
        let mut parser = CssParser {
            pos: 0,
            input: current.trim().to_string(),
        };
        let simple = parser.parse_simple_selector();
        if !parts.is_empty() {
            combinators.push(pending);
        }
        parts.push(simple);
        current.clear();
    };

    let chars: Vec<char> = raw.trim().chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '>' => {
                push_current(&mut current, &mut parts, &mut combinators, pending);
                pending = Combinator::Child;
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
            }
            c if c.is_whitespace() => {
                push_current(&mut current, &mut parts, &mut combinators, pending);
                if pending != Combinator::Child {
                    pending = Combinator::Descendant;
                }
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
            }
            c => {
                current.push(c);
                i += 1;
            }
        }
    }
    push_current(&mut current, &mut parts, &mut combinators, pending);

    let supported = !parts.is_empty()
        && combinators.len() + 1 == parts.len()
        && parts.iter().all(|p| {
            !p.unsupported
                && (p.tag_name.is_some()
                    || p.id.is_some()
                    || !p.class.is_empty()
                    || !p.attributes.is_empty()
                    || p.root_only
                    || !p.negations.is_empty())
        });
    Selector {
        parts,
        combinators,
        pseudo_element,
        supported,
    }
}

/// Parse a CSS source string into a `Stylesheet`.
pub fn parse_css(source: String) -> Stylesheet {
    let clean_source = strip_css_comments(&source);
    let mut parser = CssParser {
        pos: 0,
        input: clean_source,
    };
    Stylesheet {
        rules: parser.parse_rules(),
    }
}

/// Parse an inline `style="..."` attribute value into declarations.
/// This handles shorthand expansion and all value types.
pub fn parse_inline_style(style_str: &str) -> Vec<Declaration> {
    let clean_style = strip_css_comments(style_str);
    let mut parser = CssParser {
        pos: 0,
        input: clean_style,
    };
    let mut declarations = Vec::new();
    loop {
        parser.consume_whitespace();
        if parser.eof() {
            break;
        }
        declarations.extend(parser.parse_declaration());
    }
    declarations
}

/// Strip all CSS comments `/* ... */` from a string.
pub fn strip_css_comments(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut quote = None;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if escaped {
            result.push(c);
            escaped = false;
        } else if c == '\\' {
            result.push(c);
            escaped = true;
        } else if let Some(active_quote) = quote {
            result.push(c);
            if c == active_quote {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
            result.push(c);
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next(); // consume '*'
            while let Some(c2) = chars.next() {
                if c2 == '*' && chars.peek() == Some(&'/') {
                    chars.next(); // consume '/'
                    break;
                }
            }
        } else {
            result.push(c);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_combinators_and_important_priority() {
        let sheet = parse_css("main .card > span.title { color: red !important; }".into());
        let selector = &sheet.rules[0].selectors[0];
        assert!(selector.supported);
        assert_eq!(selector.parts.len(), 3);
        assert_eq!(
            selector.combinators,
            vec![Combinator::Descendant, Combinator::Child]
        );
        assert!(sheet.rules[0].declarations[0].important);
    }

    #[test]
    fn unsupported_selectors_are_not_broadened() {
        let sheet = parse_css("button:hover { color: red; } [disabled] { color: blue; }".into());
        assert!(!sheet.rules[0].selectors[0].supported);
        assert!(sheet.rules[1].selectors[0].supported);
    }

    #[test]
    fn supports_root_and_simple_not_without_broadening_unknown_pseudos() {
        // `:hover` remains an unsupported (dynamic) pseudo — it must not be
        // broadened into a bare `li`. (`:first-child` is now supported and
        // covered by its own structural-pseudo test.)
        let sheet = parse_css(
            ":root { --brand: #123456; } .card:not(.muted) { color: var(--brand); } li:hover { color:red }".into(),
        );
        assert!(sheet.rules[0].selectors[0].supported);
        assert!(sheet.rules[0].selectors[0].parts[0].root_only);
        assert!(sheet.rules[1].selectors[0].supported);
        assert_eq!(sheet.rules[1].selectors[0].parts[0].negations.len(), 1);
        assert!(!sheet.rules[2].selectors[0].supported);
    }

    #[test]
    fn resolves_custom_properties_fallbacks_cycles_and_reducible_calc() {
        let mut properties = HashMap::new();
        properties.insert("--gap".into(), Value::Keyword("10px".into()));
        properties.insert("--a".into(), Value::Keyword("var(--b)".into()));
        properties.insert("--b".into(), Value::Keyword("var(--a)".into()));

        assert_eq!(
            resolve_css_value(
                &Value::Keyword("calc(var(--gap) + 6px)".into()),
                &properties
            ),
            Some(Value::Length(16.0, Unit::Px))
        );
        assert_eq!(
            resolve_css_value(
                &Value::Keyword("var(--missing, #ff0000)".into()),
                &properties
            ),
            Some(Value::ColorValue(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            }))
        );
        assert!(resolve_css_value(&Value::Keyword("var(--a)".into()), &properties).is_none());
    }

    #[test]
    fn mixed_unit_calc_is_retained_as_a_calc_value() {
        let props = HashMap::new();
        assert_eq!(
            resolve_css_value(&Value::Keyword("calc(100% - 20px)".into()), &props),
            Some(Value::Calc {
                percent: 100.0,
                px: -20.0
            })
        );
        assert_eq!(
            resolve_css_value(&Value::Keyword("calc(50% + 10px)".into()), &props),
            Some(Value::Calc {
                percent: 50.0,
                px: 10.0
            })
        );
        // Pure-absolute still reduces to a plain Length.
        assert_eq!(
            resolve_css_value(&Value::Keyword("calc(10px + 6px)".into()), &props),
            Some(Value::Length(16.0, Unit::Px))
        );
        // Pure-percentage reduces to a percentage Length.
        assert_eq!(
            resolve_css_value(&Value::Keyword("calc(80% - 30%)".into()), &props),
            Some(Value::Length(50.0, Unit::Percent))
        );
    }

    #[test]
    fn supports_blocks_only_apply_for_features_the_engine_claims() {
        let sheet = parse_css(
            "@supports (display:flex) { .yes { color:green } } @supports (display:grid) { .no { color:red } }".into(),
        );
        assert_eq!(sheet.rules.len(), 2);
        assert!(sheet.rules[0].selectors[0].supported);
    }

    #[test]
    fn media_queries_respect_live_viewport_and_skip_contradictions() {
        let css = "@media (min-width:1024px) { .desktop { color:green } } \
                   @media (max-width:600px) { .mobile { color:red } } \
                   @media print { .paper { color:blue } }";

        // Wide screen: only the desktop breakpoint applies; the mobile and print
        // blocks are dropped instead of all applying together.
        set_media_viewport(1280.0, 720.0);
        let sheet = parse_css(css.to_string());
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].selectors[0].parts[0].class, vec!["desktop"]);

        // Narrow screen: the same stylesheet flips to the mobile block only.
        set_media_viewport(480.0, 800.0);
        let sheet = parse_css(css.to_string());
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].selectors[0].parts[0].class, vec!["mobile"]);

        // A compound range and an OR list both evaluate against the viewport.
        set_media_viewport(800.0, 600.0);
        let sheet = parse_css(
            "@media (min-width:768px) and (max-width:1024px) { .tablet { color:red } } \
             @media (max-width:200px), (min-width:700px) { .either { color:red } }"
                .to_string(),
        );
        assert_eq!(sheet.rules.len(), 2);

        set_media_prefers_dark(true);
        let sheet = parse_css(
            "@media (prefers-color-scheme:dark) { .dark { color:white } } \
             @media (prefers-color-scheme:light) { .light { color:black } }"
                .to_string(),
        );
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].selectors[0].parts[0].class, vec!["dark"]);
        set_media_prefers_dark(false);
    }

    #[test]
    fn complex_values_do_not_desynchronize_following_declarations() {
        let sheet = parse_css(
            ".icon { background-image:url(\"data:image/svg+xml;a/*literal*/b\"); color:#123456; width:20px }".into(),
        );
        let declarations = &sheet.rules[0].declarations;
        assert_eq!(declarations.len(), 3);
        assert!(matches!(
            declarations.iter().find(|declaration| declaration.name == "color").map(|declaration| &declaration.value),
            Some(Value::ColorValue(color)) if color.r == 0x12 && color.g == 0x34 && color.b == 0x56
        ));
        assert!(matches!(
            declarations
                .iter()
                .find(|declaration| declaration.name == "width")
                .map(|declaration| &declaration.value),
            Some(Value::Length(20.0, Unit::Px))
        ));
    }
}
