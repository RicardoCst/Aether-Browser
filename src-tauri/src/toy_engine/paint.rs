//! Painter — walks a `SerializableBox` tree and emits `PaintCommand`s.
//!
//! Each box contributes up to three layers (back-to-front):
//!   1. A background fill rectangle (from CSS background-color).
//!   2. An image element (for `<img>` tags).
//!   3. Text content for leaf boxes, word-wrapped to the content width.
//!
//! Font metrics come from `text_metrics` (per-glyph Helvetica/Helvetica-Bold
//! advance tables; no shaping). Line height defaults to `font_size × 1.2`.

use crate::toy_engine::serialize::SerializableBox;

// ============================================================================
// Paint Commands
// ============================================================================

/// RGBA tuple `(r, g, b, a)`.
pub type Rgba = (u8, u8, u8, u8);

/// A single paint command, ordered back-to-front.
#[derive(Debug)]
pub enum PaintCommand {
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Rgba,
    },
    FillRoundedRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Rgba,
    },
    DrawLinearGradient {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        angle_degrees: f32,
        stops: Vec<Rgba>,
    },
    DrawBoxShadow {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        offset_x: f32,
        offset_y: f32,
        blur: f32,
        spread: f32,
        color: Rgba,
    },
    PushClip {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    },
    PopClip,
    StrokeRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Rgba,
        stroke_width: f32,
        dasharray: Option<String>,
    },
    DrawText {
        x: f32,
        y: f32,
        max_width: f32,
        text: String,
        font_size: f32,
        letter_spacing: f32,
        color: Rgba,
        bold: bool,
        italic: bool,
        underline: bool,
        block_x: Option<f32>,
        text_align: Option<String>,
        link_url: Option<String>,
        /// True when this command is a single inline word-fragment. Fragments
        /// on the same visual line are grouped into one selectable `<text>`
        /// element by the SVG backend so double-click and copy behave normally.
        is_fragment: bool,
    },
    DrawImage {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        url: String,
        opacity: f32,
    },
}

// ============================================================================
// Painter
// ============================================================================

/// Recursively walk the box tree and push paint commands (back-to-front).
pub fn paint_box(b: &SerializableBox, commands: &mut Vec<PaintCommand>) {
    paint_box_with_marker(b, commands, None, 1.0);
}

fn paint_box_with_marker(
    b: &SerializableBox,
    commands: &mut Vec<PaintCommand>,
    marker: Option<String>,
    inherited_opacity: f32,
) {
    let opacity = (inherited_opacity * b.opacity).clamp(0.0, 1.0);
    if !b.visible {
        for child in &b.children {
            paint_box_with_marker(child, commands, None, opacity);
        }
        return;
    }
    let x = b.rect.x;
    let y = b.rect.y;
    let w = b.rect.width;
    let h = b.rect.height;

    // Shadows paint behind the box background. Phase 2 supports the common
    // single, non-inset shadow form; unsupported extra layers are ignored.
    if let Some(shadow) = b.box_shadow.as_deref().and_then(parse_box_shadow) {
        let mut shadow = shadow;
        shadow.color.3 = (shadow.color.3 as f32 * opacity) as u8;
        let rect = b.border_rect.as_ref().unwrap_or(&b.rect);
        commands.push(PaintCommand::DrawBoxShadow {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            radius: b.border_radius.unwrap_or(0.0),
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur: shadow.blur,
            spread: shadow.spread,
            color: shadow.color,
        });
    }

    // 1. Background covers the padding box, as CSS requires.
    if w > 0.0 && h > 0.0 {
        if let Some(bg) = b.background_color {
            if bg[3] > 0 {
                let rect = b.background_rect.as_ref().unwrap_or(&b.rect);
                let color = (bg[0], bg[1], bg[2], (bg[3] as f32 * opacity) as u8);
                if let Some(radius) = b.border_radius.filter(|radius| *radius > 0.0) {
                    commands.push(PaintCommand::FillRoundedRect {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        radius,
                        color,
                    });
                } else {
                    commands.push(PaintCommand::FillRect {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        color,
                    });
                }
            }
        }
        if let Some(background) = b.background_image.as_deref() {
            let rect = b.background_rect.as_ref().unwrap_or(&b.rect);
            if let Some((angle_degrees, mut stops)) = parse_linear_gradient(background) {
                for stop in &mut stops {
                    stop.3 = (stop.3 as f32 * opacity) as u8;
                }
                commands.push(PaintCommand::DrawLinearGradient {
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                    radius: b.border_radius.unwrap_or(0.0),
                    angle_degrees,
                    stops,
                });
            } else if let Some(url) = extract_css_url(background) {
                // Network CSS images are embedded by the loader before they
                // reach SVG. Refuse raw remote URLs to preserve that boundary.
                if url.starts_with("data:image/") {
                    commands.push(PaintCommand::DrawImage {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        url,
                        opacity,
                    });
                }
            }
        }
    }

    // Paint individual border edges so asymmetric widths remain accurate.
    if let (Some(rect), Some(widths), Some(color)) =
        (&b.border_rect, b.border_widths, b.border_color)
    {
        let [top, right, bottom, left] = widths;
        let rgba = (
            color[0],
            color[1],
            color[2],
            (color[3] as f32 * opacity) as u8,
        );
        let non_solid = matches!(
            b.border_style.as_deref(),
            Some("dashed" | "dotted" | "double")
        );
        if non_solid && top > 0.0 && top == right && top == bottom && top == left {
            let dasharray = match b.border_style.as_deref() {
                Some("dotted") => Some(format!("{} {}", top, top * 1.5)),
                Some("dashed") => Some(format!("{} {}", top * 3.0, top * 2.0)),
                Some("double") => Some(format!("{} {}", top, top)),
                _ => None,
            };
            commands.push(PaintCommand::StrokeRect {
                x: rect.x + top / 2.0,
                y: rect.y + top / 2.0,
                width: (rect.width - top).max(0.0),
                height: (rect.height - top).max(0.0),
                color: rgba,
                stroke_width: top,
                dasharray,
            });
        } else if top > 0.0 {
            commands.push(PaintCommand::FillRect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: top,
                color: rgba,
            });
        }
        if !non_solid && right > 0.0 {
            commands.push(PaintCommand::FillRect {
                x: rect.x + rect.width - right,
                y: rect.y,
                width: right,
                height: rect.height,
                color: rgba,
            });
        }
        if !non_solid && bottom > 0.0 {
            commands.push(PaintCommand::FillRect {
                x: rect.x,
                y: rect.y + rect.height - bottom,
                width: rect.width,
                height: bottom,
                color: rgba,
            });
        }
        if !non_solid && left > 0.0 {
            commands.push(PaintCommand::FillRect {
                x: rect.x,
                y: rect.y,
                width: left,
                height: rect.height,
                color: rgba,
            });
        }
    }

    // 2. Image — for <img> elements with a src URL
    if let Some(ref url) = b.image_url {
        if w > 0.0 && h > 0.0 && !url.is_empty() {
            commands.push(PaintCommand::DrawImage {
                x,
                y,
                width: w,
                height: h,
                url: url.clone(),
                opacity,
            });
        }
    }

    // 3. Recurse — children paint on top. Stable z-index sorting approximates
    // positioned painting order until full stacking contexts arrive.
    if b.overflow_hidden {
        let rect = b.background_rect.as_ref().unwrap_or(&b.rect);
        commands.push(PaintCommand::PushClip {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            radius: b.border_radius.unwrap_or(0.0),
        });
    }
    let mut ordered_children: Vec<_> = b.children.iter().enumerate().collect();
    ordered_children.sort_by_key(|(source_index, child)| (child.z_index, *source_index));
    for &(index, child) in ordered_children
        .iter()
        .filter(|(_, child)| child.z_index <= 0)
    {
        let child_marker = if child.tag_name.as_deref() == Some("li") {
            match b.tag_name.as_deref() {
                Some("ol") => Some(format!("{}.", index + 1)),
                Some("ul") => Some("•".to_string()),
                _ => None,
            }
        } else {
            None
        };
        paint_box_with_marker(child, commands, child_marker, opacity);
    }

    // 3.5. List Bullets
    if let Some(marker) = marker {
        let font_size = b.font_size.unwrap_or(14.0);
        let tc = b.text_color.unwrap_or([20, 20, 20, 255]);
        commands.push(PaintCommand::DrawText {
            x: (x - 20.0).max(0.0),
            y: y + crate::toy_engine::text_metrics::baseline_offset(font_size, font_size * 1.2),
            max_width: 20.0,
            text: marker,
            font_size,
            letter_spacing: b.letter_spacing,
            color: (tc[0], tc[1], tc[2], (tc[3] as f32 * opacity) as u8),
            bold: false,
            italic: false,
            underline: false,
            block_x: None,
            text_align: b.text_align.clone(),
            link_url: None,
            is_fragment: false,
        });
    }

    // 4. Text fragments produced by inline layout. Each word has exact flow
    // coordinates, so nested inline elements can share the remainder of a line.
    if !b.text_fragments.is_empty() && b.image_url.is_none() {
        let font_size = b.font_size.unwrap_or(14.0);
        let bold = b.font_weight_bold.unwrap_or(false);
        let tc = b.text_color.unwrap_or([20, 20, 20, 255]);
        for fragment in &b.text_fragments {
            commands.push(PaintCommand::DrawText {
                x: fragment.rect.x,
                y: fragment.rect.y
                    + crate::toy_engine::text_metrics::baseline_offset(
                        font_size,
                        fragment.rect.height,
                    ),
                max_width: fragment.rect.width + 0.5,
                text: fragment.text.clone(),
                font_size,
                letter_spacing: b.letter_spacing,
                color: (tc[0], tc[1], tc[2], (tc[3] as f32 * opacity) as u8),
                bold,
                italic: b.font_style_italic.unwrap_or(false),
                underline: b.text_decoration_underline.unwrap_or(false),
                block_x: None,
                text_align: None,
                link_url: b.link_url.clone(),
                is_fragment: true,
            });
        }
    // 5. Legacy single-fragment text for boxes outside inline formatting.
    } else if b.children.is_empty() && b.image_url.is_none() {
        if let Some(ref text) = b.text_content {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                // Use CSS font-size if available, else fallback by tag
                let font_size: f32 = b.font_size.unwrap_or_else(|| {
                    let is_heading = b
                        .tag_name
                        .as_deref()
                        .map(|t| matches!(t, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"))
                        .unwrap_or(false);
                    if is_heading {
                        20.0
                    } else {
                        14.0
                    }
                });
                let bold = b.font_weight_bold.unwrap_or_else(|| {
                    b.tag_name
                        .as_deref()
                        .map(|t| {
                            matches!(t, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "b" | "strong")
                        })
                        .unwrap_or(false)
                });
                let tc = b.text_color.unwrap_or([20, 20, 20, 255]);

                // Compute text x-position based on text-align
                let text_width_est = crate::toy_engine::text_metrics::measure_str(
                    trimmed,
                    font_size,
                    crate::toy_engine::text_metrics::FontStyle {
                        monospace: false,
                        bold,
                    },
                ) + b.letter_spacing
                    * trimmed.chars().count().saturating_sub(1) as f32;
                // Layout already assigned the exact measured fragment width.
                // Shrinking it here caused the final word of otherwise
                // single-line fragments to wrap into the following line.
                let container_w = w.max(0.0);
                let text_x = match b.text_align.as_deref() {
                    Some("center") => {
                        let offset = ((container_w - text_width_est) / 2.0).max(0.0);
                        x + offset
                    }
                    Some("right") => {
                        let offset = (container_w - text_width_est).max(0.0);
                        x + offset
                    }
                    _ => x,
                };

                commands.push(PaintCommand::DrawText {
                    x: text_x,
                    y: y + crate::toy_engine::text_metrics::baseline_offset(
                        font_size,
                        font_size * 1.2,
                    ),
                    max_width: container_w,
                    text: trimmed.to_string(),
                    font_size,
                    letter_spacing: b.letter_spacing,
                    color: (tc[0], tc[1], tc[2], (tc[3] as f32 * opacity) as u8),
                    bold,
                    italic: b.font_style_italic.unwrap_or(false),
                    underline: b.text_decoration_underline.unwrap_or(false),
                    block_x: b.block_container_x,
                    text_align: b.text_align.clone(),
                    link_url: b.link_url.clone(),
                    is_fragment: false,
                });
            }
        }
    }
    // Positive positioned layers paint above the element's in-flow text while
    // remaining trapped inside this stacking-context subtree.
    for &(index, child) in ordered_children
        .iter()
        .filter(|(_, child)| child.z_index > 0)
    {
        let child_marker = if child.tag_name.as_deref() == Some("li") {
            match b.tag_name.as_deref() {
                Some("ol") => Some(format!("{}.", index + 1)),
                Some("ul") => Some("•".to_string()),
                _ => None,
            }
        } else {
            None
        };
        paint_box_with_marker(child, commands, child_marker, opacity);
    }
    if b.overflow_hidden {
        commands.push(PaintCommand::PopClip);
    }
}

struct ParsedShadow {
    offset_x: f32,
    offset_y: f32,
    blur: f32,
    spread: f32,
    color: Rgba,
}

fn parse_px(token: &str) -> Option<f32> {
    token.trim().trim_end_matches("px").parse().ok()
}

fn parse_color(token: &str) -> Option<Rgba> {
    let token = token.trim();
    if let Some(hex) = token.strip_prefix('#') {
        let expand = |index: usize| {
            u8::from_str_radix(&hex[index..index + 1], 16)
                .ok()
                .map(|n| n * 17)
        };
        return match hex.len() {
            3 => Some((expand(0)?, expand(1)?, expand(2)?, 255)),
            6 | 8 => Some((
                u8::from_str_radix(&hex[0..2], 16).ok()?,
                u8::from_str_radix(&hex[2..4], 16).ok()?,
                u8::from_str_radix(&hex[4..6], 16).ok()?,
                if hex.len() == 8 {
                    u8::from_str_radix(&hex[6..8], 16).ok()?
                } else {
                    255
                },
            )),
            _ => None,
        };
    }
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
        let inner = token[token.find('(')? + 1..].trim_end_matches(')');
        let parts: Vec<_> = inner.split(',').map(str::trim).collect();
        let channel = |index: usize| {
            parts
                .get(index)?
                .parse::<f32>()
                .ok()
                .map(|n| n.clamp(0.0, 255.0) as u8)
        };
        let alpha = parts
            .get(3)
            .and_then(|value| value.parse::<f32>().ok())
            .map(|value| (value.clamp(0.0, 1.0) * 255.0) as u8)
            .unwrap_or(255);
        return Some((channel(0)?, channel(1)?, channel(2)?, alpha));
    }
    Some(match lower.as_str() {
        "transparent" => (0, 0, 0, 0),
        "white" => (255, 255, 255, 255),
        "red" => (255, 0, 0, 255),
        "green" => (0, 128, 0, 255),
        "blue" => (0, 0, 255, 255),
        "gray" | "grey" => (128, 128, 128, 255),
        "black" => (0, 0, 0, 255),
        _ => return None,
    })
}

fn split_css_arguments(value: &str) -> Vec<&str> {
    let mut depth = 0_i32;
    let mut start = 0;
    let mut result = Vec::new();
    for (index, ch) in value.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                result.push(value[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    result.push(value[start..].trim());
    result
}

fn parse_linear_gradient(value: &str) -> Option<(f32, Vec<Rgba>)> {
    let lower = value.to_ascii_lowercase();
    let start = lower.find("linear-gradient(")? + "linear-gradient(".len();
    let inner = &value[start..value.rfind(')')?];
    let mut parts = split_css_arguments(inner);
    let angle = parts
        .first()
        .and_then(|part| part.trim().strip_suffix("deg"))
        .and_then(|angle| angle.trim().parse().ok())
        .inspect(|_| {
            parts.remove(0);
        })
        .unwrap_or(180.0);
    let stops: Vec<_> = parts
        .into_iter()
        .filter_map(|part| parse_color(part.split_ascii_whitespace().next()?))
        .collect();
    (stops.len() >= 2).then_some((angle, stops))
}

fn parse_box_shadow(value: &str) -> Option<ParsedShadow> {
    if value.to_ascii_lowercase().contains("inset") {
        return None;
    }
    let color = split_css_arguments(value)
        .first()
        .and_then(|layer| {
            let color_start = layer
                .find('#')
                .or_else(|| layer.to_ascii_lowercase().find("rgb("));
            color_start.and_then(|start| parse_color(&layer[start..]))
        })
        .or_else(|| value.split_ascii_whitespace().find_map(parse_color))
        .unwrap_or((0, 0, 0, 85));
    let lengths: Vec<_> = value
        .split_ascii_whitespace()
        .filter_map(parse_px)
        .collect();
    if lengths.len() < 2 {
        return None;
    }
    Some(ParsedShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        color,
    })
}

fn extract_css_url(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let start = lower.find("url(")? + 4;
    let end = value[start..].find(')')? + start;
    Some(
        value[start..end]
            .trim()
            .trim_matches(['\"', '\''])
            .to_string(),
    )
}

// ============================================================================
// Text wrapping helper
// ============================================================================

/// Word-wrap `text` so that no line exceeds `max_width` pixels.
pub fn wrap_text(text: &str, max_width: f32, ch_width: f32) -> Vec<String> {
    if max_width <= 0.0 || ch_width <= 0.0 {
        return vec![text.to_string()];
    }
    let max_chars = ((max_width / ch_width).floor() as usize).max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let mut chunks = Vec::new();
        let chars: Vec<char> = word.chars().collect();
        if chars.len() > max_chars {
            chunks.extend(
                chars
                    .chunks(max_chars)
                    .map(|chunk| chunk.iter().collect::<String>()),
            );
        } else {
            chunks.push(word.to_string());
        }
        for word in chunks {
            if current.is_empty() {
                current.push_str(&word);
            } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
                current.push(' ');
                current.push_str(&word);
            } else {
                lines.push(current.clone());
                current = word;
            }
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
    use crate::toy_engine::pipeline::render_pipeline;
    use crate::toy_engine::serialize::SerializableBox;

    #[test]
    fn paints_background_and_each_border_edge() {
        let json = render_pipeline(
            "<div style='display:block;width:100px;height:20px;padding:5px;border:2px solid red;background:blue'></div>".into(),
            String::new(), None, String::new(), None,
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let mut commands = Vec::new();
        paint_box(&root, &mut commands);
        let fills = commands
            .iter()
            .filter(|c| matches!(c, PaintCommand::FillRect { .. }))
            .count();
        assert_eq!(fills, 5);
    }

    #[test]
    fn paints_rounded_gradient_and_shadow_layers() {
        let json = render_pipeline(
            "<div style='display:block;width:120px;height:40px;border-radius:8px;background-image:linear-gradient(90deg, #ff0000, #0000ff);box-shadow:3px 4px 6px #00000080'></div>".into(),
            String::new(), None, String::new(), None,
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let mut commands = Vec::new();
        paint_box(&root, &mut commands);
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::DrawLinearGradient { radius, .. } if (*radius - 8.0).abs() < 0.01)));
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::DrawBoxShadow { blur, .. } if (*blur - 6.0).abs() < 0.01)));
        let svg = crate::toy_engine::svg_backend::commands_to_svg(&commands, 200.0, 100.0);
        assert!(svg.contains("<linearGradient"));
        assert!(svg.contains("rx=\"8.0\""));
        assert!(svg.contains("<feGaussianBlur"));
    }

    #[test]
    fn clips_overflow_and_orders_children_by_z_index() {
        let json = render_pipeline(
            "<div style='display:block;width:100px;height:30px;overflow:hidden'><i style='display:block;width:10px;height:10px;background:red;z-index:2'></i><b style='display:block;width:10px;height:10px;background:blue;z-index:1'></b></div>".into(),
            String::new(), None, String::new(), None,
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let mut commands = Vec::new();
        paint_box(&root, &mut commands);
        let push = commands
            .iter()
            .position(|command| matches!(command, PaintCommand::PushClip { .. }))
            .unwrap();
        let pop = commands
            .iter()
            .position(|command| matches!(command, PaintCommand::PopClip))
            .unwrap();
        assert!(push < pop);
        let child_colours: Vec<_> = commands[push..pop]
            .iter()
            .filter_map(|command| match command {
                PaintCommand::FillRect { color, .. } => Some(*color),
                _ => None,
            })
            .collect();
        let blue = child_colours
            .iter()
            .position(|color| color.2 == 255)
            .unwrap();
        let red = child_colours
            .iter()
            .position(|color| color.0 == 255)
            .unwrap();
        assert!(blue < red);
    }

    #[test]
    fn positive_z_layer_paints_after_in_flow_text() {
        let json = render_pipeline(
            "<div style='display:block;position:relative'><p style='display:block'>normal</p><span style='display:block;position:absolute;z-index:2;width:10px;height:10px;background:red'></span></div>".into(),
            String::new(), None, String::new(), None,
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let mut commands = Vec::new();
        paint_box(&root, &mut commands);
        let text = commands
            .iter()
            .position(|command| matches!(command, PaintCommand::DrawText { .. }))
            .unwrap();
        let positive = commands
            .iter()
            .rposition(|command| matches!(command, PaintCommand::FillRect { color, .. } if color.0 == 255 && color.1 == 0))
            .unwrap();
        assert!(positive > text);
    }
}
