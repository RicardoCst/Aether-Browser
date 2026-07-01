//! HTML5 parsing and conversion into Aether's compact DOM representation.

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Node {
    pub children: Vec<Node>,
    pub node_type: NodeType,
}

#[derive(Debug, Clone)]
pub enum NodeType {
    Text(String),
    Element(ElementData),
}

#[derive(Debug, Clone)]
pub struct ElementData {
    pub tag_name: String,
    pub attributes: AttrMap,
}

pub type AttrMap = HashMap<String, String>;

impl Node {
    pub fn text(data: String) -> Node {
        Node {
            children: Vec::new(),
            node_type: NodeType::Text(data),
        }
    }

    pub fn elem(name: String, attrs: AttrMap, children: Vec<Node>) -> Node {
        Node {
            children,
            node_type: NodeType::Element(ElementData {
                tag_name: name,
                attributes: attrs,
            }),
        }
    }
}

pub fn parse_html(source: String) -> Node {
    use kuchikiki::traits::TendrilSink;

    fn convert(node: &kuchikiki::NodeRef) -> Option<Node> {
        match node.data() {
            kuchikiki::NodeData::Text(text) => Some(Node::text(text.borrow().to_string())),
            kuchikiki::NodeData::Element(element) => {
                let attrs = element
                    .attributes
                    .borrow()
                    .map
                    .iter()
                    .map(|(name, attr)| {
                        (
                            name.local.to_string().to_ascii_lowercase(),
                            attr.value.clone(),
                        )
                    })
                    .collect();
                let children = node
                    .children()
                    .filter_map(|child| convert(&child))
                    .collect();
                Some(Node::elem(
                    element.name.local.to_string().to_ascii_lowercase(),
                    attrs,
                    children,
                ))
            }
            kuchikiki::NodeData::Document(_) | kuchikiki::NodeData::DocumentFragment => {
                let mut children: Vec<Node> = node
                    .children()
                    .filter_map(|child| convert(&child))
                    .collect();
                if children.len() == 1 {
                    Some(children.swap_remove(0))
                } else {
                    Some(Node::elem("html".into(), HashMap::new(), children))
                }
            }
            _ => None,
        }
    }

    let document = kuchikiki::parse_html().one(source);
    convert(&document).unwrap_or_else(|| Node::elem("html".into(), HashMap::new(), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_slashes_in_unquoted_urls_and_normalizes_attributes() {
        let root = parse_html("<img SRC=https://example.test/a.png>".into());
        fn find_img(node: &Node) -> Option<&ElementData> {
            if let NodeType::Element(elem) = &node.node_type {
                if elem.tag_name == "img" {
                    return Some(elem);
                }
            }
            node.children.iter().find_map(find_img)
        }
        let elem = find_img(&root).expect("expected img");
        assert_eq!(
            elem.attributes.get("src").map(String::as_str),
            Some("https://example.test/a.png")
        );
    }

    #[test]
    fn mismatched_closer_does_not_truncate_following_content() {
        let root = parse_html("<div><span>one</div><p>two</p>".into());
        let debug = format!("{root:?}");
        assert!(debug.contains("one"));
        assert!(debug.contains("two"));
    }
}
