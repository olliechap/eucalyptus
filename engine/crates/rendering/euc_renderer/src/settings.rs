//! The renderer's settings, read by key from the game's resolved values.

use euc_reflect::settings::{Resolved, SettingValue};

use crate::deferred::DebugView;
use crate::renderer::PipelineKind;

pub const PIPELINE: &str = "r.pipeline";
pub const MAX_INSTANCES: &str = "r.max_instances";
pub const COMPACT_STATIC: &str = "r.scene.compact_static";
pub const TRANSIENT_HEAP_MB: &str = "r.graph.transient_heap_mb";
pub const ALIAS_TRANSIENTS: &str = "r.graph.alias_transients";
pub const VALIDATE_GRAPH: &str = "r.graph.validate";
pub const PARALLEL_RECORD: &str = "r.graph.parallel_record";
pub const DEBUG_VIEW: &str = "r.debug_view";
/// Owned by post-upscaling; the renderer hands it to features on an HDR output.
pub const PAPER_WHITE: &str = "r.post.paper_white";

/// Renderer settings. Missing or malformed values keep the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererSettings {
    /// `r.pipeline`. `forward3d` is not built and falls back to `deferred`.
    pub pipeline: PipelineKind,
    /// `r.max_instances`: the GPU scene refuses spawns past this.
    pub max_instances: u32,
    /// `r.scene.compact_static`: static instances that fit are kept in the 32-byte layout.
    pub compact_static: bool,
    /// `r.graph.transient_heap_mb`: a frame whose transients need more fails to compile.
    pub transient_heap_mb: u32,
    /// `r.graph.alias_transients`.
    pub alias_transients: bool,
    /// `r.graph.validate`: hazard checks at compile.
    pub validate_graph: bool,
    /// `r.graph.parallel_record`: record runs of passes on the renderer's job system, when it
    /// has one with workers.
    pub parallel_record: bool,
    /// `r.debug_view`.
    pub debug_view: DebugView,
    /// `r.post.paper_white`, in whole nits: white for the UI on an HDR output.
    pub paper_white_nits: u32,
}

impl Default for RendererSettings {
    fn default() -> Self {
        Self {
            pipeline: PipelineKind::Deferred,
            max_instances: 16_000_000,
            compact_static: true,
            transient_heap_mb: 1200,
            alias_transients: true,
            validate_graph: false,
            parallel_record: true,
            debug_view: DebugView::None,
            paper_white_nits: 200,
        }
    }
}

impl RendererSettings {
    /// Reads every key through `lookup`.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        if let Some(kind) = lookup(PIPELINE).and_then(|v| v.as_str().map(PipelineKind::parse)) {
            s.pipeline = kind;
        }
        if let Some(n) = lookup(MAX_INSTANCES).and_then(|v| v.as_f64()) {
            s.max_instances = n.clamp(1.0, u32::MAX as f64) as u32;
        }
        if let Some(on) = lookup(COMPACT_STATIC).and_then(|v| v.as_bool()) {
            s.compact_static = on;
        }
        if let Some(mb) = lookup(TRANSIENT_HEAP_MB).and_then(|v| v.as_f64()) {
            s.transient_heap_mb = mb.clamp(1.0, u32::MAX as f64) as u32;
        }
        if let Some(on) = lookup(ALIAS_TRANSIENTS).and_then(|v| v.as_bool()) {
            s.alias_transients = on;
        }
        if let Some(on) = lookup(VALIDATE_GRAPH).and_then(|v| v.as_bool()) {
            s.validate_graph = on;
        }
        if let Some(on) = lookup(PARALLEL_RECORD).and_then(|v| v.as_bool()) {
            s.parallel_record = on;
        }
        if let Some(view) =
            lookup(DEBUG_VIEW).and_then(|v| v.as_str().and_then(DebugView::from_key))
        {
            s.debug_view = view;
        }
        if let Some(nits) = lookup(PAPER_WHITE).and_then(|v| v.as_f64()) {
            s.paper_white_nits = nits.clamp(80.0, 500.0).round() as u32;
        }
        s
    }

    pub fn from_resolved(resolved: &Resolved) -> Self {
        Self::from_lookup(&|key| resolved.get(key).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_and_keeps_defaults() {
        let lookup = |key: &str| match key {
            "r.pipeline" => Some(SettingValue::Text("forward2d".into())),
            "r.max_instances" => Some(SettingValue::Int(5000)),
            "r.scene.compact_static" => Some(SettingValue::Bool(false)),
            "r.graph.transient_heap_mb" => Some(SettingValue::Int(64)),
            "r.debug_view" => Some(SettingValue::Text("normals".into())),
            "r.graph.alias_transients" => Some(SettingValue::Text("bad".into())),
            "r.post.paper_white" => Some(SettingValue::Float(1000.0)),
            _ => None,
        };
        let s = RendererSettings::from_lookup(&lookup);
        assert_eq!(s.pipeline, PipelineKind::Forward2d);
        assert_eq!(s.max_instances, 5000);
        assert!(!s.compact_static);
        assert!(RendererSettings::default().compact_static);
        assert_eq!(s.transient_heap_mb, 64);
        assert_eq!(s.debug_view, DebugView::Normals);
        assert!(s.alias_transients);
        assert_eq!(s.paper_white_nits, 500, "clamped to the setting's range");
        let s = RendererSettings::from_lookup(&|k: &str| {
            (k == "r.pipeline").then(|| SettingValue::Text("visbuffer".into()))
        });
        assert_eq!(s.pipeline, PipelineKind::VisBuffer);
        let s = RendererSettings::from_lookup(&|k: &str| {
            (k == "r.pipeline").then(|| SettingValue::Text("forward3d".into()))
        });
        assert_eq!(s.pipeline, PipelineKind::Deferred);
    }
}
