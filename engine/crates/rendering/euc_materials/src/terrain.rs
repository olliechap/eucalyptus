//! The terrain domain (MAT-10): a Terrain material shades one layer of the ground at one
//! point, and a stage its caller (the terrain render feature) registers owns everything else:
//! the vertex and fragment entries, the tiles, the weights, the world's layer table and the
//! layers' maps. The stage's fragment calls the material once for each layer with weight at
//! the point and blends the answers with [`crate::TERRAIN_TEMPLATE_WGSL`]'s functions, whose
//! CPU twin is [`twin`].
//!
//! One material shades every layer of a terrain: layers differ by their row of the stage's
//! table (colour, roughness, tiling, blend contrast) and by their maps, which the material
//! reads with the `material.terrain_layer` and `material.terrain_layer_texture` nodes.

use euc_rhi::{
    BindGroup, BindGroupLayoutDesc, ContentHash, Format, PipelineHandle, PrimitiveTopology,
    VertexBufferLayout,
};

use crate::compile::{CompiledGraph, LineOrigin, ShaderVariant};
use crate::MaterialError;

/// What a caller registers to draw terrain materials. It owns groups 1 and 2 and the draw.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainStage {
    /// `[a-z0-9_]{1,32}`. Part of pipeline labels.
    pub name: String,
    /// Declares only group 1 and group 2 bindings, and defines:
    /// - the vertex entry `vertex_entry`;
    /// - the fragment entry `fragment_entry`, which returns `MatTerrainOut` from
    ///   `mat_terrain_gbuffer`, having filled a `SurfaceContext` (with its one-pixel
    ///   differences, taken outside any branch) and called `mat_terrain_layer` for each
    ///   layer it blends;
    /// - `fn terrain_layer_texel(map: u32, layer: u32, uv: vec2<f32>, uv_dx: vec2<f32>,
    ///   uv_dy: vec2<f32>) -> vec4<f32>`, which reads map `TERRAIN_MAP_*` of the layer at
    ///   `layer` in the world's table, or the map's neutral value for a layer without it.
    ///
    /// It may read `u_view` (group 0) and `u_mat.header`. It must not declare group 0 or 3
    /// bindings.
    pub wgsl: String,
    pub vertex_entry: String,
    pub fragment_entry: String,
    /// Group 1: the stage's own data.
    pub layout: BindGroupLayoutDesc,
    /// Group 2: what the stage's fragment needs to shade layers (the layer table and the
    /// layers' maps).
    pub layers_layout: BindGroupLayoutDesc,
    pub topology: PrimitiveTopology,
    pub vertex_buffers: Vec<VertexBufferLayout>,
    /// Where the fragment writes. `None`: the G-buffer, with the depth test and write, and the
    /// fragment returns `MatTerrainOut`. `Some(formats)`: those colour targets only, no depth,
    /// and the fragment returns the stage's own output (TERR-06's virtual texture composer
    /// draws a blended surface into an atlas this way). One to eight formats.
    pub targets: Option<Vec<Format>>,
}

impl TerrainStage {
    /// The checks `add_terrain_stage` makes before compiling anything.
    pub(crate) fn check(&self) -> Result<(), MaterialError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 32
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !name_ok {
            return Err(MaterialError::Format(format!(
                "terrain stage name {:?} must match [a-z0-9_]{{1,32}}",
                self.name
            )));
        }
        if self.vertex_entry.is_empty() || self.fragment_entry.is_empty() {
            return Err(MaterialError::Format(format!(
                "terrain stage {} needs a vertex and a fragment entry",
                self.name
            )));
        }
        for group in [0, 3] {
            if self.wgsl.contains(&format!("@group({group})")) {
                return Err(MaterialError::Format(format!(
                    "terrain stage {} declares @group({group}); a stage owns groups 1 and 2 only",
                    self.name
                )));
            }
        }
        if let Some(t) = &self.targets
            && !(1..=8).contains(&t.len())
        {
            return Err(MaterialError::Format(format!(
                "terrain stage {} names {} targets; it may name one to eight",
                self.name,
                t.len()
            )));
        }
        if !self.wgsl.contains("fn terrain_layer_texel(") {
            return Err(MaterialError::Format(format!(
                "terrain stage {} does not define terrain_layer_texel",
                self.name
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerrainStageId(pub u32);

/// What a caller binds to draw terrain with one material instance and one stage this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainDraw {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
    /// The `standard.terrain` fallback while the instance's own pipeline compiles.
    pub fallback: bool,
}

/// The text the RHI compiles for one terrain stage: `compiled.wgsl`, a line
/// `// terrain stage <name>`, then the stage's WGSL. Its hash names the pipeline's shader.
pub fn terrain_module(compiled: &CompiledGraph, stage: &TerrainStage) -> (String, ContentHash) {
    debug_assert_eq!(compiled.variant, ShaderVariant::Raster);
    let mut text = compiled.wgsl.clone();
    text.push_str(&format!("// terrain stage {}\n", stage.name));
    text.push_str(&stage.wgsl);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let hash = ContentHash::of(text.as_bytes());
    (text, hash)
}

/// `compiled` completed for `stage`: the module [`terrain_module`] gives, with the stage's
/// lines in the source map as `terrain_stage.<name>`, so an error in the stage names it and
/// its line.
pub(crate) fn stage_compiled(compiled: &CompiledGraph, stage: &TerrainStage) -> CompiledGraph {
    let (wgsl, hash) = terrain_module(compiled, stage);
    let mut out = compiled.clone();
    out.source_map.lines.push(LineOrigin::Generated);
    let name = format!("terrain_stage.{}", stage.name);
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

/// The CPU twin of [`crate::TERRAIN_TEMPLATE_WGSL`], term for term.
pub mod twin {
    /// The ground where no layer has any weight: linear colour and roughness.
    pub const UNPAINTED_COLOR: [f32; 3] = [0.35, 0.35, 0.35];
    pub const UNPAINTED_ROUGHNESS: f32 = 0.9;
    /// How much a layer's blend contrast steepens its weight: the exponent is one plus this
    /// times the contrast.
    pub const CONTRAST_POWER: f32 = 8.0;
    /// How much a layer's height counts in a blend: its share doubles this times the
    /// contrast times for a whole unit of height.
    pub const HEIGHT_POWER: f32 = 16.0;

    /// One layer's surface, or a blend of them. The normal is in tangent space.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Surface {
        pub base_color: [f32; 3],
        pub normal: [f32; 3],
        pub roughness: f32,
        pub metallic: f32,
        pub occlusion: f32,
        pub height: f32,
    }

    impl Surface {
        /// A flat, matt, non-metal surface of one colour at the middle height.
        pub fn flat(base_color: [f32; 3], roughness: f32) -> Surface {
            Surface {
                base_color,
                normal: [0.0, 0.0, 1.0],
                roughness,
                metallic: 0.0,
                occlusion: 1.0,
                height: 0.5,
            }
        }

        /// Unpainted ground.
        pub fn unpainted() -> Surface {
            Surface::flat(UNPAINTED_COLOR, UNPAINTED_ROUGHNESS)
        }

        /// `mat_terrain_layer`'s clamps on a material's answer.
        pub fn clamped(self) -> Surface {
            Surface {
                base_color: self.base_color.map(|c| c.clamp(0.0, 1.0)),
                normal: self.normal,
                roughness: self.roughness.clamp(0.0, 1.0),
                metallic: self.metallic.clamp(0.0, 1.0),
                occlusion: self.occlusion.clamp(0.0, 1.0),
                height: self.height.clamp(0.0, 1.0),
            }
        }
    }

    /// `mat_terrain_share`: a layer's share of a blend. Without contrast it is the weight;
    /// with contrast the weight is raised to a power and the height counts.
    pub fn share(weight: f32, contrast: f32, height: f32) -> f32 {
        if weight <= 0.0 {
            return 0.0;
        }
        weight.powf(1.0 + CONTRAST_POWER * contrast)
            * (HEIGHT_POWER * contrast * (height - 0.5)).exp2()
    }

    /// `mat_terrain_add` over `layers` (each a surface and its share) and
    /// `mat_terrain_finish`: their average by share, or unpainted ground when nothing has a
    /// share.
    pub fn blend(layers: impl IntoIterator<Item = (Surface, f32)>) -> Surface {
        let mut sum = Surface {
            base_color: [0.0; 3],
            normal: [0.0; 3],
            roughness: 0.0,
            metallic: 0.0,
            occlusion: 0.0,
            height: 0.0,
        };
        let mut total = 0.0f32;
        for (layer, share) in layers {
            for i in 0..3 {
                sum.base_color[i] += layer.base_color[i] * share;
                sum.normal[i] += layer.normal[i] * share;
            }
            sum.roughness += layer.roughness * share;
            sum.metallic += layer.metallic * share;
            sum.occlusion += layer.occlusion * share;
            sum.height += layer.height * share;
            total += share;
        }
        if total <= 0.0 {
            return Surface::unpainted();
        }
        let inv = 1.0 / total;
        Surface {
            base_color: sum.base_color.map(|c| c * inv),
            normal: sum.normal.map(|c| c * inv),
            roughness: sum.roughness * inv,
            metallic: sum.metallic * inv,
            occlusion: sum.occlusion * inv,
            height: sum.height * inv,
        }
    }

    /// `mat_terrain_normal`: a tangent-space normal on ground whose unit normal is `n`, in
    /// world space. The tangent is world +X laid on the ground; the bitangent is
    /// `cross(n, tangent)`.
    pub fn world_normal(n: [f32; 3], tangent_normal: [f32; 3]) -> [f32; 3] {
        let along = [1.0 - n[0] * n[0], -n[1] * n[0], -n[2] * n[0]];
        let len2 = dot(along, along);
        if len2 < 1e-12 {
            return n;
        }
        let t = along.map(|c| c / len2.sqrt());
        let b = [
            n[1] * t[2] - n[2] * t[1],
            n[2] * t[0] - n[0] * t[2],
            n[0] * t[1] - n[1] * t[0],
        ];
        let v: [f32; 3] = std::array::from_fn(|i| {
            t[i] * tangent_normal[0] + b[i] * tangent_normal[1] + n[i] * tangent_normal[2]
        });
        let v2 = dot(v, v);
        if v2 < 1e-12 {
            return n;
        }
        v.map(|c| c / v2.sqrt())
    }

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use super::*;
    use euc_rhi::BindGroupLayoutDesc;

    fn stage() -> TerrainStage {
        TerrainStage {
            name: "unit".into(),
            wgsl: "fn terrain_layer_texel(map: u32, layer: u32, uv: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>) -> vec4<f32> { return vec4<f32>(1.0); }".into(),
            vertex_entry: "vs_unit".into(),
            fragment_entry: "fs_unit".into(),
            layout: BindGroupLayoutDesc::new("unit.data", Vec::new()),
            layers_layout: BindGroupLayoutDesc::new("unit.layers", Vec::new()),
            topology: PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
            targets: None,
        }
    }

    #[test]
    fn a_stage_is_checked_before_anything_compiles() {
        assert!(stage().check().is_ok());
        type Change = fn(&mut TerrainStage);
        let cases: [(Change, &str); 7] = [
            (|s| s.targets = Some(Vec::new()), "one to eight"),
            (|s| s.name = "Bad Name".into(), "must match"),
            (|s| s.name = String::new(), "must match"),
            (|s| s.vertex_entry = String::new(), "needs a vertex"),
            (|s| s.fragment_entry = String::new(), "needs a vertex"),
            (
                |s| s.wgsl.push_str("\n@group(3) @binding(0) var x: sampler;"),
                "@group(3)",
            ),
            (|s| s.wgsl = "// nothing".into(), "terrain_layer_texel"),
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
    fn the_twin_constants_match_the_template() {
        let constant = |name: &str| -> f32 {
            let line = crate::TERRAIN_TEMPLATE_WGSL
                .lines()
                .find(|l| l.starts_with(&format!("const {name}: f32 = ")))
                .unwrap_or_else(|| panic!("{name}"));
            line.rsplit(' ')
                .next()
                .unwrap()
                .trim_end_matches(';')
                .parse()
                .unwrap()
        };
        assert_eq!(constant("TERRAIN_CONTRAST_POWER"), CONTRAST_POWER);
        assert_eq!(constant("TERRAIN_HEIGHT_POWER"), HEIGHT_POWER);
        assert_eq!(constant("TERRAIN_UNPAINTED_ROUGHNESS"), UNPAINTED_ROUGHNESS);
        assert!(crate::TERRAIN_TEMPLATE_WGSL
            .contains("const TERRAIN_UNPAINTED_COLOR: vec3<f32> = vec3<f32>(0.35, 0.35, 0.35);"));
        assert_eq!(UNPAINTED_COLOR, [0.35; 3]);
        for (map, index) in [
            (crate::TerrainMap::BaseColor, "TERRAIN_MAP_BASE_COLOR"),
            (crate::TerrainMap::Normal, "TERRAIN_MAP_NORMAL"),
            (crate::TerrainMap::Surface, "TERRAIN_MAP_SURFACE"),
        ] {
            assert!(crate::TERRAIN_TEMPLATE_WGSL
                .contains(&format!("const {index}: u32 = {}u;", map.index())));
        }
    }

    #[test]
    fn a_share_is_the_weight_until_contrast_brings_in_power_and_height() {
        // Without contrast the height does not count.
        for height in [0.0, 0.5, 1.0] {
            assert_eq!(share(0.25, 0.0, height), 0.25);
        }
        assert_eq!(share(0.0, 1.0, 1.0), 0.0);
        assert_eq!(share(-1.0, 0.5, 1.0), 0.0);
        // At the middle height contrast is the weight's power alone.
        assert_eq!(share(0.5, 1.0, 0.5), 0.5f32.powi(9));
        assert_eq!(share(1.0, 1.0, 0.5), 1.0);
        // A whole unit of height at full contrast is sixteen doublings.
        assert_eq!(share(1.0, 1.0, 1.0), 256.0);
        assert_eq!(share(1.0, 1.0, 0.0), 1.0 / 256.0);
        assert_eq!(share(1.0, 0.5, 1.0), 16.0);
        // More height is never less share.
        let mut last = 0.0;
        for step in 0..=10 {
            let s = share(0.5, 0.7, step as f32 / 10.0);
            assert!(s > last);
            last = s;
        }
    }

    #[test]
    fn a_blend_is_the_average_by_share_and_height_picks_the_winner() {
        let red = Surface::flat([1.0, 0.0, 0.0], 0.2);
        let blue = Surface {
            metallic: 1.0,
            occlusion: 0.5,
            ..Surface::flat([0.0, 0.0, 1.0], 1.0)
        };
        let mixed = blend([(red, 0.75), (blue, 0.25)]);
        assert_eq!(mixed.base_color, [0.75, 0.0, 0.25]);
        assert!((mixed.roughness - 0.4).abs() < 1e-6);
        assert_eq!(mixed.metallic, 0.25);
        assert_eq!(mixed.occlusion, 0.875);
        assert_eq!(mixed.normal, [0.0, 0.0, 1.0]);
        // Shares need not sum to one.
        let scaled = blend([(red, 0.3), (blue, 0.1)]);
        assert!((scaled.base_color[0] - 0.75).abs() < 1e-6);
        assert_eq!(blend([]), Surface::unpainted());
        assert_eq!(blend([(red, 0.0)]), Surface::unpainted());
        // Two layers at even weight with contrast: the one that stands higher takes the point.
        let stones = Surface { height: 0.9, ..red };
        let sand = Surface {
            height: 0.2,
            ..blue
        };
        let at = |a: Surface, b: Surface| {
            blend([
                (a, share(0.5, 1.0, a.height)),
                (b, share(0.5, 1.0, b.height)),
            ])
            .base_color
        };
        assert!(at(stones, sand)[0] > 0.99);
        assert!(at(Surface { height: 0.1, ..red }, sand)[2] > 0.7);
        // The clamps keep a material's answer in range.
        let wild = Surface {
            base_color: [2.0, -1.0, 0.5],
            normal: [0.0, 0.0, 1.0],
            roughness: 4.0,
            metallic: -2.0,
            occlusion: 9.0,
            height: -0.5,
        }
        .clamped();
        assert_eq!(wild.base_color, [1.0, 0.0, 0.5]);
        assert_eq!(
            (wild.roughness, wild.metallic, wild.occlusion, wild.height),
            (1.0, 0.0, 1.0, 0.0)
        );
    }

    #[test]
    fn the_tangent_frame_lies_east_and_north_on_the_ground() {
        let up = [0.0, 1.0, 0.0];
        assert_eq!(world_normal(up, [0.0, 0.0, 1.0]), up);
        // +x in the map leans east, +y leans to world -Z.
        assert_eq!(world_normal(up, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(world_normal(up, [0.0, 1.0, 0.0]), [0.0, 0.0, -1.0]);
        // A flat map on a slope is the slope's normal.
        let slope = [0.6f32, 0.8, 0.0];
        let n = world_normal(slope, [0.0, 0.0, 1.0]);
        for i in 0..3 {
            assert!((n[i] - slope[i]).abs() < 1e-6);
        }
        // A leaning map still gives a unit vector.
        let leaning = world_normal(slope, [0.3, -0.2, 0.9]);
        let len: f32 = leaning.iter().map(|c| c * c).sum();
        assert!((len - 1.0).abs() < 1e-5);
        // Ground facing straight along X has no east tangent: the normal stands.
        assert_eq!(
            world_normal([1.0, 0.0, 0.0], [0.5, 0.5, 0.7]),
            [1.0, 0.0, 0.0]
        );
        // A zero map leaves the ground's normal.
        assert_eq!(world_normal(up, [0.0; 3]), up);
    }
}
