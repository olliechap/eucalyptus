//! The particle domain (MAT-07): vertex stages a caller (VFX) registers, the draw a caller
//! binds per material instance and stage, the two group 2 layouts (the scene depth, and with
//! it the renderer's forward lighting for a stage's lit entry, VFX-07, or its pixel part,
//! VFX-17), and the CPU twin of the particle fragment.

use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, ContentHash, PipelineHandle,
    PrimitiveTopology, ShaderStages, Texture, VertexBufferLayout,
};

use euc_renderer::{
    forward_fog_layout_entries, forward_light_layout_entries, forward_volume_layout_entries,
};

use crate::compile::{CompiledGraph, LineOrigin, ShaderVariant};
use crate::material::{ParticleBlend, ParticleLighting, ParticleOptions};
use crate::MaterialError;

/// `u_mat.header.y` bit for every lit `ParticleLighting` (`PARTICLE_LIT` in the template).
pub(crate) const PARTICLE_LIT_FLAG: u32 = 2;
/// `u_mat.header.y` bits 2..3 hold the blend (`PARTICLE_BLEND_SHIFT` in the template).
pub(crate) const PARTICLE_BLEND_SHIFT: u32 = 2;

/// The header bits a particle material's options set: lit, then the blend.
pub(crate) fn option_bits(options: ParticleOptions) -> u32 {
    let lit = if options.lighting.is_lit() {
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
/// `// particle stage <name>`, then the stage's WGSL. Its hash names the pipeline's shader. A
/// module compiled for `ParticleLighting::LitPerPixel` takes the stage's pixel part after it,
/// behind a line `// particle stage <name>_pixel` (VFX-17).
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
    if let Some(pixel) = pixel_part(compiled, stage) {
        text.push_str(&format!(
            "// particle stage {}{PARTICLE_PIXEL_SUFFIX}\n",
            stage.name
        ));
        text.push_str(&pixel.wgsl);
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    let hash = ContentHash::of(text.as_bytes());
    (text, hash)
}

/// What [`particle_module`] appends to a per-pixel lit material's module for `stage`.
fn pixel_part<'a>(
    compiled: &CompiledGraph,
    stage: &'a ParticleVertexStage,
) -> Option<&'a ParticlePixelStage> {
    stage.pixel.as_ref().filter(|_| compiled.pixel_lit)
}

/// `compiled` completed for `stage`: the module [`particle_module`] gives, with the stage's lines
/// in the source map as `particle_stage.<name>` (and its pixel part's as
/// `particle_stage.<name>_pixel`), so an error in the stage names it and its line.
pub(crate) fn stage_compiled(
    compiled: &CompiledGraph,
    stage: &ParticleVertexStage,
) -> CompiledGraph {
    let (wgsl, hash) = particle_module(compiled, stage);
    let mut out = compiled.clone();
    out.source_map.lines.push(LineOrigin::Generated);
    let lines = |name: String, text: &str| {
        (1..=text.lines().count() as u32).map(move |line| LineOrigin::Include {
            name: name.clone(),
            line,
        })
    };
    let name = format!("particle_stage.{}", stage.name);
    if let Some(pixel) = pixel_part(compiled, stage) {
        let pixel_name = format!("{name}{PARTICLE_PIXEL_SUFFIX}");
        out.source_map.lines.extend(lines(name, &stage.wgsl));
        out.source_map.lines.push(LineOrigin::Generated);
        out.source_map.lines.extend(lines(pixel_name, &pixel.wgsl));
    } else {
        out.source_map.lines.extend(lines(name, &stage.wgsl));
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
    /// The vertex entry Lit materials draw with, which lights each vertex from the renderer's
    /// forward lighting (it may call FORWARD_LIGHT_WGSL's functions). Its pipelines bind
    /// [`particle_lit_inputs_layout_desc`] at group 2. None: Lit materials draw with `entry`
    /// and the depth-only group 2, and the stage supplies `lighting` itself (MAT-07's
    /// behaviour).
    pub lit_entry: Option<String>,
    /// The vertex entries Volume and VolumeIsotropic materials draw with (VFX-27), which light
    /// each vertex from the renderer's lighting volume (FORWARD_VOLUME_WGSL's functions). Their
    /// pipelines bind [`particle_volume_inputs_layout_desc`] at group 2. None: those materials
    /// draw as `Lit` ones do.
    pub volume_entries: Option<ParticleVolumeEntries>,
    /// The part LitPerPixel materials draw with (VFX-17). None: those materials draw as `Lit`
    /// ones do.
    pub pixel: Option<ParticlePixelStage>,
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
        // `<stage>_pixel` labels a stage's per-pixel pipelines.
        if self.name.ends_with(PARTICLE_PIXEL_SUFFIX) {
            return Err(MaterialError::Format(format!(
                "particle stage name {:?} must not end in {PARTICLE_PIXEL_SUFFIX}, which labels \
                 a stage's per-pixel pipelines",
                self.name
            )));
        }
        if self.entry.is_empty() {
            return Err(MaterialError::Format(format!(
                "particle stage {} has no entry",
                self.name
            )));
        }
        if let Some(lit) = &self.lit_entry
            && (lit.is_empty() || *lit == self.entry)
        {
            return Err(MaterialError::Format(format!(
                "particle stage {}'s lit_entry must be a vertex entry other than {}",
                self.name, self.entry
            )));
        }
        if let Some(v) = &self.volume_entries {
            let names = [&v.irradiance, &v.isotropic];
            let taken = |n: &String| *n == self.entry || Some(n) == self.lit_entry.as_ref();
            if names.iter().any(|n| n.is_empty() || taken(n)) || v.irradiance == v.isotropic {
                return Err(MaterialError::Format(format!(
                    "particle stage {}'s volume entries must be two vertex entries other than \
                     its entry and lit_entry",
                    self.name
                )));
            }
        }
        if let Some(pixel) = &self.pixel {
            let volume = self.volume_entries.iter();
            let taken = std::iter::once(&self.entry)
                .chain(&self.lit_entry)
                .chain(volume.flat_map(|v| [&v.irradiance, &v.isotropic]))
                .any(|n| *n == pixel.entry);
            if pixel.entry.is_empty() || taken {
                return Err(MaterialError::Format(format!(
                    "particle stage {}'s pixel entry must be a vertex entry other than its other \
                     entries",
                    self.name
                )));
            }
        }
        let pixel_wgsl = self.pixel.as_ref().map_or("", |p| p.wgsl.as_str());
        for group in [0, 2, 3] {
            let decl = format!("@group({group})");
            if self.wgsl.contains(&decl) || pixel_wgsl.contains(&decl) {
                return Err(MaterialError::Format(format!(
                    "particle stage {} declares @group({group}); a stage owns group 1 only",
                    self.name
                )));
            }
        }
        Ok(())
    }
}

/// A stage's two vertex entries that read the lighting volume (VFX-27).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticleVolumeEntries {
    /// For `ParticleLighting::Volume`: the irradiance along the vertex normal over π.
    pub irradiance: String,
    /// For `ParticleLighting::VolumeIsotropic`: the mean radiance at the vertex.
    pub isotropic: String,
}

/// Ends the label of a stage's per-pixel pipelines: `materials.<material>.particle.<stage>_pixel`.
pub(crate) const PARTICLE_PIXEL_SUFFIX: &str = "_pixel";

/// A stage's part for materials lit at each pixel (VFX-17). Appended to their modules only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticlePixelStage {
    /// Declares `entry` and what it needs besides the stage's own WGSL, under the same rules.
    pub wgsl: String,
    /// A vertex entry returning `ParticlePixelVarying`. Its pipelines bind
    /// [`particle_lit_inputs_layout_desc`] at group 2.
    pub entry: String,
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
    /// The group 2 this pipeline expects.
    pub inputs: ParticleInputs,
    /// The pipeline lights each pixel (VFX-17): the instance's material is LitPerPixel, the
    /// stage has a pixel part and the caller allowed it. False for a fallback.
    pub per_pixel: bool,
}

/// Which group 2 a particle pipeline binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParticleInputs {
    /// [`particle_inputs_layout_desc`]: binding 1, the scene depth.
    Depth,
    /// [`particle_lit_inputs_layout_desc`]: binding 1 and the forward lighting at 2..=9.
    ForwardLit,
    /// [`particle_volume_inputs_layout_desc`]: the lit group and the lighting volume at
    /// 13..=15 (VFX-27).
    ForwardVolume,
}

impl ParticleInputs {
    /// Which group 2 a pipeline drawn with `lighting` and `stage` binds: the volume one for a
    /// Volume or VolumeIsotropic material on a stage with volume entries; the lit one for any
    /// lit material on a stage with a `lit_entry` (a volume material on a stage without
    /// volume entries is lit per vertex, and so is a LitPerPixel one drawn without a pixel
    /// part); otherwise the depth-only one. A per-pixel pipeline
    /// ([`crate::shader::particle_pixel_pipeline`]) binds the lit one.
    pub fn of(lighting: ParticleLighting, stage: &ParticleVertexStage) -> Self {
        let volume = matches!(
            lighting,
            ParticleLighting::Volume | ParticleLighting::VolumeIsotropic
        );
        if volume && stage.volume_entries.is_some() {
            ParticleInputs::ForwardVolume
        } else if lighting.is_lit() && stage.lit_entry.is_some() {
            ParticleInputs::ForwardLit
        } else {
            ParticleInputs::Depth
        }
    }

    /// The vertex entry of `stage` a pipeline drawn with `lighting` runs.
    pub fn entry(lighting: ParticleLighting, stage: &ParticleVertexStage) -> &str {
        match (
            Self::of(lighting, stage),
            &stage.lit_entry,
            &stage.volume_entries,
        ) {
            (ParticleInputs::ForwardVolume, _, Some(v)) => {
                if lighting == ParticleLighting::VolumeIsotropic {
                    &v.isotropic
                } else {
                    &v.irradiance
                }
            }
            (ParticleInputs::ForwardLit, Some(lit), _) => lit,
            _ => &stage.entry,
        }
    }

    /// Whether the pipeline reads the renderer's forward lighting (bindings 2..=9).
    pub fn reads_forward_light(self) -> bool {
        self != ParticleInputs::Depth
    }

    pub fn layout_desc(self) -> BindGroupLayoutDesc {
        match self {
            ParticleInputs::Depth => particle_inputs_layout_desc(),
            ParticleInputs::ForwardLit => particle_lit_inputs_layout_desc(),
            ParticleInputs::ForwardVolume => particle_volume_inputs_layout_desc(),
        }
    }
}

/// Group 2 of a particle (or forward) pipeline: binding 1 is the opaque scene depth, bindings
/// 10..=12 the renderer's fog (`euc_renderer::forward_fog_layout_entries`, ENV-19). Binding 0
/// is left free for REND-07's visible list, and bindings 2..=9 for the renderer's forward
/// lighting (`euc_renderer::forward_light_layout_entries`, LGT-14).
pub fn particle_inputs_layout_desc() -> BindGroupLayoutDesc {
    let mut entries = vec![BindGroupLayoutEntry::new(
        1,
        ShaderStages::VERTEX_FRAGMENT,
        BindingType::DEPTH_2D,
    )];
    entries.extend(forward_fog_layout_entries(ShaderStages::VERTEX_FRAGMENT));
    BindGroupLayoutDesc::new("materials.forward", entries)
}

/// `materials.forward_lit`, group 2 of a lit entry's pipelines: binding 1 the opaque scene
/// depth, then the renderer's forward lighting at bindings 2..=9 and 16 and its fog at 10..=12. Every
/// binding is visible to both stages, so a per-pixel lit entry (VFX-17) binds the same layout.
pub fn particle_lit_inputs_layout_desc() -> BindGroupLayoutDesc {
    let mut entries = vec![BindGroupLayoutEntry::new(
        1,
        ShaderStages::VERTEX_FRAGMENT,
        BindingType::DEPTH_2D,
    )];
    entries.extend(forward_light_layout_entries(ShaderStages::VERTEX_FRAGMENT));
    entries.extend(forward_fog_layout_entries(ShaderStages::VERTEX_FRAGMENT));
    BindGroupLayoutDesc::new("materials.forward_lit", entries)
}

/// `materials.forward_volume`, group 2 of a volume entry's pipelines (VFX-27): the lit layout,
/// then the renderer's lighting volume at bindings 13..=15
/// (`euc_renderer::forward_volume_layout_entries`, LGT-16). Every binding is visible to both
/// stages.
pub fn particle_volume_inputs_layout_desc() -> BindGroupLayoutDesc {
    let mut desc = particle_lit_inputs_layout_desc();
    desc.label = "materials.forward_volume".into();
    desc.entries
        .extend(forward_volume_layout_entries(ShaderStages::VERTEX_FRAGMENT));
    desc
}

/// Group 2 for a lit entry's pipeline: binding 1 = the opaque scene depth, then `forward`
/// (bindings 2..=9 and 16, from `euc_renderer::ForwardLightReads::entries`) and `fog` (10..=12, from
/// `euc_renderer::ForwardFogReads::entries`).
pub fn particle_lit_inputs_group(
    layout: BindGroupLayout,
    scene_depth: Texture,
    forward: Vec<BindGroupEntry>,
    fog: Vec<BindGroupEntry>,
) -> BindGroupDesc {
    let mut entries = vec![BindGroupEntry {
        binding: 1,
        resource: BindingResource::Texture(scene_depth),
    }];
    entries.extend(forward);
    entries.extend(fog);
    BindGroupDesc {
        label: "materials.forward_lit".into(),
        layout,
        entries,
    }
}

/// Group 2 for a volume entry's pipeline: [`particle_lit_inputs_group`]'s entries, then
/// `volume` (bindings 13..=15, from `euc_renderer::ForwardVolumeReads::entries`).
pub fn particle_volume_inputs_group(
    layout: BindGroupLayout,
    scene_depth: Texture,
    forward: Vec<BindGroupEntry>,
    fog: Vec<BindGroupEntry>,
    volume: Vec<BindGroupEntry>,
) -> BindGroupDesc {
    let mut desc = particle_lit_inputs_group(layout, scene_depth, forward, fog);
    desc.label = "materials.forward_volume".into();
    desc.entries.extend(volume);
    desc
}

/// Group 2 for a particle (or forward) pipeline: binding 1 = the opaque scene depth, then
/// `fog` (bindings 10..=12, from `euc_renderer::ForwardFogReads::entries`).
pub fn particle_inputs_group(
    layout: BindGroupLayout,
    scene_depth: Texture,
    fog: Vec<BindGroupEntry>,
) -> BindGroupDesc {
    let mut entries = vec![BindGroupEntry {
        binding: 1,
        resource: BindingResource::Texture(scene_depth),
    }];
    entries.extend(fog);
    BindGroupDesc {
        label: "materials.forward".into(),
        layout,
        entries,
    }
}

/// The CPU twin of `fs_material_particle` and `FORWARD_WGSL`, term for term.
pub mod twin {
    use crate::material::{ParticleBlend, ParticleOptions};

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
        let lit = options.lighting.is_lit();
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
        // Every lit variant sets the lit bit and nothing else (VFX-27, VFX-17).
        assert_eq!(bits(ParticleLighting::LitPerPixel, ParticleBlend::Alpha), 2);
        assert_eq!(bits(ParticleLighting::Volume, ParticleBlend::Alpha), 2);
        assert_eq!(
            bits(ParticleLighting::VolumeIsotropic, ParticleBlend::Alpha),
            2
        );
        assert_eq!(
            bits(
                ParticleLighting::VolumeIsotropic,
                ParticleBlend::Premultiplied
            ),
            bits(ParticleLighting::Lit, ParticleBlend::Premultiplied)
        );
        assert_eq!(
            bits(ParticleLighting::Unlit, ParticleBlend::Additive),
            1 << 2
        );
        assert_eq!(
            bits(ParticleLighting::Lit, ParticleBlend::Premultiplied),
            2 | (2 << 2)
        );
    }

    #[test]
    fn pixel_parts_are_checked() {
        use super::{ParticlePixelStage, ParticleVertexStage, ParticleVolumeEntries};
        let stage = |name: &str, entry: &str, wgsl: &str| ParticleVertexStage {
            name: name.into(),
            wgsl: "// a stage\n".into(),
            entry: "vs_unit".into(),
            lit_entry: Some("vs_lit".into()),
            volume_entries: Some(ParticleVolumeEntries {
                irradiance: "vs_volume".into(),
                isotropic: "vs_iso".into(),
            }),
            pixel: Some(ParticlePixelStage {
                wgsl: wgsl.into(),
                entry: entry.into(),
            }),
            layout: euc_rhi::BindGroupLayoutDesc::new("unit", Vec::new()),
            topology: euc_rhi::PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
        };
        stage("unit", "vs_pixel", "").check().unwrap();
        let refused = |s: ParticleVertexStage| s.check().unwrap_err().to_string();
        for taken in ["", "vs_unit", "vs_lit", "vs_volume", "vs_iso"] {
            let message = refused(stage("unit", taken, ""));
            assert!(message.contains("pixel entry"), "{taken:?}: {message}");
        }
        for group in [0, 2, 3] {
            let decl = format!("@group({group})");
            let wgsl = format!("{decl} @binding(0) var<uniform> nope: vec4<f32>;");
            assert!(refused(stage("unit", "vs_pixel", &wgsl)).contains(&decl));
        }
        // The label of another stage's per-pixel pipelines, with a pixel part or without.
        let mut named = stage("unit_pixel", "vs_pixel", "");
        assert!(named.check().is_err());
        named.pixel = None;
        assert!(refused(named).contains("unit_pixel"));
        stage("unit_pixels", "vs_pixel", "").check().unwrap();
    }
}
