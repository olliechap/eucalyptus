//! The particle domain (MAT-07): vertex stages a caller (VFX) registers, the draw a caller
//! binds per material instance and stage, the group 2 forward inputs, and the CPU twin of the
//! particle fragment.

use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, ContentHash, PipelineHandle,
    PrimitiveTopology, ShaderStages, Texture, VertexBufferLayout,
};

use crate::compile::{CompiledGraph, LineOrigin, ShaderVariant};
use crate::material::{ParticleBlend, ParticleLighting, ParticleOptions};
use crate::MaterialError;

/// `u_mat.header.y` bit for `ParticleLighting::Lit` (`PARTICLE_LIT` in the template).
pub(crate) const PARTICLE_LIT_FLAG: u32 = 2;
/// `u_mat.header.y` bits 2..3 hold the blend (`PARTICLE_BLEND_SHIFT` in the template).
pub(crate) const PARTICLE_BLEND_SHIFT: u32 = 2;

/// The header bits a particle material's options set: lit, then the blend.
pub(crate) fn option_bits(options: ParticleOptions) -> u32 {
    let lit = if options.lighting == ParticleLighting::Lit {
        PARTICLE_LIT_FLAG
    } else {
        0
    };
    let blend = match options.blend {
        ParticleBlend::Alpha => 0,
        ParticleBlend::Additive => 1,
        ParticleBlend::Premultiplied => 2,
    };
    lit | (blend << PARTICLE_BLEND_SHIFT)
}

/// The text the RHI compiles for one particle stage: `compiled.wgsl`, a line
/// `// particle stage <name>`, then the stage's WGSL. Its hash names the pipeline's shader.
pub fn particle_module(
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
) -> (String, ContentHash) {
    debug_assert_eq!(compiled.variant, ShaderVariant::Raster);
    let mut text = compiled.wgsl.clone();
    text.push_str(&format!("// particle stage {}\n", stage.name));
    text.push_str(&stage.wgsl);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let hash = ContentHash::of(text.as_bytes());
    (text, hash)
}

/// `compiled` completed for `stage`: the module [`particle_module`] gives, with the stage's lines
/// in the source map as `particle_stage.<name>`, so an error in the stage names it and its line.
pub(crate) fn stage_compiled(
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
) -> CompiledGraph {
    let (wgsl, hash) = particle_module(compiled, stage);
    let mut out = compiled.clone();
    out.source_map.lines.push(LineOrigin::Generated);
    let name = format!("particle_stage.{}", stage.name);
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

/// A vertex stage that feeds particle materials. The caller (VFX) owns group 1 and the draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleVertexStage {
    /// `[a-z0-9_]{1,32}`. Part of pipeline labels.
    pub name: String,
    /// Declares only group 1 bindings and the vertex entry `entry`, which returns
    /// `ParticleVarying`. It may read `u_view` (group 0) and `fwd_scene_depth`. It must not
    /// declare group 0, 2 or 3 bindings.
    pub wgsl: String,
    pub entry: String,
    /// Group 1.
    pub layout: BindGroupLayoutDesc,
    pub topology: PrimitiveTopology,
    pub vertex_buffers: Vec<VertexBufferLayout>,
}

impl ParticleVertexStage {
    /// The checks `add_particle_stage` makes before compiling anything.
    pub(crate) fn check(&self) -> Result<(), MaterialError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 32
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !name_ok {
            return Err(MaterialError::Format(format!(
                "particle stage name {:?} must match [a-z0-9_]{{1,32}}",
                self.name
            )));
        }
        if self.entry.is_empty() {
            return Err(MaterialError::Format(format!(
                "particle stage {} has no entry",
                self.name
            )));
        }
        for group in [0, 2, 3] {
            if self.wgsl.contains(&format!("@group({group})")) {
                return Err(MaterialError::Format(format!(
                    "particle stage {} declares @group({group}); a stage owns group 1 only",
                    self.name
                )));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticleStageId(pub u32);

/// What a caller binds to draw one particle material instance with one stage this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleDraw {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
    /// The `standard.particle` fallback while the instance's own pipeline compiles.
    pub fallback: bool,
}

/// Group 2 of a particle (or forward) pipeline: binding 1 is the opaque scene depth. Binding 0
/// is left free for REND-07's visible list, and bindings 2..=9 for the renderer's forward
/// lighting (`euc_renderer::forward_light_layout_entries`, LGT-14).
pub fn particle_inputs_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "materials.forward",
        vec![BindGroupLayoutEntry::new(
            1,
            ShaderStages::VERTEX_FRAGMENT,
            BindingType::DEPTH_2D,
        )],
    )
}

/// Group 2 for a particle (or forward) pipeline: binding 1 = the opaque scene depth.
pub fn particle_inputs_group(layout: BindGroupLayout, scene_depth: Texture) -> BindGroupDesc {
    BindGroupDesc {
        label: "materials.forward".into(),
        layout,
        entries: vec![BindGroupEntry {
            binding: 1,
            resource: BindingResource::Texture(scene_depth),
        }],
    }
}

/// The CPU twin of `fs_material_particle` and `FORWARD_WGSL`, term for term.
pub mod twin {
    use crate::material::{ParticleBlend, ParticleLighting, ParticleOptions};

    /// 1 in front of the scene by `soft_m` or more, 0 behind it; a hard cut when `soft_m` is 0.
    /// `scene_view_depth` is `None` for the sky.
    pub fn soft_fade(scene_view_depth: Option<f32>, frag_view_depth: f32, soft_m: f32) -> f32 {
        let Some(scene) = scene_view_depth else {
            return 1.0;
        };
        let gap = scene - frag_view_depth;
        if soft_m > 0.0 {
            (gap / soft_m).clamp(0.0, 1.0)
        } else if gap >= 0.0 {
            1.0
        } else {
            0.0
        }
    }

    /// The fragment's premultiplied output.
    pub fn shade(
        options: ParticleOptions,
        base: [f32; 3],
        emissive: [f32; 3],
        opacity: f32,
        lighting: [f32; 3],
        fade: f32,
    ) -> [f32; 4] {
        let lit = options.lighting == ParticleLighting::Lit;
        let rgb: [f32; 3] = std::array::from_fn(|i| {
            let light = if lit { lighting[i].max(0.0) } else { 1.0 };
            base[i].max(0.0) * light + emissive[i].max(0.0)
        });
        let a = opacity.clamp(0.0, 1.0) * fade;
        match options.blend {
            ParticleBlend::Additive => [rgb[0] * a, rgb[1] * a, rgb[2] * a, 0.0],
            ParticleBlend::Premultiplied => [rgb[0] * fade, rgb[1] * fade, rgb[2] * fade, a],
            ParticleBlend::Alpha => [rgb[0] * a, rgb[1] * a, rgb[2] * a, a],
        }
    }

    /// Premultiplied "over": `src + dst·(1 − src.a)`.
    pub fn over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
        std::array::from_fn(|i| src[i] + dst[i] * (1.0 - src[3]))
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use crate::material::{ParticleBlend, ParticleLighting, ParticleOptions};

    #[test]
    fn soft_fade_twin() {
        assert_eq!(soft_fade(None, 5.0, 0.5), 1.0);
        assert_eq!(soft_fade(Some(4.0), 5.0, 0.5), 0.0);
        assert_eq!(soft_fade(Some(5.25), 5.0, 0.5), 0.5);
        assert_eq!(soft_fade(Some(6.0), 5.0, 0.5), 1.0);
        assert_eq!(soft_fade(Some(5.0), 5.0, 0.0), 1.0);
        assert_eq!(soft_fade(Some(4.99), 5.0, 0.0), 0.0);
    }

    #[test]
    fn shade_twin_blend_modes() {
        let with = |lighting, blend| ParticleOptions { lighting, blend };
        let base = [0.5, 0.25, 1.0];
        let alpha = shade(
            with(ParticleLighting::Unlit, ParticleBlend::Alpha),
            base,
            [0.0; 3],
            0.5,
            [2.0; 3],
            1.0,
        );
        assert_eq!(alpha, [0.25, 0.125, 0.5, 0.5]);
        let additive = shade(
            with(ParticleLighting::Unlit, ParticleBlend::Additive),
            base,
            [0.0; 3],
            0.5,
            [2.0; 3],
            1.0,
        );
        assert_eq!(additive, [0.25, 0.125, 0.5, 0.0]);
        let pre = shade(
            with(ParticleLighting::Unlit, ParticleBlend::Premultiplied),
            base,
            [0.0; 3],
            0.5,
            [2.0; 3],
            0.5,
        );
        assert_eq!(pre, [0.25, 0.125, 0.5, 0.25]);
        let lit = shade(
            with(ParticleLighting::Lit, ParticleBlend::Alpha),
            base,
            [0.1, 0.0, 0.0],
            1.0,
            [2.0, 0.0, -1.0],
            1.0,
        );
        assert_eq!(lit, [1.1, 0.0, 0.0, 1.0]);
        assert_eq!(
            over([1.0, 1.0, 1.0, 1.0], [0.25, 0.0, 0.0, 0.5]),
            [0.75, 0.5, 0.5, 1.0]
        );
    }

    #[test]
    fn option_bits_match_the_template() {
        let constant = |name: &str| -> u32 {
            let line = crate::shader::PARTICLE_TEMPLATE_WGSL
                .lines()
                .find(|l| l.starts_with(&format!("const {name}: u32 = ")))
                .unwrap_or_else(|| panic!("{name}"));
            line.rsplit(' ')
                .next()
                .unwrap()
                .trim_end_matches("u;")
                .parse()
                .unwrap()
        };
        assert_eq!(constant("PARTICLE_LIT"), super::PARTICLE_LIT_FLAG);
        assert_eq!(
            constant("PARTICLE_BLEND_SHIFT"),
            super::PARTICLE_BLEND_SHIFT
        );
        let bits = |lighting, blend| super::option_bits(ParticleOptions { lighting, blend });
        assert_eq!(bits(ParticleLighting::Unlit, ParticleBlend::Alpha), 0);
        assert_eq!(bits(ParticleLighting::Lit, ParticleBlend::Alpha), 2);
        assert_eq!(
            bits(ParticleLighting::Unlit, ParticleBlend::Additive),
            1 << 2
        );
        assert_eq!(
            bits(ParticleLighting::Lit, ParticleBlend::Premultiplied),
            2 | (2 << 2)
        );
    }
}
