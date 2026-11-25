//! Baked chunks on the GPU (ISO-07e): ISO-06's chunk cache with each chunk's static scenery
//! drawn once by the GPU path into textures that stay on the device, composed each frame under
//! the dynamic primitives with the depth test, and the exploration mask applied as a dither.
//!
//! The rules are the CPU cache's ([`ChunkCache`]): which chunks are near the view, one raster
//! per chunk covering every pixel its primitives reach, least recently used chunks not near the
//! view evicted while over the byte budget, rasters composed in key order with the nearer
//! surface winning and the earlier chunk winning a tie.

use std::collections::BTreeMap;

use euc_math::Vec2;
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BufferDesc, BufferUsage, ColorAttachment, ColorTarget, CompareFunction,
    DepthAttachment, DepthState, Format, GraphicsPipelineDesc, PipelineDesc, PipelineHandle,
    PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary, ShaderStages, TextureDesc,
    TextureRegion, TextureUsage,
};
use euc_tilemap::ExploreMask;

use super::{
    globals, gpu_instances, invalid, DepthRange, IsoGpu, IsoGpuFrame, IsoGpuReport, COLOR_FORMAT,
    DEPTH_FORMAT, GLOBALS_BYTES, SURFACE_FORMAT,
};
use crate::bake::{BakeReport, ChunkCache, ChunkKey};
use crate::frame::{screen_bounds, Draw, Rgba8};
use crate::projection::IsoProjection;

/// The compose and mask shaders.
pub const CHUNKS_SHADER: &str = include_str!("chunks.wgsl");

/// Bytes a baked pixel holds on the device: colour, surface and depth.
pub const GPU_BAKED_TEXEL_BYTES: usize = 4 + 16 + 4;

struct GpuBaked {
    /// The raster's top-left corner, unshifted screen pixels; `None` for a chunk with nothing
    /// to draw.
    raster: Option<([i32; 2], IsoGpuFrame)>,
    /// The depths its pixels span.
    lo: f32,
    hi: f32,
    used: u64,
}

impl GpuBaked {
    fn bytes(&self) -> usize {
        self.raster.as_ref().map_or(0, |(_, f)| {
            f.width() as usize * f.height() as usize * GPU_BAKED_TEXEL_BYTES
        })
    }
}

/// Cached chunk rasters on the GPU. Like [`ChunkCache`], they are drawn at the cache's
/// projection with a zero origin, so they stay valid while the camera scrolls by whole pixels.
pub struct GpuChunkCache {
    /// The chunk layout and the CPU cache's rules for which chunks are near the view.
    layout: ChunkCache,
    projection: IsoProjection,
    budget_bytes: usize,
    baked: BTreeMap<ChunkKey, GpuBaked>,
    frame: u64,
    compose: PipelineHandle,
    compose_layout: BindGroupLayout,
    mask: PipelineHandle,
    mask_layout: BindGroupLayout,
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
            if cache.status(p) != PipelineStatus::Ready {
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
            layout: ChunkCache::new(projection, chunk_size, max_height, 0),
            projection: IsoProjection {
                origin: Vec2::ZERO,
                ..projection
            },
            budget_bytes,
            baked: BTreeMap::new(),
            frame: 0,
            compose,
            compose_layout,
            mask,
            mask_layout,
        })
    }

    /// Device bytes the kept rasters hold.
    pub fn bytes(&self) -> usize {
        self.baked.values().map(GpuBaked::bytes).sum()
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
            if let Some((_, f)) = b.raster {
                gpu.destroy_frame(f);
            }
        }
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
        mut scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
    ) -> Result<BakeReport, RhiError> {
        self.frame += 1;
        let near = self.chunks_near(proj, view, margin);
        let mut report = BakeReport::default();
        let mut draws: Vec<Draw<'s>> = Vec::new();
        for &key in &near {
            if let Some(b) = self.baked.get_mut(&key) {
                b.used = self.frame;
                continue;
            }
            draws.clear();
            scenery(key, &mut draws);
            let baked = self.bake(gpu, &draws)?;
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
                    total -= b.bytes();
                    if let Some((_, f)) = b.raster {
                        gpu.destroy_frame(f);
                    }
                    report.evicted.push(key);
                }
            }
        }
        report.bytes = total;
        Ok(report)
    }

    fn bake(&self, gpu: &IsoGpu, draws: &[Draw<'_>]) -> Result<GpuBaked, RhiError> {
        let basis = self.projection.basis();
        let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
        for d in draws {
            if let Some([x0, y0, x1, y1]) = screen_bounds(&basis, &d.prim) {
                lo = [lo[0].min(x0), lo[1].min(y0)];
                hi = [hi[0].max(x1), hi[1].max(y1)];
            }
        }
        if lo[0] >= hi[0] || lo[1] >= hi[1] {
            return Ok(GpuBaked {
                raster: None,
                lo: 0.0,
                hi: 0.0,
                used: self.frame,
            });
        }
        let (w, h) = ((hi[0] - lo[0]) as u32, (hi[1] - lo[1]) as u32);
        let proj = IsoProjection {
            origin: Vec2::new(-lo[0] as f32, -lo[1] as f32),
            ..self.projection
        };
        let basis = proj.basis();
        let built = gpu_instances(&basis, draws, w, h);
        let range = DepthRange::of(&built.instances);
        let mut frame = gpu.frame(w, h)?;
        gpu.record(&mut frame, &basis, &built, range, true)?;
        // The depths drawn lie within the instances' range less its margin.
        Ok(GpuBaked {
            raster: Some((lo, frame)),
            lo: range.lo + 1.0,
            hi: range.lo + 1.0 / range.scale - 1.0,
            used: self.frame,
        })
    }

    /// Clears `frame`, copies every baked chunk into it with the depth test in key order, then
    /// draws `dynamic` over it, for a frame drawn with `proj` (the cache's projection with a
    /// whole-pixel origin). The result is what a full redraw of the baked chunks' scenery (in
    /// key order) and then `dynamic` gives.
    pub fn compose(
        &mut self,
        gpu: &IsoGpu,
        frame: &mut IsoGpuFrame,
        proj: &IsoProjection,
        dynamic: &[Draw<'_>],
    ) -> Result<IsoGpuReport, RhiError> {
        if frame.layers().is_some() {
            return Err(invalid(
                "GpuChunkCache composes plain frames; layered compose is ISO-24",
            ));
        }
        let basis = proj.basis();
        let built = gpu_instances(&basis, dynamic, frame.width(), frame.height());
        let (ox, oy) = (proj.origin.x.floor() as i32, proj.origin.y.floor() as i32);
        let (fw, fh) = (frame.width() as i32, frame.height() as i32);
        // The chunks that land in the frame, with their corners in its pixels.
        let mut parts = Vec::new();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for b in self.baked.values_mut() {
            b.used = self.frame;
            let Some((at, raster)) = &b.raster else {
                continue;
            };
            let (bx, by) = (at[0] + ox, at[1] + oy);
            if bx >= fw
                || by >= fh
                || bx + raster.width() as i32 <= 0
                || by + raster.height() as i32 <= 0
            {
                continue;
            }
            lo = lo.min(b.lo);
            hi = hi.max(b.hi);
            parts.push((
                [
                    bx as f32,
                    by as f32,
                    raster.width() as f32,
                    raster.height() as f32,
                ],
                raster.color(),
                raster.surface(),
            ));
        }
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
        for (rect, _, _) in &parts {
            let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
            rects.push(device.create_buffer_init(
                &BufferDesc::new("iso.gpu.compose.rect", 16, BufferUsage::UNIFORM),
                &bytes,
            )?);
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
            for ((_, color, surface), rect) in parts.iter().zip(&rects) {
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
                            BindingResource::Texture(*color),
                            BindingResource::Texture(*surface),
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
        gpu.record(frame, &basis, &built, range, false)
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
