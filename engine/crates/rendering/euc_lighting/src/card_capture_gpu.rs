//! Card capture through the material graph on the GPU (LGT-43).
//!
//! A resident card whose mesh has a GPU source ([`GiMeshGpu`]) is captured by drawing the mesh
//! with each part's card-capture pipeline (the material system's `ShaderVariant::CardCapture`,
//! published as [`CardCaptureDraw`]s) into scratch targets looking along the card's axis
//! ([`euc_renderer::card_capture`]), then `lighting.surface_cache_capture` box-filters the
//! scratch down to the card's resident size, turns the base colour, roughness and metallic into
//! the card's albedo ([`card_albedo`]) and writes the atlas's albedo, normal and depth, and
//! emissive at the card's rectangle. It runs when a card becomes resident or moves level, and
//! when one of its materials' parameters change (the draw's revision), at most
//! `r.gi.surface_cache_captures` cards a frame. A card whose materials are not all published
//! yet keeps its CPU capture ([`GiMeshDesc::captures`]).
//!
//! [`GiMeshGpu`]: crate::surface_cache::GiMeshGpu
//! [`GiMeshDesc::captures`]: crate::surface_cache::GiMeshDesc::captures
//! [`card_albedo`]: crate::surface_cache::card_albedo

use std::collections::{BTreeMap, BTreeSet};

use euc_renderer::card_capture::{
    card_capture_layout_desc, CardCaptureUniform, CARD_CAPTURE_DEPTH, CARD_CAPTURE_FORMATS,
    CARD_CAPTURE_UNIFORM_BYTES,
};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::Recorder;
use euc_renderer::{CardCaptureDraw, MaterialId, MeshPool, RenderError};
use euc_rhi::{
    BindGroup, BindGroupLayout, BindGroupLayoutDesc, BindingResource, BindingType, Buffer,
    BufferUsage, ColorAttachment, ComputePassDesc, ComputePipelineDesc, DepthAttachment, Device,
    Format, IndexFormat, PassTimestamps, PipelineDesc, PipelineHandle, RenderPassDesc, SampleKind,
    ShaderLibrary, ShaderStages, StorageAccess, Texture, TextureDesc, TextureUsage, ViewDimension,
};

use crate::gpu::layout;
use crate::surface_cache::{FramePlan, SurfaceCache};
use crate::surface_cache_gpu::Grown;
use crate::LightingError;

/// The pass that captures cards through their materials and writes them into the atlas.
pub const SURFACE_CACHE_CAPTURE_PASS: &str = "lighting.surface_cache_capture";
/// The most a GPU capture supersamples a card's resident size: `2^2` a side, so cards at
/// levels 0 to 2 are captured at their cooked resolution, as the CPU capture is.
pub const CARD_CAPTURE_SUPERSAMPLE_LOG2: u32 = 2;
/// The largest side a card is captured at; a larger capture supersamples less.
pub const CARD_CAPTURE_MAX_SIDE: u32 = 1024;
/// Bytes between two cards' uniforms (the uniform-offset alignment).
const STRIDE: u64 = 256;

/// What a card's rectangle holds: its place, and the revisions of the draws it was captured
/// with (`None`: the CPU capture).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    at: [u32; 2],
    size: [u32; 2],
    level: u32,
    revisions: Option<Vec<u64>>,
}

/// One part of a mesh drawn into a capture.
#[derive(Clone, Copy, Debug)]
struct Part {
    pipeline: PipelineHandle,
    bind_group: BindGroup,
    first_index: u32,
    count: u32,
    base_vertex: i32,
}

#[derive(Clone, Debug)]
struct Job {
    parts: Vec<Part>,
    /// The capture's size (the scratch's used corner) and the shift down to `size`.
    capture: [u32; 2],
    shift: u32,
}

/// Counts of the capture's work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardCaptureStats {
    /// Cards captured on the GPU, in all.
    pub gpu_captures: u64,
    /// Cards given their CPU capture while a GPU source was waiting (its materials not
    /// published yet, or the frame's captures spent), in all.
    pub cpu_fallbacks: u64,
    /// Resident cards with a GPU source whose rectangle does not hold their current capture.
    pub pending: u32,
}

/// What the scene offers the capture this frame: the material system's draws and the meshes.
pub struct CaptureSources<'a> {
    pub draws: &'a [CardCaptureDraw],
    pub meshes: &'a MeshPool,
    /// `r.gi.surface_cache_captures`.
    pub limit: u32,
}

/// The GPU side of card capture: scratch targets, the resolve pipeline and what each card's
/// rectangle holds.
pub struct CardCaptureGpu {
    resolve: (PipelineHandle, BindGroupLayout),
    card_layout: BindGroupLayout,
    empty_layout: BindGroupLayout,
    scratch: Option<(u32, [Texture; 4], Texture)>,
    uniforms: Grown,
    params: Grown,
    held: BTreeMap<(u64, u8), Held>,
    stats: CardCaptureStats,
}

/// A frame's captures, copyable into a graph pass.
#[derive(Clone)]
pub(crate) struct CardCaptureDispatch {
    jobs: Vec<Job>,
    uniforms: Buffer,
    params: Buffer,
    scratch: [Texture; 4],
    depth: Texture,
    atlas: [Texture; 3],
    vertices: Buffer,
    indices: Buffer,
    resolve: (PipelineHandle, BindGroupLayout),
    card_layout: BindGroupLayout,
    empty_layout: BindGroupLayout,
}

impl CardCaptureDispatch {
    pub(crate) fn record(&self, rec: &mut impl Recorder, stamps: Option<PassTimestamps>) {
        let mut stamps = stamps;
        for (n, job) in self.jobs.iter().enumerate() {
            let offset = n as u64 * STRIDE;
            rec.encoder().begin_render_pass(&RenderPassDesc {
                label: SURFACE_CACHE_CAPTURE_PASS.into(),
                color: self
                    .scratch
                    .iter()
                    .map(|t| ColorAttachment::clear(*t, [0.0; 4]))
                    .collect(),
                depth: Some(DepthAttachment::clear(self.depth, 1.0)),
                timestamps: stamps.take(),
            });
            let [w, h] = job.capture;
            rec.encoder().set_viewport(0.0, 0.0, w as f32, h as f32);
            rec.encoder().set_scissor(0, 0, w, h);
            rec.encoder().set_vertex_buffer(0, self.vertices, 0);
            rec.encoder()
                .set_index_buffer(self.indices, 0, IndexFormat::U32);
            for part in &job.parts {
                rec.encoder().set_pipeline(part.pipeline);
                rec.bind_sequential(
                    0,
                    "lighting.surface_cache_capture.card",
                    self.card_layout,
                    [BindingResource::Buffer {
                        buffer: self.uniforms,
                        offset,
                        size: Some(CARD_CAPTURE_UNIFORM_BYTES),
                    }],
                );
                for group in [1, 2] {
                    rec.bind_sequential(
                        group,
                        "lighting.surface_cache_capture.empty",
                        self.empty_layout,
                        Vec::new(),
                    );
                }
                rec.encoder().set_bind_group(3, part.bind_group);
                rec.encoder()
                    .draw_indexed(part.count, 1, part.first_index, part.base_vertex, 0);
            }
            rec.encoder().end_render_pass();
            rec.encoder()
                .begin_compute_pass(&ComputePassDesc::new(SURFACE_CACHE_CAPTURE_PASS));
            rec.encoder().set_pipeline(self.resolve.0);
            let mut bindings = vec![BindingResource::Buffer {
                buffer: self.params,
                offset,
                size: Some(32),
            }];
            bindings.extend(self.scratch.iter().map(|t| BindingResource::Texture(*t)));
            bindings.extend(self.atlas.iter().map(|t| BindingResource::Texture(*t)));
            rec.bind_sequential(0, SURFACE_CACHE_CAPTURE_PASS, self.resolve.1, bindings);
            let size = [w >> job.shift, h >> job.shift];
            rec.encoder()
                .dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
            rec.encoder().end_compute_pass();
        }
    }
}

impl CardCaptureGpu {
    pub fn new(device: &Device, shaders: &ShaderLibrary) -> Result<Self, LightingError> {
        let err = |e: RenderError| LightingError::BadMeshCards(e.to_string());
        let c = ShaderStages::COMPUTE;
        let texture = |sample| BindingType::SampledTexture {
            sample,
            dimension: ViewDimension::D2,
            multisampled: false,
        };
        let float = texture(SampleKind::Float { filterable: false });
        let storage = |format| BindingType::StorageTexture {
            format,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2,
        };
        let resolve_layout = layout(
            device,
            SURFACE_CACHE_CAPTURE_PASS,
            &[
                (c, BindingType::UniformBuffer),
                (c, float),
                (c, float),
                (c, float),
                (c, float),
                (c, storage(Format::Rgba8Unorm)),
                (c, storage(Format::Rgba16Float)),
                (c, storage(Format::Rgba16Float)),
            ],
        )
        .map_err(err)?;
        let source = format!("{}{RESOLVE_WGSL}", card_albedo_wgsl());
        let resolve = create_pipeline(
            device,
            shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: SURFACE_CACHE_CAPTURE_PASS.into(),
                shader: shaders.stage(&source, "surface_cache_capture"),
                layouts: vec![resolve_layout],
                push_constant_bytes: 0,
            }),
        )
        .map_err(err)?;
        let card_layout = device.create_bind_group_layout(&card_capture_layout_desc())?;
        let empty_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "lighting.surface_cache_capture.empty",
            Vec::new(),
        ))?;
        Ok(Self {
            resolve: (resolve, resolve_layout),
            card_layout,
            empty_layout,
            scratch: None,
            uniforms: Grown::default(),
            params: Grown::default(),
            held: BTreeMap::new(),
            stats: CardCaptureStats::default(),
        })
    }

    pub fn stats(&self) -> CardCaptureStats {
        self.stats
    }

    /// GPU bytes of the scratch targets and buffers.
    pub fn gpu_bytes(&self) -> u64 {
        let scratch = self.scratch.as_ref().map_or(0, |(side, _, _)| {
            u64::from(*side) * u64::from(*side) * (4 + 8 + 8 + 4 + 4)
        });
        scratch + self.uniforms.bytes() + self.params.bytes()
    }

    /// Forgets what every rectangle holds: the atlas was made again.
    pub fn reset(&mut self) {
        self.held.clear();
    }

    /// Decides this frame's captures: the card indices to upload from their CPU captures (the
    /// plan's new cards without a GPU capture this frame, and cards whose GPU source went), and
    /// the GPU captures to record, writing their uniforms. `atlas` is the surface cache's
    /// albedo, normal and depth, and emissive textures.
    pub(crate) fn plan(
        &mut self,
        device: &Device,
        cache: &SurfaceCache,
        plan: &FramePlan,
        sources: Option<&CaptureSources<'_>>,
        atlas: [Texture; 3],
    ) -> Result<(Vec<usize>, Option<CardCaptureDispatch>), LightingError> {
        let cards = cache.cards();
        let new: BTreeSet<usize> = plan.uploads.iter().copied().collect();
        let keys: BTreeSet<(u64, u8)> = cards
            .iter()
            .map(|c| (c.instance, c.axis.index() as u8))
            .collect();
        self.held.retain(|k, _| keys.contains(k));
        let draws: BTreeMap<MaterialId, &CardCaptureDraw> = sources
            .map(|s| s.draws.iter().map(|d| (d.material, d)).collect())
            .unwrap_or_default();
        let limit = sources.map_or(0, |s| s.limit as usize);
        // The plan's new cards first (nearest first, as residency placed them), then the rest
        // in card order.
        let mut order: Vec<usize> = plan.uploads.clone();
        order.extend((0..cards.len()).filter(|i| !new.contains(i)));
        let mut cpu = Vec::new();
        let mut jobs: Vec<(Job, CardCaptureUniform, [u32; 8])> = Vec::new();
        let mut pending = 0u32;
        for i in order {
            let card = cards[i];
            let key = (card.instance, card.axis.index() as u8);
            let source = sources.and_then(|s| {
                let (gpu, cooked, lo, hi) = cache.card_source(i)?;
                Some((s, gpu, cooked, lo, hi))
            });
            let Some((sources, gpu, cooked, mesh_lo, mesh_hi)) = source else {
                if new.contains(&i) {
                    cpu.push(i);
                }
                self.held.remove(&key);
                continue;
            };
            let parts: Option<Vec<&CardCaptureDraw>> = gpu
                .parts
                .iter()
                .map(|p| draws.get(&p.material).copied())
                .collect();
            let want = Held {
                at: card.at,
                size: card.size,
                level: card.level,
                revisions: parts
                    .as_ref()
                    .map(|p| p.iter().map(|d| d.revision).collect()),
            };
            let have = self.held.get(&key);
            if have == Some(&want) && !new.contains(&i) {
                pending += u32::from(want.revisions.is_none());
                continue;
            }
            // Each part's index range in the pool, `None` if any part's mesh is gone or
            // skinned; a part whose range is empty or runs past its mesh draws nothing.
            let ranges: Option<Vec<Option<(u32, u32, i32)>>> = gpu
                .parts
                .iter()
                .map(|p| {
                    let range = sources.meshes.range(p.mesh).filter(|r| !r.skinned)?;
                    let r = &p.indices;
                    Some((r.end <= range.index_count && r.start < r.end).then_some((
                        range.first_index + r.start,
                        r.end - r.start,
                        range.base_vertex,
                    )))
                })
                .collect();
            let mut shift = card.level.min(CARD_CAPTURE_SUPERSAMPLE_LOG2);
            while shift > 0 && (card.size[0].max(card.size[1]) << shift) > CARD_CAPTURE_MAX_SIDE {
                shift -= 1;
            }
            let fits = card.size[0].max(card.size[1]) <= CARD_CAPTURE_MAX_SIDE;
            match (parts, ranges) {
                (Some(parts), Some(ranges)) if fits && jobs.len() < limit => {
                    let job = Job {
                        parts: ranges
                            .iter()
                            .zip(&parts)
                            .filter_map(|(r, d)| r.map(|r| (r, d)))
                            .map(|((first_index, count, base_vertex), d)| Part {
                                pipeline: d.pipeline,
                                bind_group: d.bind_group,
                                first_index,
                                count,
                                base_vertex,
                            })
                            .collect(),
                        capture: [card.size[0] << shift, card.size[1] << shift],
                        shift,
                    };
                    let k = cooked.axis.component();
                    let two_sided = parts.iter().any(|d| d.two_sided);
                    let uniform = CardCaptureUniform::for_card(
                        cooked.obb_min,
                        cooked.obb_max,
                        k,
                        cooked.axis.positive(),
                        cooked.axis.uv_axes(),
                        mesh_lo,
                        mesh_hi,
                        two_sided,
                    );
                    jobs.push((
                        job,
                        uniform,
                        [
                            card.at[0],
                            card.at[1],
                            card.size[0],
                            card.size[1],
                            shift,
                            0,
                            0,
                            0,
                        ],
                    ));
                    self.held.insert(key, want);
                    self.stats.gpu_captures += 1;
                }
                _ => {
                    // Not now. A new rectangle, or one whose GPU capture's source went, takes
                    // its CPU capture until the GPU one is drawn; any other keeps what it has.
                    let lost =
                        have.is_some_and(|h| h.revisions.is_some()) && want.revisions.is_none();
                    if new.contains(&i) || lost {
                        cpu.push(i);
                        self.stats.cpu_fallbacks += 1;
                    }
                    if new.contains(&i) || lost || have.is_none() {
                        self.held.insert(
                            key,
                            Held {
                                revisions: None,
                                ..want
                            },
                        );
                    }
                    pending += 1;
                }
            }
        }
        self.stats.pending = pending;
        cpu.sort_unstable();
        if jobs.is_empty() {
            return Ok((cpu, None));
        }
        let sources = sources.expect("jobs need sources");
        // Scratch: a square as large as the frame's largest capture, a power of two.
        let side = jobs
            .iter()
            .map(|(j, _, _)| j.capture[0].max(j.capture[1]))
            .max()
            .unwrap_or(1)
            .next_power_of_two()
            .max(16);
        if self.scratch.as_ref().is_none_or(|(s, _, _)| *s < side) {
            if let Some((_, targets, depth)) = self.scratch.take() {
                for t in targets {
                    device.destroy_texture(t);
                }
                device.destroy_texture(depth);
            }
            let usage = TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED;
            let make = |label: &str, format: Format| {
                device.create_texture(&TextureDesc::d2(label, side, side, format, usage))
            };
            let targets = [
                make(
                    "lighting.surface_cache_capture.base",
                    CARD_CAPTURE_FORMATS[0],
                )?,
                make(
                    "lighting.surface_cache_capture.normal",
                    CARD_CAPTURE_FORMATS[1],
                )?,
                make(
                    "lighting.surface_cache_capture.emissive",
                    CARD_CAPTURE_FORMATS[2],
                )?,
                make(
                    "lighting.surface_cache_capture.surface",
                    CARD_CAPTURE_FORMATS[3],
                )?,
            ];
            let depth = device.create_texture(&TextureDesc::d2(
                "lighting.surface_cache_capture.depth",
                side,
                side,
                CARD_CAPTURE_DEPTH,
                TextureUsage::DEPTH_STENCIL,
            ))?;
            self.scratch = Some((side, targets, depth));
        }
        let bytes = jobs.len() as u64 * STRIDE;
        let uniforms = self.uniforms.ensure(
            device,
            "lighting.surface_cache_capture.cards",
            bytes,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        )?;
        let params = self.params.ensure(
            device,
            "lighting.surface_cache_capture.params",
            bytes,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        )?;
        let mut u = vec![0u8; bytes as usize];
        let mut p = vec![0u8; bytes as usize];
        for (n, (_, uniform, words)) in jobs.iter().enumerate() {
            let at = n * STRIDE as usize;
            u[at..at + CARD_CAPTURE_UNIFORM_BYTES as usize].copy_from_slice(&uniform.to_bytes());
            for (k, w) in words.iter().enumerate() {
                p[at + k * 4..at + k * 4 + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
        device.write_buffer(uniforms, 0, &u)?;
        device.write_buffer(params, 0, &p)?;
        let (_, scratch, depth) = self.scratch.expect("made above");
        Ok((
            cpu,
            Some(CardCaptureDispatch {
                jobs: jobs.into_iter().map(|(j, _, _)| j).collect(),
                uniforms,
                params,
                scratch,
                depth,
                atlas,
                vertices: sources.meshes.static_vertices(),
                indices: sources.meshes.indices(),
                resolve: self.resolve,
                card_layout: self.card_layout,
                empty_layout: self.empty_layout,
            }),
        ))
    }

    pub fn destroy(mut self, device: &Device) {
        if let Some((_, targets, depth)) = self.scratch.take() {
            for t in targets {
                device.destroy_texture(t);
            }
            device.destroy_texture(depth);
        }
        self.uniforms.destroy(device);
        self.params.destroy(device);
    }
}

/// [`card_albedo`](crate::surface_cache::card_albedo) in WGSL, its tables written from the
/// same constants.
fn card_albedo_wgsl() -> String {
    let list = |v: &[f32]| {
        v.iter()
            .map(|x| format!("{x:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (a, b) = crate::surface_cache::specular_albedo_tables();
    format!(
        "const SPEC_A = array<f32, 17>({});\nconst SPEC_B = array<f32, 17>({});\n{CARD_ALBEDO_WGSL}",
        list(a),
        list(b)
    )
}

const CARD_ALBEDO_WGSL: &str = r#"
fn specular_albedo(roughness: f32, f0: f32) -> f32 {
    let x = clamp(roughness, 0.0, 1.0) * 16.0;
    let i = min(u32(x), 15u);
    let t = x - f32(i);
    let a = SPEC_A[i] + (SPEC_A[i + 1u] - SPEC_A[i]) * t;
    let b = SPEC_B[i] + (SPEC_B[i + 1u] - SPEC_B[i]) * t;
    return f0 * a + b;
}

fn card_albedo(base: vec3<f32>, roughness: f32, metallic: f32) -> vec3<f32> {
    let m = clamp(metallic, 0.0, 1.0);
    // Whole vectors, not one part at a time: for a write by index Direct3D 12's D3DCompile unrolls
    // the loops around it, and gives up on the caller's.
    let f0 = 0.04 + (base - 0.04) * m;
    let specular = vec3<f32>(
        specular_albedo(roughness, f0.x),
        specular_albedo(roughness, f0.y),
        specular_albedo(roughness, f0.z),
    );
    return clamp(base * (1.0 - m) + specular, vec3<f32>(0.0), vec3<f32>(1.0));
}
"#;

const RESOLVE_WGSL: &str = r#"
struct Params {
    // The card's rectangle in the atlas, and the shift from the capture down to it.
    at: vec2<u32>,
    size: vec2<u32>,
    shift: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var base_tex: texture_2d<f32>;
@group(0) @binding(2) var normal_tex: texture_2d<f32>;
@group(0) @binding(3) var emissive_tex: texture_2d<f32>;
@group(0) @binding(4) var surface_tex: texture_2d<f32>;
@group(0) @binding(5) var albedo_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(6) var normal_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var emissive_out: texture_storage_2d<rgba16float, write>;

// A texel of the card: the valid texels of its block of the capture averaged (albedo through
// the engine's BRDF per texel, normals renormalised), valid where at least half the block is,
// as `downsample_capture` does on the CPU.
@compute @workgroup_size(8, 8)
fn surface_cache_capture(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let texel = wg.xy * 8u + lid.xy;
    let f = 1u << params.shift;
    // The dispatch covers the card; texels past it are another card's.
    if (any(texel >= params.size)) {
        return;
    }
    var albedo = vec3<f32>(0.0);
    var emissive = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var depth = 0.0;
    var count = 0u;
    for (var y = 0u; y < f; y++) {
        for (var x = 0u; x < f; x++) {
            let p = vec2<i32>(texel * f + vec2<u32>(x, y));
            let b = textureLoad(base_tex, p, 0);
            let s = textureLoad(surface_tex, p, 0);
            if (b.a > 0.5 && s.a > 0.5) {
                let nd = textureLoad(normal_tex, p, 0);
                albedo += card_albedo(b.rgb, s.r, s.g);
                emissive += textureLoad(emissive_tex, p, 0).rgb;
                normal += nd.xyz;
                depth += nd.w;
                count += 1u;
            }
        }
    }
    let at = vec2<i32>(params.at + texel);
    if (count > 0u && count * 2u >= f * f) {
        let inv = 1.0 / f32(count);
        let l = length(normal);
        var n = vec3<f32>(0.0);
        if (l > 0.0) {
            n = normal / l;
        }
        textureStore(albedo_out, at, vec4<f32>(albedo * inv, 1.0));
        textureStore(normal_out, at, vec4<f32>(n, depth * inv));
        textureStore(emissive_out, at, vec4<f32>(emissive * inv, 0.0));
    } else {
        textureStore(albedo_out, at, vec4<f32>(0.0));
        textureStore(normal_out, at, vec4<f32>(0.0));
        textureStore(emissive_out, at, vec4<f32>(0.0));
    }
}
"#;
