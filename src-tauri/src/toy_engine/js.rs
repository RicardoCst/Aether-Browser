//! JavaScript Engine — Boa-powered script execution with DOM bindings.
//!
//! Implements a "mutation collector with shadow overlay" pattern:
//! - Scripts execute once at page load against a snapshot of the DOM
//! - Mutations are recorded and applied in batch to the real DOM tree
//! - A shadow overlay ensures getters reflect pending writes immediately
//! - Errors are collected as warnings, never crash the renderer
//!
//! # Supported DOM API
//! - `console.log(...)`
//! - `document.getElementById(id)` → ElementProxy
//! - `element.textContent` (get/set)
//! - `element.style.<property>` (get/set)
//! - `element.getAttribute(name)` / `element.setAttribute(name, value)`

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::{property::Attribute, Context, JsArgs, JsString, JsValue, NativeFunction, Source};

use crate::toy_engine::html::{Node, NodeType};

// ============================================================================
// DOM Mutation Types
// ============================================================================

/// A deferred DOM change collected during script execution.
#[derive(Debug, Clone)]
pub enum DomMutation {
    SetTextContent {
        element_id: String,
        text: String,
    },
    SetStyle {
        element_id: String,
        property: String,
        value: String,
    },
    SetAttribute {
        element_id: String,
        attr: String,
        value: String,
    },
    SetInnerHtml {
        element_id: String,
        html: String,
    },
}

// ============================================================================
// DOM Snapshot — read-only view of the DOM before script execution
// ============================================================================

/// A lightweight snapshot of element data indexed by `id` attribute.
#[derive(Debug, Clone)]
pub struct ElementSnapshot {
    pub tag_name: String,
    pub attributes: HashMap<String, String>,
    pub text_content: String,
}

#[derive(Debug, Clone, Default)]
pub struct DomSnapshot {
    pub elements: HashMap<String, ElementSnapshot>,
}

impl DomSnapshot {
    /// Build a snapshot by walking the DOM tree and indexing elements by id.
    pub fn from_tree(root: &Node) -> Self {
        let mut snap = DomSnapshot::default();
        snap.walk(root);
        snap
    }

    fn walk(&mut self, node: &Node) {
        if let NodeType::Element(ref elem) = node.node_type {
            if let Some(id) = elem.attributes.get("id") {
                if !id.is_empty() {
                    let text = collect_text_content(node);
                    self.elements.insert(
                        id.clone(),
                        ElementSnapshot {
                            tag_name: elem.tag_name.clone(),
                            attributes: elem.attributes.clone(),
                            text_content: text,
                        },
                    );
                }
            }
        }
        for child in &node.children {
            self.walk(child);
        }
    }
}

/// Recursively collect all text content from a node and its descendants.
fn collect_text_content(node: &Node) -> String {
    let mut result = String::new();
    match &node.node_type {
        NodeType::Text(t) => result.push_str(t),
        NodeType::Element(e) => {
            // Skip script and style content
            let tag = e.tag_name.to_lowercase();
            if tag == "script" || tag == "style" {
                return result;
            }
            for child in &node.children {
                result.push_str(&collect_text_content(child));
            }
        }
    }
    result
}

// ============================================================================
// Shared JS State — accessible from native function closures
// ============================================================================

/// Shared mutable state passed into native JS function closures.
/// Contains the DOM snapshot, the shadow overlay for read-after-write,
/// collected mutations, and JS warnings/errors.
#[derive(Debug, Clone, Default)]
pub struct JsSharedState {
    /// Original DOM snapshot (read-only baseline)
    pub snapshot: DomSnapshot,
    /// Shadow overlay: text content overrides (element_id → text)
    pub text_overlay: HashMap<String, String>,
    /// Shadow overlay: style overrides (element_id → {property → value})
    pub style_overlay: HashMap<String, HashMap<String, String>>,
    /// Shadow overlay: attribute overrides (element_id → {attr → value})
    pub attr_overlay: HashMap<String, HashMap<String, String>>,
    /// Current id aliases mapped back to the stable snapshot id.
    pub id_aliases: HashMap<String, String>,
    /// Collected DOM mutations to apply after execution
    pub mutations: Vec<DomMutation>,
    /// Collected JS warnings and errors
    pub warnings: Vec<String>,
}

impl JsSharedState {
    pub fn new(snapshot: DomSnapshot) -> Self {
        Self {
            snapshot,
            text_overlay: HashMap::new(),
            style_overlay: HashMap::new(),
            attr_overlay: HashMap::new(),
            id_aliases: HashMap::new(),
            mutations: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Check if an element exists (in snapshot or created via overlay)
    pub fn element_exists(&self, id: &str) -> bool {
        self.snapshot.elements.contains_key(id) || self.id_aliases.contains_key(id)
    }

    fn stable_id(&self, id: &str) -> String {
        self.id_aliases
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    /// Get text content: overlay first, then snapshot
    pub fn get_text_content(&self, id: &str) -> String {
        let id = self.stable_id(id);
        if let Some(text) = self.text_overlay.get(&id) {
            return text.clone();
        }
        self.snapshot
            .elements
            .get(&id)
            .map(|e| e.text_content.clone())
            .unwrap_or_default()
    }

    /// Set text content: record mutation + update overlay
    pub fn set_text_content(&mut self, id: &str, text: &str) {
        let id = self.stable_id(id);
        self.text_overlay.insert(id.clone(), text.to_string());
        self.mutations.push(DomMutation::SetTextContent {
            element_id: id,
            text: text.to_string(),
        });
    }

    pub fn set_inner_html(&mut self, id: &str, html: &str) {
        let id = self.stable_id(id);
        self.text_overlay.insert(id.clone(), String::new());
        self.mutations.push(DomMutation::SetInnerHtml {
            element_id: id,
            html: html.to_string(),
        });
    }

    /// Get an attribute: overlay first, then snapshot
    pub fn get_attribute(&self, id: &str, attr: &str) -> String {
        let id = self.stable_id(id);
        if let Some(attrs) = self.attr_overlay.get(&id) {
            if let Some(val) = attrs.get(attr) {
                return val.clone();
            }
        }
        self.snapshot
            .elements
            .get(&id)
            .and_then(|e| e.attributes.get(attr))
            .cloned()
            .unwrap_or_default()
    }

    pub fn has_attribute(&self, id: &str, attr: &str) -> bool {
        let id = self.stable_id(id);
        self.attr_overlay
            .get(&id)
            .is_some_and(|attrs| attrs.contains_key(attr))
            || self
                .snapshot
                .elements
                .get(&id)
                .is_some_and(|e| e.attributes.contains_key(attr))
    }

    /// Set an attribute: record mutation + update overlay
    pub fn set_attribute(&mut self, id: &str, attr: &str, value: &str) {
        let id = self.stable_id(id);
        if attr.eq_ignore_ascii_case("id") {
            self.id_aliases.retain(|_, stable| stable != &id);
            self.id_aliases.insert(value.to_string(), id.clone());
        }
        self.attr_overlay
            .entry(id.clone())
            .or_default()
            .insert(attr.to_string(), value.to_string());
        self.mutations.push(DomMutation::SetAttribute {
            element_id: id,
            attr: attr.to_string(),
            value: value.to_string(),
        });
    }

    /// Get a style property: overlay first, then snapshot's style attribute
    pub fn get_style(&self, id: &str, property: &str) -> String {
        let id = self.stable_id(id);
        if let Some(styles) = self.style_overlay.get(&id) {
            if let Some(val) = styles.get(property) {
                return val.clone();
            }
        }
        // Parse the inline style attribute from snapshot as fallback
        self.snapshot
            .elements
            .get(&id)
            .and_then(|e| e.attributes.get("style"))
            .and_then(|style_str| {
                for (name, value) in parse_style_declarations(style_str) {
                    if name == property {
                        return Some(value);
                    }
                }
                None
            })
            .unwrap_or_default()
    }

    /// Set a style property: record mutation + update overlay
    pub fn set_style(&mut self, id: &str, property: &str, value: &str) {
        let id = self.stable_id(id);
        self.style_overlay
            .entry(id.clone())
            .or_default()
            .insert(property.to_string(), value.to_string());
        self.mutations.push(DomMutation::SetStyle {
            element_id: id,
            property: property.to_string(),
            value: value.to_string(),
        });
    }
}

// ============================================================================
// Script Extraction
// ============================================================================

/// Recursively walk the DOM tree and extract all `<script>` tag text content.
/// Only extracts inline scripts (not external `src="..."` scripts).
pub fn extract_scripts(node: &Node) -> Vec<String> {
    let mut scripts = Vec::new();

    if let NodeType::Element(ref elem) = node.node_type {
        if elem.tag_name.eq_ignore_ascii_case("script") {
            // Skip external scripts (we can't fetch and execute them safely)
            if elem.attributes.contains_key("src") {
                // External scripts are not supported yet
            } else {
                // Skip non-JavaScript script types (JSON-LD, templates, etc.)
                let is_js = match elem.attributes.get("type") {
                    None => true, // no type attribute = JavaScript
                    Some(t) => {
                        let lower = t.to_lowercase();
                        lower.is_empty()
                            || lower == "text/javascript"
                            || lower == "application/javascript"
                            || lower == "module"
                    }
                };
                if is_js {
                    for child in &node.children {
                        if let NodeType::Text(ref text) = child.node_type {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                scripts.push(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    for child in &node.children {
        scripts.extend(extract_scripts(child));
    }

    scripts
}

// ============================================================================
// JS Shim — injected before user scripts
// ============================================================================

/// The JavaScript shim that creates the `document`, `console`, and element
/// proxy API surface, wrapping our flat native functions.
const JS_SHIM: &str = r#"
(function() {
    // ---- console ----
    var console = {
        log: function() {
            var args = [];
            for (var i = 0; i < arguments.length; i++) {
                args.push(String(arguments[i]));
            }
            __aether_console_log(args.join(' '));
        },
        warn: function() {
            var args = [];
            for (var i = 0; i < arguments.length; i++) {
                args.push(String(arguments[i]));
            }
            __aether_console_log('[WARN] ' + args.join(' '));
        },
        error: function() {
            var args = [];
            for (var i = 0; i < arguments.length; i++) {
                args.push(String(arguments[i]));
            }
            __aether_console_log('[ERROR] ' + args.join(' '));
        }
    };
    this.console = console;

    // ---- StyleProxy ----
    function StyleProxy(id) {
        this.__id = id;
    }
    StyleProxy.prototype.setProperty = function(k, v) {
        __aether_set_style(this.__id, k, String(v));
    };
    StyleProxy.prototype.getPropertyValue = function(k) {
        return __aether_get_style(this.__id, k);
    };

    // Map camelCase CSS properties to kebab-case and define accessors
    var cssProperties = [
        ['color', 'color'],
        ['backgroundColor', 'background-color'],
        ['display', 'display'],
        ['width', 'width'],
        ['height', 'height'],
        ['fontSize', 'font-size'],
        ['fontWeight', 'font-weight'],
        ['fontFamily', 'font-family'],
        ['fontStyle', 'font-style'],
        ['margin', 'margin'],
        ['marginTop', 'margin-top'],
        ['marginBottom', 'margin-bottom'],
        ['marginLeft', 'margin-left'],
        ['marginRight', 'margin-right'],
        ['padding', 'padding'],
        ['paddingTop', 'padding-top'],
        ['paddingBottom', 'padding-bottom'],
        ['paddingLeft', 'padding-left'],
        ['paddingRight', 'padding-right'],
        ['border', 'border'],
        ['borderColor', 'border-color'],
        ['borderWidth', 'border-width'],
        ['opacity', 'opacity'],
        ['textAlign', 'text-align'],
        ['textDecoration', 'text-decoration'],
        ['visibility', 'visibility'],
        ['overflow', 'overflow'],
        ['position', 'position'],
        ['top', 'top'],
        ['left', 'left'],
        ['right', 'right'],
        ['bottom', 'bottom'],
        ['zIndex', 'z-index'],
        ['cursor', 'cursor'],
        ['maxWidth', 'max-width'],
        ['minWidth', 'min-width'],
        ['maxHeight', 'max-height'],
        ['minHeight', 'min-height'],
        ['lineHeight', 'line-height'],
        ['letterSpacing', 'letter-spacing'],
        ['flexDirection', 'flex-direction'],
        ['justifyContent', 'justify-content'],
        ['alignItems', 'align-items'],
        ['flexGrow', 'flex-grow'],
        ['flexShrink', 'flex-shrink'],
        ['flexBasis', 'flex-basis'],
        ['gap', 'gap'],
        ['borderRadius', 'border-radius'],
        ['boxShadow', 'box-shadow'],
        ['textTransform', 'text-transform'],
        ['whiteSpace', 'white-space']
    ];

    for (var i = 0; i < cssProperties.length; i++) {
        (function(camel, kebab) {
            Object.defineProperty(StyleProxy.prototype, camel, {
                get: function() { return __aether_get_style(this.__id, kebab); },
                set: function(v) { __aether_set_style(this.__id, kebab, String(v)); },
                configurable: true
            });
        })(cssProperties[i][0], cssProperties[i][1]);
    }

    // ---- ElementProxy ----
    function ElementProxy(id) {
        this.__id = id;
        this.style = new StyleProxy(id);
    }

    Object.defineProperty(ElementProxy.prototype, 'textContent', {
        get: function() { return __aether_get_text(this.__id); },
        set: function(v) { __aether_set_text(this.__id, String(v)); }
    });

    Object.defineProperty(ElementProxy.prototype, 'innerText', {
        get: function() { return __aether_get_text(this.__id); },
        set: function(v) { __aether_set_text(this.__id, String(v)); }
    });

    Object.defineProperty(ElementProxy.prototype, 'innerHTML', {
        get: function() { return __aether_get_text(this.__id); },
        set: function(v) { __aether_set_html(this.__id, String(v)); }
    });

    ElementProxy.prototype.getAttribute = function(name) {
        if (!__aether_has_attr(this.__id, name)) return null;
        var val = __aether_get_attr(this.__id, name);
        return val;
    };

    ElementProxy.prototype.setAttribute = function(name, value) {
        __aether_set_attr(this.__id, name, String(value));
    };

    // ---- document ----
    var document = {
        getElementById: function(id) {
            if (__aether_element_exists(id)) {
                return new ElementProxy(id);
            }
            return null;
        },
        body: {
            appendChild: function() {},
            removeChild: function() {},
            addEventListener: function() {},
            style: {}
        },
        documentElement: {
            style: {}
        }
    };
    this.document = document;

    // ---- window (self-reference) ----
    this.window = this;
    this.self = this;

    // ---- Missing Globals ----
    this.HTMLElement = function() {};
})();
"#;

// ============================================================================
// Script Execution
// ============================================================================

/// Result of executing JavaScript on a page.
pub struct JsExecutionResult {
    /// DOM mutations to apply to the real DOM tree.
    pub mutations: Vec<DomMutation>,
    /// Warnings and errors collected during execution.
    pub warnings: Vec<String>,
}

/// Execute all extracted scripts against a DOM snapshot.
/// Returns collected mutations and warnings.
pub fn execute_scripts(scripts: Vec<String>, snapshot: &DomSnapshot) -> JsExecutionResult {
    let state = Rc::new(RefCell::new(JsSharedState::new(snapshot.clone())));
    let mut context = Context::builder()
        .instructions_remaining(2_000_000)
        .build()
        .expect("failed to create bounded JavaScript context");

    // Prevent infinite loops from hanging the renderer
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(100_000);
    context.runtime_limits_mut().set_recursion_limit(256);
    context.runtime_limits_mut().set_stack_size_limit(1024);

    // Register all native functions
    register_native_functions(&mut context, state.clone());

    // Execute the JS shim first
    match context.eval(Source::from_bytes(JS_SHIM.as_bytes())) {
        Ok(_) => {}
        Err(e) => {
            let msg = format!("JS shim initialization error: {}", e);
            eprintln!("[JS WARNING] {}", msg);
            state.borrow_mut().warnings.push(msg);
        }
    }

    // Execute each user script
    for (i, script) in scripts.iter().enumerate() {
        match context.eval(Source::from_bytes(script.as_bytes())) {
            Ok(_) => {
                println!("[JS] Script {} executed successfully", i + 1);
            }
            Err(e) => {
                let msg = format!("Script {} error: {}", i + 1, e);
                eprintln!("[JS WARNING] {}", msg);
                state.borrow_mut().warnings.push(msg);
                // Continue executing remaining scripts (don't crash)
            }
        }
    }

    let state = Rc::try_unwrap(state)
        .unwrap_or_else(|rc| (*rc).clone())
        .into_inner();

    JsExecutionResult {
        mutations: state.mutations,
        warnings: state.warnings,
    }
}

// ============================================================================
// Native Function Registration
// ============================================================================

/// Register all native Rust functions into the Boa JS context.
fn register_native_functions(context: &mut Context, state: Rc<RefCell<JsSharedState>>) {
    // __aether_console_log(msg)
    {
        let _s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, _ctx| {
                let msg = args.get_or_undefined(0).to_string(_ctx)?;
                let msg_str = msg.to_std_string_escaped();
                println!("[JS] {}", msg_str);
                // Note: intentionally not pushing to warnings — console.log is informational
                Ok(JsValue::undefined())
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_console_log"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_console_log");
    }

    // __aether_element_exists(id) -> bool
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let exists = s.borrow().element_exists(&id_str);
                Ok(JsValue::Boolean(exists))
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_element_exists"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_element_exists");
    }

    // __aether_get_text(id) -> string
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let text = s.borrow().get_text_content(&id_str);
                Ok(JsValue::String(JsString::from(text.as_str())))
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_get_text"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_get_text");
    }

    // __aether_set_text(id, text)
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let text = args.get_or_undefined(1).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let text_str = text.to_std_string_escaped();
                s.borrow_mut().set_text_content(&id_str, &text_str);
                Ok(JsValue::undefined())
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_set_text"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_set_text");
    }

    // __aether_set_html(id, html)
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let html = args.get_or_undefined(1).to_string(ctx)?;
                s.borrow_mut()
                    .set_inner_html(&id.to_std_string_escaped(), &html.to_std_string_escaped());
                Ok(JsValue::undefined())
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_set_html"),
                func.to_js_function(context.realm()),
                Attribute::READONLY | Attribute::NON_ENUMERABLE | Attribute::PERMANENT,
            )
            .expect("failed to register __aether_set_html");
    }

    // __aether_get_attr(id, attr) -> string
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let attr = args.get_or_undefined(1).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let attr_str = attr.to_std_string_escaped();
                let val = s.borrow().get_attribute(&id_str, &attr_str);
                Ok(JsValue::String(JsString::from(val.as_str())))
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_get_attr"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_get_attr");
    }

    // __aether_has_attr(id, attr) -> bool
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let attr = args.get_or_undefined(1).to_string(ctx)?;
                Ok(JsValue::Boolean(s.borrow().has_attribute(
                    &id.to_std_string_escaped(),
                    &attr.to_std_string_escaped(),
                )))
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_has_attr"),
                func.to_js_function(context.realm()),
                Attribute::READONLY | Attribute::NON_ENUMERABLE | Attribute::PERMANENT,
            )
            .expect("failed to register __aether_has_attr");
    }

    // __aether_set_attr(id, attr, value)
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let attr = args.get_or_undefined(1).to_string(ctx)?;
                let val = args.get_or_undefined(2).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let attr_str = attr.to_std_string_escaped();
                let val_str = val.to_std_string_escaped();
                s.borrow_mut().set_attribute(&id_str, &attr_str, &val_str);
                Ok(JsValue::undefined())
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_set_attr"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_set_attr");
    }

    // __aether_get_style(id, property) -> string
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let prop = args.get_or_undefined(1).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let prop_str = prop.to_std_string_escaped();
                let val = s.borrow().get_style(&id_str, &prop_str);
                Ok(JsValue::String(JsString::from(val.as_str())))
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_get_style"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_get_style");
    }

    // __aether_set_style(id, property, value)
    {
        let s = state.clone();
        let func = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args.get_or_undefined(0).to_string(ctx)?;
                let prop = args.get_or_undefined(1).to_string(ctx)?;
                let val = args.get_or_undefined(2).to_string(ctx)?;
                let id_str = id.to_std_string_escaped();
                let prop_str = prop.to_std_string_escaped();
                let val_str = val.to_std_string_escaped();
                s.borrow_mut().set_style(&id_str, &prop_str, &val_str);
                Ok(JsValue::undefined())
            })
        };
        context
            .register_global_property(
                JsString::from("__aether_set_style"),
                func.to_js_function(context.realm()),
                Attribute::all(),
            )
            .expect("failed to register __aether_set_style");
    }
}

// ============================================================================
// DOM Mutation Application
// ============================================================================

/// Apply collected DOM mutations to the real DOM tree.
pub fn apply_mutations(root: &mut Node, mutations: &[DomMutation]) {
    // Keep stable snapshot ids usable until every mutation targeting them has
    // been applied. Renaming an id is the final operation for that element.
    let ordered = mutations
        .iter()
        .filter(|m| !matches!(m, DomMutation::SetAttribute { attr, .. } if attr.eq_ignore_ascii_case("id")))
        .chain(mutations.iter().filter(|m| matches!(m, DomMutation::SetAttribute { attr, .. } if attr.eq_ignore_ascii_case("id"))));
    for mutation in ordered {
        match mutation {
            DomMutation::SetTextContent { element_id, text } => {
                if let Some(node) = find_element_by_id_mut(root, element_id) {
                    // Replace all children with a single text node
                    node.children = vec![Node::text(text.clone())];
                }
            }
            DomMutation::SetStyle {
                element_id,
                property,
                value,
            } => {
                if let Some(node) = find_element_by_id_mut(root, element_id) {
                    if let NodeType::Element(ref mut elem) = node.node_type {
                        // Update or create the inline style attribute
                        let style = elem.attributes.entry("style".to_string()).or_default();
                        update_inline_style(style, property, value);
                    }
                }
            }
            DomMutation::SetInnerHtml { element_id, html } => {
                if let Some(node) = find_element_by_id_mut(root, element_id) {
                    let parsed =
                        crate::toy_engine::html::parse_html(format!("<body>{html}</body>"));
                    fn body_children(node: &Node) -> Option<Vec<Node>> {
                        if matches!(&node.node_type, NodeType::Element(e) if e.tag_name == "body") {
                            return Some(node.children.clone());
                        }
                        node.children.iter().find_map(body_children)
                    }
                    node.children = body_children(&parsed).unwrap_or_default();
                }
            }
            DomMutation::SetAttribute {
                element_id,
                attr,
                value,
            } => {
                if let Some(node) = find_element_by_id_mut(root, element_id) {
                    if let NodeType::Element(ref mut elem) = node.node_type {
                        elem.attributes.insert(attr.clone(), value.clone());
                    }
                }
            }
        }
    }
}

/// Find an element node by its `id` attribute (mutable reference).
fn find_element_by_id_mut<'a>(node: &'a mut Node, id: &str) -> Option<&'a mut Node> {
    if let NodeType::Element(ref elem) = node.node_type {
        if elem.attributes.get("id").map(|s| s.as_str()) == Some(id) {
            return Some(node);
        }
    }
    // Use iter_mut() to avoid the multiple mutable borrow issue with index-based access
    node.children
        .iter_mut()
        .find_map(|child| find_element_by_id_mut(child, id))
}

/// Update a single property in an inline style string.
/// If the property already exists, replace its value. Otherwise, append it.
fn update_inline_style(style: &mut String, property: &str, value: &str) {
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut found = false;

    for (p, v) in parse_style_declarations(style) {
        if p == property {
            parts.push((p, value.to_string()));
            found = true;
        } else {
            parts.push((p, v));
        }
    }

    if !found {
        parts.push((property.to_string(), value.to_string()));
    }

    *style = parts
        .iter()
        .map(|(p, v)| format!("{}: {}", p, v))
        .collect::<Vec<_>>()
        .join("; ");
}

fn parse_style_declarations(style: &str) -> Vec<(String, String)> {
    let mut declarations = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut depth = 0usize;
    let chars: Vec<(usize, char)> = style.char_indices().collect();
    for (index, ch) in chars
        .iter()
        .copied()
        .chain(std::iter::once((style.len(), ';')))
    {
        match ch {
            '\'' | '"' if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            '(' if quote.is_none() => depth += 1,
            ')' if quote.is_none() => depth = depth.saturating_sub(1),
            ';' if quote.is_none() && depth == 0 => {
                let declaration = style[start..index].trim();
                if let Some(colon) = declaration.find(':') {
                    declarations.push((
                        declaration[..colon].trim().to_string(),
                        declaration[colon + 1..].trim().to_string(),
                    ));
                }
                start = index.saturating_add(1);
            }
            _ => {}
        }
    }
    declarations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy_engine::html::parse_html;

    fn run(html: &str, script: &str) -> Node {
        let mut root = parse_html(html.to_string());
        let snapshot = DomSnapshot::from_tree(&root);
        let result = execute_scripts(vec![script.to_string()], &snapshot);
        apply_mutations(&mut root, &result.mutations);
        root
    }

    fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
        if matches!(&node.node_type, NodeType::Element(e) if e.attributes.get("id").map(String::as_str) == Some(id))
        {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, id))
    }

    #[test]
    fn id_renames_keep_later_mutations_stable() {
        let root = run(
            "<div id='old'></div>",
            "var e=document.getElementById('old');e.setAttribute('id','new');document.getElementById('new').textContent='ok';",
        );
        assert!(
            matches!(&find(&root, "new").unwrap().children[0].node_type, NodeType::Text(text) if text == "ok")
        );
    }

    #[test]
    fn inner_html_is_parsed_as_markup() {
        let root = run(
            "<div id='app'></div>",
            "document.getElementById('app').innerHTML='<strong id=child>ok</strong>';",
        );
        assert!(find(&root, "child").is_some());
    }

    #[test]
    fn instruction_budget_stops_runaway_script() {
        let root = parse_html("<div id='app'></div>".into());
        let result = execute_scripts(vec!["while(true){}".into()], &DomSnapshot::from_tree(&root));
        assert!(!result.warnings.is_empty());
    }
}
