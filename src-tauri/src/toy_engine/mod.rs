//! Aether Toy Engine
//!
//! A from-scratch toy browser engine demonstrating the full pipeline:
//!
//! ```text
//! HTML source  ──► html::parse_html  ──► Node (DOM)
//!                                           │
//! CSS source   ──► css::parse_css    ──► Stylesheet
//!                                           │
//!                  style::style_tree ──► StyledNode tree
//!                                           │
//!                  layout::build_layout_tree ──► LayoutBox tree
//!                                           │
//!                  ipc::run_toy_engine ──► JSON (SerializableBox)
//!                                           │
//!                  paint::paint_box ──► Vec<PaintCommand>
//!                                           │
//!                  svg_backend::commands_to_svg ──► SVG string
//! ```
//!
//! # Disclaimer
//! This is a simplified toy engine. `Box::leak` is used to satisfy lifetime
//! requirements; a production engine would use an arena allocator.

pub mod css;
pub mod fallback;
pub mod html;
pub mod ipc;
pub mod js;
pub mod layout;
pub mod limits;
pub mod paint;
pub mod pipeline;
pub mod resource_loader;
pub mod serialize;
pub mod style;
pub mod svg_backend;
pub mod text_metrics;
pub mod url_resolver;

// Convenience re-exports used by main.rs
pub use ipc::run_toy_engine;
pub use svg_backend::paint_layout_json;
