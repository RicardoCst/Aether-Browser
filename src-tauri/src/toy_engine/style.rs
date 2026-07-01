//! Style Tree — matches DOM nodes with computed CSS values.
//!
//! Enhancements over the original:
//! - `Display::Flex` for flexbox containers
//! - CSS property inheritance (color, font-size, etc. cascade to children)
//! - Inline `style="..."` attribute parsing (highest specificity)

use crate::toy_engine::css::{
    nth_matches, parse_inline_style, resolve_css_value, Combinator, Rule, Selector, SimpleSelector,
    Specificity, Stylesheet, Value,
};
use crate::toy_engine::html::{ElementData, Node, NodeType};
use std::collections::HashMap;

// ============================================================================
// Style Tree Types
// ============================================================================

pub type PropertyMap = HashMap<String, Value>;

/// A node in the Style Tree.
#[derive(Debug)]
pub struct StyledNode<'a> {
    pub node: &'a Node,
    pub specified_values: PropertyMap,
    pub children: Vec<StyledNode<'a>>,
}

impl<'a> StyledNode<'a> {
    pub fn value(&self, name: &str) -> Option<Value> {
        self.specified_values.get(name).cloned()
    }

    pub fn lookup(&self, name: &str, fallback_name: &str, default: &Value) -> Value {
        self.value(name)
            .unwrap_or_else(|| self.value(fallback_name).unwrap_or_else(|| default.clone()))
    }

    pub fn display(&self) -> Display {
        match self.value("display") {
            Some(Value::Keyword(s)) => match s.as_str() {
                "block" => Display::Block,
                "none" => Display::None,
                "flex" => Display::Flex,
                "inline-flex" => Display::Flex,
                // Degrade unsupported formatting contexts to the closest safe
                // flow model instead of incorrectly treating them as inline.
                "grid" | "inline-grid" => Display::Flex,
                "table" | "inline-table" | "table-row" | "table-cell" | "list-item" => {
                    Display::Block
                }
                "contents" => Display::Inline,
                _ => Display::Inline,
            },
            _ => Display::Inline,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Display {
    Inline,
    Block,
    Flex,
    None,
}

// ============================================================================
// CSS Inheritance
// ============================================================================

/// CSS properties that are inherited by default.
/// <https://www.w3.org/TR/CSS21/propidx.html>
const INHERITED_PROPERTIES: &[&str] = &[
    "color",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "line-height",
    "list-style",
    "list-style-type",
    "text-align",
    "text-indent",
    "text-transform",
    "visibility",
    "white-space",
    "word-spacing",
    "direction",
    "cursor",
];

// ============================================================================
// Selector Matching
// ============================================================================

/// 1-based index of an element among its element siblings, and the total
/// element-sibling count. `(0, 0)` means "position unknown" (non-element node).
type SiblingPos = (usize, usize);

fn matches_simple_selector(
    elem: &ElementData,
    selector: &SimpleSelector,
    is_root: bool,
    pos: SiblingPos,
) -> bool {
    if selector.root_only && !is_root {
        return false;
    }
    let (index, count) = pos;
    if selector.first_child && index != 1 {
        return false;
    }
    if selector.last_child && (count == 0 || index != count) {
        return false;
    }
    if let Some(nth) = selector.nth_child {
        if index == 0 || !nth_matches(nth, index as i64) {
            return false;
        }
    }
    if selector
        .tag_name
        .iter()
        .any(|name| !elem.tag_name.eq_ignore_ascii_case(name))
    {
        return false;
    }
    if selector
        .id
        .iter()
        .any(|id| elem.attributes.get("id") != Some(id))
    {
        return false;
    }
    let elem_classes: Vec<&str> = elem
        .attributes
        .get("class")
        .map(|c| c.split_whitespace().collect())
        .unwrap_or_default();
    if selector
        .class
        .iter()
        .any(|cls| !elem_classes.contains(&&**cls))
    {
        return false;
    }
    for (name, expected) in &selector.attributes {
        let Some(actual) = elem.attributes.get(name) else {
            return false;
        };
        if expected.as_ref().is_some_and(|value| value != actual) {
            return false;
        }
    }
    if selector
        .negations
        .iter()
        .any(|negation| matches_simple_selector(elem, negation, is_root, pos))
    {
        return false;
    }
    true
}

fn matches(
    elem: &ElementData,
    ancestors: &[&ElementData],
    ancestor_positions: &[SiblingPos],
    self_pos: SiblingPos,
    selector: &Selector,
) -> bool {
    if !selector.supported || selector.parts.is_empty() {
        return false;
    }
    if !matches_simple_selector(
        elem,
        selector.parts.last().unwrap(),
        ancestors.is_empty(),
        self_pos,
    ) {
        return false;
    }

    let mut ancestor_end = ancestors.len();
    for part_index in (1..selector.parts.len()).rev() {
        let wanted = &selector.parts[part_index - 1];
        match selector.combinators[part_index - 1] {
            Combinator::Child => {
                if ancestor_end == 0 {
                    return false;
                }
                ancestor_end -= 1;
                if !matches_simple_selector(
                    ancestors[ancestor_end],
                    wanted,
                    ancestor_end == 0,
                    ancestor_positions[ancestor_end],
                ) {
                    return false;
                }
            }
            Combinator::Descendant => {
                let Some(found) = (0..ancestor_end).rev().find(|&i| {
                    matches_simple_selector(ancestors[i], wanted, i == 0, ancestor_positions[i])
                }) else {
                    return false;
                };
                ancestor_end = found;
            }
        }
    }
    true
}

type MatchedRule<'a> = (Specificity, &'a Rule);

fn match_rule<'a>(
    elem: &ElementData,
    ancestors: &[&ElementData],
    ancestor_positions: &[SiblingPos],
    self_pos: SiblingPos,
    rule: &'a Rule,
) -> Option<MatchedRule<'a>> {
    rule.selectors
        .iter()
        .filter(|sel| matches(elem, ancestors, ancestor_positions, self_pos, sel))
        .max_by_key(|sel| sel.specificity())
        .map(|sel| (sel.specificity(), rule))
}

fn matching_rules<'a>(
    elem: &ElementData,
    ancestors: &[&ElementData],
    ancestor_positions: &[SiblingPos],
    self_pos: SiblingPos,
    stylesheet: &'a Stylesheet,
) -> Vec<MatchedRule<'a>> {
    stylesheet
        .rules
        .iter()
        .filter_map(|r| match_rule(elem, ancestors, ancestor_positions, self_pos, r))
        .collect()
}

fn specified_values(
    elem: &ElementData,
    ancestors: &[&ElementData],
    ancestor_positions: &[SiblingPos],
    self_pos: SiblingPos,
    stylesheet: &Stylesheet,
) -> (PropertyMap, HashMap<String, bool>) {
    let mut values = HashMap::new();
    let mut priorities = HashMap::new();
    let mut rules = matching_rules(elem, ancestors, ancestor_positions, self_pos, stylesheet);
    // Cascade order (ascending; later wins): layer rank first, then specificity.
    // Unlayered rules (`None`) sort last so they beat any layered rule regardless
    // of specificity, matching CSS cascade-layer precedence.
    rules.sort_by_key(|&(specificity, rule)| (rule.layer.unwrap_or(u32::MAX), specificity));
    for (_, rule) in rules {
        for decl in &rule.declarations {
            let existing_important = priorities.get(&decl.name).copied().unwrap_or(false);
            if decl.important || !existing_important {
                values.insert(decl.name.clone(), decl.value.clone());
                priorities.insert(decl.name.clone(), decl.important);
            }
        }
    }
    (values, priorities)
}

// ============================================================================
// Style Tree Construction
// ============================================================================

/// Recursively build a style tree from a DOM node and a stylesheet.
/// Top-level entry point — starts with no inherited properties.
pub fn style_tree<'a>(root: &'a Node, stylesheet: &'a Stylesheet) -> StyledNode<'a> {
    style_tree_inner(root, stylesheet, &HashMap::new(), &[], &[], (1, 1))
}

/// Internal recursive builder that propagates inherited properties.
/// `self_pos` is this node's 1-based position among its element siblings and the
/// sibling count; `ancestor_positions` is the parallel position for each entry
/// in `ancestors`. Both feed `:first-child`/`:last-child`/`:nth-child` matching.
fn style_tree_inner<'a>(
    root: &'a Node,
    stylesheet: &'a Stylesheet,
    parent_props: &PropertyMap,
    ancestors: &[&'a ElementData],
    ancestor_positions: &[SiblingPos],
    self_pos: SiblingPos,
) -> StyledNode<'a> {
    let mut specified = match root.node_type {
        NodeType::Element(ref elem) => {
            let (mut vals, priorities) =
                specified_values(elem, ancestors, ancestor_positions, self_pos, stylesheet);

            // Phase 7: Apply inline `style="..."` attribute (highest priority)
            if let Some(style_str) = elem.attributes.get("style") {
                let inline_decls = parse_inline_style(style_str);
                for decl in inline_decls {
                    let stylesheet_important = priorities.get(&decl.name).copied().unwrap_or(false);
                    if decl.important || !stylesheet_important {
                        vals.insert(decl.name, decl.value);
                    }
                }
            }

            // The HTML `hidden` attribute affects visual layout. ARIA does not.
            let has_hidden = elem.attributes.contains_key("hidden");
            if has_hidden {
                vals.insert("display".to_string(), Value::Keyword("none".to_string()));
            }

            vals
        }
        NodeType::Text(_) => HashMap::new(),
    };

    // Custom properties inherit by default, independently of the ordinary
    // inherited-property table.
    for (name, value) in parent_props {
        if name.starts_with("--") && !specified.contains_key(name) {
            specified.insert(name.clone(), value.clone());
        }
    }

    // Resolve var() only after the custom-property cascade and inheritance are
    // complete. Invalid/unresolved declarations disappear as CSS requires.
    let custom_properties: HashMap<String, Value> = specified
        .iter()
        .filter(|(name, _)| name.starts_with("--"))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let resolvable: Vec<String> = specified
        .keys()
        .filter(|name| !name.starts_with("--"))
        .cloned()
        .collect();
    for name in resolvable {
        let resolved = specified
            .get(&name)
            .and_then(|value| resolve_css_value(value, &custom_properties));
        if let Some(value) = resolved {
            specified.insert(name, value);
        } else {
            specified.remove(&name);
        }
    }

    // Phase 5: Inherit ordinary inherited properties not explicitly set.
    for &prop in INHERITED_PROPERTIES {
        if !specified.contains_key(prop) {
            if let Some(val) = parent_props.get(prop) {
                specified.insert(prop.to_string(), val.clone());
            }
        }
    }

    let mut child_ancestors = ancestors.to_vec();
    let mut child_ancestor_positions = ancestor_positions.to_vec();
    if let NodeType::Element(ref elem) = root.node_type {
        child_ancestors.push(elem);
        child_ancestor_positions.push(self_pos);
    }

    // Precompute each child's position among its *element* siblings so
    // structural pseudo-classes resolve without a second tree walk.
    let element_count = root
        .children
        .iter()
        .filter(|c| matches!(c.node_type, NodeType::Element(_)))
        .count();
    let mut element_index = 0usize;

    StyledNode {
        node: root,
        specified_values: specified.clone(),
        children: root
            .children
            .iter()
            .map(|c| {
                let pos = if matches!(c.node_type, NodeType::Element(_)) {
                    element_index += 1;
                    (element_index, element_count)
                } else {
                    (0, 0)
                };
                style_tree_inner(
                    c,
                    stylesheet,
                    &specified,
                    &child_ancestors,
                    &child_ancestor_positions,
                    pos,
                )
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy_engine::css::parse_css;
    use crate::toy_engine::html::parse_html;

    fn find<'a>(node: &'a StyledNode<'a>, tag: &str) -> Option<&'a StyledNode<'a>> {
        if matches!(&node.node.node_type, NodeType::Element(e) if e.tag_name == tag) {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, tag))
    }

    #[test]
    fn structural_pseudo_classes_match_by_sibling_position() {
        let dom = parse_html("<ul><li>a</li><li>b</li><li>c</li><li>d</li></ul>".into());
        let css = parse_css(
            "li:first-child { color: #ff0000 } \
             li:last-child { color: #00ff00 } \
             li:nth-child(2) { color: #0000ff } \
             li:nth-child(odd) { background-color: #111111 }"
                .into(),
        );
        let styled = style_tree(&dom, &css);
        let ul = find(&styled, "ul").unwrap();
        let li: Vec<&StyledNode> = ul
            .children
            .iter()
            .filter(|c| matches!(&c.node.node_type, NodeType::Element(e) if e.tag_name == "li"))
            .collect();
        assert_eq!(li.len(), 4);

        let color = |n: &StyledNode| match n.value("color") {
            Some(Value::ColorValue(c)) => Some((c.r, c.g, c.b)),
            _ => None,
        };
        let has_odd_bg = |n: &StyledNode| matches!(n.value("background-color"), Some(Value::ColorValue(c)) if c.r == 0x11);

        assert_eq!(color(li[0]), Some((255, 0, 0)), "1st li is :first-child");
        assert_eq!(color(li[1]), Some((0, 0, 255)), "2nd li is :nth-child(2)");
        assert_eq!(color(li[3]), Some((0, 255, 0)), "4th li is :last-child");
        assert!(has_odd_bg(li[0]) && has_odd_bg(li[2]), "odd children (1,3)");
        assert!(
            !has_odd_bg(li[1]) && !has_odd_bg(li[3]),
            "even children unset"
        );
    }

    #[test]
    fn cascade_layers_rank_below_unlayered_and_by_declaration_order() {
        let dom = parse_html("<p class='x'>hi</p>".into());
        let color = |css: &str| -> (u8, u8, u8) {
            let sheet = parse_css(css.into());
            let styled = style_tree(&dom, &sheet);
            match find(&styled, "p").unwrap().value("color") {
                Some(Value::ColorValue(c)) => (c.r, c.g, c.b),
                other => panic!("no color: {other:?}"),
            }
        };

        // Unlayered wins over any layered rule of equal specificity.
        assert_eq!(
            color(
                "@layer base, theme; \
                 @layer theme { .x { color:#00ff00 } } \
                 @layer base { .x { color:#ff0000 } } \
                 .x { color:#0000ff }"
            ),
            (0, 0, 255),
            "unlayered rule beats every layer"
        );

        // Among layers, the later-declared layer (theme) beats the earlier (base).
        assert_eq!(
            color(
                "@layer base, theme; \
                 @layer base { .x { color:#ff0000 } } \
                 @layer theme { .x { color:#00ff00 } }"
            ),
            (0, 255, 0),
            "later-declared layer wins"
        );
    }

    #[test]
    fn matches_ancestor_combinators_and_honors_important() {
        let dom =
            parse_html("<main><div class='card'><span class='title'>x</span></div></main>".into());
        let css = parse_css(".title { color: blue; } main .card > span.title { color: red !important; } .title { color: green; }".into());
        let styled = style_tree(&dom, &css);
        let span = find(&styled, "span").unwrap();
        assert!(
            matches!(span.value("color"), Some(Value::ColorValue(c)) if c.r == 255 && c.g == 0)
        );
    }

    #[test]
    fn inherits_and_resolves_custom_properties_with_root_and_not_selectors() {
        let dom = parse_html(
            "<main><div class='card'>ok</div><div class='card muted'>muted</div></main>".into(),
        );
        let css = parse_css(
            ":root { --brand:#123456; --gap:10px } .card:not(.muted) { color:var(--brand); width:calc(var(--gap) + 6px) }".into(),
        );
        let styled = style_tree(&dom, &css);
        fn find_class<'a>(node: &'a StyledNode<'a>, class: &str) -> Option<&'a StyledNode<'a>> {
            if matches!(&node.node.node_type, NodeType::Element(element) if element.attributes.get("class").is_some_and(|classes| classes.split_whitespace().any(|candidate| candidate == class)))
            {
                return Some(node);
            }
            node.children
                .iter()
                .find_map(|child| find_class(child, class))
        }
        let card = find_class(&styled, "card").unwrap();
        assert!(
            matches!(card.value("color"), Some(Value::ColorValue(color)) if color.r == 0x12 && color.g == 0x34 && color.b == 0x56)
        );
        assert_eq!(
            card.value("width"),
            Some(Value::Length(16.0, crate::toy_engine::css::Unit::Px))
        );
    }
}
