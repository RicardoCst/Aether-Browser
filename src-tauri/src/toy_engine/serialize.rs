//! Serialization — the JSON-serializable `SerializableBox` tree produced from
//! the layout tree and consumed by the painter / SVG backend and the frontend.

use crate::toy_engine::css::{Unit, Value};
use crate::toy_engine::html::NodeType;
use crate::toy_engine::layout::{BoxType, LayoutBox, Rect};
use crate::toy_engine::style::StyledNode;
use serde::Serialize;

#[derive(Debug, Serialize, serde::Deserialize, Clone)]
pub struct SerializableRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl From<&Rect> for SerializableRect {
    fn from(r: &Rect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

#[derive(Serialize, serde::Deserialize)]
pub struct SerializableBox {
    pub rect: SerializableRect,
    pub box_type: String,
    pub tag_name: Option<String>,
    pub text_content: Option<String>,
    pub children: Vec<SerializableBox>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_fragments: Vec<SerializableTextFragment>,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub background_rect: Option<SerializableRect>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub border_rect: Option<SerializableRect>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub border_widths: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub border_color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub border_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub background_color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub background_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub border_radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub box_shadow: Option<String>,
    #[serde(default)]
    pub overflow_hidden: bool,
    #[serde(default)]
    pub z_index: i32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text_color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub font_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub font_weight_bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub font_style_italic: Option<bool>,
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text_decoration_underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text_align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub block_container_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub link_url: Option<String>,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct SerializableTextFragment {
    pub rect: SerializableRect,
    pub text: String,
}

impl SerializableBox {
    pub fn from_layout_box(lb: &LayoutBox<'_>) -> Self {
        Self::from_layout_box_inner(lb, None, None, None)
    }

    fn from_layout_box_inner(
        lb: &LayoutBox<'_>,
        parent_text_align: Option<&str>,
        block_x: Option<f32>,
        parent_link: Option<&str>,
    ) -> Self {
        let current_block_x = match &lb.box_type {
            BoxType::BlockNode(_) | BoxType::FlexNode(_) | BoxType::AnonymousBlock => {
                Some(lb.dimensions.content.x)
            }
            _ => block_x,
        };

        let mut box_type_str = "AnonymousBlock".to_string();
        let mut tag_name = None;
        let mut text_content = None;
        let mut background_color = None;
        let mut background_image = None;
        let mut border_radius = None;
        let mut box_shadow = None;
        let mut overflow_hidden = false;
        let mut z_index = 0;
        let mut text_color = None;
        let mut image_url = None;
        let mut font_size = None;
        let mut font_weight_bold = None;
        let mut font_style_italic = None;
        let mut letter_spacing = 0.0;
        let mut text_decoration_underline = None;
        let mut text_align = None;
        let mut border_color = None;
        let mut border_style = None;
        let mut visible = true;
        let mut opacity = 1.0;
        let mut link_url = parent_link.map(str::to_string);

        match &lb.box_type {
            BoxType::BlockNode(node) | BoxType::InlineNode(node) | BoxType::FlexNode(node) => {
                box_type_str = match &lb.box_type {
                    BoxType::BlockNode(_) => "BlockNode",
                    BoxType::InlineNode(_) => "InlineNode",
                    BoxType::FlexNode(_) => "FlexNode",
                    _ => "AnonymousBlock",
                }
                .to_string();
                background_color = extract_color(node, "background-color")
                    .or_else(|| extract_color(node, "background"));
                background_image = keyword_value(node, "background-image").or_else(|| {
                    keyword_value(node, "background").filter(|value| {
                        value.contains("gradient(") || value.trim_start().starts_with("url(")
                    })
                });
                border_radius = match node.value("border-radius") {
                    Some(Value::Length(value, Unit::Px)) => Some(value.max(0.0)),
                    _ => None,
                };
                box_shadow = keyword_value(node, "box-shadow")
                    .filter(|value| !value.eq_ignore_ascii_case("none"));
                overflow_hidden = matches!(node.value("overflow"), Some(Value::Keyword(value)) if value == "hidden" || value == "clip");
                z_index = match node.value("z-index") {
                    Some(Value::Length(value, _)) => value as i32,
                    Some(Value::Keyword(value)) => value.parse().unwrap_or(0),
                    _ => 0,
                };
                text_color = extract_color(node, "color");
                border_color = extract_color(node, "border-color");
                border_style = match node.value("border-style") {
                    Some(Value::Keyword(value)) => Some(value),
                    _ => None,
                };
                visible = !matches!(node.value("visibility"), Some(Value::Keyword(value)) if value.eq_ignore_ascii_case("hidden"));
                opacity = match node.value("opacity") {
                    Some(Value::Length(value, Unit::Px)) => value.clamp(0.0, 1.0),
                    Some(Value::Length(value, Unit::Percent)) => (value / 100.0).clamp(0.0, 1.0),
                    _ => 1.0,
                };

                // Extract font-size from CSS
                font_size = match node.value("font-size") {
                    Some(Value::Length(sz, Unit::Px)) => Some(sz),
                    Some(Value::Length(sz, Unit::Pt)) => Some(sz * 1.333),
                    Some(Value::Length(pct, Unit::Percent)) => Some(16.0 * pct / 100.0),
                    _ => None,
                };

                // Extract font-weight
                font_weight_bold = match node.value("font-weight") {
                    Some(Value::Keyword(ref w)) => {
                        let wl = w.to_lowercase();
                        Some(
                            wl == "bold"
                                || wl == "bolder"
                                || wl == "700"
                                || wl == "800"
                                || wl == "900",
                        )
                    }
                    // CSS parses numeric font-weight as a length (e.g. "700" -> Length(700, Px))
                    Some(Value::Length(n, _)) => Some(n >= 600.0),
                    _ => None,
                };
                font_style_italic = Some(matches!(
                    node.value("font-style"),
                    Some(Value::Keyword(value)) if value == "italic" || value == "oblique"
                ));
                letter_spacing = match node.value("letter-spacing") {
                    Some(Value::Length(value, Unit::Px)) => value,
                    _ => 0.0,
                };
                text_decoration_underline = Some(matches!(
                    node.value("text-decoration"),
                    Some(Value::Keyword(value)) if value.contains("underline")
                ));

                // Extract text-align
                text_align = match node.value("text-align") {
                    Some(Value::Keyword(ref a)) => {
                        let al = a.to_lowercase();
                        if al == "center" || al == "right" || al == "justify" {
                            Some(al)
                        } else {
                            None // "left" / "start" are the default
                        }
                    }
                    _ => None,
                };

                match &node.node.node_type {
                    NodeType::Element(e) => {
                        tag_name = Some(e.tag_name.clone());
                        if e.tag_name.eq_ignore_ascii_case("a") {
                            link_url = e.attributes.get("href").cloned();
                        }
                        if e.tag_name.eq_ignore_ascii_case("img") {
                            image_url = e.attributes.get("src").cloned();
                        }
                    }
                    NodeType::Text(t) => text_content = Some(t.clone()),
                }
            }
            BoxType::AnonymousBlock => {}
        }

        // Inherit text-align from parent if not set on this node
        if text_align.is_none() {
            text_align = parent_text_align.map(|s| s.to_string());
        }
        let mut children = Vec::new();
        for child in &lb.children {
            children.push(SerializableBox::from_layout_box_inner(
                child,
                text_align.as_deref().or(parent_text_align),
                current_block_x,
                link_url.as_deref(),
            ));
        }
        let text_fragments = lb
            .text_fragments
            .iter()
            .map(|fragment| SerializableTextFragment {
                rect: SerializableRect {
                    x: fragment.rect.x,
                    y: fragment.rect.y,
                    width: fragment.rect.width,
                    height: fragment.rect.height,
                },
                text: fragment.text.clone(),
            })
            .collect();

        Self {
            rect: SerializableRect {
                x: lb.dimensions.content.x,
                y: lb.dimensions.content.y,
                width: lb.dimensions.content.width,
                height: lb.dimensions.content.height,
            },
            box_type: box_type_str,
            tag_name,
            text_content,
            children,
            text_fragments,
            visible,
            opacity,
            background_rect: Some(SerializableRect::from(&lb.dimensions.padding_box())),
            border_rect: Some(SerializableRect::from(&lb.dimensions.border_box())),
            border_widths: Some([
                lb.dimensions.border.top,
                lb.dimensions.border.right,
                lb.dimensions.border.bottom,
                lb.dimensions.border.left,
            ]),
            border_color,
            border_style,
            background_color,
            background_image,
            border_radius,
            box_shadow,
            overflow_hidden,
            z_index,
            text_color,
            image_url,
            font_size,
            font_weight_bold,
            font_style_italic,
            letter_spacing,
            text_decoration_underline,
            text_align,
            block_container_x: current_block_x,
            link_url,
        }
    }
}

fn keyword_value(node: &StyledNode<'_>, property: &str) -> Option<String> {
    match node.value(property) {
        Some(Value::Keyword(value)) => Some(value),
        _ => None,
    }
}

fn default_true() -> bool {
    true
}
fn default_opacity() -> f32 {
    1.0
}

/// Extract an RGBA color from a styled node's CSS property.
fn extract_color(styled: &StyledNode, prop: &str) -> Option<[u8; 4]> {
    match styled.value(prop) {
        Some(Value::ColorValue(c)) => Some([c.r, c.g, c.b, c.a]),
        Some(Value::Keyword(ref s)) => named_color(s),
        _ => None,
    }
}

/// Map a CSS named color to RGBA.
fn named_color(name: &str) -> Option<[u8; 4]> {
    let lower = name.trim().to_lowercase();
    match lower.as_str() {
        "black" => Some([0, 0, 0, 255]),
        "white" => Some([255, 255, 255, 255]),
        "red" => Some([255, 0, 0, 255]),
        "green" => Some([0, 128, 0, 255]),
        "blue" => Some([0, 0, 255, 255]),
        "yellow" => Some([255, 255, 0, 255]),
        "orange" => Some([255, 165, 0, 255]),
        "purple" => Some([128, 0, 128, 255]),
        "gray" | "grey" => Some([128, 128, 128, 255]),
        "silver" => Some([192, 192, 192, 255]),
        "navy" => Some([0, 0, 128, 255]),
        "teal" => Some([0, 128, 128, 255]),
        "maroon" => Some([128, 0, 0, 255]),
        "olive" => Some([128, 128, 0, 255]),
        "aqua" | "cyan" => Some([0, 255, 255, 255]),
        "fuchsia" | "magenta" => Some([255, 0, 255, 255]),
        "lime" => Some([0, 255, 0, 255]),
        "transparent" => Some([0, 0, 0, 0]),
        _ => None,
    }
}
