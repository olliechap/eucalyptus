//! The terrain virtual texture composer (TERR-06).
//!
//! Terrain shading reads its blended layers from three runtime virtual textures
//! ([`TERRAIN_VT_NAMES`]): albedo with the blend's height in alpha, the tangent-space normal,
//! and occlusion, roughness and metallic. Each is a producer on the renderer's
//! `VirtualTextureFeature` (REND-44): the renderer decides which pages are wanted from the
//! G-buffer pass's feedback, and [`TerrainProducer`] draws each page it is handed with the same
//! `blend_ground` the per-pixel fragment calls.
//!
//! The textures cover a square of ground around the eye, [`VtArea`], [`VT_TEXELS`] a side at
//! `terrain.vt_texels_per_m`. They wrap: a texel holds the ground in the area whose position,
//! over the area's side, has the texel's coordinate as its fraction. As the eye moves, the
//! area moves by whole steps of an eighth of its side, and only the strips of ground that came
//! into it are composed again ([`VtArea::entering`]); nothing is remade. Ground outside the
//! area, and a band along its edge, blends per pixel as without the virtual textures.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_materials::{SharedRuntime, TerrainStage, TerrainStageId};
use euc_renderer::{InsertionPoint, MaterialId, PassKind, RenderGraph};
use euc_renderer_vt::{
    VirtualTextureDesc, VtAddress, VtCompose, VtComposeContext, VtPageFormat, VtPageProducer,
    VtPageRequest, VtRegion, VtWorldArea,
};
use euc_rhi::{
    BindGroupLayout, BindingResource, Buffer, BufferDesc, BufferUsage, LoadOp, PipelineStatus,
    PrimitiveTopology, StoreOp,
};

use crate::feature::{data_layout_desc, layers_layout_desc, vt_data_layout_desc};
use crate::shader::{TERRAIN_GEOMETRY_WGSL, TERRAIN_LAYERS_WGSL};
use crate::vt_shader::{TERRAIN_COMPOSE_WGSL, TERRAIN_VT_SURFACE_WGSL};

/// The three textures' names in the renderer's `VirtualTextures`: albedo and height, normal,
/// and occlusion, roughness and metallic.
pub const TERRAIN_VT_NAMES: [&str; 3] = [
    "terrain.vt.albedo_height",
    "terrain.vt.normal",
    "terrain.vt.orm",
];
/// Their page formats, in [`TERRAIN_VT_NAMES`]' order.
pub const TERRAIN_VT_FORMATS: [VtPageFormat; 3] = [
    VtPageFormat::Rgba8Srgb,
    VtPageFormat::Rgba8Unorm,
    VtPageFormat::Rgba8Unorm,
];
/// Texels a side of each texture at mip 0: 1,024 pages of 128.
pub const VT_TEXELS: u32 = 1 << 17;
/// The G-buffer stage that reads the textures, and the three compose stages, as the material
/// runtime names them.
pub const TERRAIN_VT_STAGE: &str = "cdlod_vt";
pub const TERRAIN_COMPOSE_STAGES: [&str; 3] = ["vt_albedo", "vt_normal", "vt_orm"];
/// The compose passes' name: their GPU time is the terrain budget's `terrain.vt_compose`.
pub const TERRAIN_VT_COMPOSE_PASS: &str = "terrain.vt_compose";
/// The area moves in steps of this fraction of its side.
const STEPS_PER_SIDE: f64 = 8.0;
/// What a sample reads before a texture's top mip is composed: unpainted ground.
const FALLBACKS: [[u8; 8]; 3] = [
    [160, 160, 160, 128, 0, 0, 0, 0],
    [128, 128, 255, 255, 0, 0, 0, 0],
    [255, 230, 0, 255, 0, 0, 0, 0],
];
const PAGE_RECORD_BYTES: u64 = 32;

/// What the composer has done since the feature was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainVtStats {
    /// Pages drawn that were not resident.
    pub composed: u64,
    /// Resident pages drawn again: their ground changed, or came into the area.
    pub recomposed: u64,
    /// Times the area moved.
    pub recentres: u64,
}

/// The square of ground the textures hold: `side_m` metres from `min` along x and z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VtArea {
    pub min: [f64; 2],
    pub side_m: f64,
}

impl VtArea {
    /// The side at `texels_per_m`.
    pub fn side_for(texels_per_m: u32) -> f64 {
        f64::from(VT_TEXELS) / f64::from(texels_per_m.max(1))
    }

    /// The area around `eye` (x, z): its corner on the grid of steps, so the eye is within a
    /// step of its centre.
    pub fn around(eye: [f64; 2], side_m: f64) -> VtArea {
        let step = side_m / STEPS_PER_SIDE;
        VtArea {
            min: eye.map(|e| ((e - 0.5 * side_m) / step).floor() * step),
            side_m,
        }
    }

    pub fn max(&self) -> [f64; 2] {
        [self.min[0] + self.side_m, self.min[1] + self.side_m]
    }

    /// The texture coordinate of a world position along one axis, wrapped into 0..1.
    pub fn texture_coord(&self, v: f64) -> f64 {
        (v / self.side_m).rem_euclid(1.0)
    }

    /// The world area the renderer is told of, for stamps: the area itself.
    pub fn world_area(&self) -> VtWorldArea {
        VtWorldArea::new(
            euc_math::WorldPos(euc_math::DVec3::new(self.min[0], 0.0, self.min[1])),
            [self.side_m, self.side_m],
        )
    }

    /// The texture regions that hold the ground of `min..max` inside the area: up to four,
    /// where the rectangle crosses the textures' wrap. Empty when it misses the area.
    pub fn regions(&self, min: [f64; 2], max: [f64; 2]) -> Vec<VtRegion> {
        let amax = self.max();
        let lo = [min[0].max(self.min[0]), min[1].max(self.min[1])];
        let hi = [max[0].min(amax[0]), max[1].min(amax[1])];
        let finite = lo.iter().chain(&hi).all(|v| v.is_finite());
        if !finite || lo[0] >= hi[0] || lo[1] >= hi[1] {
            return Vec::new();
        }
        let xs = self.spans(lo[0], hi[0]);
        let zs = self.spans(lo[1], hi[1]);
        let mut out = Vec::with_capacity(xs.len() * zs.len());
        for x in &xs {
            for z in &zs {
                out.push(VtRegion::new(
                    [x.0 as f32, z.0 as f32],
                    [x.1 as f32, z.1 as f32],
                ));
            }
        }
        out
    }

    /// The texture spans of the world interval `a..b`, at most a side long: one, or two where
    /// it crosses the wrap.
    fn spans(&self, a: f64, b: f64) -> Vec<(f64, f64)> {
        let u0 = self.texture_coord(a);
        let len = ((b - a) / self.side_m).min(1.0);
        if len >= 1.0 {
            return vec![(0.0, 1.0)];
        }
        if u0 + len <= 1.0 {
            vec![(u0, u0 + len)]
        } else {
            vec![(u0, 1.0), (0.0, u0 + len - 1.0)]
        }
    }

    /// The texture regions whose ground changed when the area moved from `old` to `self`: the
    /// strips that came into it. The whole texture when the sides differ or it moved a side or
    /// more.
    pub fn entering(&self, old: &VtArea) -> Vec<VtRegion> {
        if old.side_m != self.side_m
            || (0..2).any(|a| (self.min[a] - old.min[a]).abs() >= self.side_m)
        {
            return vec![VtRegion::WHOLE];
        }
        let (min, max) = (self.min, self.max());
        let (omin, omax) = (old.min, old.max());
        let mut out = Vec::new();
        // Along x: the strip past the old area, over the new area's whole z.
        if min[0] > omin[0] {
            out.extend(self.regions([omax[0], min[1]], max));
        } else if min[0] < omin[0] {
            out.extend(self.regions(min, [omin[0], max[1]]));
        }
        // Along z: the strip past the old area, over the x the old area shared.
        let x = [min[0].max(omin[0]), max[0].min(omax[0])];
        if min[1] > omin[1] {
            out.extend(self.regions([x[0], omax[1]], [x[1], max[1]]));
        } else if min[1] < omin[1] {
            out.extend(self.regions([x[0], min[1]], [x[1], omin[1]]));
        }
        out
    }
}

/// The three runtime textures' descriptions at `area`, each composing at most `pages` a frame.
pub(crate) fn texture_descs(area: &VtArea, pages: u32) -> [VirtualTextureDesc; 3] {
    std::array::from_fn(|k| {
        let mut desc = VirtualTextureDesc::new(VT_TEXELS, VT_TEXELS, TERRAIN_VT_FORMATS[k])
            .with_address(VtAddress::Wrap)
            .with_area(area.world_area())
            .with_compose_cap(pages);
        desc.fallback = FALLBACKS[k];
        desc
    })
}

/// The G-buffer stage that reads the virtual textures, then the three compose stages, for the
/// material runtime. A cook that has no device gives them to `PsoCook::add_terrain_stage`
/// beside [`crate::terrain_stage`], so their pipelines are in the payload.
pub fn terrain_vt_stages() -> [TerrainStage; 4] {
    let read = format!(
        "{TERRAIN_GEOMETRY_WGSL}{TERRAIN_LAYERS_WGSL}{}{}{TERRAIN_VT_SURFACE_WGSL}",
        euc_renderer_vt::VT_WGSL,
        euc_renderer_vt::VT_FEEDBACK_WGSL
    );
    let compose = format!("{TERRAIN_GEOMETRY_WGSL}{TERRAIN_LAYERS_WGSL}{TERRAIN_COMPOSE_WGSL}");
    let compose_stage = |k: usize, entry: &str| TerrainStage {
        name: TERRAIN_COMPOSE_STAGES[k].into(),
        wgsl: compose.clone(),
        vertex_entry: "vs_terrain_compose".into(),
        fragment_entry: entry.into(),
        layout: data_layout_desc(),
        layers_layout: layers_layout_desc(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
        targets: Some(vec![euc_renderer_vt::atlas_format(TERRAIN_VT_FORMATS[k])]),
    };
    [
        TerrainStage {
            name: TERRAIN_VT_STAGE.into(),
            wgsl: read,
            vertex_entry: "vs_terrain".into(),
            fragment_entry: "fs_terrain_vt".into(),
            layout: vt_data_layout_desc(),
            layers_layout: layers_layout_desc(),
            topology: PrimitiveTopology::TriangleList,
            vertex_buffers: Vec::new(),
            targets: None,
        },
        compose_stage(0, "fs_terrain_vt_albedo"),
        compose_stage(1, "fs_terrain_vt_normal"),
        compose_stage(2, "fs_terrain_vt_orm"),
    ]
}

/// What the compose passes bind: group 1 over the composer's buffers (its page records go in
/// at binding 1, the producer's own) and group 2 over the composer's layer table.
#[derive(Clone)]
pub(crate) struct ComposeBinds {
    pub layout: BindGroupLayout,
    pub layers_layout: BindGroupLayout,
    pub data: Vec<BindingResource>,
    pub layers: Vec<BindingResource>,
}

/// State the terrain feature and its three producers share.
#[derive(Default)]
pub(crate) struct ComposeShared {
    /// The producers draw only while this is the generation they were made in.
    pub generation: u64,
    pub binds: Option<ComposeBinds>,
    pub runtime: Option<SharedRuntime>,
    pub material: Option<MaterialId>,
    pub stages: Option<[TerrainStageId; 3]>,
    pub view_layout: Option<BindGroupLayout>,
    pub stats: TerrainVtStats,
    /// A page was drawn with `standard.terrain` while the material's own pipeline compiled,
    /// or with a pipeline not yet ready: every page is drawn again once it is.
    pub fallback_drawn: bool,
}

pub(crate) type SharedCompose = Arc<Mutex<ComposeShared>>;

pub(crate) fn lock(shared: &SharedCompose) -> MutexGuard<'_, ComposeShared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

/// One texture's producer: draws the pages it is handed, a scissored triangle each, into the
/// atlas through texture `k`'s compose stage.
pub(crate) struct TerrainProducer {
    pub k: usize,
    pub generation: u64,
    pub shared: SharedCompose,
    pages: Option<(Buffer, u64)>,
    bytes: Vec<u8>,
}

impl TerrainProducer {
    pub fn new(k: usize, generation: u64, shared: SharedCompose) -> Self {
        Self {
            k,
            generation,
            shared,
            pages: None,
            bytes: Vec::new(),
        }
    }

    /// The page record buffer, grown to hold `count` pages.
    fn page_buffer(&mut self, ctx: &VtComposeContext<'_>, count: usize) -> Option<Buffer> {
        let need = (count as u64).max(64) * PAGE_RECORD_BYTES;
        if let Some((buffer, size)) = self.pages {
            if size >= need {
                return Some(buffer);
            }
            ctx.device.destroy_buffer(buffer);
            self.pages = None;
        }
        let buffer = ctx
            .device
            .create_buffer(&BufferDesc::new(
                "terrain.vt_pages",
                need,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .inspect_err(|e| euc_rhi::report!("terrain: the virtual texture's pages: {e}"))
            .ok()?;
        self.pages = Some((buffer, need));
        Some(buffer)
    }
}

/// A page's two rows of the compose stage's `patches`.
pub(crate) fn page_record(p: &VtPageRequest) -> [i32; 8] {
    [
        p.atlas_origin[0] as i32,
        p.atlas_origin[1] as i32,
        p.texel_origin[0] as i32,
        p.texel_origin[1] as i32,
        p.mip_size[0] as i32,
        p.mip_size[1] as i32,
        i32::from(p.key.mip),
        0,
    ]
}

impl VtPageProducer for TerrainProducer {
    fn compose_pages(
        &mut self,
        pages: &[VtPageRequest],
        graph: &mut RenderGraph,
        ctx: &VtComposeContext<'_>,
    ) {
        let (binds, draw, view_layout) = {
            let mut shared = lock(&self.shared);
            if shared.generation != self.generation {
                return;
            }
            let missing = pages.iter().filter(|p| p.why == VtCompose::Missing).count() as u64;
            shared.stats.composed += missing;
            shared.stats.recomposed += pages.len() as u64 - missing;
            let (Some(binds), Some(stages), Some(runtime), Some(view_layout)) = (
                shared.binds.clone(),
                shared.stages,
                shared.runtime.clone(),
                shared.view_layout,
            ) else {
                return;
            };
            let material = shared.material;
            let draw = runtime
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .terrain_draw(material, stages[self.k]);
            let Some(draw) = draw else {
                return;
            };
            // Drawn with `standard.terrain`, or with a pipeline still compiling (which draws
            // nothing): every page is drawn again once the material's own is ready.
            if draw.fallback
                || ctx.device.pipeline_cache().status(draw.pipeline) != PipelineStatus::Ready
            {
                shared.fallback_drawn = true;
            }
            (binds, draw, view_layout)
        };
        let Some(buffer) = self.page_buffer(ctx, pages.len()) else {
            return;
        };
        self.bytes.clear();
        for p in pages {
            for v in page_record(p) {
                self.bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        if ctx.device.write_buffer(buffer, 0, &self.bytes).is_err() {
            return;
        }
        let slots: Vec<([u32; 2], u32)> = pages
            .iter()
            .map(|p| (p.atlas_origin, p.slot_texels))
            .collect();
        let mut data = binds.data;
        data[1] = BindingResource::buffer(buffer);
        let (layout, layers_layout, layers) = (binds.layout, binds.layers_layout, binds.layers);
        let (atlas, side) = (ctx.atlas, ctx.atlas_side);
        graph.add_pass(
            TERRAIN_VT_COMPOSE_PASS,
            InsertionPoint::PreDepth,
            PassKind::Raster,
            move |pass| {
                if let Some(atlas) = pass.texture(atlas) {
                    pass.color_target(0, atlas, LoadOp::Load, StoreOp::Store);
                }
                pass.side_effect();
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(draw.pipeline);
                    ctx.bind_sequential(
                        0,
                        "renderer.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.bind_sequential(1, "terrain.vt_data", layout, data);
                    ctx.bind_sequential(2, "terrain.vt_layers", layers_layout, layers);
                    ctx.encoder.set_bind_group(3, draw.bind_group);
                    ctx.encoder.set_viewport(0.0, 0.0, side as f32, side as f32);
                    for (i, (origin, s)) in slots.iter().enumerate() {
                        ctx.encoder.set_scissor(origin[0], origin[1], *s, *s);
                        ctx.encoder.draw(3, 1, 0, i as u32);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

/// The compose stage's `TerrainParams` (see [`crate::vt_shader::TERRAIN_COMPOSE_WGSL`]).
pub(crate) fn compose_params(
    area: &VtArea,
    corner: [f64; 2],
    cells: u32,
    spacing_m: f32,
    ground_wrap_m: f64,
    out: &mut [u8],
) {
    out.fill(0);
    let mut put = |at: usize, v: [u8; 4]| out[at..at + 4].copy_from_slice(&v);
    put(0, ((area.min[0] - corner[0]) as f32).to_le_bytes());
    put(8, ((area.min[1] - corner[1]) as f32).to_le_bytes());
    put(12, spacing_m.to_le_bytes());
    put(16, (area.side_m as f32).to_le_bytes());
    put(
        20,
        (area.min[0].rem_euclid(area.side_m) as f32).to_le_bytes(),
    );
    put(
        24,
        (area.min[1].rem_euclid(area.side_m) as f32).to_le_bytes(),
    );
    put(64, 1u32.to_le_bytes());
    put(68, cells.to_le_bytes());
    put(
        80,
        (corner[0].rem_euclid(ground_wrap_m) as f32).to_le_bytes(),
    );
    put(
        84,
        (corner[1].rem_euclid(ground_wrap_m) as f32).to_le_bytes(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: VtRegion, min: [f32; 2], max: [f32; 2]) -> bool {
        (0..2).all(|i| (a.min[i] - min[i]).abs() < 1e-6 && (a.max[i] - max[i]).abs() < 1e-6)
    }

    #[test]
    fn the_area_sits_on_its_steps_around_the_eye() {
        let side = VtArea::side_for(128);
        assert_eq!(side, 1024.0);
        for eye in [[0.0, 0.0], [130.0, -7.5], [-5000.3, 12_345.6]] {
            let a = VtArea::around(eye, side);
            for i in 0..2 {
                assert_eq!(a.min[i] % 128.0, 0.0, "on the step grid");
                let from_centre = eye[i] - (a.min[i] + 512.0);
                assert!((0.0..128.0).contains(&from_centre), "{eye:?}: {a:?}");
            }
        }
        // Within a step the area stays.
        let a = VtArea::around([10.0, 10.0], side);
        assert_eq!(VtArea::around([100.0, 120.0], side), a);
        assert_ne!(VtArea::around([140.0, 10.0], side), a);
    }

    #[test]
    fn a_ground_rectangle_finds_its_texture_regions_across_the_wrap() {
        let a = VtArea {
            min: [-512.0, 0.0],
            side_m: 1024.0,
        };
        // Inside, off the wrap: x 0..256 is u 0..0.25; z 512..768 is v 0.5..0.75.
        let r = a.regions([0.0, 512.0], [256.0, 768.0]);
        assert_eq!(r.len(), 1);
        assert!(close(r[0], [0.0, 0.5], [0.25, 0.75]), "{r:?}");
        // Across the wrap at x = 0 (u 0.875..1 and 0..0.125).
        let r = a.regions([-128.0, 0.0], [128.0, 64.0]);
        assert_eq!(r.len(), 2);
        assert!(close(r[0], [0.875, 0.0], [1.0, 0.0625]), "{r:?}");
        assert!(close(r[1], [0.0, 0.0], [0.125, 0.0625]), "{r:?}");
        // Clipped to the area, and nothing outside it.
        assert_eq!(a.regions([600.0, 0.0], [900.0, 10.0]).len(), 0);
        let r = a.regions([-2000.0, -2000.0], [-384.0, 128.0]);
        assert_eq!(r.len(), 1);
        assert!(close(r[0], [0.5, 0.0], [0.625, 0.125]), "{r:?}");
    }

    #[test]
    fn moving_a_step_recomposes_the_strip_that_came_in() {
        let side = 1024.0;
        let old = VtArea {
            min: [0.0, 0.0],
            side_m: side,
        };
        // A step along +x: x 1024..1152 came in, u 0..0.125, over all of v.
        let new = VtArea {
            min: [128.0, 0.0],
            side_m: side,
        };
        let r = new.entering(&old);
        assert_eq!(r.len(), 1);
        assert!(close(r[0], [0.0, 0.0], [0.125, 1.0]), "{r:?}");
        // A step back along -z as well: z -128..0, v 0.875..1, over the x both share.
        let new = VtArea {
            min: [128.0, -128.0],
            side_m: side,
        };
        let r = new.entering(&old);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(r.iter().any(|r| close(*r, [0.125, 0.875], [1.0, 1.0])));
        // A jump of a side or more: everything.
        let far = VtArea {
            min: [5000.0, 0.0],
            side_m: side,
        };
        assert_eq!(far.entering(&old), vec![VtRegion::WHOLE]);
        assert!(old.entering(&old).is_empty());
    }

    #[test]
    fn a_page_record_names_its_slot_texel_and_mip() {
        let layout = euc_renderer_vt::VtLayout::new(VT_TEXELS, VT_TEXELS, 128, 4).unwrap();
        let key = euc_renderer_vt::PageKey::new(euc_renderer_vt::VirtualTextureId(3), 2, 5, 7);
        let r = VtPageRequest::new(key, VtCompose::Missing, 9, &layout, 60);
        assert_eq!(
            page_record(&r),
            [
                9 * 136,
                0,
                5 * 128 - 4,
                7 * 128 - 4,
                (VT_TEXELS >> 2) as i32,
                (VT_TEXELS >> 2) as i32,
                2,
                0
            ]
        );
    }
}
