//! The foliage domain (TERR-21): a Foliage material shades one point of a blade, card or leaf
//! whose vertices a stage its caller registers makes (ground cover's tufts). The material says
//! the point's colour, normal, roughness and alpha mask; the module's fragment entries cut by the
//! mask and write the G-buffer ([`crate::FOLIAGE_TEMPLATE_WGSL`]'s `mat_foliage_gbuffer`) or,
//! in shadow views, depth alone. The stage owns everything else: the instances, the wind, the
//! vertex entries and the draw.
//!
//! A module has two pipelines for each stage ([`FoliagePass`]): the G-buffer one and the shadow
//! one, which runs the stage's shadow vertex entry, so a stage can leave out what casts no
//! shadow.

use euc_rhi::{
    BindGroup, BindGroupLayoutDesc, ContentHash, PipelineHandle, PrimitiveTopology,
    VertexBufferLayout,
};

use crate::compile::{CompiledGraph, LineOrigin, ShaderVariant};
use crate::MaterialError;

/// The G-buffer fragment entry of every Foliage module.
pub const FS_FOLIAGE: &str = "fs_material_foliage";
/// The shadow fragment entry of every Foliage module: the alpha cut, depth only.
pub const FS_FOLIAGE_DEPTH: &str = "fs_material_foliage_depth";

/// What a caller registers to draw foliage materials. It owns groups 1 and 2 and the draw.
#[derive(Clone, Debug, PartialEq)]
pub struct FoliageStage {
    /// `[a-z0-9_]{1,32}`. Part of pipeline labels.
    pub name: String,
    /// Declares only group 1 and group 2 bindings, and defines the vertex entry `vertex_entry`
    /// (and `shadow_vertex_entry`, when set), each returning `FoliageVarying`. It may read
    /// `u_view` (group 0) and `u_mat.header`. It must not declare group 0 or 3 bindings.
    pub wgsl: String,
    pub vertex_entry: String,
    /// The vertex entry shadow views draw with; `None` draws them with `vertex_entry`.
    pub shadow_vertex_entry: Option<String>,
    /// Group 1: the stage's own data (instances, their types).
    pub layout: BindGroupLayoutDesc,
    /// Group 2: what the stage reads besides (a wind volume, an interaction field).
    pub inputs_layout: BindGroupLayoutDesc,
    pub topology: PrimitiveTopology,
    pub vertex_buffers: Vec<VertexBufferLayout>,
}

impl FoliageStage {
    /// The checks `add_foliage_stage` makes before compiling anything.
    pub(crate) fn check(&self) -> Result<(), MaterialError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 32
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !name_ok {
            return Err(MaterialError::Format(format!(
                "foliage stage name {:?} must match [a-z0-9_]{{1,32}}",
                self.name
            )));
        }
        if self.vertex_entry.is_empty() || self.shadow_vertex_entry.as_deref() == Some("") {
            return Err(MaterialError::Format(format!(
                "foliage stage {} needs a vertex entry",
                self.name
            )));
        }
        for group in [0, 3] {
            if self.wgsl.contains(&format!("@group({group})")) {
                return Err(MaterialError::Format(format!(
                    "foliage stage {} declares @group({group}); a stage owns groups 1 and 2 only",
                    self.name
                )));
            }
        }
        for entry in std::iter::once(&self.vertex_entry).chain(&self.shadow_vertex_entry) {
            if !self.wgsl.contains(&format!("fn {entry}(")) {
                return Err(MaterialError::Format(format!(
                    "foliage stage {} does not define the vertex entry {entry}",
                    self.name
                )));
            }
        }
        Ok(())
    }

    /// The vertex entry `pass` draws with.
    pub fn entry(&self, pass: FoliagePass) -> &str {
        match (pass, &self.shadow_vertex_entry) {
            (FoliagePass::Shadow, Some(entry)) => entry,
            _ => &self.vertex_entry,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FoliageStageId(pub u32);

/// Which of a module's two pipelines for a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FoliagePass {
    /// Into the G-buffer's targets and depth: `materials.<m>.foliage.<stage>`.
    GBuffer,
    /// Into a shadow view's depth: `materials.<m>.foliage_shadow.<stage>`.
    Shadow,
}

impl FoliagePass {
    pub const BOTH: [FoliagePass; 2] = [FoliagePass::GBuffer, FoliagePass::Shadow];

    /// The pass's part of a pipeline label.
    pub fn label(self) -> &'static str {
        match self {
            FoliagePass::GBuffer => "foliage",
            FoliagePass::Shadow => "foliage_shadow",
        }
    }
}

/// What a caller binds to draw foliage with one material instance, one stage and one pass this
/// frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageDraw {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
    /// The `standard.foliage` fallback while the instance's own pipeline compiles.
    pub fallback: bool,
}

/// The text the RHI compiles for one foliage stage: `compiled.wgsl`, a line
/// `// foliage stage <name>`, then the stage's WGSL. Its hash names both of the stage's
/// pipelines' shader.
pub fn foliage_module(compiled: &CompiledGraph, stage: &FoliageStage) -> (String, ContentHash) {
    debug_assert_eq!(compiled.variant, ShaderVariant::Raster);
    let mut text = compiled.wgsl.clone();
    text.push_str(&format!("// foliage stage {}\n", stage.name));
    text.push_str(&stage.wgsl);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let hash = ContentHash::of(text.as_bytes());
    (text, hash)
}

/// `compiled` completed for `stage`: the module [`foliage_module`] gives, with the stage's
/// lines in the source map as `foliage_stage.<name>`, so an error in the stage names it and its
/// line.
pub(crate) fn stage_compiled(compiled: &CompiledGraph, stage: &FoliageStage) -> CompiledGraph {
    let (wgsl, hash) = foliage_module(compiled, stage);
    let mut out = compiled.clone();
    out.source_map.lines.push(LineOrigin::Generated);
    let name = format!("foliage_stage.{}", stage.name);
    for line in 1..=stage.wgsl.lines().count() as u32 {
        out.source_map.lines.push(LineOrigin::Include {
            name: name.clone(),
            line,
        });
    }
    out.wgsl = wgsl;
    out.hash = hash;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> FoliageStage {
        FoliageStage {
            name: "unit".into(),
            wgsl: "@vertex fn vs_unit() -> FoliageVarying { var o: FoliageVarying; return o; }\n\
                   @vertex fn vs_unit_shadow() -> FoliageVarying { var o: FoliageVarying; return o; }"
                .into(),
            vertex_entry: "vs_unit".into(),
            shadow_vertex_entry: Some("vs_unit_shadow".into()),
            layout: BindGroupLayoutDesc::new("unit.data", Vec::new()),
            inputs_layout: BindGroupLayoutDesc::new("unit.inputs", Vec::new()),
            topology: PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        }
    }

    #[test]
    fn a_foliage_stage_is_checked() {
        assert!(stage().check().is_ok());
        type Change = fn(&mut FoliageStage);
        let cases: [(Change, &str); 7] = [
            (|s| s.name = "Bad Name".into(), "must match"),
            (|s| s.name = "x".repeat(33), "must match"),
            (|s| s.vertex_entry = String::new(), "needs a vertex entry"),
            (
                |s| s.shadow_vertex_entry = Some(String::new()),
                "needs a vertex entry",
            ),
            (
                |s| s.vertex_entry = "vs_other".into(),
                "vertex entry vs_other",
            ),
            (
                |s| s.shadow_vertex_entry = Some("vs_gone".into()),
                "vertex entry vs_gone",
            ),
            (
                |s| s.wgsl.push_str("\n@group(3) @binding(0) var x: sampler;"),
                "@group(3)",
            ),
        ];
        for (change, want) in cases {
            let mut bad = stage();
            change(&mut bad);
            match bad.check() {
                Err(MaterialError::Format(message)) => {
                    assert!(message.contains(want), "{message}")
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn shadow_views_draw_with_the_shadow_entry_or_the_vertex_entry() {
        let mut s = stage();
        assert_eq!(s.entry(FoliagePass::GBuffer), "vs_unit");
        assert_eq!(s.entry(FoliagePass::Shadow), "vs_unit_shadow");
        s.shadow_vertex_entry = None;
        assert_eq!(s.entry(FoliagePass::Shadow), "vs_unit");
        assert_eq!(
            FoliagePass::BOTH.map(FoliagePass::label),
            ["foliage", "foliage_shadow"]
        );
    }
}
