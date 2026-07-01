//! Resource limits — byte caps, `@import` recursion bounds, and the DOM budget.
//!
//! Centralizes the numbers that keep the toy engine from being wedged by a
//! hostile or pathological page.

use crate::toy_engine::html::Node;

/// Maximum bytes accepted for a fetched HTML document.
pub(crate) const MAX_HTML_BYTES: usize = 5 * 1024 * 1024;
/// Maximum bytes accepted for a fetched stylesheet.
pub(crate) const MAX_CSS_BYTES: usize = 1024 * 1024;
/// `@import` recursion depth cap and total imported-sheet cap (loop protection).
pub(crate) const MAX_IMPORT_DEPTH: usize = 4;
pub(crate) const MAX_IMPORT_TOTAL: usize = 15;

/// Reject documents that exceed the node-count or nesting budget before layout.
pub(crate) fn validate_dom_budget(root: &Node) -> Result<(), String> {
    fn walk(node: &Node, depth: usize, count: &mut usize) -> Result<(), String> {
        *count += 1;
        if *count > 100_000 {
            return Err("Document exceeds the 100,000-node limit".into());
        }
        if depth > 512 {
            return Err("Document exceeds the 512-level nesting limit".into());
        }
        for child in &node.children {
            walk(child, depth + 1, count)?;
        }
        Ok(())
    }
    walk(root, 0, &mut 0)
}
