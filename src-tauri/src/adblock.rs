use std::collections::HashMap;

/// A node in the Radix Trie used for fast domain interception.
/// We use a token-based radix trie (often just called a Trie) where each level
/// represents a segment of the domain name (e.g., "com", "example", "ads").
#[derive(Debug, Default)]
pub struct RadixNode {
    /// True if this node marks the end of a blocked domain.
    /// If this is true, any subdomains of this path are also considered blocked.
    pub is_terminal: bool,
    /// Maps a domain segment (like "com" or "example") to its child node.
    pub children: HashMap<String, RadixNode>,
}

/// RadixTrie optimized for domain name matching.
/// Domains are inserted and matched in reverse order of their dot-separated segments.
#[derive(Debug, Default)]
pub struct DomainRadixTrie {
    root: RadixNode,
}

impl DomainRadixTrie {
    /// Creates a new, empty DomainRadixTrie.
    pub fn new() -> Self {
        Self {
            root: RadixNode::default(),
        }
    }

    /// Inserts a domain into the blocklist.
    /// Example: `insert("ads.example.com")`
    pub fn insert(&mut self, domain: &str) {
        // We iterate over the segments in reverse order.
        // For "ads.example.com", the order is "com" -> "example" -> "ads".
        let segments = domain.split('.').rev();
        let mut current_node = &mut self.root;

        for segment in segments {
            // Traverse down the trie, creating nodes if they do not exist.
            current_node = current_node
                .children
                .entry(segment.to_string())
                .or_default();
        }

        // Mark the final node as a terminal block rule.
        current_node.is_terminal = true;
    }

    /// Checks whether a given domain (or any of its parent domains) is blocked.
    /// Example: If "example.com" is blocked, `is_blocked("ads.example.com")` returns true.
    pub fn is_blocked(&self, domain: &str) -> bool {
        let segments = domain.split('.').rev();
        let mut current_node = &self.root;

        for segment in segments {
            if let Some(child) = current_node.children.get(segment) {
                current_node = child;

                // If we reach a terminal node while traversing, the domain is blocked.
                // e.g., We match "com" -> "example", which is terminal, so "ads.example.com" is blocked.
                if current_node.is_terminal {
                    return true;
                }
            } else {
                // The current segment doesn't match any block rules.
                return false;
            }
        }

        // Exactly matched a domain that isn't explicitly marked terminal (though unusual in this context).
        current_node.is_terminal
    }
}
