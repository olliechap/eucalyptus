//! Graph tools: one framework for every node graph the studio edits (GRAPH-D1).
//!
//! Each domain (materials, animation blend trees and state machines, visual scripts) has an
//! adapter in `mer_editor_graph_domains` that maps its graph asset to the common form in
//! [`doc`] and declares its node catalogue, pin types, link rules and validation. This crate
//! holds what every domain shares:
//!
//! - [`GraphModel`] and [`Graph`]: reading a graph and turning edits into reflected patches.
//! - [`commands`]: the `graph.*` editor commands. Each edit is one shell transaction, so it
//!   undoes as one step, and agents reach every command through the shell's `editor` surface.
//! - [`GraphDocs`]: the open documents, as the shell store those commands change.
//! - The toy `test.math` domain ([`math`]) the framework's tests use.
//!
//! Drawing lives in the studio (`mer_editor`, `pages/graphs`), which keeps toolkit types out
//! of this crate.

#![forbid(unsafe_code)]

pub mod clipboard;
pub mod commands;
pub mod diff;
pub mod doc;
pub mod editor_section;
pub mod geometry;
pub mod json;
pub mod layout;
pub mod math;
mod model;
pub mod palette;
mod registry;
pub mod request;
pub mod ron_comments;
pub mod settings;
mod store;
mod types;

pub use commands::{graph_document, graph_target, EditOp, GraphEdit, GraphPlugin};
pub use diff::{apply, diff, GraphDiff};
pub use doc::{DocComment, DocLink, DocNode, GraphDoc, Subgraph, REROUTE, TOP};
pub use model::{
    rebase, reroute_desc, CompatCache, Graph, GraphDomainAdapter, GraphModel, NodeView,
};
pub use registry::{adapter_for, adapter_for_file, is_graph_path, register_domain, registered};
pub use store::{saved_target_id, GraphDocs};
pub use types::{
    Compat, GraphDiagnostic, GraphDomain, GraphError, GraphStyle, Link, NodeDesc, NodeFlags,
    NodeId, NodeKindId, NodePins, PinDesc, PinDir, PinName, PinRef, PinShape, PinType, PreviewKind,
    Severity,
};

/// The invariants every change to graph tools keeps (the spec's six).
pub const INVARIANTS: [&str; 6] = [
    "The domain asset is the single source of truth; the widget holds no graph state across frames except caches keyed by the document's change counter.",
    "Every edit is a reflected patch inside a shell transaction.",
    "Node ids are stable for the node's lifetime and never reused within a graph.",
    "Adapters never implement domain semantics (compilation, execution); they call the domain crate.",
    "AI features return diffs for review; they never edit the open document directly.",
    "Pin colours are always paired with shape coding.",
];

#[cfg(test)]
mod tests;
