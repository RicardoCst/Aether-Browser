//! Layout Engine — box model, block layout, inline flow, and flexbox.
//!
//! Enhancements over the original:
//! - Percentage unit resolution relative to containing block
//! - `FlexNode` box type with `layout_flex` for row/column layout
//! - `to_px_ref()` for contextual unit resolution

use crate::toy_engine::css::{Unit, Value};
use crate::toy_engine::html::NodeType;
use crate::toy_engine::style::{Display, StyledNode};
use std::cell::Cell;

thread_local! {
    static VIEWPORT_SIZE: Cell<(f32, f32)> = const { Cell::new((800.0, 600.0)) };
}

pub fn set_viewport_size(width: f32, height: f32) {
    VIEWPORT_SIZE.with(|size| size.set((width.max(1.0), height.max(1.0))));
}

// ============================================================================
// Geometry
// ============================================================================

#[derive(Debug, Clone, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn expanded_by(self, edge: EdgeSizes) -> Rect {
        Rect {
            x: self.x - edge.left,
            y: self.y - edge.top,
            width: self.width + edge.left + edge.right,
            height: self.height + edge.top + edge.bottom,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EdgeSizes {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Dimensions {
    pub content: Rect,
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
}

impl Dimensions {
    pub fn padding_box(&self) -> Rect {
        self.content.clone().expanded_by(self.padding.clone())
    }
    pub fn border_box(&self) -> Rect {
        self.padding_box().expanded_by(self.border.clone())
    }
    pub fn margin_box(&self) -> Rect {
        self.border_box().expanded_by(self.margin.clone())
    }
}

// ============================================================================
// Layout Box
// ============================================================================

#[derive(Debug)]
pub struct LayoutBox<'a> {
    pub dimensions: Dimensions,
    pub box_type: BoxType<'a>,
    pub children: Vec<LayoutBox<'a>>,
    pub text_fragments: Vec<TextFragment>,
    text_align: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TextFragment {
    pub rect: Rect,
    pub text: String,
}

#[derive(Debug)]
pub enum BoxType<'a> {
    BlockNode(&'a StyledNode<'a>),
    InlineNode(&'a StyledNode<'a>),
    FlexNode(&'a StyledNode<'a>),
    AnonymousBlock,
}

impl<'a> LayoutBox<'a> {
    pub fn new(box_type: BoxType<'a>) -> LayoutBox<'a> {
        LayoutBox {
            box_type,
            dimensions: Default::default(),
            children: Vec::new(),
            text_fragments: Vec::new(),
            text_align: None,
        }
    }

    pub fn get_style_node(&self) -> &'a StyledNode<'a> {
        match self.box_type {
            BoxType::BlockNode(n) | BoxType::InlineNode(n) | BoxType::FlexNode(n) => n,
            BoxType::AnonymousBlock => panic!("Anonymous block box has no style node"),
        }
    }

    pub fn is_absolute(&self) -> bool {
        if matches!(self.box_type, BoxType::AnonymousBlock) {
            return false;
        }
        let position = self.get_style_node().lookup(
            "position",
            "position",
            &Value::Keyword("static".to_string()),
        );
        match position {
            Value::Keyword(ref s) => {
                s.eq_ignore_ascii_case("absolute") || s.eq_ignore_ascii_case("fixed")
            }
            _ => false,
        }
    }

    // -------------------------------------------------------------------------
    // Layout entry point
    // -------------------------------------------------------------------------

    pub fn layout(&mut self, containing_block: Dimensions) {
        match self.box_type {
            BoxType::BlockNode(_) => self.layout_block(containing_block),
            BoxType::FlexNode(_) => self.layout_flex(containing_block),
            BoxType::InlineNode(_) => {
                // Standalone inline — position like block, flow children inline
                self.dimensions.content.x = containing_block.content.x;
                self.dimensions.content.y =
                    containing_block.content.y + containing_block.content.height;
                self.dimensions.content.width = containing_block.content.width;
                if self.children.is_empty() {
                    self.dimensions.content.height = 18.0;
                } else {
                    self.layout_inline_children();
                }
            }
            BoxType::AnonymousBlock => {
                // Holds inline children — horizontal flow with line wrapping
                self.dimensions.content.x = containing_block.content.x;
                self.dimensions.content.y =
                    containing_block.content.y + containing_block.content.height;
                self.dimensions.content.width = containing_block.content.width;
                self.layout_inline_children();
            }
        }
    }

    // -------------------------------------------------------------------------
    // Block Layout
    // -------------------------------------------------------------------------

    fn layout_block(&mut self, containing_block: Dimensions) {
        let containing_height = containing_block.content.height;
        self.calculate_block_width(containing_block.clone());
        self.calculate_block_position(containing_block.clone());
        if self.has_element_tag("table") {
            self.layout_table_children();
        } else {
            self.layout_block_children();
        }
        self.calculate_block_height(containing_height);
    }

    fn has_element_tag(&self, expected: &str) -> bool {
        matches!(
            &self.box_type,
            BoxType::BlockNode(style) | BoxType::InlineNode(style) | BoxType::FlexNode(style)
                if matches!(&style.node.node_type, NodeType::Element(element) if element.tag_name.eq_ignore_ascii_case(expected))
        )
    }

    fn layout_table_children(&mut self) {
        let column_count = self
            .children
            .iter()
            .map(table_column_count)
            .max()
            .unwrap_or(0)
            .max(1);
        let table_width = self.dimensions.content.width.max(1.0);
        let mut hints = vec![0.0_f32; column_count];
        for child in &self.children {
            collect_table_width_hints(child, table_width, &mut hints);
        }
        let hinted_total: f32 = hints.iter().sum();
        if hinted_total > table_width {
            let scale = table_width / hinted_total;
            for hint in &mut hints {
                *hint *= scale;
            }
        } else {
            let flexible = hints.iter().filter(|hint| **hint <= 0.0).count();
            let share = if flexible > 0 {
                (table_width - hinted_total) / flexible as f32
            } else {
                (table_width - hinted_total) / column_count as f32
            };
            if flexible > 0 {
                for hint in &mut hints {
                    if *hint <= 0.0 {
                        *hint = share;
                    }
                }
            } else if share > 0.0 {
                for hint in &mut hints {
                    *hint += share;
                }
            }
        }

        let mut cursor_y = self.dimensions.content.y;
        for child in &mut self.children {
            cursor_y += layout_table_group(
                child,
                self.dimensions.content.x,
                cursor_y,
                table_width,
                &hints,
            );
        }
        self.dimensions.content.height = cursor_y - self.dimensions.content.y;
    }

    fn calculate_block_width(&mut self, containing_block: Dimensions) {
        let style = self.get_style_node();
        let auto = Value::Keyword("auto".to_string());
        let zero = Value::Length(0.0, Unit::Px);
        let ref_w = containing_block.content.width;

        let mut width = style.value("width").unwrap_or_else(|| auto.clone());
        let mut margin_left = style.lookup("margin-left", "margin", &zero);
        let mut margin_right = style.lookup("margin-right", "margin", &zero);
        let border_left = style.lookup("border-left-width", "border-width", &zero);
        let border_right = style.lookup("border-right-width", "border-width", &zero);
        let padding_left = style.lookup("padding-left", "padding", &zero);
        let padding_right = style.lookup("padding-right", "padding", &zero);

        let border_box = matches!(
            style.value("box-sizing"),
            Some(Value::Keyword(ref k)) if k.eq_ignore_ascii_case("border-box")
        );
        let edge_px = to_px_ref(&border_left, ref_w)
            + to_px_ref(&border_right, ref_w)
            + to_px_ref(&padding_left, ref_w)
            + to_px_ref(&padding_right, ref_w);
        let min_w = style
            .value("min-width")
            .map(|v| to_px_ref(&v, ref_w))
            .filter(|v| *v > 0.0);
        let max_w = style
            .value("max-width")
            .map(|v| to_px_ref(&v, ref_w))
            .filter(|v| *v > 0.0);

        // `width: auto` capped by max-width behaves like an explicit width so
        // auto margins still center (`max-width + margin:auto` idiom).
        if width == auto {
            if let Some(max) = max_w {
                let margin_px = |value: &Value| {
                    if *value == auto {
                        0.0
                    } else {
                        to_px_ref(value, ref_w)
                    }
                };
                let fill =
                    (ref_w - edge_px - margin_px(&margin_left) - margin_px(&margin_right)).max(0.0);
                let capped_content = if border_box { max - edge_px } else { max };
                if fill > capped_content.max(0.0) {
                    // Store the declared (box-sizing-relative) value; the
                    // shared declared→content adjustment below removes edges.
                    width = Value::Length(max, Unit::Px);
                }
            }
        }

        if width == auto {
            if margin_left == auto {
                margin_left = Value::Length(0.0, Unit::Px);
            }
            if margin_right == auto {
                margin_right = Value::Length(0.0, Unit::Px);
            }
            // Sum of non-width components
            let non_width_total = sum_lengths_ref(
                &[
                    &margin_left,
                    &margin_right,
                    &border_left,
                    &border_right,
                    &padding_left,
                    &padding_right,
                ],
                ref_w,
            );
            width = Value::Length((ref_w - non_width_total).max(0.0), Unit::Px);
        } else {
            let left_auto = margin_left == auto;
            let right_auto = margin_right == auto;
            let fixed_total = to_px_ref(&width, ref_w)
                + to_px_ref(&border_left, ref_w)
                + to_px_ref(&border_right, ref_w)
                + to_px_ref(&padding_left, ref_w)
                + to_px_ref(&padding_right, ref_w)
                + if left_auto {
                    0.0
                } else {
                    to_px_ref(&margin_left, ref_w)
                }
                + if right_auto {
                    0.0
                } else {
                    to_px_ref(&margin_right, ref_w)
                };
            let remaining = (ref_w - fixed_total).max(0.0);
            match (left_auto, right_auto) {
                (true, true) => {
                    margin_left = Value::Length(remaining / 2.0, Unit::Px);
                    margin_right = Value::Length(remaining / 2.0, Unit::Px);
                }
                (true, false) => margin_left = Value::Length(remaining, Unit::Px),
                (false, true) => margin_right = Value::Length(remaining, Unit::Px),
                (false, false) => {}
            }
        }

        // Resolve the used content width, honoring box-sizing and min/max.
        // With border-box, declared widths and their clamps include padding and
        // borders, so the content box is what remains after removing them.
        // (`width: auto` fill already excludes edges, so no adjustment there.)
        let width_was_declared = style.value("width").is_some_and(|w| w != auto)
            || (max_w.is_some() && matches!(width, Value::Length(_, Unit::Px)));
        let declared_to_content = |v: f32| {
            if border_box && width_was_declared {
                (v - edge_px).max(0.0)
            } else {
                v
            }
        };
        let mut used = declared_to_content(to_px_ref(&width, ref_w)).max(0.0);
        if let Some(max) = max_w {
            used = used.min(declared_to_content(max));
        }
        if let Some(min) = min_w {
            used = used.max(declared_to_content(min));
        }
        self.dimensions.content.width = used;
        self.dimensions.margin.left = to_px_ref(&margin_left, ref_w);
        self.dimensions.margin.right = to_px_ref(&margin_right, ref_w);
        self.dimensions.border.left = to_px_ref(&border_left, ref_w);
        self.dimensions.border.right = to_px_ref(&border_right, ref_w);
        self.dimensions.padding.left = to_px_ref(&padding_left, ref_w);
        self.dimensions.padding.right = to_px_ref(&padding_right, ref_w);
    }

    fn calculate_block_position(&mut self, containing_block: Dimensions) {
        let style = self.get_style_node();
        let d = &mut self.dimensions;
        let zero = Value::Length(0.0, Unit::Px);
        let ref_w = containing_block.content.width;

        d.margin.top = to_px_ref(&style.lookup("margin-top", "margin", &zero), ref_w);
        d.margin.bottom = to_px_ref(&style.lookup("margin-bottom", "margin", &zero), ref_w);
        d.border.top = to_px_ref(
            &style.lookup("border-top-width", "border-width", &zero),
            ref_w,
        );
        d.border.bottom = to_px_ref(
            &style.lookup("border-bottom-width", "border-width", &zero),
            ref_w,
        );
        d.padding.top = to_px_ref(&style.lookup("padding-top", "padding", &zero), ref_w);
        d.padding.bottom = to_px_ref(&style.lookup("padding-bottom", "padding", &zero), ref_w);

        let position = style.lookup(
            "position",
            "position",
            &Value::Keyword("static".to_string()),
        );
        let is_absolute = match position {
            Value::Keyword(ref s) => {
                s.eq_ignore_ascii_case("absolute") || s.eq_ignore_ascii_case("fixed")
            }
            _ => false,
        };

        if is_absolute {
            // Very basic absolute positioning relative to containing block bounds
            let top = style.lookup("top", "top", &Value::Keyword("auto".to_string()));
            let bottom = style.lookup("bottom", "bottom", &Value::Keyword("auto".to_string()));
            let left = style.lookup("left", "left", &Value::Keyword("auto".to_string()));
            let right = style.lookup("right", "right", &Value::Keyword("auto".to_string()));

            let mut x = containing_block.content.x;
            let mut y = containing_block.content.y; // Absolute coords start at container origin for toy engine

            if let Value::Length(_, _) = left {
                x += to_px_ref(&left, ref_w);
            } else if let Value::Length(_, _) = right {
                x = containing_block.content.x + containing_block.content.width
                    - to_px_ref(&right, ref_w)
                    - d.content.width;
            }

            if let Value::Length(_, _) = top {
                y += to_px_ref(&top, containing_block.content.height);
            } else if let Value::Length(_, _) = bottom {
                let positioned_height = match style.value("height") {
                    Some(Value::Length(value, Unit::Px)) => value,
                    Some(Value::Length(value, Unit::Pt)) => value * 1.333,
                    Some(Value::Length(value, Unit::Percent)) => {
                        containing_block.content.height * value / 100.0
                    }
                    Some(value @ Value::Length(_, Unit::Vw | Unit::Vh)) => to_px(&value),
                    _ => d.content.height,
                };
                y = containing_block.content.y + containing_block.content.height
                    - to_px_ref(&bottom, containing_block.content.height)
                    - positioned_height;
            }

            d.content.x = x + d.margin.left + d.border.left + d.padding.left;
            d.content.y = y + d.margin.top + d.border.top + d.padding.top;
        } else {
            d.content.x =
                containing_block.content.x + d.margin.left + d.border.left + d.padding.left;
            d.content.y = containing_block.content.height
                + containing_block.content.y
                + d.margin.top
                + d.border.top
                + d.padding.top;

            // `position: relative` — lay out in normal flow, then shift by the
            // given offsets. Children lay out after this, so they inherit the
            // shifted origin automatically.
            let is_relative =
                matches!(&position, Value::Keyword(s) if s.eq_ignore_ascii_case("relative"));
            if is_relative {
                let left = style.lookup("left", "left", &Value::Keyword("auto".into()));
                let right = style.lookup("right", "right", &Value::Keyword("auto".into()));
                let top = style.lookup("top", "top", &Value::Keyword("auto".into()));
                let bottom = style.lookup("bottom", "bottom", &Value::Keyword("auto".into()));
                if matches!(left, Value::Length(..) | Value::Calc { .. }) {
                    d.content.x += to_px_ref(&left, ref_w);
                } else if matches!(right, Value::Length(..) | Value::Calc { .. }) {
                    d.content.x -= to_px_ref(&right, ref_w);
                }
                if matches!(top, Value::Length(..) | Value::Calc { .. }) {
                    d.content.y += to_px_ref(&top, containing_block.content.height);
                } else if matches!(bottom, Value::Length(..) | Value::Calc { .. }) {
                    d.content.y -= to_px_ref(&bottom, containing_block.content.height);
                }
            }
        }
    }

    fn layout_block_children(&mut self) {
        // Parent/first-child margin collapsing: when nothing separates the
        // parent's top edge from its first in-flow block child (no top border
        // or padding), the child's top margin collapses out of the parent
        // instead of opening a gap inside it.
        let parent_has_top_edge =
            self.dimensions.border.top > 0.0 || self.dimensions.padding.top > 0.0;
        if !parent_has_top_edge && !matches!(self.box_type, BoxType::AnonymousBlock) {
            if let Some(first) = self.children.iter().find(|child| !child.is_absolute()) {
                if let BoxType::BlockNode(style) | BoxType::FlexNode(style) = &first.box_type {
                    let zero = Value::Length(0.0, Unit::Px);
                    let first_margin_top = to_px_ref(
                        &style.lookup("margin-top", "margin", &zero),
                        self.dimensions.content.width,
                    )
                    .max(0.0);
                    if first_margin_top > 0.0 {
                        // The collapsed margin is max(parent, child) and lives
                        // *outside* the parent: grow the parent's own top
                        // margin to the max (shifting it down by the delta,
                        // which chains the collapse upward), then absorb the
                        // child's margin so it sits flush with the parent top.
                        let delta = first_margin_top.max(self.dimensions.margin.top)
                            - self.dimensions.margin.top;
                        self.dimensions.margin.top += delta;
                        self.dimensions.content.y += delta;
                        self.dimensions.content.height -= first_margin_top;
                    }
                }
            }
        }

        let mut previous_bottom_margin: Option<f32> = None;
        let mut left_float: Option<(f32, f32)> = None;
        let mut right_float: Option<(f32, f32)> = None;
        for child in &mut self.children {
            let keyword = |child: &LayoutBox<'_>, property: &str| {
                if matches!(child.box_type, BoxType::AnonymousBlock) {
                    return None;
                }
                match child.get_style_node().value(property) {
                    Some(Value::Keyword(value)) => Some(value),
                    _ => None,
                }
            };
            let float = keyword(child, "float");
            let clear = keyword(child, "clear");
            let clears_left = matches!(clear.as_deref(), Some("left" | "both"));
            let clears_right = matches!(clear.as_deref(), Some("right" | "both"));
            if clears_left || clears_right {
                let clear_bottom = [
                    clears_left.then_some(left_float.map(|(_, bottom)| bottom).unwrap_or(0.0)),
                    clears_right.then_some(right_float.map(|(_, bottom)| bottom).unwrap_or(0.0)),
                ]
                .into_iter()
                .flatten()
                .fold(0.0_f32, f32::max);
                self.dimensions.content.height = self
                    .dimensions
                    .content
                    .height
                    .max(clear_bottom - self.dimensions.content.y);
            }

            let child_top_margin = match &child.box_type {
                BoxType::BlockNode(style) | BoxType::FlexNode(style) => {
                    let zero = Value::Length(0.0, Unit::Px);
                    to_px_ref(
                        &style.lookup("margin-top", "margin", &zero),
                        self.dimensions.content.width,
                    )
                    .max(0.0)
                }
                _ => 0.0,
            };

            if let Some(previous_bottom) = previous_bottom_margin {
                self.dimensions.content.height -= previous_bottom.min(child_top_margin);
            }

            let is_left_float = float.as_deref() == Some("left");
            let is_right_float = float.as_deref() == Some("right");
            if is_left_float || is_right_float {
                child.layout(self.dimensions.clone());
                let mut float_box = child.dimensions.margin_box();
                let mut active_left = left_float
                    .filter(|(_, bottom)| *bottom > float_box.y)
                    .map(|(width, _)| width)
                    .unwrap_or(0.0);
                let mut active_right = right_float
                    .filter(|(_, bottom)| *bottom > float_box.y)
                    .map(|(width, _)| width)
                    .unwrap_or(0.0);
                if active_left + float_box.width + active_right > self.dimensions.content.width {
                    let next_y = left_float
                        .into_iter()
                        .chain(right_float)
                        .map(|(_, bottom)| bottom)
                        .fold(float_box.y, f32::max);
                    offset_subtree(child, 0.0, next_y - float_box.y);
                    float_box = child.dimensions.margin_box();
                    left_float = None;
                    right_float = None;
                    active_left = 0.0;
                    active_right = 0.0;
                }
                if is_right_float {
                    let target_x = self.dimensions.content.x
                        + (self.dimensions.content.width - active_right - float_box.width).max(0.0);
                    offset_subtree(child, target_x - float_box.x, 0.0);
                    float_box = child.dimensions.margin_box();
                    right_float = Some((
                        active_right + float_box.width,
                        right_float
                            .map(|(_, bottom)| bottom)
                            .unwrap_or(float_box.y)
                            .max(float_box.y + float_box.height),
                    ));
                } else {
                    let target_x = self.dimensions.content.x + active_left;
                    offset_subtree(child, target_x - float_box.x, 0.0);
                    float_box = child.dimensions.margin_box();
                    left_float = Some((
                        active_left + float_box.width,
                        left_float
                            .map(|(_, bottom)| bottom)
                            .unwrap_or(float_box.y)
                            .max(float_box.y + float_box.height),
                    ));
                }
                previous_bottom_margin = None;
                continue;
            }

            let flow_y = self.dimensions.content.y + self.dimensions.content.height;
            if left_float.is_some_and(|(_, bottom)| flow_y >= bottom) {
                left_float = None;
            }
            if right_float.is_some_and(|(_, bottom)| flow_y >= bottom) {
                right_float = None;
            }
            let left_exclusion = left_float.map(|(width, _)| width).unwrap_or(0.0);
            let right_exclusion = right_float.map(|(width, _)| width).unwrap_or(0.0);
            let mut containing = self.dimensions.clone();
            containing.content.x += left_exclusion;
            containing.content.width =
                (containing.content.width - left_exclusion - right_exclusion).max(0.0);
            child.layout(containing);

            if !child.is_absolute() {
                self.dimensions.content.height += child.dimensions.margin_box().height;
                previous_bottom_margin = Some(child.dimensions.margin.bottom.max(0.0));
            }
        }
        // The DOM model has no generated ::after box yet. Containing the
        // remaining float band gives clearfix-based layouts the same geometry
        // instead of letting the following section paint through the floats.
        let float_bottom = left_float
            .into_iter()
            .chain(right_float)
            .map(|(_, bottom)| bottom)
            .fold(self.dimensions.content.y, f32::max);
        self.dimensions.content.height = self
            .dimensions
            .content
            .height
            .max(float_bottom - self.dimensions.content.y);
    }

    fn calculate_block_height(&mut self, containing_height: f32) {
        let style = self.get_style_node();
        let border_box = matches!(
            style.value("box-sizing"),
            Some(Value::Keyword(ref k)) if k.eq_ignore_ascii_case("border-box")
        );
        let edge_px = self.dimensions.padding.top
            + self.dimensions.padding.bottom
            + self.dimensions.border.top
            + self.dimensions.border.bottom;
        let declared_to_content = |v: f32| {
            if border_box {
                (v - edge_px).max(0.0)
            } else {
                v
            }
        };

        match style.value("height") {
            Some(Value::Length(h, Unit::Px)) => {
                self.dimensions.content.height = declared_to_content(h);
            }
            Some(Value::Length(h, Unit::Pt)) => {
                self.dimensions.content.height = declared_to_content(h * 1.333);
            }
            Some(Value::Length(h, Unit::Percent)) if containing_height > 0.0 => {
                self.dimensions.content.height = declared_to_content(containing_height * h / 100.0);
            }
            Some(value @ Value::Length(_, Unit::Vw | Unit::Vh)) => {
                self.dimensions.content.height = declared_to_content(to_px(&value));
            }
            _ => {}
        }

        // min/max-height clamp the used height regardless of how it was set.
        let resolve = |value: Value| match value {
            Value::Length(h, Unit::Percent) if containing_height > 0.0 => {
                Some(containing_height * h / 100.0)
            }
            Value::Length(_, Unit::Percent) => None,
            other => Some(to_px(&other)),
        };
        if let Some(max) = style
            .value("max-height")
            .and_then(resolve)
            .filter(|v| *v > 0.0)
        {
            let max = declared_to_content(max);
            if self.dimensions.content.height > max {
                self.dimensions.content.height = max;
            }
        }
        if let Some(min) = style
            .value("min-height")
            .and_then(resolve)
            .filter(|v| *v > 0.0)
        {
            let min = declared_to_content(min);
            if self.dimensions.content.height < min {
                self.dimensions.content.height = min;
            }
        }
    }

    // -------------------------------------------------------------------------
    // Flexbox Layout
    // -------------------------------------------------------------------------

    fn layout_flex(&mut self, containing_block: Dimensions) {
        let containing_height = containing_block.content.height;
        self.calculate_block_width(containing_block.clone());
        self.calculate_block_position(containing_block.clone());

        if matches!(self.get_style_node().value("display"), Some(Value::Keyword(value)) if value == "grid" || value == "inline-grid")
        {
            self.layout_grid_children();
            self.calculate_block_height(containing_height);
            return;
        }

        // Determine flex direction
        let direction = self
            .get_style_node()
            .value("flex-direction")
            .map(|v| match v {
                Value::Keyword(s) => s,
                _ => "row".into(),
            })
            .unwrap_or_else(|| "row".into());

        if direction == "column" {
            self.layout_block_children();
        } else {
            self.layout_flex_row();
        }

        self.calculate_block_height(containing_height);
    }

    fn layout_grid_children(&mut self) {
        let style = self.get_style_node();
        let width = self.dimensions.content.width.max(1.0);
        let gap_value = |primary: &str, fallback: &str| {
            style
                .value(primary)
                .or_else(|| style.value(fallback))
                .map(|value| to_px_ref(&value, width))
                .unwrap_or(0.0)
                .max(0.0)
        };
        let column_gap = gap_value("column-gap", "gap");
        let row_gap = gap_value("row-gap", "gap");
        let template = match style.value("grid-template-columns") {
            Some(Value::Keyword(value)) => value,
            Some(Value::Length(value, Unit::Px)) => format!("{value}px"),
            _ => "1fr".into(),
        };
        let tracks = resolve_grid_tracks(&template, width, column_gap);
        let column_count = tracks.len().max(1);
        let mut placements = Vec::with_capacity(self.children.len());
        let mut next_slot = 0_usize;
        for child in &self.children {
            if child.is_absolute() {
                placements.push(None);
                continue;
            }
            let (explicit_start, span) = grid_column_placement(child, column_count);
            let slot = explicit_start
                .map(|start| (next_slot / column_count) * column_count + start)
                .unwrap_or(next_slot);
            let safe_span = span.min(column_count - slot % column_count).max(1);
            placements.push(Some((slot / column_count, slot % column_count, safe_span)));
            next_slot = slot + safe_span;
        }

        let mut row_heights = Vec::<f32>::new();
        for (child, placement) in self.children.iter_mut().zip(placements.iter()) {
            let Some((row, column, span)) = placement else {
                let mut containing = self.dimensions.clone();
                containing.content.height = 0.0;
                child.layout(containing);
                continue;
            };
            let x = self.dimensions.content.x
                + tracks[..*column].iter().sum::<f32>()
                + column_gap * *column as f32;
            let cell_width = tracks[*column..*column + *span].iter().sum::<f32>()
                + column_gap * span.saturating_sub(1) as f32;
            let y_offset: f32 = row_heights.iter().sum::<f32>() + row_gap * *row as f32;
            let mut containing = Dimensions::default();
            containing.content.x = x;
            containing.content.y = self.dimensions.content.y + y_offset;
            containing.content.width = cell_width;
            child.layout(containing);
            if child.children.is_empty() && child.dimensions.content.height <= 0.0 {
                child.dimensions.content.height = get_leaf_height(child, 18.0);
            }
            if row_heights.len() <= *row {
                row_heights.resize(*row + 1, 0.0);
            }
            row_heights[*row] =
                row_heights[*row].max(child.dimensions.margin_box().height.max(18.0));
        }
        self.dimensions.content.height =
            row_heights.iter().sum::<f32>() + row_gap * row_heights.len().saturating_sub(1) as f32;
    }

    /// Lay out flex children in horizontal rows with wrapping, flex sizing
    /// (`flex-basis` / `flex-grow` / `flex-shrink`), main-axis distribution
    /// (`justify-content`), and cross-axis alignment (`align-items` /
    /// `align-self`, including default `stretch`).
    fn layout_flex_row(&mut self) {
        let container_width = self.dimensions.content.width;
        let start_x = self.dimensions.content.x;
        let start_y = self.dimensions.content.y;
        let container_style = self.get_style_node();
        let flex_wrap = matches!(
            container_style.value("flex-wrap"),
            Some(Value::Keyword(value)) if value == "wrap" || value == "wrap-reverse"
        );
        let gap = container_style
            .value("gap")
            .map(|value| to_px_ref(&value, container_width))
            .unwrap_or(0.0)
            .max(0.0);
        let keyword = |name: &str, default: &str| -> String {
            match container_style.value(name) {
                Some(Value::Keyword(k)) => k,
                _ => default.to_string(),
            }
        };
        let justify = keyword("justify-content", "flex-start");
        let align_items = keyword("align-items", "stretch");

        if self.children.is_empty() {
            self.dimensions.content.height = 0.0;
            return;
        }

        // Pass 1 — per-item flex inputs: base size (flex-basis > width >
        // content estimate), grow, and shrink factors. Absolutes are skipped.
        let number_of = |child: &LayoutBox<'_>, prop: &str, default: f32| -> f32 {
            match &child.box_type {
                BoxType::BlockNode(s) | BoxType::InlineNode(s) | BoxType::FlexNode(s) => {
                    match s.value(prop) {
                        Some(Value::Length(n, _)) => n.max(0.0),
                        _ => default,
                    }
                }
                BoxType::AnonymousBlock => default,
            }
        };
        let child_count = self.children.len();
        let mut base: Vec<f32> = Vec::with_capacity(child_count);
        let mut grow: Vec<f32> = Vec::with_capacity(child_count);
        let mut shrink: Vec<f32> = Vec::with_capacity(child_count);
        for child in &self.children {
            if child.is_absolute() {
                base.push(0.0);
                grow.push(0.0);
                shrink.push(0.0);
                continue;
            }
            let basis = match &child.box_type {
                BoxType::BlockNode(s) | BoxType::InlineNode(s) | BoxType::FlexNode(s) => {
                    match s.value("flex-basis") {
                        Some(value @ (Value::Length(..) | Value::Calc { .. })) => {
                            Some(to_px_ref(&value, container_width).max(0.0))
                        }
                        _ => None,
                    }
                }
                BoxType::AnonymousBlock => None,
            };
            let size = basis
                .or_else(|| get_explicit_width(child, container_width))
                .unwrap_or_else(|| estimate_inline_width(child, container_width).max(40.0));
            base.push(size);
            grow.push(number_of(child, "flex-grow", 0.0));
            shrink.push(number_of(child, "flex-shrink", 1.0));
        }

        // Pass 2 — assemble rows by base size (single row unless wrapping).
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut cursor = 0.0_f32;
        for (i, child) in self.children.iter().enumerate() {
            if child.is_absolute() {
                continue;
            }
            let advance = base[i] + if cursor > 0.0 { gap } else { 0.0 };
            if flex_wrap && cursor > 0.0 && cursor + advance > container_width + 0.5 {
                rows.push(Vec::new());
                cursor = 0.0;
            }
            cursor += base[i] + if cursor > 0.0 { gap } else { 0.0 };
            rows.last_mut().unwrap().push(i);
        }

        // Pass 3 — per row: resolve grow/shrink, main-axis distribution, then
        // lay out each item at its final position and align the cross axis.
        let mut row_y = 0.0_f32;
        for row in &rows {
            if row.is_empty() {
                continue;
            }
            let gaps_total = gap * (row.len() - 1) as f32;
            let base_total: f32 = row.iter().map(|&i| base[i]).sum();
            let mut free = container_width - base_total - gaps_total;
            let mut sizes: Vec<f32> = row.iter().map(|&i| base[i]).collect();

            if free > 0.0 {
                let grow_total: f32 = row.iter().map(|&i| grow[i]).sum();
                if grow_total > 0.0 {
                    for (slot, &i) in row.iter().enumerate() {
                        sizes[slot] += free * grow[i] / grow_total;
                    }
                    free = 0.0;
                }
            } else if free < 0.0 {
                let weight_total: f32 = row.iter().map(|&i| shrink[i] * base[i]).sum();
                if weight_total > 0.0 {
                    let deficit = -free;
                    for (slot, &i) in row.iter().enumerate() {
                        sizes[slot] =
                            (sizes[slot] - deficit * shrink[i] * base[i] / weight_total).max(0.0);
                    }
                }
                free = 0.0;
            }

            // Main-axis distribution of any leftover free space.
            let n = row.len() as f32;
            let (leading, between) = match justify.as_str() {
                "center" => (free / 2.0, 0.0),
                "flex-end" | "end" => (free, 0.0),
                "space-between" if row.len() > 1 => (0.0, free / (n - 1.0)),
                "space-around" => (free / (2.0 * n), free / n),
                "space-evenly" => (free / (n + 1.0), free / (n + 1.0)),
                _ => (0.0, 0.0),
            };

            let mut x = leading.max(0.0);
            let mut row_height = 0.0_f32;
            for (slot, &i) in row.iter().enumerate() {
                if slot > 0 {
                    x += gap + between;
                }
                let child = &mut self.children[i];
                let mut child_cb = Dimensions::default();
                child_cb.content.x = start_x + x;
                child_cb.content.y = start_y + row_y;
                child_cb.content.width = sizes[slot];
                child.layout(child_cb);
                if child.children.is_empty() && child.dimensions.content.height <= 0.0 {
                    child.dimensions.content.height = get_leaf_height(child, 18.0);
                }
                let outer = child.dimensions.margin_box();
                x += outer.width.max(sizes[slot]);
                row_height = row_height.max(outer.height.max(18.0));
            }

            // Cross-axis alignment now that the row height is known.
            for &i in row {
                let child = &mut self.children[i];
                let self_align = match &child.box_type {
                    BoxType::BlockNode(s) | BoxType::InlineNode(s) | BoxType::FlexNode(s) => {
                        match s.value("align-self") {
                            Some(Value::Keyword(k)) if k != "auto" => k,
                            _ => align_items.clone(),
                        }
                    }
                    BoxType::AnonymousBlock => align_items.clone(),
                };
                let outer_h = child.dimensions.margin_box().height;
                match self_align.as_str() {
                    "center" => offset_subtree(child, 0.0, (row_height - outer_h).max(0.0) / 2.0),
                    "flex-end" | "end" => {
                        offset_subtree(child, 0.0, (row_height - outer_h).max(0.0))
                    }
                    "stretch" => {
                        // Stretch fills the row unless the item declared its
                        // own height. Children keep their positions; only the
                        // item's box (background/border extent) grows.
                        let has_explicit_height = match &child.box_type {
                            BoxType::BlockNode(s)
                            | BoxType::InlineNode(s)
                            | BoxType::FlexNode(s) => s.value("height").is_some(),
                            BoxType::AnonymousBlock => false,
                        };
                        if !has_explicit_height && outer_h < row_height {
                            child.dimensions.content.height += row_height - outer_h;
                        }
                    }
                    _ => {}
                }
            }

            row_y += row_height;
        }

        // Absolutes position against the container, outside the flex flow.
        for child in &mut self.children {
            if child.is_absolute() {
                let cb = self.dimensions.clone();
                child.layout(cb);
            }
        }

        self.dimensions.content.height = row_y;
    }

    // -------------------------------------------------------------------------
    // Inline Layout
    // -------------------------------------------------------------------------

    /// Lay out children using inline (horizontal) flow with line wrapping.
    fn layout_inline_children(&mut self) {
        let start_x = self.dimensions.content.x;
        let start_y = self.dimensions.content.y;
        let max_width = self.dimensions.content.width;

        let mut cursor_x: f32 = 0.0;
        let mut cursor_y: f32 = 0.0;
        let mut current_line_height: f32 = 0.0;
        let mut pending_space = false;

        self.layout_inline_children_impl(
            start_x,
            start_y,
            max_width,
            &mut cursor_x,
            &mut cursor_y,
            &mut current_line_height,
            &mut pending_space,
        );

        if let Some(align) = self.text_align.as_deref() {
            align_text_fragment_lines(&mut self.children, start_x, max_width, align);
        }

        let total = if self.children.is_empty()
            || (cursor_x == 0.0 && current_line_height == 0.0 && cursor_y == 0.0)
        {
            0.0
        } else {
            cursor_y + current_line_height.max(18.0)
        };
        self.dimensions.content.height = total;
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_inline_children_impl(
        &mut self,
        start_x: f32,
        start_y: f32,
        max_width: f32,
        cursor_x: &mut f32,
        cursor_y: &mut f32,
        current_line_height: &mut f32,
        pending_space: &mut bool,
    ) {
        let line_height: f32 = 18.0;

        for child in &mut self.children {
            if child.is_absolute() {
                let cb = self.dimensions.clone();
                child.layout(cb);
                continue; // Do not increment cursor_x or line_height
            }

            // Block child inside anonymous block — treat as line break + block
            if matches!(child.box_type, BoxType::BlockNode(_) | BoxType::FlexNode(_)) {
                if *cursor_x > 0.0 {
                    *cursor_y += current_line_height.max(line_height);
                    *cursor_x = 0.0;
                    *current_line_height = 0.0;
                }
                let mut cb = self.dimensions.clone();
                cb.content.y = start_y + *cursor_y;
                cb.content.height = 0.0;
                child.layout(cb);
                *cursor_y += child.dimensions.margin_box().height;
                continue;
            }

            // Check for <br> — force a line break
            if let BoxType::InlineNode(styled) = &child.box_type {
                if let NodeType::Element(elem) = &styled.node.node_type {
                    if elem.tag_name == "br" {
                        *cursor_y += current_line_height.max(line_height);
                        *cursor_x = 0.0;
                        *current_line_height = 0.0;
                        child.dimensions.content = Rect::default();
                        continue;
                    }
                }
            }

            // Inline-block establishes an atomic formatting box: its children
            // lay out internally, while the resulting margin box participates
            // as one item in the surrounding inline line.
            let is_inline_block = matches!(
                &child.box_type,
                BoxType::InlineNode(styled)
                    if matches!(styled.value("display"), Some(Value::Keyword(value)) if value == "inline-block")
            );
            if is_inline_block {
                let natural_width = estimate_inline_width(child, max_width).max(1.0);
                let requested_width = child
                    .get_style_node()
                    .value("width")
                    .map(|value| to_px_ref(&value, max_width))
                    .filter(|value| *value > 0.0)
                    .unwrap_or(natural_width)
                    .min(max_width);
                if *cursor_x > 0.0 && *cursor_x + requested_width > max_width {
                    *cursor_y += current_line_height.max(line_height);
                    *cursor_x = 0.0;
                    *current_line_height = 0.0;
                }
                let mut containing = Dimensions::default();
                containing.content.x = start_x + *cursor_x;
                containing.content.y = start_y;
                containing.content.height = *cursor_y;
                containing.content.width = requested_width;
                child.calculate_block_width(containing.clone());
                child.calculate_block_position(containing);
                if child.children.is_empty() {
                    child.dimensions.content.height = get_leaf_height(child, line_height);
                } else {
                    child.layout_inline_children();
                }
                child.calculate_block_height(max_width);
                let atomic = child.dimensions.margin_box();
                *cursor_x += atomic.width;
                *current_line_height = current_line_height.max(atomic.height);
                continue;
            }

            if child.children.is_empty() {
                // Leaf node (text or img)
                if matches!(&child.box_type, BoxType::InlineNode(styled) if matches!(&styled.node.node_type, NodeType::Text(_)))
                {
                    layout_text_fragments(
                        child,
                        start_x,
                        start_y,
                        max_width,
                        cursor_x,
                        cursor_y,
                        current_line_height,
                        pending_space,
                    );
                    continue;
                }
                let child_width = estimate_inline_width(child, max_width);
                if child_width <= 0.0 {
                    child.dimensions.content = Rect::default();
                    continue;
                }

                // Wrap to next line if this child overflows
                if *cursor_x > 0.0 && *cursor_x + child_width > max_width {
                    *cursor_y += current_line_height.max(line_height);
                    *cursor_x = 0.0;
                    *current_line_height = 0.0;
                }

                child.dimensions.content.x = start_x + *cursor_x;
                child.dimensions.content.y = start_y + *cursor_y;
                child.dimensions.content.width = child_width.min(max_width).max(0.0);
                child.dimensions.content.height = get_leaf_height(child, line_height);

                *cursor_x += child.dimensions.content.width;
                *current_line_height = current_line_height.max(child.dimensions.content.height);
            } else {
                // Nested inline element (e.g. <strong>, <a>)
                child.dimensions.content.x = start_x + *cursor_x;
                child.dimensions.content.y = start_y + *cursor_y;

                let start_cursor_x = *cursor_x;
                let start_cursor_y = *cursor_y;

                child.layout_inline_children_impl(
                    start_x,
                    start_y,
                    max_width,
                    cursor_x,
                    cursor_y,
                    current_line_height,
                    pending_space,
                );

                // Approximate container dimensions for the inline parent
                child.dimensions.content.width = if *cursor_y > start_cursor_y {
                    max_width
                } else {
                    (*cursor_x - start_cursor_x).max(0.0)
                };
                if *cursor_y > start_cursor_y {
                    child.dimensions.content.x = start_x;
                }
                child.dimensions.content.height =
                    (*cursor_y - start_cursor_y) + *current_line_height;
            }
        }
    }

    // -------------------------------------------------------------------------
    // Inline container helper
    // -------------------------------------------------------------------------

    pub fn get_inline_container(&mut self) -> &mut LayoutBox<'a> {
        match self.box_type {
            BoxType::InlineNode(_) | BoxType::AnonymousBlock => self,
            BoxType::BlockNode(_) | BoxType::FlexNode(_) => {
                match self.children.last() {
                    Some(LayoutBox {
                        box_type: BoxType::AnonymousBlock,
                        ..
                    }) => {}
                    _ => {
                        let mut anonymous = LayoutBox::new(BoxType::AnonymousBlock);
                        anonymous.text_align = match self.get_style_node().value("text-align") {
                            Some(Value::Keyword(value))
                                if value == "center" || value == "right" =>
                            {
                                Some(value)
                            }
                            _ => None,
                        };
                        self.children.push(anonymous);
                    }
                }
                self.children.last_mut().unwrap()
            }
        }
    }
}

#[derive(Clone, Copy)]
struct LineBounds {
    y: f32,
    min_x: f32,
    max_x: f32,
}

/// Shift an already-laid-out box and all of its descendants (including text
/// fragments) by `(dx, dy)`. Used for post-layout alignment passes.
fn offset_subtree(layout_box: &mut LayoutBox<'_>, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    layout_box.dimensions.content.x += dx;
    layout_box.dimensions.content.y += dy;
    for fragment in &mut layout_box.text_fragments {
        fragment.rect.x += dx;
        fragment.rect.y += dy;
    }
    for child in &mut layout_box.children {
        offset_subtree(child, dx, dy);
    }
}

fn align_text_fragment_lines(
    children: &mut [LayoutBox<'_>],
    container_x: f32,
    container_width: f32,
    align: &str,
) {
    fn collect(boxes: &[LayoutBox<'_>], lines: &mut Vec<LineBounds>) {
        for layout_box in boxes {
            for fragment in &layout_box.text_fragments {
                if let Some(line) = lines
                    .iter_mut()
                    .find(|line| (line.y - fragment.rect.y).abs() < 0.1)
                {
                    line.min_x = line.min_x.min(fragment.rect.x);
                    line.max_x = line.max_x.max(fragment.rect.x + fragment.rect.width);
                } else {
                    lines.push(LineBounds {
                        y: fragment.rect.y,
                        min_x: fragment.rect.x,
                        max_x: fragment.rect.x + fragment.rect.width,
                    });
                }
            }
            collect(&layout_box.children, lines);
        }
    }

    fn shift(boxes: &mut [LayoutBox<'_>], offsets: &[(f32, f32)]) {
        for layout_box in boxes {
            for fragment in &mut layout_box.text_fragments {
                if let Some((_, offset)) = offsets
                    .iter()
                    .find(|(y, _)| (*y - fragment.rect.y).abs() < 0.1)
                {
                    fragment.rect.x += offset;
                }
            }
            shift(&mut layout_box.children, offsets);
            recompute_inline_bounds(layout_box);
        }
    }

    let mut lines = Vec::new();
    collect(children, &mut lines);
    let offsets: Vec<_> = lines
        .iter()
        .map(|line| {
            let line_width = line.max_x - line.min_x;
            let target_x = match align {
                "center" => container_x + (container_width - line_width).max(0.0) / 2.0,
                "right" => container_x + (container_width - line_width).max(0.0),
                _ => line.min_x,
            };
            (line.y, target_x - line.min_x)
        })
        .collect();
    shift(children, &offsets);
}

fn recompute_inline_bounds(layout_box: &mut LayoutBox<'_>) {
    let rects: Vec<Rect> = if layout_box.text_fragments.is_empty() {
        layout_box
            .children
            .iter()
            .filter(|child| matches!(child.box_type, BoxType::InlineNode(_)))
            .map(|child| child.dimensions.content.clone())
            .collect()
    } else {
        layout_box
            .text_fragments
            .iter()
            .map(|fragment| fragment.rect.clone())
            .collect()
    };
    if let Some(first) = rects.first() {
        let min_x = rects.iter().map(|rect| rect.x).fold(first.x, f32::min);
        let min_y = rects.iter().map(|rect| rect.y).fold(first.y, f32::min);
        let max_x = rects
            .iter()
            .map(|rect| rect.x + rect.width)
            .fold(first.x + first.width, f32::max);
        let max_y = rects
            .iter()
            .map(|rect| rect.y + rect.height)
            .fold(first.y + first.height, f32::max);
        layout_box.dimensions.content = Rect {
            x: min_x,
            y: min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_text_fragments(
    child: &mut LayoutBox<'_>,
    start_x: f32,
    start_y: f32,
    max_width: f32,
    cursor_x: &mut f32,
    cursor_y: &mut f32,
    current_line_height: &mut f32,
    pending_space: &mut bool,
) {
    let (text, font_size, font, line_height, white_space, letter_spacing, word_spacing, direction) =
        match &child.box_type {
            BoxType::InlineNode(styled) => match &styled.node.node_type {
                NodeType::Text(text) => {
                    let font_size = match styled.value("font-size") {
                        Some(Value::Length(size, Unit::Px)) => size,
                        Some(Value::Length(size, Unit::Pt)) => size * 1.333,
                        Some(Value::Length(percent, Unit::Percent)) => 16.0 * percent / 100.0,
                        _ => 14.0,
                    };
                    (
                        text.clone(),
                        font_size,
                        crate::toy_engine::text_metrics::font_style_of(styled),
                        crate::toy_engine::text_metrics::line_height_px(styled, font_size),
                        match styled.value("white-space") {
                            Some(Value::Keyword(value)) => value,
                            _ => "normal".into(),
                        },
                        styled
                            .value("letter-spacing")
                            .map(|value| to_px_ref(&value, font_size))
                            .unwrap_or(0.0),
                        styled
                            .value("word-spacing")
                            .map(|value| to_px_ref(&value, font_size))
                            .unwrap_or(0.0),
                        match styled.value("direction") {
                            Some(Value::Keyword(value)) => value,
                            _ => "ltr".into(),
                        },
                    )
                }
                _ => return,
            },
            _ => return,
        };

    child.text_fragments.clear();
    let preserves_newlines = matches!(white_space.as_str(), "pre" | "pre-wrap" | "pre-line");
    let no_wrap = matches!(white_space.as_str(), "nowrap" | "pre");
    let mut words: Vec<(String, bool)> = if preserves_newlines {
        text.split('\n')
            .enumerate()
            .flat_map(|(line_index, line)| {
                line.split_whitespace()
                    .enumerate()
                    .map(move |(word_index, word)| {
                        (word.to_string(), line_index > 0 && word_index == 0)
                    })
            })
            .collect()
    } else {
        text.split_whitespace()
            .map(|word| (word.to_string(), false))
            .collect()
    };
    if direction.eq_ignore_ascii_case("rtl") {
        words.reverse();
    }
    if words.is_empty() {
        *pending_space |= text.chars().any(char::is_whitespace);
        child.dimensions.content = Rect::default();
        return;
    }

    use crate::toy_engine::text_metrics::{char_advance, measure_str};
    let space_advance = char_advance(' ', font) * font_size + word_spacing + letter_spacing;
    let starts_with_space = text.chars().next().is_some_and(char::is_whitespace);
    let ends_with_space = text.chars().next_back().is_some_and(char::is_whitespace);

    for (word_index, (word, force_break)) in words.iter().enumerate() {
        if *force_break {
            *cursor_y += current_line_height.max(line_height);
            *cursor_x = 0.0;
            *current_line_height = 0.0;
        }
        let needs_space =
            (*pending_space || starts_with_space || word_index > 0) && *cursor_x > 0.0;
        let space_width = if needs_space { space_advance } else { 0.0 };
        let word_width = measure_str(word, font_size, font)
            + letter_spacing * word.chars().count().saturating_sub(1) as f32;
        if !no_wrap && *cursor_x > 0.0 && *cursor_x + space_width + word_width > max_width {
            *cursor_y += current_line_height.max(line_height);
            *cursor_x = 0.0;
            *current_line_height = 0.0;
        } else {
            *cursor_x += space_width;
        }

        // Split the word into measured chunks that each fit `max_width`, so a
        // pathological unbroken word never produces an overflowing fragment.
        let mut chunks: Vec<(String, f32)> = Vec::new();
        if no_wrap || word_width <= max_width {
            chunks.push((word.to_string(), word_width));
        } else {
            let mut chunk = String::new();
            let mut chunk_width = 0.0_f32;
            for c in word.chars() {
                let advance = char_advance(c, font) * font_size
                    + if chunk.is_empty() {
                        0.0
                    } else {
                        letter_spacing
                    };
                if !chunk.is_empty() && chunk_width + advance > max_width {
                    chunks.push((std::mem::take(&mut chunk), chunk_width));
                    chunk_width = 0.0;
                }
                chunk.push(c);
                chunk_width += advance;
            }
            if !chunk.is_empty() {
                chunks.push((chunk, chunk_width));
            }
        }

        for (chunk_index, (fragment_text, width)) in chunks.into_iter().enumerate() {
            if chunk_index > 0 {
                *cursor_y += current_line_height.max(line_height);
                *cursor_x = 0.0;
                *current_line_height = 0.0;
            }
            child.text_fragments.push(TextFragment {
                rect: Rect {
                    x: start_x + *cursor_x,
                    y: start_y + *cursor_y,
                    width,
                    height: line_height,
                },
                text: fragment_text,
            });
            *cursor_x += width;
            *current_line_height = current_line_height.max(line_height);
        }
        *pending_space = false;
    }
    *pending_space = ends_with_space;

    let first = &child.text_fragments[0].rect;
    let min_x = child
        .text_fragments
        .iter()
        .map(|fragment| fragment.rect.x)
        .fold(first.x, f32::min);
    let min_y = first.y;
    let max_x = child
        .text_fragments
        .iter()
        .map(|fragment| fragment.rect.x + fragment.rect.width)
        .fold(first.x + first.width, f32::max);
    let max_y = child
        .text_fragments
        .iter()
        .map(|fragment| fragment.rect.y + fragment.rect.height)
        .fold(first.y + first.height, f32::max);
    child.dimensions.content = Rect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    };
}

// ============================================================================
// Tree Construction
// ============================================================================

/// Build a layout tree from a style tree node.
fn table_span(cell: &LayoutBox<'_>) -> usize {
    match &cell.box_type {
        BoxType::BlockNode(style) | BoxType::InlineNode(style) | BoxType::FlexNode(style) => {
            match &style.node.node_type {
                NodeType::Element(element) => element
                    .attributes
                    .get("colspan")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(1)
                    .clamp(1, 100),
                _ => 1,
            }
        }
        BoxType::AnonymousBlock => 1,
    }
}

fn split_grid_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut depth = 0_i32;
    for (index, ch) in value.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ch if ch.is_ascii_whitespace() && depth == 0 => {
                if start < index {
                    tokens.push(value[start..index].trim().to_string());
                }
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    if start < value.len() {
        tokens.push(value[start..].trim().to_string());
    }
    tokens
}

fn expand_grid_repeat(token: &str) -> Vec<String> {
    let lower = token.to_ascii_lowercase();
    if !lower.starts_with("repeat(") || !token.ends_with(')') {
        return vec![token.into()];
    }
    let inner = &token[7..token.len() - 1];
    let Some(comma) = inner.find(',') else {
        return vec![token.into()];
    };
    let count = inner[..comma]
        .trim()
        .parse::<usize>()
        .unwrap_or(1)
        .clamp(1, 32);
    let repeated = split_grid_tokens(inner[comma + 1..].trim());
    (0..count).flat_map(|_| repeated.clone()).collect()
}

fn resolve_grid_tracks(template: &str, container_width: f32, gap: f32) -> Vec<f32> {
    let tokens: Vec<String> = split_grid_tokens(template)
        .into_iter()
        .flat_map(|token| expand_grid_repeat(&token))
        .collect();
    if tokens.is_empty() {
        return vec![container_width];
    }
    let available = (container_width - gap * tokens.len().saturating_sub(1) as f32).max(0.0);
    let mut fixed = 0.0_f32;
    let mut fr_total = 0.0_f32;
    let parsed: Vec<(f32, bool)> = tokens
        .iter()
        .map(|token| {
            let lower = token.to_ascii_lowercase();
            let effective = if lower.starts_with("minmax(") && token.ends_with(')') {
                token[7..token.len() - 1]
                    .rsplit(',')
                    .next()
                    .unwrap_or("1fr")
                    .trim()
            } else {
                token.trim()
            };
            if let Some(value) = effective.strip_suffix("fr") {
                let fraction = value.trim().parse::<f32>().unwrap_or(1.0).max(0.0);
                fr_total += fraction;
                (fraction, true)
            } else if let Some(value) = effective.strip_suffix('%') {
                let size = container_width * value.trim().parse::<f32>().unwrap_or(0.0) / 100.0;
                fixed += size;
                (size, false)
            } else if let Some(value) = effective.strip_suffix("px") {
                let size = value.trim().parse::<f32>().unwrap_or(0.0).max(0.0);
                fixed += size;
                (size, false)
            } else {
                fr_total += 1.0;
                (1.0, true)
            }
        })
        .collect();
    let free = (available - fixed).max(0.0);
    parsed
        .into_iter()
        .map(|(value, fractional)| {
            if fractional {
                if fr_total > 0.0 {
                    free * value / fr_total
                } else {
                    0.0
                }
            } else {
                value
            }
        })
        .collect()
}

fn grid_column_placement(child: &LayoutBox<'_>, column_count: usize) -> (Option<usize>, usize) {
    if matches!(child.box_type, BoxType::AnonymousBlock) {
        return (None, 1);
    }
    let Some(value) = child.get_style_node().value("grid-column") else {
        return (None, 1);
    };
    let text = match value {
        Value::Keyword(value) => value,
        Value::Length(value, _) => (value as usize).to_string(),
        _ => return (None, 1),
    };
    let mut sides = text.split('/').map(str::trim);
    let start = sides
        .next()
        .and_then(|value| value.parse::<usize>().ok())
        .map(|value| value.saturating_sub(1).min(column_count.saturating_sub(1)));
    let span = sides
        .next()
        .and_then(|value| value.strip_prefix("span "))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, column_count.max(1));
    (start, span)
}

fn is_table_row(node: &LayoutBox<'_>) -> bool {
    node.has_element_tag("tr")
}

fn is_table_cell(node: &LayoutBox<'_>) -> bool {
    node.has_element_tag("td") || node.has_element_tag("th")
}

fn table_column_count(node: &LayoutBox<'_>) -> usize {
    if is_table_row(node) {
        return node
            .children
            .iter()
            .filter(|child| is_table_cell(child))
            .map(table_span)
            .sum();
    }
    node.children
        .iter()
        .map(table_column_count)
        .max()
        .unwrap_or(0)
}

fn collect_table_width_hints(node: &LayoutBox<'_>, table_width: f32, hints: &mut [f32]) {
    if is_table_row(node) {
        let mut column = 0;
        for cell in node.children.iter().filter(|child| is_table_cell(child)) {
            let span = table_span(cell).min(hints.len().saturating_sub(column).max(1));
            if let Some(width) = get_explicit_width(cell, table_width) {
                let share = width / span as f32;
                for hint in hints.iter_mut().skip(column).take(span) {
                    *hint = hint.max(share);
                }
            }
            column += span;
            if column >= hints.len() {
                break;
            }
        }
        return;
    }
    for child in &node.children {
        collect_table_width_hints(child, table_width, hints);
    }
}

fn layout_table_group(
    node: &mut LayoutBox<'_>,
    x: f32,
    y: f32,
    width: f32,
    columns: &[f32],
) -> f32 {
    if is_table_row(node) {
        let mut column = 0;
        let mut row_height = 0.0_f32;
        for cell in node
            .children
            .iter_mut()
            .filter(|child| is_table_cell(child))
        {
            if column >= columns.len() {
                break;
            }
            let span = table_span(cell).min(columns.len() - column).max(1);
            let cell_x = x + columns[..column].iter().sum::<f32>();
            let cell_width = columns[column..column + span].iter().sum::<f32>();
            let mut containing = Dimensions::default();
            containing.content.x = cell_x;
            containing.content.y = y;
            containing.content.width = cell_width;
            cell.layout(containing);
            let edges = cell.dimensions.padding.left
                + cell.dimensions.padding.right
                + cell.dimensions.border.left
                + cell.dimensions.border.right
                + cell.dimensions.margin.left
                + cell.dimensions.margin.right;
            cell.dimensions.content.width = (cell_width - edges).max(0.0);
            row_height = row_height.max(cell.dimensions.margin_box().height.max(18.0));
            column += span;
        }
        for cell in node
            .children
            .iter_mut()
            .filter(|child| is_table_cell(child))
        {
            let vertical_edges = cell.dimensions.padding.top
                + cell.dimensions.padding.bottom
                + cell.dimensions.border.top
                + cell.dimensions.border.bottom
                + cell.dimensions.margin.top
                + cell.dimensions.margin.bottom;
            cell.dimensions.content.height = cell
                .dimensions
                .content
                .height
                .max(row_height - vertical_edges);
        }
        node.dimensions.content = Rect {
            x,
            y,
            width,
            height: row_height,
        };
        return row_height;
    }

    let start_y = y;
    let mut cursor_y = y;
    for child in &mut node.children {
        cursor_y += layout_table_group(child, x, cursor_y, width, columns);
    }
    node.dimensions.content = Rect {
        x,
        y: start_y,
        width,
        height: cursor_y - start_y,
    };
    cursor_y - start_y
}

fn positioned_keyword(node: &LayoutBox<'_>) -> String {
    if matches!(node.box_type, BoxType::AnonymousBlock) {
        return "static".into();
    }
    match node.get_style_node().specified_values.get("position") {
        Some(Value::Keyword(value)) => value.clone(),
        _ => "static".into(),
    }
}

fn dimensions_from_rect(rect: Rect) -> Dimensions {
    Dimensions {
        content: rect,
        ..Default::default()
    }
}

fn resolve_positioned_descendants(
    node: &mut LayoutBox<'_>,
    inherited_context: &Dimensions,
    viewport: &Dimensions,
) {
    let position = positioned_keyword(node);
    let descendant_context = if position != "static" {
        dimensions_from_rect(node.dimensions.padding_box())
    } else {
        inherited_context.clone()
    };

    for child in &mut node.children {
        let child_position = positioned_keyword(child);
        if child_position == "absolute" || child_position == "fixed" {
            let target = if child_position == "fixed" {
                viewport
            } else {
                &descendant_context
            };
            child.calculate_block_width(target.clone());
            let style = child.get_style_node();
            let auto = Value::Keyword("auto".into());
            let left = style.lookup("left", "left", &auto);
            let right = style.lookup("right", "right", &auto);
            let top = style.lookup("top", "top", &auto);
            let bottom = style.lookup("bottom", "bottom", &auto);
            let horizontal_edges = child.dimensions.margin.left
                + child.dimensions.border.left
                + child.dimensions.padding.left;
            let vertical_edges = child.dimensions.margin.top
                + child.dimensions.border.top
                + child.dimensions.padding.top;
            let desired_x = if matches!(left, Value::Length(..) | Value::Calc { .. }) {
                target.content.x + to_px_ref(&left, target.content.width) + horizontal_edges
            } else if matches!(right, Value::Length(..) | Value::Calc { .. }) {
                target.content.x + target.content.width
                    - to_px_ref(&right, target.content.width)
                    - child.dimensions.margin_box().width
                    + horizontal_edges
            } else {
                target.content.x + horizontal_edges
            };
            let desired_y = if matches!(top, Value::Length(..) | Value::Calc { .. }) {
                target.content.y + to_px_ref(&top, target.content.height) + vertical_edges
            } else if matches!(bottom, Value::Length(..) | Value::Calc { .. }) {
                target.content.y + target.content.height
                    - to_px_ref(&bottom, target.content.height)
                    - child.dimensions.margin_box().height
                    + vertical_edges
            } else {
                target.content.y + vertical_edges
            };
            offset_subtree(
                child,
                desired_x - child.dimensions.content.x,
                desired_y - child.dimensions.content.y,
            );
        }
        resolve_positioned_descendants(child, &descendant_context, viewport);
    }
}

/// Resolve `absolute` boxes against their nearest positioned ancestor and
/// `fixed` boxes against the viewport after normal-flow geometry is known.
pub fn resolve_positioned_layout(root: &mut LayoutBox<'_>, width: f32, height: f32) {
    let viewport = Dimensions {
        content: Rect {
            x: 0.0,
            y: 0.0,
            width: width.max(1.0),
            height: height.max(1.0),
        },
        ..Default::default()
    };
    resolve_positioned_descendants(root, &viewport, &viewport);
}

pub fn build_layout_tree<'a>(style_node: &'a StyledNode<'a>) -> Option<LayoutBox<'a>> {
    let display = style_node.display();

    if display == Display::None {
        return None;
    }

    let mut root = LayoutBox::new(match display {
        Display::Block => BoxType::BlockNode(style_node),
        Display::Inline => BoxType::InlineNode(style_node),
        Display::Flex => BoxType::FlexNode(style_node),
        Display::None => unreachable!(),
    });

    for (index, child) in style_node.children.iter().enumerate() {
        if matches!(display, Display::Block | Display::Flex)
            && matches!(&child.node.node_type, NodeType::Text(text) if text.trim().is_empty())
        {
            let neighbor_is_inline_content = |candidate: &StyledNode<'_>| {
                candidate.display() == Display::Inline
                    && !matches!(&candidate.node.node_type, NodeType::Text(text) if text.trim().is_empty())
            };
            let inline_before = style_node.children[..index]
                .iter()
                .rev()
                .find(|candidate| candidate.display() != Display::None)
                .is_some_and(neighbor_is_inline_content);
            let inline_after = style_node.children[index + 1..]
                .iter()
                .find(|candidate| candidate.display() != Display::None)
                .is_some_and(neighbor_is_inline_content);
            if !(inline_before && inline_after) {
                continue;
            }
        }
        if let Some(child_box) = build_layout_tree(child) {
            let child_display = child.display();
            match display {
                Display::Flex => {
                    // Flex containers: all children become direct flex items
                    root.children.push(child_box);
                }
                _ => {
                    match child_display {
                        Display::Block | Display::Flex => root.children.push(child_box),
                        Display::Inline => root.get_inline_container().children.push(child_box),
                        Display::None => {} // already filtered above
                    }
                }
            }
        }
    }

    Some(root)
}

// ============================================================================
// Inline Measurement Helpers
// ============================================================================

/// Estimate the pixel width of an inline layout box from its content.
fn estimate_inline_width(lb: &LayoutBox, max_width: f32) -> f32 {
    match &lb.box_type {
        BoxType::InlineNode(styled) | BoxType::BlockNode(styled) | BoxType::FlexNode(styled) => {
            match &styled.node.node_type {
                NodeType::Text(text) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        // Whitespace-only text node: give a small width to
                        // preserve inter-element spacing
                        if !text.is_empty() {
                            return 4.0;
                        }
                        return 0.0;
                    }
                    let font_size = match styled.value("font-size") {
                        Some(Value::Length(size, Unit::Px)) => size,
                        Some(Value::Length(size, Unit::Pt)) => size * 1.333,
                        Some(Value::Length(percent, Unit::Percent)) => 16.0 * percent / 100.0,
                        _ => 14.0,
                    };
                    let font = crate::toy_engine::text_metrics::font_style_of(styled);
                    crate::toy_engine::text_metrics::measure_str(trimmed, font_size, font)
                        .min(max_width)
                }
                NodeType::Element(elem) => {
                    // <img> — use width attribute or default 200px, clamped to container and viewport
                    if elem.tag_name == "img" {
                        let viewport_limit = VIEWPORT_SIZE.with(|size| size.get().0);
                        let clamp = max_width.min(viewport_limit);
                        let css_width = styled
                            .value("width")
                            .filter(|value| !matches!(value, Value::Keyword(keyword) if keyword == "auto"))
                            .map(|value| to_px_ref(&value, max_width))
                            .filter(|value| *value > 0.0);
                        let attribute_width = elem
                            .attributes
                            .get("width")
                            .and_then(|value| parse_dimension_attribute(value, 16.0));
                        let height_hint = styled
                            .value("height")
                            .map(|value| to_px_ref(&value, max_width))
                            .filter(|value| *value > 0.0)
                            .or_else(|| {
                                elem.attributes
                                    .get("height")
                                    .and_then(|value| parse_dimension_attribute(value, 16.0))
                            });
                        return css_width
                            .or(attribute_width)
                            // Inline SVG/icon images are commonly square and
                            // specify only height in CSS or an HTML em value.
                            .or(height_hint)
                            .unwrap_or(200.0)
                            .min(clamp);
                    }
                    if lb.children.is_empty() {
                        return 0.0;
                    }
                    lb.children
                        .iter()
                        .map(|c| estimate_inline_width(c, max_width))
                        .sum::<f32>()
                        .min(max_width)
                }
            }
        }
        BoxType::AnonymousBlock => lb
            .children
            .iter()
            .map(|c| estimate_inline_width(c, max_width))
            .sum::<f32>()
            .min(max_width),
    }
}

fn parse_dimension_attribute(value: &str, font_size: f32) -> Option<f32> {
    let value = value.trim();
    if let Some(number) = value.strip_suffix("px") {
        number.trim().parse().ok()
    } else if let Some(number) = value.strip_suffix("em") {
        number
            .trim()
            .parse::<f32>()
            .ok()
            .map(|number| number * font_size)
    } else {
        value.parse().ok()
    }
}

/// Get the height of a leaf (childless) layout box.
fn get_leaf_height(lb: &LayoutBox, line_height: f32) -> f32 {
    if let BoxType::InlineNode(styled) | BoxType::BlockNode(styled) | BoxType::FlexNode(styled) =
        &lb.box_type
    {
        // 1. Explicit CSS height has highest priority
        if let Some(Value::Length(h, Unit::Px)) = styled.value("height") {
            return h;
        }
        if let Some(value @ Value::Length(_, Unit::Vw | Unit::Vh)) = styled.value("height") {
            return to_px(&value);
        }

        // 2. Fall back to proportional scaling for image elements
        if let NodeType::Element(elem) = &styled.node.node_type {
            if elem.tag_name == "img" {
                let attr_w = elem
                    .attributes
                    .get("width")
                    .and_then(|v| v.parse::<f32>().ok());
                let attr_h = elem
                    .attributes
                    .get("height")
                    .and_then(|v| v.parse::<f32>().ok());

                match (attr_w, attr_h) {
                    (Some(w), Some(h)) => {
                        if w > 0.0 {
                            let ratio = h / w;
                            let computed_width = lb.dimensions.content.width;
                            if computed_width > 0.0 {
                                return computed_width * ratio;
                            }
                        }
                        return h;
                    }
                    (_, Some(h)) => return h,
                    _ => return 150.0, // Default leaf image size
                }
            }
        }

        // 3. For text nodes, estimate wrapped height based on content width
        if let NodeType::Text(text) = &styled.node.node_type {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let content_w = lb.dimensions.content.width;
                if content_w > 0.0 {
                    let font_sz = match styled.value("font-size") {
                        Some(Value::Length(sz, Unit::Px)) => sz,
                        _ => 14.0,
                    };
                    let font = crate::toy_engine::text_metrics::font_style_of(styled);
                    let text_width =
                        crate::toy_engine::text_metrics::measure_str(trimmed, font_sz, font);
                    let lines = (text_width / content_w).ceil().max(1.0);
                    return lines
                        * crate::toy_engine::text_metrics::line_height_px(styled, font_sz);
                }
            }
        }
    }
    line_height
}

/// Get the explicit CSS width of a layout box, if specified.
fn get_explicit_width(lb: &LayoutBox, container_width: f32) -> Option<f32> {
    match &lb.box_type {
        BoxType::BlockNode(s) | BoxType::InlineNode(s) | BoxType::FlexNode(s) => {
            match s.value("width") {
                Some(Value::Length(w, Unit::Px)) => Some(w),
                Some(Value::Length(pct, Unit::Percent)) => Some(container_width * pct / 100.0),
                Some(value @ Value::Length(_, Unit::Vw | Unit::Vh)) => Some(to_px(&value)),
                Some(value @ Value::Calc { .. }) => Some(to_px_ref(&value, container_width)),
                _ => None,
            }
        }
        BoxType::AnonymousBlock => None,
    }
}

// ============================================================================
// Unit Resolution Helpers
// ============================================================================

/// Convert a CSS value to pixels (without a reference for percentage).
pub fn to_px(value: &Value) -> f32 {
    match value {
        Value::Length(f, Unit::Px) => *f,
        Value::Length(f, Unit::Pt) => f * 1.333,
        Value::Length(_, Unit::Percent) => 0.0, // no reference available
        Value::Length(f, Unit::Vw) => VIEWPORT_SIZE.with(|size| size.get().0 * f / 100.0),
        Value::Length(f, Unit::Vh) => VIEWPORT_SIZE.with(|size| size.get().1 * f / 100.0),
        // Safety net: the computed-style pass resolves em/rem to px before
        // layout. If one slips through, use the 16px default root size.
        Value::Length(f, Unit::Em | Unit::Rem) => f * 16.0,
        // No containing-block reference, so the percentage part contributes 0.
        Value::Calc { px, .. } => *px,
        _ => 0.0,
    }
}

/// Convert a CSS value to pixels with a reference value for percentage resolution.
pub fn to_px_ref(value: &Value, reference: f32) -> f32 {
    match value {
        Value::Length(f, Unit::Px) => *f,
        Value::Length(f, Unit::Pt) => f * 1.333,
        Value::Length(f, Unit::Percent) => reference * f / 100.0,
        Value::Length(f, Unit::Vw) => VIEWPORT_SIZE.with(|size| size.get().0 * f / 100.0),
        Value::Length(f, Unit::Vh) => VIEWPORT_SIZE.with(|size| size.get().1 * f / 100.0),
        // Safety net; see `to_px`.
        Value::Length(f, Unit::Em | Unit::Rem) => f * 16.0,
        // `calc(percent% ± px)` resolved against the containing-block dimension.
        Value::Calc { percent, px } => reference * percent / 100.0 + px,
        _ => 0.0,
    }
}

fn sum_lengths_ref(values: &[&Value], reference: f32) -> f32 {
    values.iter().map(|v| to_px_ref(v, reference)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy_engine::{css::parse_css, html::parse_html, style::style_tree};

    fn assert_non_negative_widths(node: &LayoutBox<'_>) {
        assert!(
            node.dimensions.content.width >= 0.0,
            "negative box width: {:?}",
            node.dimensions
        );
        for child in &node.children {
            assert_non_negative_widths(child);
        }
    }

    fn find_tag<'a, 'b>(node: &'a LayoutBox<'b>, tag: &str) -> Option<&'a LayoutBox<'b>> {
        let matches = match &node.box_type {
            BoxType::BlockNode(style) | BoxType::InlineNode(style) | BoxType::FlexNode(style) => {
                matches!(&style.node.node_type, NodeType::Element(element) if element.tag_name == tag)
            }
            BoxType::AnonymousBlock => false,
        };
        if matches {
            return Some(node);
        }
        node.children.iter().find_map(|child| find_tag(child, tag))
    }

    #[test]
    fn nested_inline_wrap_never_produces_negative_width() {
        let dom = parse_html(
            "<div><span>prefix <strong>a very long wrapped phrase</strong></span></div>".into(),
        );
        let css =
            parse_css("div { display:block; width:60px } span,strong { display:inline }".into());
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 60.0;
        layout.layout(viewport);
        assert_non_negative_widths(&layout);
    }

    #[test]
    fn viewport_units_and_auto_margins_use_live_viewport() {
        set_viewport_size(1280.0, 720.0);
        assert_eq!(to_px(&Value::Length(60.0, Unit::Vw)), 768.0);
        assert_eq!(to_px(&Value::Length(15.0, Unit::Vh)), 108.0);

        let dom = parse_html("<div>centered</div>".into());
        let css =
            parse_css("html, body, div { display:block } div { width:60vw; margin:0 auto }".into());
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 1280.0;
        layout.layout(viewport);
        let div = find_tag(&layout, "div").unwrap();
        assert!((div.dimensions.content.width - 768.0).abs() < 0.01);
        assert!(
            (div.dimensions.content.x - 256.0).abs() < 0.01,
            "unexpected centered x: {} (margins {:?})",
            div.dimensions.content.x,
            div.dimensions.margin
        );
    }

    #[test]
    fn mixed_unit_calc_width_resolves_against_containing_block() {
        // `to_px_ref` is the shared resolution point.
        assert_eq!(
            to_px_ref(
                &Value::Calc {
                    percent: 100.0,
                    px: -20.0
                },
                500.0
            ),
            480.0
        );

        // End-to-end: a block whose width is `calc(100% - 40px)` against a
        // 500px containing block lays out at 460px (the calc value survives the
        // full parse → style → layout pipeline, not just `to_px_ref`).
        let dom = parse_html("<div class='a'>x</div>".into());
        let css =
            parse_css("html, body, div { display:block } .a { width: calc(100% - 40px) }".into());
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        let a = find_tag(&layout, "div").unwrap();
        assert!(
            (a.dimensions.content.width - 460.0).abs() < 0.01,
            "calc width resolved to {}",
            a.dimensions.content.width
        );
    }

    #[test]
    fn box_sizing_border_box_and_min_max_clamps() {
        let dom = parse_html("<div class='bb'>x</div><div class='mx'>y</div>".into());
        let css = parse_css(
            "html, body, div { display:block } \
             .bb { box-sizing:border-box; width:200px; padding:20px; border:5px solid red } \
             .mx { width:900px; max-width:300px; min-height:50px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);

        fn find_class<'a, 'b>(node: &'a LayoutBox<'b>, class: &str) -> Option<&'a LayoutBox<'b>> {
            if let BoxType::BlockNode(s) | BoxType::InlineNode(s) | BoxType::FlexNode(s) =
                &node.box_type
            {
                if let NodeType::Element(e) = &s.node.node_type {
                    if e.attributes.get("class").map(String::as_str) == Some(class) {
                        return Some(node);
                    }
                }
            }
            node.children.iter().find_map(|c| find_class(c, class))
        }

        // border-box: 200 declared − 2×20 padding − 2×5 border = 150 content.
        let bb = find_class(&layout, "bb").unwrap();
        assert!(
            (bb.dimensions.content.width - 150.0).abs() < 0.01,
            "border-box content width: {}",
            bb.dimensions.content.width
        );
        // max-width caps 900 → 300; min-height raises to 50.
        let mx = find_class(&layout, "mx").unwrap();
        assert!((mx.dimensions.content.width - 300.0).abs() < 0.01);
        assert!(mx.dimensions.content.height >= 50.0);
    }

    #[test]
    fn relative_position_offsets_box_and_children() {
        let dom = parse_html("<div class='r'><p>inner</p></div>".into());
        let css = parse_css(
            "html, body, div, p { display:block } \
             .r { position:relative; left:30px; top:10px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        let div = find_tag(&layout, "div").unwrap();
        let p = find_tag(&layout, "p").unwrap();
        assert!((div.dimensions.content.x - 30.0).abs() < 0.01);
        // The child lays out after the shift, so it inherits the offset.
        assert!((p.dimensions.content.x - 30.0).abs() < 0.01);
        assert!(div.dimensions.content.y >= 10.0);
    }

    #[test]
    fn parent_and_first_child_top_margins_collapse() {
        let dom = parse_html("<div class='outer'><p class='inner'>x</p></div>".into());
        let css = parse_css(
            "html, body, div, p { display:block } \
             .outer { margin-top:8px } .inner { margin-top:20px; height:10px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        let outer = find_tag(&layout, "div").unwrap();
        let inner = find_tag(&layout, "p").unwrap();
        // Collapsed: the child sits flush with the parent's top edge, and the
        // pair sits max(8, 20) = 20 below the flow position, not 8 + 20 = 28.
        assert!(
            (inner.dimensions.content.y - outer.dimensions.content.y).abs() < 0.01,
            "child should be flush with parent top: parent {} child {}",
            outer.dimensions.content.y,
            inner.dimensions.content.y
        );
        assert!(
            (outer.dimensions.margin.top - 20.0).abs() < 0.01,
            "collapsed margin should be max(8,20)=20, got {}",
            outer.dimensions.margin.top
        );
    }

    #[test]
    fn flex_grow_justify_and_align_items() {
        // grow: 100px fixed + grow-1 + grow-3 in 500px → 100 + 100 + 300.
        let dom = parse_html(
            "<div class='row'>\
             <div class='a'>a</div><div class='b'>b</div><div class='c'>c</div></div>"
                .into(),
        );
        let css = parse_css(
            "html, body, div { display:block } \
             .row { display:flex; width:500px } \
             .a { width:100px; height:10px } \
             .b { flex-grow:1; flex-basis:0; height:10px } \
             .c { flex-grow:3; flex-basis:0; height:40px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);

        fn collect<'a, 'b>(node: &'a LayoutBox<'b>, out: &mut Vec<&'a LayoutBox<'b>>) {
            if let BoxType::BlockNode(s) | BoxType::FlexNode(s) = &node.box_type {
                if let NodeType::Element(e) = &s.node.node_type {
                    if matches!(
                        e.attributes.get("class").map(String::as_str),
                        Some("a" | "b" | "c")
                    ) {
                        out.push(node);
                    }
                }
            }
            for child in &node.children {
                collect(child, out);
            }
        }
        let mut items = Vec::new();
        collect(&layout, &mut items);
        assert_eq!(items.len(), 3);
        let widths: Vec<f32> = items.iter().map(|b| b.dimensions.content.width).collect();
        assert!((widths[0] - 100.0).abs() < 0.5, "fixed: {:?}", widths);
        assert!((widths[1] - 100.0).abs() < 0.5, "grow 1: {:?}", widths);
        assert!((widths[2] - 300.0).abs() < 0.5, "grow 3: {:?}", widths);

        // justify-content: center leaves equal space either side.
        let dom2 = parse_html("<div class='row'><div class='a'>a</div></div>".into());
        let css2 = parse_css(
            "html, body, div { display:block } \
             .row { display:flex; width:500px; justify-content:center } \
             .a { width:100px; height:10px }"
                .into(),
        );
        let styled2 = style_tree(&dom2, &css2);
        let mut layout2 = build_layout_tree(&styled2).unwrap();
        let mut viewport2 = Dimensions::default();
        viewport2.content.width = 500.0;
        layout2.layout(viewport2);
        let mut items2 = Vec::new();
        collect(&layout2, &mut items2);
        assert!(
            (items2[0].dimensions.content.x - 200.0).abs() < 0.5,
            "centered item x: {}",
            items2[0].dimensions.content.x
        );
    }

    #[test]
    fn block_formatting_ignores_indentation_whitespace() {
        let dom = parse_html("<div>\n  <p>one</p>\n  <p>two</p>\n</div>".into());
        let css = parse_css("div,p { display:block }".into());
        let styled = style_tree(&dom, &css);
        let layout = build_layout_tree(&styled).unwrap();
        let div = find_tag(&layout, "div").unwrap();
        assert_eq!(div.children.len(), 2);
    }

    #[test]
    fn adjacent_positive_block_margins_collapse() {
        let dom = parse_html("<main><p>one</p><section>two</section></main>".into());
        let css = parse_css(
            "main,p,section { display:block } p { height:10px; margin-bottom:20px } section { height:10px; margin-top:30px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        let first = find_tag(&layout, "p").unwrap().dimensions.border_box();
        let second = find_tag(&layout, "section")
            .unwrap()
            .dimensions
            .border_box();
        assert!((second.y - (first.y + first.height) - 30.0).abs() < 0.01);
    }

    #[test]
    fn image_width_uses_live_viewport_clamp() {
        set_viewport_size(1000.0, 720.0);
        let dom = parse_html("<img width=1200 height=600>".into());
        let css = parse_css("html, body { display:block } img { display:inline }".into());
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 1000.0;
        layout.layout(viewport);
        let image = find_tag(&layout, "img").unwrap();
        assert!((image.dimensions.content.width - 1000.0).abs() < 0.01);
    }

    #[test]
    fn css_height_only_image_uses_square_inline_fallback() {
        let dom = parse_html("<div><img src='icon.svg'></div>".into());
        let css = parse_css(
            "html,body,div { display:block } img { display:inline; height:1em; font-size:16px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 300.0;
        layout.layout(viewport);
        let image = find_tag(&layout, "img").unwrap();
        assert!((image.dimensions.content.width - 16.0).abs() < 0.1);
        assert!((image.dimensions.content.height - 16.0).abs() < 0.1);
    }

    #[test]
    fn unitless_line_height_scales_with_descendant_font_size() {
        let dom = parse_html("<main><h1>heading</h1></main>".into());
        let css = parse_css(
            "html,body,main,h1 { display:block } main { line-height:1.4 } h1 { font-size:32px }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        let heading = find_tag(&layout, "h1").unwrap();
        assert!((heading.dimensions.content.height - 44.8).abs() < 0.1);
    }

    #[test]
    fn inline_block_is_atomic_in_surrounding_line() {
        let dom = parse_html("<div><i><b>inside</b></i><em>after</em></div>".into());
        let css = parse_css(
            "html,body,div { display:block } i { display:inline-block; width:80px; padding:5px } b,em { display:inline }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 300.0;
        layout.layout(viewport);
        let atomic = find_tag(&layout, "i").unwrap().dimensions.margin_box();
        let following = find_tag(&layout, "em").unwrap();
        assert!((atomic.width - 90.0).abs() < 0.1);
        assert!(following.dimensions.content.x >= atomic.x + atomic.width - 0.1);
    }

    #[test]
    fn float_excludes_following_block_and_clear_moves_below_it() {
        let dom = parse_html(
            "<main><aside>float</aside><p>wrapped text</p><section>clear</section></main>".into(),
        );
        let css = parse_css(
            "html,body,main,aside,p,section { display:block } aside { float:left; width:80px; height:60px } p { height:20px } section { clear:both; height:10px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 300.0;
        layout.layout(viewport);
        let floated = find_tag(&layout, "aside").unwrap().dimensions.margin_box();
        let paragraph = find_tag(&layout, "p").unwrap();
        let cleared = find_tag(&layout, "section").unwrap();
        assert!(paragraph.dimensions.content.x >= floated.x + floated.width - 0.1);
        assert!((paragraph.dimensions.content.width - 220.0).abs() < 0.1);
        assert!(cleared.dimensions.content.y >= floated.y + floated.height - 0.1);
    }

    #[test]
    fn adjacent_left_floats_share_a_line_and_parent_contains_band() {
        let dom = parse_html("<main><aside></aside><section></section></main>".into());
        let css = parse_css(
            "html,body,main,aside,section { display:block } main { width:800px } aside { float:left; width:40%; height:100px; margin-right:16px } section { float:left; width:55%; height:80px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 800.0;
        layout.layout(viewport);
        let parent = find_tag(&layout, "main").unwrap();
        let left = find_tag(&layout, "aside").unwrap().dimensions.margin_box();
        let right = find_tag(&layout, "section")
            .unwrap()
            .dimensions
            .margin_box();
        assert!(right.x >= left.x + left.width - 0.1);
        assert!((right.y - left.y).abs() < 0.1);
        assert!(parent.dimensions.content.height >= 100.0);
    }

    #[test]
    fn table_lays_out_rows_columns_and_colspan() {
        let dom = parse_html(
            "<table><tbody><tr><th width='100'>A</th><th>B</th></tr><tr><td colspan='2'>wide</td></tr></tbody></table>".into(),
        );
        let css = parse_css(
            "html,body,table,tbody,tr,th,td { display:block } table { width:300px } th,td { border:1px solid black; padding:2px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 300.0;
        layout.layout(viewport);

        fn collect_cells<'a, 'b>(node: &'a LayoutBox<'b>, out: &mut Vec<&'a LayoutBox<'b>>) {
            if is_table_cell(node) {
                out.push(node);
            }
            for child in &node.children {
                collect_cells(child, out);
            }
        }
        let mut cells = Vec::new();
        collect_cells(&layout, &mut cells);
        assert_eq!(cells.len(), 3);
        assert!(cells[1].dimensions.content.x > cells[0].dimensions.content.x);
        assert!((cells[2].dimensions.margin_box().width - 300.0).abs() < 0.2);
        assert!(cells[2].dimensions.content.y >= cells[0].dimensions.margin_box().height - 0.1);
    }

    #[test]
    fn grid_resolves_tracks_gaps_and_column_span() {
        let dom = parse_html(
            "<main><div class='a'>A</div><div class='b'>B</div><div class='c'>C</div></main>"
                .into(),
        );
        let css = parse_css(
            "html,body,div { display:block } main { display:grid; width:400px; grid-template-columns:100px 1fr 1fr; column-gap:10px; row-gap:5px } .a { height:20px } .b { height:20px; grid-column:2 / span 2 } .c { height:20px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 400.0;
        layout.layout(viewport);
        let grid = find_tag(&layout, "main").unwrap();
        let a = &grid.children[0];
        let b = &grid.children[1];
        let c = &grid.children[2];
        assert!((a.dimensions.content.width - 100.0).abs() < 0.1);
        assert!(b.dimensions.content.x >= a.dimensions.content.x + 110.0 - 0.1);
        assert!((b.dimensions.margin_box().width - 290.0).abs() < 0.2);
        assert!(c.dimensions.content.y >= a.dimensions.content.y + 25.0 - 0.1);
    }

    #[test]
    fn absolute_uses_nearest_positioned_ancestor_and_fixed_uses_viewport() {
        let dom = parse_html("<main><section><i></i></section></main><aside></aside>".into());
        let css = parse_css(
            "html,body,main,section,i,aside { display:block } main { position:relative; width:200px; height:100px; padding:20px } section { margin-left:50px } i { position:absolute; left:10px; top:15px; width:30px; height:10px } aside { position:fixed; right:5px; bottom:7px; width:40px; height:20px }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 500.0;
        layout.layout(viewport);
        resolve_positioned_layout(&mut layout, 500.0, 300.0);
        let main = find_tag(&layout, "main").unwrap();
        let absolute = find_tag(&layout, "i").unwrap();
        let fixed = find_tag(&layout, "aside").unwrap();
        let containing = main.dimensions.padding_box();
        assert!((absolute.dimensions.content.x - (containing.x + 10.0)).abs() < 0.1);
        assert!((absolute.dimensions.content.y - (containing.y + 15.0)).abs() < 0.1);
        assert!(
            (fixed.dimensions.margin_box().x + fixed.dimensions.margin_box().width - 495.0).abs()
                < 0.1
        );
        assert!(
            (fixed.dimensions.margin_box().y + fixed.dimensions.margin_box().height - 293.0).abs()
                < 0.1
        );
    }

    #[test]
    fn typography_honors_nowrap_newlines_spacing_and_rtl_order() {
        fn fragments<'a>(node: &'a LayoutBox<'_>, out: &mut Vec<&'a TextFragment>) {
            out.extend(&node.text_fragments);
            for child in &node.children {
                fragments(child, out);
            }
        }
        let dom = parse_html("<div>ab cd</div>".into());
        let css = parse_css(
            "html,body,div { display:block } div { width:30px; white-space:nowrap; letter-spacing:2px; word-spacing:5px; direction:rtl }".into(),
        );
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 100.0;
        layout.layout(viewport);
        let mut words = Vec::new();
        fragments(&layout, &mut words);
        assert_eq!(
            words
                .iter()
                .map(|fragment| fragment.text.as_str())
                .collect::<Vec<_>>(),
            vec!["cd", "ab"]
        );
        assert!((words[0].rect.y - words[1].rect.y).abs() < 0.1);
        assert!(words[1].rect.x + words[1].rect.width - words[0].rect.x > 30.0);

        let dom = parse_html("<div>first\nsecond</div>".into());
        let css = parse_css("html,body,div { display:block } div { white-space:pre-line }".into());
        let styled = style_tree(&dom, &css);
        let mut layout = build_layout_tree(&styled).unwrap();
        let mut viewport = Dimensions::default();
        viewport.content.width = 200.0;
        layout.layout(viewport);
        let mut lines = Vec::new();
        fragments(&layout, &mut lines);
        assert!(lines[1].rect.y > lines[0].rect.y);
    }
}
