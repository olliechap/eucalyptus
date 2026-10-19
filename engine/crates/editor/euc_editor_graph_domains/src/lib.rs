//! Graph tools' domain adapters (graph-tools.md, GRAPH-D1).
//!
//! Each adapter maps one domain crate's graph asset to the common form in `euc_editor_graph`
//! and back, and takes its node catalogue, pin types, link rules and validation from that
//! crate. Compiling and running graphs stay in the domain crates.
//!
//! - [`material`]: `euc_materials` graphs (`.mgraph`), with the GPU preview in [`preview`].
//! - [`animation`]: `euc_animation` graphs (`.magraph`): a blend tree and its state machines,
//!   with the skeleton preview in [`anim_preview`].
//! - [`script`]: `euc_script` visual scripts (`.mgraph` with an `api_version`).
//!
//! [`register`] adds every adapter to the graph registry; the studio calls it at start.

#![forbid(unsafe_code)]

pub mod anim_preview;
pub mod animation;
mod comments;
pub mod material;
pub mod preview;
pub mod script;

use std::sync::Arc;

pub use anim_preview::AnimPreview;
pub use animation::AnimationAdapter;
pub use euc_animation::{ParamKind, ParamValue};
pub use euc_materials::MaterialGraph;
pub use material::MaterialAdapter;
pub use preview::{MaterialPreview, PreviewFrame, PreviewRenderer, PreviewShape};
pub use script::ScriptAdapter;

/// Registers every domain adapter with the graph registry. Calling it again changes nothing.
pub fn register() {
    euc_editor_graph::register_domain(Arc::new(MaterialAdapter::new()));
    euc_editor_graph::register_domain(Arc::new(AnimationAdapter::new()));
    euc_editor_graph::register_domain(Arc::new(ScriptAdapter::new()));
}
