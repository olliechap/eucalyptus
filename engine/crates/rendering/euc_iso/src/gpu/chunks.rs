//! Baked chunks on the GPU (ISO-07e): ISO-06's chunk cache with each chunk's static scenery
//! drawn once by the GPU path into textures that stay on the device, composed each frame under
//! the dynamic primitives with the depth test, and the exploration mask applied as a dither.
//!
//! The rules are the CPU cache's ([`ChunkCache`]): which chunks are near the view, one raster
//! per chunk covering every pixel its primitives reach, least recently used chunks not near the
//! view evicted while over the byte budget, rasters composed in key order with the nearer
//! surface winning and the earlier chunk winning a tie.
//!
//! ISO-24 follows the CPU cache on most of its options: chunks baked into layered frames
//! (ISO-23) whose under and ground layers compose into a layered frame, the ground pass baked
//! with each chunk and its water repainted, and swaying draws baked apart and composed moved by
//! [`sway_offset`] at the flutter step. ISO-25 adds the rest: decals painted into the rasters
//! after the bake, and shadows of static scenery baked as a mark in every layer, which
//! [`GpuChunkCache::seed_light`] turns into a light target's shadow flags.

use std::collections::BTreeMap;

use euc_math::{Vec2, Vec3};
use euc_reflect::settings::SettingValue;
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, CompareFunction,
    DepthAttachment, DepthState, Device, Format, GraphicsPipelineDesc, PipelineDesc,
    PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary, ShaderStages, Texture,
    TextureDesc, TextureRegion, TextureUsage,
};
use euc_tilemap::ExploreMask;

use super::ground::GroundPaints;
use super::instances::instances_with;
use super::layered::{built, greater, layered_targets, Objects, OBJECT_FORMAT};
use super::layered::{Layered, UNANCHORED};
use super::marks::{DecalUpload, LayerKind, MarkPipes, SunCasters};
use super::{
    destroy_frame_on, globals, gpu_instances, invalid, DepthRange, IsoGpu, IsoGpuFrame,
    IsoGpuLayers, IsoGpuLight, IsoGpuReport, COLOR_FORMAT, DEPTH_FORMAT, GLOBALS_BYTES,
    INSTANCE_BYTES, SURFACE_FORMAT,
};
use super::{DRAWN, FLAGS_SHIFT, MARK};
use crate::bake::{decal_rect, sway_groups, BakeReport, ChunkCache, ChunkKey, Decal, SwayMotion};
use crate::frame::{screen_bounds, Draw, Gust, Paint, Rgba8, Texel};
use crate::ground::{grow_tufts, GroundPaint, GroundSample, Tufts};
use crate::passes::ShadowReceivers;
use crate::projection::IsoProjection;
use crate::shade::Sun;

/// The compose and mask shaders.
pub const CHUNKS_SHADER: &str = include_str!("chunks.wgsl");

/// Bytes a baked pixel holds on the device in a plain cache: colour, surface and depth.
pub const GPU_BAKED_TEXEL_BYTES: usize = 4 + 16 + 4;

/// Bytes a baked pixel holds on the device in a cache with `layers` (ISO-24): the plain
/// [`GPU_BAKED_TEXEL_BYTES`], then the object (4), the under layer's colour, surface, object and
/// depth (28) and the ground layer (16) when kept.
pub fn gpu_baked_texel_bytes(layers: Option<IsoGpuLayers>) -> usize {
    let Some(l) = layers else {
        return GPU_BAKED_TEXEL_BYTES;
    };
    GPU_BAKED_TEXEL_BYTES
        + 4
        + if l.under { 4 + 16 + 4 + 4 } else { 0 }
        + if l.ground { 16 } else { 0 }
}

type GroundFn<'g> = &'g mut dyn FnMut(GroundSample) -> Option<GroundPaint>;

/// One baked raster: a chunk's still scenery, or one sway's draws.
struct Raster {
    /// Its top-left corner, unshifted screen pixels.
    at: [i32; 2],
    frame: IsoGpuFrame,
    /// The depths its pixels span.
    lo: f32,
    hi: f32,
    /// Its own object numbering (layered only): the anchors by id less 1, and how many draws
    /// it numbered, whose unanchored ids are `UNANCHORED | i`.
    anchors: Vec<Vec2>,
    draws: u32,
}

impl Raster {
    fn bytes(&self, layers: Option<IsoGpuLayers>) -> usize {
        self.frame.width() as usize * self.frame.height() as usize * gpu_baked_texel_bytes(layers)
    }
}

struct GpuBaked {
    /// The still scenery and the ground; `None` for a chunk with nothing to draw.
    raster: Option<Raster>,
    /// One raster a group of swaying texels, in the order the CPU bakes them (ISO-09,
    /// ISO-36): the swaying draws' groups, then the tufts'.
    flutter: Vec<(SwayMotion, Raster)>,
    /// The chunk's ground paints, kept when some are animated so they can be repainted.
    ground: Option<GroundPaints>,
    used: u64,
}

impl GpuBaked {
    fn bytes(&self, layers: Option<IsoGpuLayers>) -> usize {
        self.raster.as_ref().map_or(0, |r| r.bytes(layers))
            + self
                .flutter
                .iter()
                .map(|(_, r)| r.bytes(layers))
                .sum::<usize>()
            + self.ground.as_ref().map_or(0, GroundPaints::kept_bytes)
    }

    fn destroy(self, device: &Device) {
        for r in self
            .raster
            .into_iter()
            .chain(self.flutter.into_iter().map(|(_, r)| r))
        {
            destroy_frame_on(device, r.frame);
        }
    }
}

/// The layered compose's pipelines (ISO-24), built the first time a layered frame is composed.
struct LayeredCompose {
    top: PipelineHandle,
    top_layout: BindGroupLayout,
    under: PipelineHandle,
    under_layout: BindGroupLayout,
    ground: PipelineHandle,
    ground_layout: BindGroupLayout,
}

impl LayeredCompose {
    fn new(device: &Device) -> Result<Self, RhiError> {
        use BindingType as B;
        let both = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let layout = |label: &str, entries: &[(ShaderStages, BindingType)]| {
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(
                label,
                entries
                    .iter()
                    .enumerate()
                    .map(|(i, (stages, ty))| BindGroupLayoutEntry::new(i as u32, *stages, *ty))
                    .collect(),
            ))
        };
        let f = ShaderStages::FRAGMENT;
        let parts = [
            (both, B::UniformBuffer),
            (both, B::UniformBuffer),
            (f, B::TEXTURE_2D_UNFILTERED),
            (f, B::TEXTURE_2D_UINT),
            (f, B::TEXTURE_2D_UINT),
            (f, B::STORAGE_READ),
        ];
        let top_layout = layout("iso.gpu.compose.layered", &parts)?;
        let mut with_top = parts.to_vec();
        with_top.push((f, B::TEXTURE_2D_UINT));
        let under_layout = layout("iso.gpu.compose.under", &with_top)?;
        let ground_layout = layout(
            "iso.gpu.compose.ground",
            &[
                (both, B::UniformBuffer),
                (both, B::UniformBuffer),
                (f, B::TEXTURE_2D_UINT),
            ],
        )?;
        let library = ShaderLibrary::new();
        let pipe = |label: &str, fs: &str, layout, targets, depth| {
            let mut desc =
                GraphicsPipelineDesc::new(label, library.stage(CHUNKS_SHADER, "part_vs"));
            desc.fragment = Some(library.stage(CHUNKS_SHADER, fs));
            desc.color_targets = targets;
            desc.depth = depth;
            desc.layouts = vec![layout];
            built(device, desc, &library)
        };
        Ok(Self {
            top: pipe(
                "iso.gpu.compose.layered",
                "compose_layered_fs",
                top_layout,
                layered_targets(),
                Some(greater()),
            )?,
            top_layout,
            under: pipe(
                "iso.gpu.compose.under",
                "compose_under_fs",
                under_layout,
                layered_targets(),
                Some(greater()),
            )?,
            under_layout,
            ground: pipe(
                "iso.gpu.compose.ground",
                "compose_ground_fs",
                ground_layout,
                vec![ColorTarget::new(SURFACE_FORMAT)],
                None,
            )?,
            ground_layout,
        })
    }
}

/// A raster that lands in the frame being composed.
struct Part<'a> {
    /// Its corner in the frame's pixels, its width and height.
    rect: [f32; 4],
    raster: &'a Raster,
    /// Whether it is a chunk's still raster, whose under and ground layers compose too.
    still: bool,
    /// The frame's pixels it may write, x, y, width and height: a run of rows for a swaying
    /// raster that bends (ISO-36), the whole frame otherwise.
    scissor: [u32; 4],
}

/// Cached chunk rasters on the GPU. Like [`ChunkCache`], they are drawn at the cache's
/// projection with a zero origin, so they stay valid while the camera scrolls by whole pixels.
///
/// Off by default, as on the CPU: layered rasters ([`GpuChunkCache::with_layers`]), baked ground
/// ([`GpuChunkCache::update_with_ground`]) and swaying draws ([`Draw::with_sway`]) (ISO-24).
/// Decals ([`GpuChunkCache::add_decal`]) and baked shadows
/// ([`GpuChunkCache::with_baked_shadows`]) as on the CPU (ISO-25).
pub struct GpuChunkCache {
    device: Device,
    /// The chunk layout, the flutter step, the baked shadows' sun and reach, the kept decals,
    /// and the CPU cache's rules for which chunks are near the view.
    layout: ChunkCache,
    projection: IsoProjection,
    budget_bytes: usize,
    baked: BTreeMap<ChunkKey, GpuBaked>,
    frame: u64,
    layers: Option<IsoGpuLayers>,
    ground_height: f32,
    compose: PipelineHandle,
    compose_layout: BindGroupLayout,
    mask: PipelineHandle,
    mask_layout: BindGroupLayout,
    layered: Option<LayeredCompose>,
    /// The mark, decal and seed passes (ISO-25), built the first time one is needed.
    marks: Option<MarkPipes>,
}

impl Drop for GpuChunkCache {
    fn drop(&mut self) {
        for (_, b) in std::mem::take(&mut self.baked) {
            b.destroy(&self.device);
        }
    }
}

impl GpuChunkCache {
    /// A cache for `projection` (its origin is ignored) with chunks of `chunk_size` metres,
    /// scenery up to `max_height` tall and a device budget in bytes.
    pub fn new(
        gpu: &IsoGpu,
        projection: IsoProjection,
        chunk_size: f32,
        max_height: f32,
        budget_bytes: usize,
    ) -> Result<Self, RhiError> {
        let device = gpu.device();
        let compose_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "iso.gpu.compose",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    BindingType::UniformBuffer,
                ),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    BindingType::UniformBuffer,
                ),
                BindGroupLayoutEntry::new(
                    2,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
                BindGroupLayoutEntry::new(3, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
            ],
        ))?;
        let mask_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "iso.gpu.mask",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    BindingType::UniformBuffer,
                ),
                BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::UniformBuffer),
                BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
                BindGroupLayoutEntry::new(3, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
            ],
        ))?;
        let library = ShaderLibrary::new();
        let cache = device.pipeline_cache();
        let build = |label: &str, vs: &str, fs: &str, layout, targets, depth| {
            let mut desc = GraphicsPipelineDesc::new(label, library.stage(CHUNKS_SHADER, vs));
            desc.fragment = Some(library.stage(CHUNKS_SHADER, fs));
            desc.color_targets = targets;
            desc.depth = depth;
            desc.layouts = vec![layout];
            let p = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
            if cache.status(p) == PipelineStatus::Failed {
                return Err(RhiError::Pipeline(
                    cache.error(p).unwrap_or_else(|| format!("{label} failed")),
                ));
            }
            Ok(p)
        };
        let compose = build(
            "iso.gpu.compose",
            "compose_vs",
            "compose_fs",
            compose_layout,
            vec![
                ColorTarget::new(COLOR_FORMAT),
                ColorTarget::new(SURFACE_FORMAT),
            ],
            Some(DepthState {
                format: DEPTH_FORMAT,
                write: true,
                compare: CompareFunction::Greater,
                bias: 0,
                bias_slope_scale: 0.0,
            }),
        )?;
        let mask = build(
            "iso.gpu.mask",
            "mask_vs",
            "mask_fs",
            mask_layout,
            vec![ColorTarget::new(COLOR_FORMAT)],
            None,
        )?;
        Ok(Self {
            device: device.clone(),
            layout: ChunkCache::new(projection, chunk_size, max_height, 0),
            projection: IsoProjection {
                origin: Vec2::ZERO,
                ..projection
            },
            budget_bytes,
            baked: BTreeMap::new(),
            frame: 0,
            layers: None,
            ground_height: 0.0,
            compose,
            compose_layout,
            mask,
            mask_layout,
            layered: None,
            marks: None,
        })
    }

    /// Bakes each chunk's shadows from `sun` with it (ISO-25), as
    /// [`ChunkCache::with_baked_shadows`] does: the chunk's own still and swaying draws and
    /// those of the chunks within [`GpuChunkCache::shadow_reach`] cast on the texels `receivers`
    /// names, as a mark in every layer, which composed frames carry through the layer passes.
    /// Each frame, [`GpuChunkCache::seed_light`] then
    /// [`IsoGpuPasses::shadows_with`](super::IsoGpuPasses::shadows_with) with
    /// [`ShadowPass::keep`](crate::ShadowPass::keep) over the moving casters. Drops what is
    /// baked.
    pub fn with_baked_shadows(mut self, sun: Sun, receivers: ShadowReceivers) -> Self {
        let layout = std::mem::replace(
            &mut self.layout,
            ChunkCache::new(self.projection, 1.0, 0.0, 0),
        );
        self.layout = layout.with_baked_shadows(sun, receivers);
        self.drop_baked();
        self
    }

    /// The sun and receivers the cache bakes shadows with, when it does.
    pub fn baked_shadows(&self) -> Option<(&Sun, &ShadowReceivers)> {
        self.layout.baked_shadows()
    }

    /// As [`ChunkCache::shadow_reach`]: how many chunks away a baked shadow may fall.
    pub fn shadow_reach(&self) -> u32 {
        self.layout.shadow_reach()
    }

    /// Frees one chunk's rasters, so the next update bakes it again; with baked shadows, the
    /// chunks within [`GpuChunkCache::shadow_reach`] too, as [`ChunkCache::invalidate`] does.
    pub fn invalidate(&mut self, gpu: &IsoGpu, key: ChunkKey) {
        let r = self.shadow_reach() as i32;
        for y in key.y - r..=key.y + r {
            for x in key.x - r..=key.x + r {
                if let Some(b) = self.baked.remove(&ChunkKey { x, y }) {
                    b.destroy(gpu.device());
                }
            }
        }
    }

    /// The decals kept, in the order they were added.
    pub fn decals(&self) -> &[Decal] {
        self.layout.decals()
    }

    /// Forgets the decals; baked rasters keep them until baked again, as on the CPU.
    pub fn clear_decals(&mut self) {
        self.layout.clear_decals();
    }

    /// The mark passes, built the first time they are needed.
    fn mark_pipes(&mut self) -> Result<&MarkPipes, RhiError> {
        if self.marks.is_none() {
            self.marks = Some(MarkPipes::new(&self.device)?);
        }
        self.marks
            .as_ref()
            .ok_or_else(|| invalid("the mark passes are missing"))
    }

    /// Paints `decal` into every baked chunk it reaches, in every layer of its still raster, as
    /// [`ChunkCache::add_decal`] does (ISO-25), and keeps it so a chunk baked later (or again)
    /// gets it too. A chunk's kept ground paints take it as well, so its animated pixels under
    /// the decal are no longer repainted. Returns the chunks painted: the texels would need a
    /// readback.
    pub fn add_decal(&mut self, gpu: &IsoGpu, decal: Decal) -> Result<u32, RhiError> {
        self.mark_pipes()?;
        let upload = DecalUpload::new(gpu.device(), &decal)?;
        let mut painted = 0;
        let mut result = Ok(());
        if let (Some(upload), Some(pipes)) = (upload.as_ref(), self.marks.as_ref()) {
            for b in self.baked.values_mut() {
                match paint_decal(pipes, &self.projection, b, &decal, upload) {
                    Ok(true) => painted += 1,
                    Ok(false) => {}
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
        }
        if let Some(u) = upload {
            u.destroy(gpu.device());
        }
        result?;
        self.layout.add_decal(decal);
        Ok(painted)
    }

    /// Writes the shadow flag of `light` from the baked marks `frame` carries (ISO-25): set on
    /// every drawn pixel whose texel is marked, cleared on every other, the occlusion kept. Call
    /// it after [`GpuChunkCache::compose`] and the layer passes, then add the moving casters with
    /// a keeping [`IsoGpuPasses::shadows_with`](super::IsoGpuPasses::shadows_with): the light
    /// then holds what [`IsoFrame::shadows_with`](crate::IsoFrame::shadows_with) leaves on a CPU
    /// composed frame.
    pub fn seed_light(
        &mut self,
        frame: &IsoGpuFrame,
        light: &mut IsoGpuLight,
    ) -> Result<(), RhiError> {
        if (frame.width(), frame.height()) != (light.width(), light.height()) {
            return Err(invalid("an iso light target must match its frame's size"));
        }
        let surface = frame.surface();
        let target = light.texture();
        self.mark_pipes()?.seed(surface, target);
        Ok(())
    }

    /// Bakes every chunk into a layered frame keeping `layers` (ISO-24, from ISO-23): its
    /// texels carry their objects, and its under and ground layers compose into a layered frame
    /// ([`IsoGpu::layered_frame`]), as [`ChunkCache::with_under_layer`] and
    /// [`ChunkCache::with_ground_layer`] do on the CPU. Only
    /// [`GpuChunkCache::update_with_ground`] fills the ground layer. Drops what is baked.
    pub fn with_layers(mut self, layers: IsoGpuLayers) -> Self {
        self.layers = Some(layers);
        self.drop_baked();
        self
    }

    /// The layers the cache bakes, when it bakes layered rasters.
    pub fn layers(&self) -> Option<IsoGpuLayers> {
        self.layers
    }

    /// Grows `tufts` from the baked ground, as [`ChunkCache::with_tufts`] does (ISO-36): the
    /// blades are grown on the CPU at bake and written into rasters of their own, one a phase
    /// and level, composed like swaying draws. Drops what is baked.
    pub fn with_tufts(mut self, tufts: Tufts) -> Self {
        self.layout.set_tufts(Some(tufts));
        self.drop_baked();
        self
    }

    /// The grass grown from baked ground, if any.
    pub fn tufts(&self) -> Option<&Tufts> {
        self.layout.tufts()
    }

    /// Starts each swaying draw's and tuft's phase from where it stands along `gust`, as
    /// [`ChunkCache::set_gust`] does (ISO-36). A different gust drops what is baked.
    pub fn set_gust(&mut self, gust: Option<Gust>) {
        if self.layout.gust() != gust {
            self.layout.set_gust(gust);
            self.drop_baked();
        }
    }

    /// The gust phases start from, if any.
    pub fn gust(&self) -> Option<Gust> {
        self.layout.gust()
    }

    /// The height of the ground [`GpuChunkCache::update_with_ground`] bakes, metres (0 unless
    /// set). Drops what is baked.
    pub fn with_ground_height(mut self, height: f32) -> Self {
        self.ground_height = if height.is_finite() { height } else { 0.0 };
        self.drop_baked();
        self
    }

    fn drop_baked(&mut self) {
        for (_, b) in std::mem::take(&mut self.baked) {
            b.destroy(&self.device);
        }
    }

    /// Bytes the kept rasters hold on the device, with the ground paints a chunk keeps on the
    /// CPU to repaint its animated ground.
    pub fn bytes(&self) -> usize {
        self.baked.values().map(|b| b.bytes(self.layers)).sum()
    }

    pub fn is_baked(&self, key: ChunkKey) -> bool {
        self.baked.contains_key(&key)
    }

    /// The chunks baked, in key order.
    pub fn keys(&self) -> impl Iterator<Item = ChunkKey> + '_ {
        self.baked.keys().copied()
    }

    /// As [`ChunkCache::chunks_near`].
    pub fn chunks_near(&self, proj: &IsoProjection, view: [u32; 2], margin: u32) -> Vec<ChunkKey> {
        self.layout.chunks_near(proj, view, margin)
    }

    /// Frees every raster.
    pub fn clear(&mut self, gpu: &IsoGpu) {
        for (_, b) in std::mem::take(&mut self.baked) {
            b.destroy(gpu.device());
        }
    }

    /// Applies [`crate::FLUTTER_FPS`] or [`crate::REDUCED_MOTION`], as
    /// [`ChunkCache::apply_setting`] does.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.layout.apply_setting(key, value)
    }

    /// How many times a second the sway steps.
    pub fn flutter_fps(&self) -> f32 {
        self.layout.flutter_fps()
    }

    /// The flutter step [`GpuChunkCache::compose`] moves swaying rasters by.
    pub fn flutter_step(&self) -> u32 {
        self.layout.flutter_step()
    }

    /// Sets the flutter step directly; 0 while reduced motion is on.
    pub fn set_flutter_step(&mut self, step: u32) {
        self.layout.set_flutter_step(step);
    }

    /// Holds swaying scenery still while `on`, as [`ChunkCache::set_reduced_motion`] does
    /// (ISO-28).
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.layout.set_reduced_motion(on);
    }

    /// Whether swaying scenery is held still.
    pub fn reduced_motion(&self) -> bool {
        self.layout.reduced_motion()
    }

    /// Sets the flutter step from the frame clock, as [`ChunkCache::set_flutter_time`] does.
    pub fn set_flutter_time(&mut self, time_s: f64) {
        self.layout.set_flutter_time(time_s);
    }

    /// Bakes the chunks near the view that are not baked yet with the GPU path, then frees the
    /// least recently used chunks not near the view while over the budget, as
    /// [`ChunkCache::update`] does.
    pub fn update<'s>(
        &mut self,
        gpu: &IsoGpu,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
    ) -> Result<BakeReport, RhiError> {
        self.update_inner(gpu, proj, view, margin, scenery, None)
    }

    /// [`GpuChunkCache::update`], with each new chunk's ground baked first (ISO-24), as
    /// [`ChunkCache::update_with_ground`] does: the plane at the cache's ground height over the
    /// chunk's square, coloured per pixel by `ground` ([`GroundPaints`]). A chunk with animated
    /// ground keeps its paints, so [`GpuChunkCache::repaint_animated`] can recolour it.
    pub fn update_with_ground<'s>(
        &mut self,
        gpu: &IsoGpu,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        mut ground: impl FnMut(GroundSample) -> Option<GroundPaint>,
    ) -> Result<BakeReport, RhiError> {
        self.update_inner(gpu, proj, view, margin, scenery, Some(&mut ground))
    }

    fn update_inner<'s>(
        &mut self,
        gpu: &IsoGpu,
        proj: &IsoProjection,
        view: [u32; 2],
        margin: u32,
        mut scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        mut ground: Option<GroundFn<'_>>,
    ) -> Result<BakeReport, RhiError> {
        self.frame += 1;
        let near = self.chunks_near(proj, view, margin);
        let mut report = BakeReport::default();
        let mut draws: Vec<Draw<'s>> = Vec::new();
        let mut casters: Vec<Draw<'s>> = Vec::new();
        let shadows = self.layout.baked_shadows().is_some();
        if (shadows || !self.layout.decals().is_empty())
            && near.iter().any(|k| !self.baked.contains_key(k))
        {
            self.mark_pipes()?;
        }
        for &key in &near {
            if let Some(b) = self.baked.get_mut(&key) {
                b.used = self.frame;
                continue;
            }
            draws.clear();
            scenery(key, &mut draws);
            casters.clear();
            if shadows {
                // As the CPU: the chunk's own draws, then those of the chunks within reach.
                casters.extend_from_slice(&draws);
                let r = self.shadow_reach() as i32;
                for y in key.y - r..=key.y + r {
                    for x in key.x - r..=key.x + r {
                        if (x, y) != (key.x, key.y) {
                            scenery(ChunkKey { x, y }, &mut casters);
                        }
                    }
                }
            }
            let baked = self.bake(
                gpu,
                key,
                &draws,
                &casters,
                ground.as_mut().map(|g| &mut **g as GroundFn<'_>),
            )?;
            self.baked.insert(key, baked);
            report.baked.push(key);
        }
        let mut total = self.bytes();
        if total > self.budget_bytes {
            let mut old: Vec<(u64, ChunkKey)> = self
                .baked
                .iter()
                .filter(|(k, _)| near.binary_search(k).is_err())
                .map(|(k, b)| (b.used, *k))
                .collect();
            old.sort();
            for (_, key) in old {
                if total <= self.budget_bytes {
                    break;
                }
                if let Some(b) = self.baked.remove(&key) {
                    total -= b.bytes(self.layers);
                    b.destroy(gpu.device());
                    report.evicted.push(key);
                }
            }
        }
        report.bytes = total;
        Ok(report)
    }

    /// A frame for a raster of `w` by `h`: layered when the cache is, with `layers` (a sway's
    /// raster keeps only its objects, as the CPU's swaying texels have no under layer).
    fn raster_frame(
        &self,
        gpu: &IsoGpu,
        w: u32,
        h: u32,
        layers: IsoGpuLayers,
    ) -> Result<IsoGpuFrame, RhiError> {
        match self.layers {
            Some(_) => gpu.layered_frame(w, h, layers),
            None => gpu.frame(w, h),
        }
    }

    fn bake(
        &self,
        gpu: &IsoGpu,
        key: ChunkKey,
        draws: &[Draw<'_>],
        casters: &[Draw<'_>],
        ground: Option<GroundFn<'_>>,
    ) -> Result<GpuBaked, RhiError> {
        let basis = self.projection.basis();
        let still: Vec<Draw<'_>> = draws.iter().filter(|d| d.sway.is_none()).copied().collect();
        // A raster covering every pixel the still primitives, and the chunk's ground, reach.
        let (mut lo, mut hi) = bounds(&basis, &still);
        if ground.is_some() {
            let s = self.layout.chunk_size();
            let base = Vec2::new(key.x as f32 * s, key.y as f32 * s);
            for c in [(0.0, 0.0), (s, 0.0), (0.0, s), (s, s)] {
                let p = basis.world_to_screen(Vec3::new(
                    base.x + c.0,
                    base.y + c.1,
                    self.ground_height,
                ));
                if p.x.is_finite() && p.y.is_finite() {
                    lo = [lo[0].min(p.x.floor() as i32), lo[1].min(p.y.floor() as i32)];
                    hi = [
                        hi[0].max(p.x.ceil() as i32 + 1),
                        hi[1].max(p.y.ceil() as i32 + 1),
                    ];
                }
            }
        }
        let mut baked = GpuBaked {
            raster: None,
            flutter: Vec::new(),
            ground: None,
            used: self.frame,
        };
        // The world-fixed pixels of the chunk's ground, which tufts grow from (ISO-36).
        let mut roots: Vec<[i32; 2]> = Vec::new();
        let tufts = self.layout.tufts().copied();
        let result = (|| {
            if lo[0] < hi[0] && lo[1] < hi[1] {
                let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
                let proj = at_corner(&self.projection, lo);
                let mut frame =
                    self.raster_frame(gpu, w, h, self.layers.unwrap_or(IsoGpuLayers::ANCHORS))?;
                let drawn = match ground {
                    Some(ground) => {
                        let layout = &self.layout;
                        let roots = &mut roots;
                        let paints = GroundPaints::new(&proj, w, h, self.ground_height, |g| {
                            let paint = (layout.chunk_of(g.world) == key)
                                .then(|| ground(g))
                                .flatten();
                            if tufts.is_some() && paint.is_some() {
                                roots.push(g.pixel);
                            }
                            paint
                        });
                        let r = gpu.draw_over_ground(&mut frame, &proj, &paints, &still);
                        if paints.animated() > 0 {
                            baked.ground = Some(paints);
                        }
                        r
                    }
                    None => gpu.draw(&mut frame, &proj, &still),
                };
                baked.raster = Some(raster(lo, frame, still.len()));
                drawn?;
            }
            // The swaying draws, one raster a group, in the CPU's order.
            for g in sway_groups(&basis, draws, self.layout.gust().as_ref()) {
                let group: Vec<Draw<'_>> = g.draws.iter().map(|&i| draws[i]).collect();
                let (lo, hi) = bounds(&basis, &group);
                if lo[0] >= hi[0] || lo[1] >= hi[1] {
                    continue;
                }
                let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
                let mut frame = self.raster_frame(gpu, w, h, IsoGpuLayers::ANCHORS)?;
                let drawn = gpu.draw(&mut frame, &at_corner(&self.projection, lo), &group);
                baked
                    .flutter
                    .push((g.motion, raster(lo, frame, group.len())));
                drawn?;
            }
            // The tufts, one raster a group, written from the texels the CPU grows (ISO-36).
            if let Some(tufts) = &tufts {
                let gust = self.layout.gust();
                let groups = grow_tufts(
                    tufts,
                    gust.as_ref(),
                    &self.projection,
                    self.ground_height,
                    &mut roots,
                );
                for g in groups {
                    if let Some(r) = written_raster(gpu, self.layers.is_some(), &g.texels)? {
                        baked.flutter.push((g.motion, r));
                    }
                }
            }
            // The marks (ISO-25): baked shadows on every layer, then the kept decals in order,
            // as the CPU's bake marks then paints.
            if let Some(pipes) = self.marks.as_ref() {
                if let Some((sun, receivers)) = self.layout.baked_shadows() {
                    let view =
                        SunCasters::draw(gpu, sun, self.projection.pixels_per_metre, casters)?;
                    let marked =
                        mark_baked(pipes, &self.projection, &baked, view.as_ref(), receivers);
                    if let Some(v) = view {
                        v.destroy(gpu);
                    }
                    marked?;
                }
                for decal in self.layout.decals() {
                    let Some(upload) = DecalUpload::new(gpu.device(), decal)? else {
                        continue;
                    };
                    let painted = paint_decal(pipes, &self.projection, &mut baked, decal, &upload);
                    upload.destroy(gpu.device());
                    painted?;
                }
            }
            Ok::<_, RhiError>(())
        })();
        match result {
            Ok(()) => Ok(baked),
            Err(e) => {
                baked.destroy(gpu.device());
                Err(e)
            }
        }
    }

    /// Asks `color` again for the animated ground of every baked chunk that shows in a `view`
    /// of canvas pixels drawn with `proj`, and writes it into the chunk's rasters in every layer
    /// (ISO-24), so the next [`GpuChunkCache::compose`] carries it: as
    /// [`IsoFrame::repaint_animated`](crate::IsoFrame::repaint_animated) does after
    /// [`ChunkCache::compose`] on the CPU, since only the ground pass makes animated texels.
    /// Returns the pixels that took a new paint.
    pub fn repaint_animated(
        &mut self,
        gpu: &IsoGpu,
        proj: &IsoProjection,
        view: [u32; 2],
        mut color: impl FnMut(GroundSample) -> Option<Paint>,
    ) -> Result<u32, RhiError> {
        let origin = floored(proj);
        let mut count = 0;
        for b in self.baked.values_mut() {
            let (Some(r), Some(paints)) = (b.raster.as_mut(), b.ground.as_mut()) else {
                continue;
            };
            let rect = rect_in(r, origin, 0, 0);
            if !lands(rect, view) {
                continue;
            }
            count += paints.repaint(&mut color);
            gpu.repaint_animated(&mut r.frame, paints)?;
        }
        Ok(count)
    }

    /// Clears `frame`, copies every baked chunk into it with the depth test in key order, then
    /// draws `dynamic` over it, for a frame drawn with `proj` (the cache's projection with a
    /// whole-pixel origin). The result is what a full redraw of the baked chunks' scenery (in
    /// key order) and then `dynamic` gives, and what [`ChunkCache::compose`] then
    /// [`IsoFrame::draw`](crate::IsoFrame::draw) give on the CPU.
    ///
    /// Swaying rasters land after their chunk's, moved sideways by [`sway_offset`](crate::sway_offset) at the
    /// flutter step. A layered frame ([`IsoGpu::layered_frame`]) needs a cache with layers
    /// ([`GpuChunkCache::with_layers`]) and gets every layer it keeps (ISO-24).
    pub fn compose(
        &mut self,
        gpu: &IsoGpu,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        dynamic: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        if frame.layers().is_some() {
            if self.layers.is_none() {
                return Err(invalid(
                    "a layered frame is composed from a GpuChunkCache with layers",
                ));
            }
            return self.compose_layered(gpu, frame, proj, dynamic);
        }
        let basis = proj.basis();
        let built = gpu_instances(&basis, dynamic, frame.width(), frame.height());
        let view = [frame.width(), frame.height()];
        let (parts, mut lo, mut hi) = self.parts(proj, view);
        let dynamic_range = DepthRange::of(&built.instances);
        if !built.instances.is_empty() {
            lo = lo.min(dynamic_range.lo + 1.0);
            hi = hi.max(dynamic_range.lo + 1.0 / dynamic_range.scale - 1.0);
        }
        let range = DepthRange::new(lo, hi);
        let device = gpu.device();
        let uniform = device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.compose.globals",
                GLOBALS_BYTES as u64,
                BufferUsage::UNIFORM,
            ),
            &globals(&basis, frame.width(), frame.height(), range),
        )?;
        let mut rects = Vec::with_capacity(parts.len());
        for p in &parts {
            let bytes: Vec<u8> = p.rect.iter().flat_map(|v| v.to_le_bytes()).collect();
            match device.create_buffer_init(
                &BufferDesc::new("iso.gpu.compose.rect", 16, BufferUsage::UNIFORM),
                &bytes,
            ) {
                Ok(b) => rects.push(b),
                Err(e) => {
                    device.destroy_buffer(uniform);
                    rects.into_iter().for_each(|r| device.destroy_buffer(r));
                    return Err(e);
                }
            }
        }
        device.submit_with("iso.gpu.compose", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.compose".into(),
                color: vec![
                    ColorAttachment::clear(frame.color(), [0.0; 4]),
                    ColorAttachment::clear(frame.surface(), [0.0; 4]),
                ],
                depth: Some(DepthAttachment::clear(frame.depth(), 0.0)),
                timestamps: None,
            });
            enc.set_pipeline(self.compose);
            for (p, rect) in parts.iter().zip(&rects) {
                let [x, y, w, h] = p.scissor;
                enc.set_scissor(x, y, w, h);
                enc.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "iso.gpu.compose",
                        self.compose_layout,
                        vec![
                            BindingResource::Buffer {
                                buffer: uniform,
                                offset: 0,
                                size: None,
                            },
                            BindingResource::Buffer {
                                buffer: *rect,
                                offset: 0,
                                size: None,
                            },
                            BindingResource::Texture(p.raster.frame.color()),
                            BindingResource::Texture(p.raster.frame.surface()),
                        ],
                    ),
                );
                enc.draw(6, 1, 0, 0);
            }
            enc.end_render_pass();
        });
        device.destroy_buffer(uniform);
        for r in rects {
            device.destroy_buffer(r);
        }
        drop(parts);
        self.touch();
        gpu.record(frame, &basis, &built, range, false)
    }

    /// Marks every chunk used in this frame.
    fn touch(&mut self) {
        for b in self.baked.values_mut() {
            b.used = self.frame;
        }
    }

    /// The rasters that land in a `view` drawn with `proj`, in compose order (each chunk's
    /// still raster, then its swaying ones moved by the flutter step), and the depths they
    /// span (infinities the wrong way round for none).
    fn parts(&self, proj: &IsoProjection, view: [u32; 2]) -> (Vec<Part<'_>>, f32, f32) {
        let origin = floored(proj);
        let step = self.layout.sway_step();
        let mut parts = Vec::new();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        let whole = [0, 0, view[0], view[1]];
        for b in self.baked.values() {
            let mut placed: Vec<(&Raster, [i32; 2], bool, [u32; 4])> = Vec::new();
            if let Some(r) = &b.raster {
                placed.push((r, [0, 0], true, whole));
            }
            for (motion, raster) in &b.flutter {
                // Each run of rows lands moved by its own offset (ISO-36).
                for (run, offset) in motion.offsets(step) {
                    let y0 = run.rows[0].saturating_add(origin[1]).max(0);
                    let y1 = run.rows[1].saturating_add(origin[1]).min(view[1] as i32);
                    if y0 < y1 {
                        let scissor = [0, y0 as u32, view[0], (y1 - y0) as u32];
                        placed.push((raster, offset, false, scissor));
                    }
                }
            }
            for (raster, [dx, dy], still, scissor) in placed {
                let rect = rect_in(raster, origin, dx, dy);
                if !lands(rect, view) || scissor[2] == 0 {
                    continue;
                }
                lo = lo.min(raster.lo);
                hi = hi.max(raster.hi);
                parts.push(Part {
                    rect: rect.map(|v| v as f32),
                    raster,
                    still,
                    scissor,
                });
            }
        }
        (parts, lo, hi)
    }

    /// [`GpuChunkCache::compose`] into a layered frame (ISO-24).
    fn compose_layered(
        &mut self,
        gpu: &IsoGpu,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        dynamic: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        if self.layered.is_none() {
            self.layered = Some(LayeredCompose::new(&self.device)?);
        }
        let pipes = gpu.layered_pipes()?;
        let basis = proj.basis();
        let (w, h) = (frame.width(), frame.height());
        let (parts, mut lo, mut hi) = self.parts(proj, [w, h]);
        let Some(compose) = self.layered.as_ref() else {
            return Err(invalid("the layered compose's pipelines are missing"));
        };
        // The frame's objects: every raster's, then the dynamic draws'.
        let mut objects = Objects::default();
        let mut table: Vec<u32> = Vec::new();
        let mut maps = Vec::with_capacity(parts.len());
        for p in &parts {
            let first = table.len() as u32;
            for a in &p.raster.anchors {
                table.push(objects.anchor(*a));
            }
            let base = objects.reserve(p.raster.draws as usize)?;
            maps.push([first, base, p.raster.anchors.len() as u32, 0]);
        }
        let ids = objects.number(dynamic)?;
        let built = instances_with(&basis, dynamic, w, h, &|i| ids[i]);
        let (dlo, dhi) = DepthRange::span(&built.instances);
        lo = lo.min(dlo);
        hi = hi.max(dhi);
        let range = DepthRange::new(lo, hi);
        let report = IsoGpuReport {
            instances: built.instances.len(),
            skipped_sprites: built.skipped_sprites,
        };
        let device = gpu.device();
        let mut buffers: Vec<Buffer> = Vec::new();
        let made = (|| {
            let uniform = device.create_buffer_init(
                &BufferDesc::new(
                    "iso.gpu.compose.globals",
                    GLOBALS_BYTES as u64,
                    BufferUsage::UNIFORM,
                ),
                &globals(&basis, w, h, range),
            )?;
            buffers.push(uniform);
            let mut words = table.clone();
            if words.is_empty() {
                words.push(0);
            }
            let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
            let table = device.create_buffer_init(
                &BufferDesc::new(
                    "iso.gpu.compose.table",
                    bytes.len() as u64,
                    BufferUsage::STORAGE,
                ),
                &bytes,
            )?;
            buffers.push(table);
            let mut uniforms = Vec::with_capacity(parts.len());
            for (p, map) in parts.iter().zip(&maps) {
                let mut bytes: Vec<u8> = p.rect.iter().flat_map(|v| v.to_le_bytes()).collect();
                bytes.extend(map.iter().flat_map(|v| v.to_le_bytes()));
                let u = device.create_buffer_init(
                    &BufferDesc::new("iso.gpu.compose.part", 32, BufferUsage::UNIFORM),
                    &bytes,
                )?;
                buffers.push(u);
                uniforms.push(u);
            }
            let mut instance_bytes = Vec::with_capacity(built.instances.len() * INSTANCE_BYTES);
            for i in &built.instances {
                i.write_bytes(&mut instance_bytes);
            }
            let vertices = if instance_bytes.is_empty() {
                None
            } else {
                let v = device.create_buffer_init(
                    &BufferDesc::new(
                        "iso.gpu.instances",
                        instance_bytes.len() as u64,
                        BufferUsage::VERTEX,
                    ),
                    &instance_bytes,
                )?;
                buffers.push(v);
                Some(v)
            };
            let atlas = gpu.atlas_texture(&built.atlas)?;
            Ok::<_, RhiError>((uniform, table, uniforms, vertices, atlas))
        })();
        let (uniform, table_buffer, uniforms, vertices, atlas) = match made {
            Ok(v) => v,
            Err(e) => {
                buffers.into_iter().for_each(|b| device.destroy_buffer(b));
                return Err(e);
            }
        };
        let Some(layered) = frame.layered.as_deref_mut() else {
            buffers.into_iter().for_each(|b| device.destroy_buffer(b));
            return Err(invalid("compose_layered needs a layered frame"));
        };
        layered.anchors = objects.anchors;
        let object = layered.object;
        let under = layered
            .under
            .as_ref()
            .map(|u| (u.color, u.surface, u.object, u.depth));
        let ground = layered.ground;
        frame.range = Some(range);
        let (color, surface, depth) = (frame.color, frame.surface, frame.depth);
        let buffer = |b| BindingResource::Buffer {
            buffer: b,
            offset: 0,
            size: None,
        };
        // A raster's layers: its top, then its under layer when it is a chunk's still raster.
        let layers_of = |p: &Part<'_>| -> Vec<(Texture, Texture, Texture)> {
            let f = &p.raster.frame;
            let mut out = Vec::new();
            if let Some(l) = f.layered.as_deref() {
                out.push((f.color, f.surface, l.object));
                if let (true, Some(u)) = (p.still, l.under.as_ref()) {
                    out.push((u.color, u.surface, u.object));
                }
            }
            out
        };
        let group =
            |layout, part_uniform, (c, s, o): (Texture, Texture, Texture), top: Option<Texture>| {
                let mut res = vec![
                    buffer(uniform),
                    buffer(part_uniform),
                    BindingResource::Texture(c),
                    BindingResource::Texture(s),
                    BindingResource::Texture(o),
                    buffer(table_buffer),
                ];
                res.extend(top.map(BindingResource::Texture));
                BindGroupDesc::sequential("iso.gpu.compose.layered", layout, res)
            };
        let count = built.instances.len() as u32;
        device.submit_with("iso.gpu.compose.layered", |enc| {
            // The top: every raster's layers in order, then the dynamic draws.
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.compose.layered".into(),
                color: vec![
                    ColorAttachment::clear(color, [0.0; 4]),
                    ColorAttachment::clear(surface, [0.0; 4]),
                    ColorAttachment::clear(object, [0.0; 4]),
                ],
                depth: Some(DepthAttachment::clear(depth, 0.0)),
                timestamps: None,
            });
            enc.set_pipeline(compose.top);
            for (p, u) in parts.iter().zip(&uniforms) {
                let [x, y, sw, sh] = p.scissor;
                enc.set_scissor(x, y, sw, sh);
                for l in layers_of(p) {
                    enc.bind_transient(0, &group(compose.top_layout, *u, l, None));
                    enc.draw(6, 1, 0, 0);
                }
            }
            enc.set_scissor(0, 0, w, h);
            if let Some(v) = vertices {
                enc.set_pipeline(pipes.top);
                enc.bind_transient(
                    0,
                    &BindGroupDesc::sequential(
                        "iso.gpu.layered",
                        gpu.layout,
                        vec![buffer(uniform), BindingResource::Texture(atlas)],
                    ),
                );
                enc.set_vertex_buffer(0, v, 0);
                enc.draw(6, count, 0, 0);
            }
            enc.end_render_pass();
            // The under layer: the same again, but the top's own object at each pixel.
            if let Some((uc, us, uo, ud)) = under {
                enc.begin_render_pass(&RenderPassDesc {
                    label: "iso.gpu.compose.under".into(),
                    color: vec![
                        ColorAttachment::clear(uc, [0.0; 4]),
                        ColorAttachment::clear(us, [0.0; 4]),
                        ColorAttachment::clear(uo, [0.0; 4]),
                    ],
                    depth: Some(DepthAttachment::clear(ud, 0.0)),
                    timestamps: None,
                });
                enc.set_pipeline(compose.under);
                for (p, u) in parts.iter().zip(&uniforms) {
                    let [x, y, sw, sh] = p.scissor;
                    enc.set_scissor(x, y, sw, sh);
                    for l in layers_of(p) {
                        enc.bind_transient(0, &group(compose.under_layout, *u, l, Some(object)));
                        enc.draw(6, 1, 0, 0);
                    }
                }
                enc.set_scissor(0, 0, w, h);
                if let Some(v) = vertices {
                    enc.set_pipeline(pipes.under);
                    enc.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "iso.gpu.layered",
                            pipes.under_layout,
                            vec![
                                buffer(uniform),
                                BindingResource::Texture(atlas),
                                BindingResource::Texture(object),
                            ],
                        ),
                    );
                    enc.set_vertex_buffer(0, v, 0);
                    enc.draw(6, count, 0, 0);
                }
                enc.end_render_pass();
            }
            // The ground layer: each chunk's own, the earlier chunk last so it wins an edge.
            if let Some(g) = ground {
                enc.begin_render_pass(&RenderPassDesc {
                    label: "iso.gpu.compose.ground".into(),
                    color: vec![ColorAttachment::clear(g, [0.0; 4])],
                    depth: None,
                    timestamps: None,
                });
                enc.set_pipeline(compose.ground);
                for (p, u) in parts.iter().zip(&uniforms).rev() {
                    let Some(src) = p
                        .raster
                        .frame
                        .layered
                        .as_deref()
                        .and_then(|l| l.ground)
                        .filter(|_| p.still)
                    else {
                        continue;
                    };
                    enc.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "iso.gpu.compose.ground",
                            compose.ground_layout,
                            vec![buffer(uniform), buffer(*u), BindingResource::Texture(src)],
                        ),
                    );
                    enc.draw(6, 1, 0, 0);
                }
                enc.end_render_pass();
            }
        });
        buffers.into_iter().for_each(|b| device.destroy_buffer(b));
        drop(parts);
        self.touch();
        Ok(report)
    }

    /// Hides the pixels of `frame` whose ground point `mask` has not seen, dithered by the
    /// seen value with the world-fixed Bayer matrix, as [`crate::draw_explore_mask`] does on
    /// the CPU. Call after shading.
    pub fn draw_explore_mask(
        &self,
        gpu: &IsoGpu,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        mask: &ExploreMask,
        fog: Rgba8,
    ) -> Result<(), RhiError> {
        let device = gpu.device();
        let basis = proj.basis();
        // The cells under the view, for scenery from below the ground to above its tallest.
        let (w, h) = (frame.width() as f32, frame.height() as f32);
        let (mut lo, mut hi) = (Vec2::new(f32::MAX, f32::MAX), Vec2::new(f32::MIN, f32::MIN));
        for c in [
            Vec2::new(0.0, 0.0),
            Vec2::new(w, 0.0),
            Vec2::new(0.0, h),
            Vec2::new(w, h),
        ] {
            for z in [-1.0, self.layout_height() + 1.0] {
                let g = basis.screen_to_plane(c, z);
                lo = lo.min(g);
                hi = hi.max(g);
            }
        }
        let (c0, c1) = (mask.cell_at(lo), mask.cell_at(hi));
        let (cw, ch) = ((c1.0 - c0.0 + 1) as u32, (c1.1 - c0.1 + 1) as u32);
        if cw == 0 || ch == 0 || cw > 8192 || ch > 8192 {
            return Err(invalid(
                "the exploration mask's cells under the view are too many",
            ));
        }
        let mut values = Vec::with_capacity(cw as usize * ch as usize * 4);
        for y in 0..ch as i32 {
            for x in 0..cw as i32 {
                let v = u32::from(mask.value((c0.0 + x, c0.1 + y)));
                values.extend_from_slice(&v.to_le_bytes());
            }
        }
        let cells = device.create_texture(&TextureDesc::d2(
            "iso.gpu.mask.cells",
            cw,
            ch,
            Format::R32Uint,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(cells, &TextureRegion::full(cw, ch), &values, None)?;
        let uniform = device.create_buffer_init(
            &BufferDesc::new(
                "iso.gpu.mask.globals",
                GLOBALS_BYTES as u64,
                BufferUsage::UNIFORM,
            ),
            &globals(
                &basis,
                frame.width(),
                frame.height(),
                DepthRange::new(0.0, 0.0),
            ),
        )?;
        let origin = [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32];
        let mut params = Vec::with_capacity(32);
        for v in [c0.0, c0.1, origin[0], origin[1]] {
            params.extend_from_slice(&v.to_le_bytes());
        }
        params.extend_from_slice(&mask.cell_size().to_le_bytes());
        params.extend_from_slice(&u32::from_le_bytes(fog).to_le_bytes());
        params.extend_from_slice(&cw.to_le_bytes());
        params.extend_from_slice(&ch.to_le_bytes());
        let params = device.create_buffer_init(
            &BufferDesc::new("iso.gpu.mask.params", 32, BufferUsage::UNIFORM),
            &params,
        )?;
        device.submit_with("iso.gpu.mask", |enc| {
            enc.begin_render_pass(&RenderPassDesc {
                label: "iso.gpu.mask".into(),
                color: vec![ColorAttachment::load(frame.color())],
                depth: None,
                timestamps: None,
            });
            enc.set_pipeline(self.mask);
            enc.bind_transient(
                0,
                &BindGroupDesc::sequential(
                    "iso.gpu.mask",
                    self.mask_layout,
                    vec![
                        BindingResource::Buffer {
                            buffer: uniform,
                            offset: 0,
                            size: None,
                        },
                        BindingResource::Buffer {
                            buffer: params,
                            offset: 0,
                            size: None,
                        },
                        BindingResource::Texture(frame.surface()),
                        BindingResource::Texture(cells),
                    ],
                ),
            );
            enc.draw(3, 1, 0, 0);
            enc.end_render_pass();
        });
        device.destroy_buffer(uniform);
        device.destroy_buffer(params);
        device.destroy_texture(cells);
        Ok(())
    }

    fn layout_height(&self) -> f32 {
        self.layout.max_height()
    }
}

/// Marks the shadows `view` holds on every layer of a chunk's rasters (ISO-25): its still
/// raster's top, under and ground layers and each sway's raster, at rest as the CPU marks its
/// swaying texels.
fn mark_baked(
    pipes: &MarkPipes,
    cache: &IsoProjection,
    baked: &GpuBaked,
    view: Option<&SunCasters>,
    receivers: &ShadowReceivers,
) -> Result<(), RhiError> {
    let rasters = baked
        .raster
        .iter()
        .map(|r| (r, true))
        .chain(baked.flutter.iter().map(|(_, r)| (r, false)));
    for (r, still) in rasters {
        let (w, h) = (r.frame.width(), r.frame.height());
        let proj = at_corner(cache, r.at);
        let mut layers = vec![(r.frame.surface(), LayerKind::Surface)];
        if let (true, Some(l)) = (still, r.frame.layered.as_deref()) {
            layers.extend(l.under.as_ref().map(|u| (u.surface, LayerKind::Surface)));
            layers.extend(l.ground.map(|g| (g, LayerKind::Ground)));
        }
        for (target, kind) in layers {
            pipes.mark(target, kind, w, h, &proj, view, receivers)?;
        }
    }
    Ok(())
}

/// Paints `decal` into a chunk's still raster, every layer, and its kept ground paints
/// (ISO-25). True when the decal's rectangle reaches the raster.
fn paint_decal(
    pipes: &MarkPipes,
    cache: &IsoProjection,
    baked: &mut GpuBaked,
    decal: &Decal,
    upload: &DecalUpload,
) -> Result<bool, RhiError> {
    let Some(r) = baked.raster.as_ref() else {
        return Ok(false);
    };
    let (w, h) = (r.frame.width(), r.frame.height());
    let basis = cache.basis();
    let Some(rect) = decal_rect(&basis, decal, r.at, w, h) else {
        return Ok(false);
    };
    let proj = at_corner(cache, r.at);
    let mut layers = vec![(Some(r.frame.color()), r.frame.surface(), LayerKind::Surface)];
    if let Some(l) = r.frame.layered.as_deref() {
        layers.extend(
            l.under
                .as_ref()
                .map(|u| (Some(u.color), u.surface, LayerKind::Surface)),
        );
        layers.extend(l.ground.map(|g| (None, g, LayerKind::Ground)));
    }
    for (color, target, kind) in layers {
        pipes.decal(color, target, kind, w, h, &proj, rect, upload)?;
    }
    let at = r.at;
    if let Some(paints) = baked.ground.as_mut() {
        paints.paint_decal(&basis, at, rect, decal);
        if paints.animated() == 0 {
            baked.ground = None;
        }
    }
    Ok(true)
}

/// A raster holding `texels` (unshifted screen pixels, one texel a pixel) written from the CPU
/// (ISO-36), cropped to them; layered with an object a texel (each unanchored, its own
/// object, as the CPU's unanchored texels are) when `layered`. `None` for no texels.
fn written_raster(
    gpu: &IsoGpu,
    layered: bool,
    texels: &[([i32; 2], Texel)],
) -> Result<Option<Raster>, RhiError> {
    let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
    let (mut dlo, mut dhi) = (f32::INFINITY, f32::NEG_INFINITY);
    for ([x, y], t) in texels {
        lo = [lo[0].min(*x), lo[1].min(*y)];
        hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
        dlo = dlo.min(t.depth);
        dhi = dhi.max(t.depth);
    }
    if lo[0] >= hi[0] || lo[1] >= hi[1] {
        return Ok(None);
    }
    let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
    let n = w as usize * h as usize;
    let mut color = vec![0u8; n * 4];
    let mut surface = vec![0u32; n * 4];
    let mut object = vec![0u32; n];
    for (k, ([x, y], t)) in texels.iter().enumerate() {
        let i = (y - lo[1]) as usize * w as usize + (x - lo[0]) as usize;
        color[i * 4..i * 4 + 4].copy_from_slice(&t.color);
        let [nx, ny, nz] = t.normal.map(|v| v as u8 as u32);
        surface[i * 4..i * 4 + 4].copy_from_slice(&[
            t.depth.to_bits(),
            nx | (ny << 8) | (nz << 16),
            u32::from(t.paint),
            DRAWN | (u32::from(t.flags) << FLAGS_SHIFT) | if t.shadowed { MARK } else { 0 },
        ]);
        object[i] = UNANCHORED | k as u32;
    }
    let device = gpu.device();
    let usage = TextureUsage::COLOR_TARGET
        | TextureUsage::SAMPLED
        | TextureUsage::COPY_SRC
        | TextureUsage::COPY_DST;
    let mut made: Vec<Texture> = Vec::new();
    let result = (|| {
        let mut target = |label: &str, format, bytes: &[u8]| {
            let t = device.create_texture(&TextureDesc::d2(label, w, h, format, usage))?;
            made.push(t);
            device.write_texture(t, &TextureRegion::full(w, h), bytes, None)?;
            Ok::<_, RhiError>(t)
        };
        let words = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let color = target("iso.gpu.color", COLOR_FORMAT, &color)?;
        let surface = target("iso.gpu.surface", SURFACE_FORMAT, &words(&surface))?;
        let object = if layered {
            Some(target("iso.gpu.object", OBJECT_FORMAT, &words(&object))?)
        } else {
            None
        };
        // Never drawn into: compose reads the depth from the surface.
        let depth = device.create_texture(&TextureDesc::d2(
            "iso.gpu.depth",
            w,
            h,
            DEPTH_FORMAT,
            TextureUsage::DEPTH_STENCIL,
        ))?;
        made.push(depth);
        Ok::<_, RhiError>((color, surface, object, depth))
    })();
    let (color, surface, object, depth) = match result {
        Ok(t) => t,
        Err(e) => {
            made.into_iter().for_each(|t| device.destroy_texture(t));
            return Err(e);
        }
    };
    let frame = IsoGpuFrame {
        width: w,
        height: h,
        color,
        surface,
        depth,
        range: None,
        layered: object.map(|object| {
            Box::new(Layered {
                layers: IsoGpuLayers::ANCHORS,
                object,
                under: None,
                ground: None,
                copies: None,
                anchors: Vec::new(),
            })
        }),
        scratch: None,
    };
    Ok(Some(Raster {
        at: lo,
        frame,
        lo: dlo,
        hi: dhi,
        anchors: Vec::new(),
        draws: u32::try_from(texels.len()).unwrap_or(u32::MAX),
    }))
}

/// The bounds of `draws`' pixels at `basis`: the low corner and one past the high corner.
fn bounds(basis: &crate::projection::IsoBasis, draws: &[Draw<'_>]) -> ([i32; 2], [i32; 2]) {
    let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
    for d in draws {
        if let Some([x0, y0, x1, y1]) = screen_bounds(basis, &d.prim) {
            lo = [lo[0].min(x0), lo[1].min(y0)];
            hi = [hi[0].max(x1), hi[1].max(y1)];
        }
    }
    (lo, hi)
}

/// `cache` with its origin moved so canvas pixel (0, 0) is unshifted screen pixel `corner`.
fn at_corner(cache: &IsoProjection, corner: [i32; 2]) -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(-corner[0] as f32, -corner[1] as f32),
        ..*cache
    }
}

/// A raster drawn at `corner` into `frame` from `draws` draws, with the depths its frame's
/// depth range spans.
fn raster(corner: [i32; 2], frame: IsoGpuFrame, draws: usize) -> Raster {
    let (lo, hi) = match frame.depth_range() {
        // The depths drawn lie within the range less its margin.
        Some(r) => (r.lo + 1.0, r.lo + 1.0 / r.scale - 1.0),
        None => (f32::INFINITY, f32::NEG_INFINITY),
    };
    let anchors = frame
        .layered
        .as_deref()
        .map(|l| l.anchors.clone())
        .unwrap_or_default();
    Raster {
        at: corner,
        frame,
        lo,
        hi,
        anchors,
        draws: u32::try_from(draws).unwrap_or(u32::MAX),
    }
}

fn floored(proj: &IsoProjection) -> [i32; 2] {
    [proj.origin.x.floor() as i32, proj.origin.y.floor() as i32]
}

/// A raster's corner in the pixels of a frame whose floored origin is `origin`, moved `dx`
/// sideways and `dy` down, and its width and height.
fn rect_in(r: &Raster, origin: [i32; 2], dx: i32, dy: i32) -> [i32; 4] {
    [
        r.at[0] + origin[0] + dx,
        r.at[1] + origin[1] + dy,
        r.frame.width() as i32,
        r.frame.height() as i32,
    ]
}

/// Whether a rectangle reaches into a `view`.
fn lands(rect: [i32; 4], view: [u32; 2]) -> bool {
    let [x, y, w, h] = rect;
    x < view[0] as i32 && y < view[1] as i32 && x + w > 0 && y + h > 0
}
