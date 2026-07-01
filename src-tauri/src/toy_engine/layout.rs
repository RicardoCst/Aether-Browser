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
        self.layout_block_children();
        self.calculate_block_height(containing_height);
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

        self.dimensions.content.width = to_px_ref(&width, ref_w).max(0.0);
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
        }
    }

    fn layout_block_children(&mut self) {
        let mut previous_bottom_margin: Option<f32> = None;
        for child in &mut self.children {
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

            child.layout(self.dimensions.clone());

            if !child.is_absolute() {
                self.dimensions.content.height += child.dimensions.margin_box().height;
                previous_bottom_margin = Some(child.dimensions.margin.bottom.max(0.0));
            }
        }
    }

    fn calculate_block_height(&mut self, containing_height: f32) {
        match self.get_style_node().value("height") {
            Some(Value::Length(h, Unit::Px)) => {
                self.dimensions.content.height = h;
            }
            Some(Value::Length(h, Unit::Pt)) => {
                self.dimensions.content.height = h * 1.333;
            }
            Some(Value::Length(h, Unit::Percent)) if containing_height > 0.0 => {
                self.dimensions.content.height = containing_height * h / 100.0;
            }
            Some(value @ Value::Length(_, Unit::Vw | Unit::Vh)) => {
                self.dimensions.content.height = to_px(&value);
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------------------
    // Flexbox Layout
    // -------------------------------------------------------------------------

    fn layout_flex(&mut self, containing_block: Dimensions) {
        let containing_height = containing_block.content.height;
        self.calculate_block_width(containing_block.clone());
        self.calculate_block_position(containing_block.clone());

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

    /// Lay out flex children in a horizontal row with wrapping.
    fn layout_flex_row(&mut self) {
        let container_width = self.dimensions.content.width;
        let start_x = self.dimensions.content.x;
        let start_y = self.dimensions.content.y;
        let flex_wrap = matches!(
            self.get_style_node().value("flex-wrap"),
            Some(Value::Keyword(value)) if value == "wrap" || value == "wrap-reverse"
        );
        let gap = self
            .get_style_node()
            .value("gap")
            .map(|value| to_px_ref(&value, container_width))
            .unwrap_or(0.0)
            .max(0.0);

        if self.children.is_empty() {
            self.dimensions.content.height = 0.0;
            return;
        }

        // Pass 1: determine each child's width
        let child_count = self.children.len();
        let mut child_widths: Vec<f32> = Vec::with_capacity(child_count);
        let mut total_explicit: f32 = 0.0;
        let mut auto_count: usize = 0;

        for child in &mut self.children {
            if child.is_absolute() {
                child_widths.push(0.0);
                continue;
            }

            if let Some(w) = get_explicit_width(child, container_width) {
                child_widths.push(w);
                total_explicit += w;
            } else {
                child_widths.push(-1.0); // marker for auto
                auto_count += 1;
            }
        }

        // Distribute remaining space to auto-width children
        let total_gap = gap * child_count.saturating_sub(1) as f32;
        let remaining = (container_width - total_explicit - total_gap).max(0.0);
        let auto_width = if auto_count > 0 {
            remaining / auto_count as f32
        } else {
            0.0
        };
        for w in &mut child_widths {
            if *w < 0.0 {
                *w = auto_width;
            }
        }

        // Pass 2: position and layout children
        let mut cursor_x: f32 = 0.0;
        let mut cursor_y: f32 = 0.0;
        let mut row_height: f32 = 0.0;

        for (i, child) in self.children.iter_mut().enumerate() {
            let cw = child_widths[i];

            if child.is_absolute() {
                // Lay out absolutely relative to container, bypassing flex cursor
                let cb = self.dimensions.clone();
                child.layout(cb);
                continue;
            }

            // Wrap to next row if overflowing
            if flex_wrap && cursor_x > 0.0 && cursor_x + cw > container_width + 0.5 {
                cursor_y += row_height;
                cursor_x = 0.0;
                row_height = 0.0;
            }

            // Run the child's normal layout path so its margin, border,
            // padding, explicit height, and nested layout are preserved.
            let mut child_cb = Dimensions::default();
            child_cb.content.x = start_x + cursor_x;
            child_cb.content.y = start_y + cursor_y;
            child_cb.content.width = cw;
            child.layout(child_cb);
            if child.children.is_empty() && child.dimensions.content.height <= 0.0 {
                child.dimensions.content.height = get_leaf_height(child, 18.0);
            }

            let outer = child.dimensions.margin_box();
            cursor_x += outer.width.max(cw) + gap;
            row_height = row_height.max(outer.height.max(18.0));
        }

        self.dimensions.content.height = cursor_y + row_height;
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
    let (text, font_size) = match &child.box_type {
        BoxType::InlineNode(styled) => match &styled.node.node_type {
            NodeType::Text(text) => {
                let font_size = match styled.value("font-size") {
                    Some(Value::Length(size, Unit::Px)) => size,
                    Some(Value::Length(size, Unit::Pt)) => size * 1.333,
                    Some(Value::Length(percent, Unit::Percent)) => 16.0 * percent / 100.0,
                    _ => 14.0,
                };
                (text.clone(), font_size)
            }
            _ => return,
        },
        _ => return,
    };

    child.text_fragments.clear();
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        *pending_space |= text.chars().any(char::is_whitespace);
        child.dimensions.content = Rect::default();
        return;
    }

    let char_width = font_size * 0.52;
    let line_height = font_size * 1.2;
    let starts_with_space = text.chars().next().is_some_and(char::is_whitespace);
    let ends_with_space = text.chars().next_back().is_some_and(char::is_whitespace);
    let max_chars = (max_width / char_width).floor().max(1.0) as usize;

    for (word_index, word) in words.iter().enumerate() {
        let needs_space =
            (*pending_space || starts_with_space || word_index > 0) && *cursor_x > 0.0;
        let space_width = if needs_space { char_width } else { 0.0 };
        let word_width = word.chars().count() as f32 * char_width;
        if *cursor_x > 0.0 && *cursor_x + space_width + word_width > max_width {
            *cursor_y += current_line_height.max(line_height);
            *cursor_x = 0.0;
            *current_line_height = 0.0;
        } else {
            *cursor_x += space_width;
        }

        let chars: Vec<char> = word.chars().collect();
        for (chunk_index, chunk) in chars.chunks(max_chars).enumerate() {
            if chunk_index > 0 {
                *cursor_y += current_line_height.max(line_height);
                *cursor_x = 0.0;
                *current_line_height = 0.0;
            }
            let fragment_text: String = chunk.iter().collect();
            let width = chunk.len() as f32 * char_width;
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
                    // ~14px font × 0.52 char-width ratio ≈ 7.3px per char
                    let font_size = match styled.value("font-size") {
                        Some(Value::Length(size, Unit::Px)) => size,
                        Some(Value::Length(size, Unit::Pt)) => size * 1.333,
                        Some(Value::Length(percent, Unit::Percent)) => 16.0 * percent / 100.0,
                        _ => 14.0,
                    };
                    (trimmed.chars().count() as f32 * font_size * 0.52).min(max_width)
                }
                NodeType::Element(elem) => {
                    // <img> — use width attribute or default 200px, clamped to container and viewport
                    if elem.tag_name == "img" {
                        let viewport_limit = VIEWPORT_SIZE.with(|size| size.get().0);
                        let clamp = max_width.min(viewport_limit);
                        return elem
                            .attributes
                            .get("width")
                            .and_then(|v| v.parse::<f32>().ok())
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
                    let ch_width = font_sz * 0.52;
                    let text_width = trimmed.chars().count() as f32 * ch_width;
                    let lines = (text_width / content_w).ceil().max(1.0);
                    return lines * font_sz * 1.2;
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
}
