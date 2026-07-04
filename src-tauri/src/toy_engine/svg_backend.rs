//! SVG Backend — converts a `PaintCommand` list into an SVG document string.
//!
//! This is one possible backend.  A future `skia_backend.rs` or
//! `wgpu_backend.rs` would consume the same `Vec<PaintCommand>` and produce
//! raster pixels instead — the painter itself stays untouched.

use crate::toy_engine::paint::paint_box;
use crate::toy_engine::paint::PaintCommand;
use crate::toy_engine::serialize::SerializableBox;
use crate::toy_engine::text_metrics::{measure_str, wrap_text_measured, FontStyle};
use std::collections::{HashMap, HashSet};

// ============================================================================
// SVG rendering
// ============================================================================

/// Escape special XML/SVG characters.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Emit one visual line of inline word-fragments as a single selectable
/// `<text>` element. Each word becomes a `<tspan>` positioned at its exact flow
/// coordinate, carries its own style (weight/italic/underline/size/colour), and
/// keeps a trailing space in its text content so copying the selection yields
/// normal space-separated words. `xml:space="preserve"` keeps those spaces in
/// the DOM. Linked words wrap their `<tspan>` in an `<a>` so clicks still work.
fn emit_fragment_line(svg: &mut String, commands: &[PaintCommand], indices: &[usize]) {
    let mut frags: Vec<&PaintCommand> = indices.iter().map(|&i| &commands[i]).collect();
    frags.sort_by(|a, b| {
        let ax = match a {
            PaintCommand::DrawText { x, .. } => *x,
            _ => 0.0,
        };
        let bx = match b {
            PaintCommand::DrawText { x, .. } => *x,
            _ => 0.0,
        };
        ax.partial_cmp(&bx).unwrap_or(std::cmp::Ordering::Equal)
    });

    svg.push_str("  <text xml:space=\"preserve\">\n");
    for frag in frags {
        if let PaintCommand::DrawText {
            x,
            y,
            text,
            font_size,
            letter_spacing,
            color: (r, g, b, a),
            bold,
            italic,
            underline,
            link_url,
            ..
        } = frag
        {
            let opacity = *a as f32 / 255.0;
            let weight = if *bold { "bold" } else { "normal" };
            let style = if *italic { "italic" } else { "normal" };
            let decoration = if *underline { "underline" } else { "none" };
            if let Some(url) = link_url {
                svg.push_str(&format!(
                    "    <a href=\"{}\" target=\"_self\">",
                    xml_escape(url)
                ));
            }
            svg.push_str(&format!(
                "<tspan x=\"{x:.1}\" y=\"{y:.1}\" font-size=\"{fs:.1}\" font-weight=\"{fw}\" \
                 font-style=\"{style}\" letter-spacing=\"{letter_spacing:.2}\" text-decoration=\"{decoration}\" fill=\"rgb({r},{g},{b})\" \
                 fill-opacity=\"{op:.3}\">{text} </tspan>",
                x = x,
                y = y,
                fs = font_size,
                letter_spacing = letter_spacing,
                fw = weight,
                style = style,
                decoration = decoration,
                r = r,
                g = g,
                b = b,
                op = opacity,
                text = xml_escape(text),
            ));
            if link_url.is_some() {
                svg.push_str("</a>");
            }
            svg.push('\n');
        }
    }
    svg.push_str("  </text>\n");
}

/// Convert a command list into a complete SVG document string.
pub fn commands_to_svg(
    commands: &[PaintCommand],
    viewport_width: f32,
    viewport_height: f32,
) -> String {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
              xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
              width=\"{w}\" height=\"{h}\" \
              viewBox=\"0 0 {w} {h}\" \
              style=\"background:#fff;font-family:sans-serif\">\n",
        w = viewport_width,
        h = viewport_height,
    );

    // Pre-index inline word-fragments by their visual line (keyed on the line's
    // top y = baseline − font_size). Every fragment sharing a line is emitted as
    // one <text> element with a <tspan> per word, so the whole line selects and
    // copies as continuous, space-separated text instead of hundreds of isolated
    // one-word <text> nodes.
    let mut fragment_lines: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, cmd) in commands.iter().enumerate() {
        if let PaintCommand::DrawText {
            is_fragment: true,
            y,
            ..
        } = cmd
        {
            let key = y.round() as i64;
            fragment_lines.entry(key).or_default().push(i);
        }
    }
    let mut emitted_lines: HashSet<i64> = HashSet::new();

    if commands.iter().any(|command| {
        matches!(
            command,
            PaintCommand::DrawLinearGradient { .. } | PaintCommand::DrawBoxShadow { .. }
        )
    }) {
        svg.push_str("  <defs>\n");
        for (index, command) in commands.iter().enumerate() {
            match command {
                PaintCommand::DrawLinearGradient {
                    angle_degrees,
                    stops,
                    ..
                } => {
                    let radians = (angle_degrees - 90.0).to_radians();
                    let x = radians.cos() * 0.5;
                    let y = radians.sin() * 0.5;
                    svg.push_str(&format!(
                        "    <linearGradient id=\"gradient-{index}\" x1=\"{:.3}\" y1=\"{:.3}\" x2=\"{:.3}\" y2=\"{:.3}\">\n",
                        0.5 - x,
                        0.5 - y,
                        0.5 + x,
                        0.5 + y
                    ));
                    let denominator = stops.len().saturating_sub(1).max(1) as f32;
                    for (stop_index, (r, g, b, a)) in stops.iter().enumerate() {
                        svg.push_str(&format!(
                            "      <stop offset=\"{:.1}%\" stop-color=\"rgb({r},{g},{b})\" stop-opacity=\"{:.3}\"/>\n",
                            stop_index as f32 / denominator * 100.0,
                            *a as f32 / 255.0
                        ));
                    }
                    svg.push_str("    </linearGradient>\n");
                }
                PaintCommand::DrawBoxShadow { blur, .. } => svg.push_str(&format!(
                    "    <filter id=\"shadow-{index}\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\"><feGaussianBlur stdDeviation=\"{:.2}\"/></filter>\n",
                    blur / 2.0
                )),
                _ => {}
            }
        }
        svg.push_str("  </defs>\n");
    }

    for (command_index, cmd) in commands.iter().enumerate() {
        match cmd {
            PaintCommand::FillRect {
                x,
                y,
                width,
                height,
                color: (r, g, b, a),
            } => {
                let opacity = *a as f32 / 255.0;
                svg.push_str(&format!(
                    "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" \
                           fill=\"rgb({r},{g},{b})\" fill-opacity=\"{op:.3}\"/>\n",
                    x = x,
                    y = y,
                    w = width,
                    h = height,
                    r = r,
                    g = g,
                    b = b,
                    op = opacity,
                ));
            }
            PaintCommand::FillRoundedRect {
                x,
                y,
                width,
                height,
                radius,
                color: (r, g, b, a),
            } => {
                svg.push_str(&format!(
                    "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" rx=\"{radius:.1}\" ry=\"{radius:.1}\" fill=\"rgb({r},{g},{b})\" fill-opacity=\"{:.3}\"/>\n",
                    *a as f32 / 255.0
                ));
            }
            PaintCommand::DrawLinearGradient {
                x,
                y,
                width,
                height,
                radius,
                ..
            } => svg.push_str(&format!(
                "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" rx=\"{radius:.1}\" ry=\"{radius:.1}\" fill=\"url(#gradient-{command_index})\"/>\n"
            )),
            PaintCommand::DrawBoxShadow {
                x,
                y,
                width,
                height,
                radius,
                offset_x,
                offset_y,
                spread,
                color: (r, g, b, a),
                ..
            } => svg.push_str(&format!(
                "  <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{:.1}\" ry=\"{:.1}\" fill=\"rgb({r},{g},{b})\" fill-opacity=\"{:.3}\" filter=\"url(#shadow-{command_index})\"/>\n",
                x + offset_x - spread,
                y + offset_y - spread,
                width + spread * 2.0,
                height + spread * 2.0,
                radius + spread,
                radius + spread,
                *a as f32 / 255.0
            )),
            PaintCommand::PushClip {
                x,
                y,
                width,
                height,
                radius,
            } => svg.push_str(&format!(
                "  <g><clipPath id=\"clip-{command_index}\"><rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" rx=\"{radius:.1}\" ry=\"{radius:.1}\"/></clipPath><g clip-path=\"url(#clip-{command_index})\">\n"
            )),
            PaintCommand::PopClip => svg.push_str("  </g></g>\n"),
            PaintCommand::StrokeRect {
                x,
                y,
                width,
                height,
                color: (r, g, b, a),
                stroke_width,
                dasharray,
            } => {
                let opacity = *a as f32 / 255.0;
                svg.push_str(&format!(
                    "  <rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" \
                           fill=\"none\" stroke=\"rgb({r},{g},{b})\" \
                           stroke-opacity=\"{op:.3}\" stroke-width=\"{sw:.1}\" {dash}/>\n",
                    x = x,
                    y = y,
                    w = width,
                    h = height,
                    r = r,
                    g = g,
                    b = b,
                    op = opacity,
                    sw = stroke_width,
                    dash = dasharray
                        .as_ref()
                        .map(|value| format!("stroke-dasharray=\"{}\"", value))
                        .unwrap_or_default(),
                ));
            }
            // Inline word-fragment: emit the whole visual line once, then skip
            // the remaining fragments that belong to the same line.
            PaintCommand::DrawText {
                is_fragment: true,
                y,
                ..
            } => {
                let key = y.round() as i64;
                if emitted_lines.insert(key) {
                    if let Some(indices) = fragment_lines.get(&key) {
                        emit_fragment_line(&mut svg, commands, indices);
                    }
                }
            }
            PaintCommand::DrawText {
                x,
                y,
                max_width,
                text,
                font_size,
                letter_spacing,
                color: (r, g, b, a),
                bold,
                italic,
                underline,
                block_x,
                text_align,
                link_url,
                is_fragment: false,
            } => {
                let line_height = font_size * 1.2;
                let opacity = *a as f32 / 255.0;
                let weight = if *bold { "bold" } else { "normal" };
                let style = if *italic { "italic" } else { "normal" };
                let decoration = if *underline { "underline" } else { "none" };
                let font = FontStyle {
                    monospace: false,
                    bold: *bold,
                };
                let lines = wrap_text_measured(text, *max_width, *font_size, font);

                if let Some(url) = link_url {
                    svg.push_str(&format!(
                        "  <a href=\"{}\" target=\"_self\">\n",
                        xml_escape(url)
                    ));
                }
                svg.push_str(&format!(
                    "  <text x=\"{x:.1}\" y=\"{y:.1}\" font-size=\"{fs:.1}\" \
                           font-weight=\"{fw}\" font-style=\"{style}\" letter-spacing=\"{letter_spacing:.2}\" text-decoration=\"{decoration}\" fill=\"rgb({r},{g},{b})\" \
                           fill-opacity=\"{op:.3}\">\n",
                    x = x,
                    y = y,
                    fs = font_size,
                    letter_spacing = letter_spacing,
                    fw = weight,
                    style = style,
                    decoration = decoration,
                    r = r,
                    g = g,
                    b = b,
                    op = opacity,
                ));
                for (i, line) in lines.iter().enumerate() {
                    let dy = if i == 0 { 0.0 } else { line_height };
                    let base_x = block_x.unwrap_or(*x);
                    let line_width = measure_str(line, *font_size, font);
                    let line_x = match text_align.as_deref() {
                        Some("center") => base_x + ((*max_width - line_width) / 2.0).max(0.0),
                        Some("right") => base_x + (*max_width - line_width).max(0.0),
                        _ if i == 0 => *x,
                        _ => base_x,
                    };
                    svg.push_str(&format!(
                        "    <tspan x=\"{x:.1}\" dy=\"{dy:.1}\">{text}</tspan>\n",
                        x = line_x,
                        dy = dy,
                        text = xml_escape(line),
                    ));
                }
                svg.push_str("  </text>\n");
                if link_url.is_some() {
                    svg.push_str("  </a>\n");
                }
            }
            PaintCommand::DrawImage {
                x,
                y,
                width,
                height,
                url,
                opacity,
            } => {
                let escaped_url = xml_escape(url);
                svg.push_str(&format!(
                    "  <image href=\"{url}\" xlink:href=\"{url}\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" opacity=\"{opacity:.3}\"/>\n",
                    url = escaped_url,
                    x = x,
                    y = y,
                    w = width,
                    h = height,
                    opacity = opacity,
                ));
            }
        }
    }

    svg.push_str("</svg>\n");
    svg
}

// ============================================================================
// High-level entry points
// ============================================================================

/// Paint a `SerializableBox` tree and return a complete SVG string.
pub fn paint_to_svg(root: &SerializableBox) -> String {
    let viewport_width = root
        .border_rect
        .as_ref()
        .map(|rect| rect.width)
        .unwrap_or(root.rect.width)
        .max(1.0);

    let mut commands = Vec::new();
    paint_box(root, &mut commands);

    // Compute the actual height from the paint commands — the layout tree
    // root height can be too small when CSS causes content overflow.
    let max_y = commands.iter().fold(0.0_f32, |acc, cmd| {
        let bottom = match cmd {
            PaintCommand::FillRect { y, height, .. } => y + height,
            PaintCommand::FillRoundedRect { y, height, .. }
            | PaintCommand::DrawLinearGradient { y, height, .. } => y + height,
            PaintCommand::DrawBoxShadow {
                y,
                height,
                offset_y,
                blur,
                spread,
                ..
            } => y + height + offset_y + blur + spread,
            PaintCommand::PushClip { y, height, .. } => y + height,
            PaintCommand::PopClip => 0.0,
            PaintCommand::StrokeRect { y, height, .. } => y + height,
            PaintCommand::DrawText {
                y,
                max_width,
                text,
                font_size,
                ..
            } => {
                // Same measured wrap the emitter uses, so height never clips.
                let line_count =
                    wrap_text_measured(text, *max_width, *font_size, FontStyle::default())
                        .len()
                        .max(1) as f32;
                y + line_count * font_size * 1.2
            }
            PaintCommand::DrawImage { y, height, .. } => y + height,
        };
        acc.max(bottom)
    });
    let viewport_height = (max_y + 32.0).max(200.0);

    commands_to_svg(&commands, viewport_width, viewport_height)
}

/// Parse a layout-tree JSON string (from `run_toy_engine`) and return SVG.
pub fn paint_layout_json(layout_json: &str) -> Result<String, String> {
    let root: SerializableBox = serde_json::from_str(layout_json)
        .map_err(|e| format!("Failed to parse layout JSON: {}", e))?;
    Ok(paint_to_svg(&root))
}
