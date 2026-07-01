//! Painter — walks a `SerializableBox` tree and emits `PaintCommand`s.
//!
//! Each box contributes up to three layers (back-to-front):
//!   1. A background fill rectangle (from CSS background-color).
//!   2. An image element (for `<img>` tags).
//!   3. Text content for leaf boxes, word-wrapped to the content width.
//!
//! Font metrics are approximated (no real shaping):
//!   ch_width    ≈ font_size × 0.52
//!   line_height ≈ font_size × 1.2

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

    // 1. Background covers the padding box, as CSS requires.
    if w > 0.0 && h > 0.0 {
        if let Some(bg) = b.background_color {
            if bg[3] > 0 {
                let rect = b.background_rect.as_ref().unwrap_or(&b.rect);
                commands.push(PaintCommand::FillRect {
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                    color: (bg[0], bg[1], bg[2], (bg[3] as f32 * opacity) as u8),
                });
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

    // 3. Recurse — children paint on top
    for (index, child) in b.children.iter().enumerate() {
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
            y: y + font_size,
            max_width: 20.0,
            text: marker,
            font_size,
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
                y: fragment.rect.y + font_size,
                max_width: fragment.rect.width + 0.5,
                text: fragment.text.clone(),
                font_size,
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
                let text_width_est = trimmed.chars().count() as f32 * font_size * 0.52;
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
                    y: y + font_size,
                    max_width: container_w,
                    text: trimmed.to_string(),
                    font_size,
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
}
