//! [`HlodFeature`]: draws the proxy meshes of [`HlodProxies`] into the G-buffer.
//!
//! Each proxy mesh is uploaded once (positions, normals and atlas UVs, 32-bit indices) with its
//! material atlas, and both are freed when its proxy is dropped. Every main view culls each
//! proxy's bounds against its frustum on the CPU and draws each submesh of the rest as one indexed draw at `VisibilityBuffer`, after the
//! G-buffer's opaque draws, as geometry's impostors do. A proxy writes the standard model:
//! its material's base colour, the world normal, roughness and metallic, the motion of a
//! static surface and id 0 (no GPU scene instance). A proxy with a baked material atlas (WPART-42)
//! writes the atlas's samples instead: its record's constants are ones and the emissive scale,
//! multiplied by the textures, and its normal is the atlas's. A proxy without one multiplies
//! its materials' constants by white. Below opacity 1 it drops pixels with the
//! impostors' screen-door threshold, so a proxy and its impostors fade as one.
//!
//! Shadows (WPART-31): [`HlodFeature::casters`] is the proxy meshes' hook into lighting's
//! shadow maps (`euc_lighting::LightingFeature::with_casters`). Each map culls each proxy's
//! bounds and draws each submesh of the rest depth only, with the renderer's shadow raster
//! bias; a proxy below opacity 1 drops the texels the impostors' screen door drops, so its
//! shadow fades with it. The proxies' impostors cast through geometry's placement groups.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_geometry::{
    pad_to, sphere_in_planes, CasterMaps, MapCasterDraws, MapCasterPass, MapCasters,
};
use euc_math::{Vec3, WorldPos};

use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{create_pipeline, gbuffer_uses};
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::{
    upload_cooked_texture, BuildContext, InsertionPoint, Mat4Ext, MaterialParams, PassKind,
    PrepareContext, RenderError, RenderFeature, RenderGraph, ResourceUse, UseKind, View, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_COLORS, GBUFFER_DEPTH, SHADOW_CONSTANT_BIAS, SHADOW_SLOPE_BIAS,
};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, CullMode,
    DepthState, Format, GraphicsPipelineDesc, IndexFormat, LoadOp, PipelineDesc, PipelineHandle,
    RasterState, Sampler, SamplerDesc, SamplerKind, ShaderStages, StoreOp, Texture, TextureDesc,
    TextureUsage, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::proxies::{Entry, HlodProxies, ProxyAtlas, ProxyMesh};

/// The setting that turns proxy drawing on (live): proxy meshes and their impostors.
pub const HLOD_DRAW: &str = "world.hlod_draw";
/// The setting that lets proxies cast shadows (live): proxy meshes and their impostors.
pub const HLOD_SHADOWS: &str = "world.hlod_shadows";
/// The proxy pass's name in the frame graph.
pub const HLOD_PASS: &str = "world.hlod";
/// Bytes of one draw record: place and opacity, base colour, surface, emission.
const DRAW_STRIDE: u64 = 64;
const VERTEX_STRIDE: u64 = 32;

const HLOD_WGSL: &str = r#"
struct ProxyDraw {
    // The HLOD origin from the scene origin, and the drawn opacity.
    place: vec4<f32>,
    base_color: vec4<f32>,
    // roughness, metallic, occlusion, and 1 where the normal is the atlas's
    surface: vec4<f32>,
    emissive: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> proxy_draws: array<ProxyDraw>;

// The proxy's baked material atlas; 1x1 white where it has none.
@group(3) @binding(0) var atlas_albedo: texture_2d<f32>;
@group(3) @binding(1) var atlas_normal: texture_2d<f32>;
@group(3) @binding(2) var atlas_orm: texture_2d<f32>;
@group(3) @binding(3) var atlas_emissive: texture_2d<f32>;
@group(3) @binding(4) var atlas_sampler: sampler;

struct ProxyIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @builtin(instance_index) draw: u32,
};

struct ProxyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) world: vec3<f32>,
    @location(2) @interpolate(flat) draw: u32,
    @location(3) uv: vec2<f32>,
};

@vertex
fn vs_proxy(v: ProxyIn) -> ProxyOut {
    let d = proxy_draws[v.draw];
    let world = d.place.xyz + v.position;
    var out: ProxyOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.normal = v.normal;
    out.world = world;
    out.draw = v.draw;
    out.uv = v.uv;
    return out;
}

// The screen-door threshold of geometry's impostors, so a proxy and its impostors fade alike.
fn proxy_door(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2<f32>(0.06711056, 0.00583715))));
}

struct ProxyGBuffer {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
};

@fragment
fn fs_proxy(in: ProxyOut, @builtin(front_facing) front: bool) -> ProxyGBuffer {
    let d = proxy_draws[in.draw];
    // Before the screen door drops a pixel, so every pixel has its mip.
    let albedo = textureSample(atlas_albedo, atlas_sampler, in.uv).rgb;
    let baked = textureSample(atlas_normal, atlas_sampler, in.uv).xyz * 2.0 - 1.0;
    let orm = textureSample(atlas_orm, atlas_sampler, in.uv).rgb;
    let glow = textureSample(atlas_emissive, atlas_sampler, in.uv).rgb;
    let opacity = d.place.w;
    if (opacity < 1.0 && opacity <= proxy_door(in.clip.xy)) {
        discard;
    }
    var n = in.normal;
    // The atlas's normal is in the proxy's space, which is the world's orientation.
    if (d.surface.w > 0.5 && dot(baked, baked) > 1e-4) {
        n = baked;
    }
    if (dot(n, n) < 1e-12) {
        n = vec3<f32>(0.0, 1.0, 0.0);
    }
    n = normalize(n);
    if (!front) {
        n = -n;
    }
    let clip = u_view.view_proj * vec4<f32>(in.world, 1.0);
    let prev = u_view.prev_view_proj * vec4<f32>(in.world, 1.0);
    var out: ProxyGBuffer;
    out.albedo = vec4<f32>(d.base_color.rgb * albedo, d.surface.z * orm.r);
    out.normal_material = vec4<f32>(oct_encode(n), d.surface.x * orm.g, d.surface.y * orm.b);
    // The standard model (word 0).
    out.emissive = vec4<f32>(d.emissive.rgb * glow, 0.0);
    out.motion = (clip.xy / clip.w - prev.xy / prev.w) * vec2<f32>(0.5, -0.5);
    // No GPU scene instance: 0, as other feature-drawn surfaces write.
    out.ids = 0u;
    return out;
}

// Depth only, for a proxy fading in a shadow map: the texels the G-buffer pass and the
// impostors drop at the same opacity are dropped here (WPART-31).
@fragment
fn fs_proxy_shadow(in: ProxyOut) {
    let opacity = proxy_draws[in.draw].place.w;
    if (opacity <= proxy_door(in.clip.xy)) {
        discard;
    }
}
"#;

struct GpuMesh {
    vertices: Buffer,
    indices: Buffer,
    /// `None` when the proxy is drawn untextured.
    atlas: Option<GpuAtlas>,
}

impl GpuMesh {
    fn destroy(self, device: &euc_rhi::Device) {
        device.destroy_buffer(self.vertices);
        device.destroy_buffer(self.indices);
        if let Some(atlas) = self.atlas {
            atlas.destroy(device);
        }
    }
}

/// A proxy's uploaded material atlas.
struct GpuAtlas {
    textures: Vec<Texture>,
    group: BindGroup,
    emissive_scale: f32,
    /// What its textures take on the GPU, over every level.
    bytes: u64,
}

impl GpuAtlas {
    fn destroy(self, device: &euc_rhi::Device) {
        device.destroy_bind_group(self.group);
        for texture in self.textures {
            device.destroy_texture(texture);
        }
    }
}

/// What every proxy's textures are bound with: the layout, the sampler, and the 1x1 white
/// texture and its bind group for what a proxy does not have.
struct AtlasBinding {
    layout: BindGroupLayout,
    sampler: Sampler,
    white: Texture,
    untextured: BindGroup,
}

impl AtlasBinding {
    fn new(device: &euc_rhi::Device) -> Result<Self, RenderError> {
        let texture = |binding| {
            BindGroupLayoutEntry::new(binding, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D)
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "world.hlod.atlas",
            vec![
                texture(0),
                texture(1),
                texture(2),
                texture(3),
                BindGroupLayoutEntry::new(
                    4,
                    ShaderStages::FRAGMENT,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
            ],
        ))?;
        // Trilinear over the levels an atlas is drawn with, clamped to the edge.
        let sampler = device.create_sampler(&SamplerDesc::linear("world.hlod.atlas"))?;
        let white = device.create_texture_with_levels(
            &TextureDesc::d2(
                "world.hlod.white",
                1,
                1,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED,
            ),
            &[&[255; 4]],
        )?;
        let untextured = Self::group(device, layout, sampler, [white; 4])?;
        Ok(Self {
            layout,
            sampler,
            white,
            untextured,
        })
    }

    fn group(
        device: &euc_rhi::Device,
        layout: BindGroupLayout,
        sampler: Sampler,
        [albedo, normal, orm, emissive]: [Texture; 4],
    ) -> Result<BindGroup, RenderError> {
        Ok(device.create_bind_group(&BindGroupDesc::sequential(
            "world.hlod.atlas",
            layout,
            vec![
                BindingResource::Texture(albedo),
                BindingResource::Texture(normal),
                BindingResource::Texture(orm),
                BindingResource::Texture(emissive),
                BindingResource::Sampler(sampler),
            ],
        ))?)
    }

    /// Uploads `atlas`; nothing is left behind when a part of it fails.
    fn upload(
        &self,
        device: &euc_rhi::Device,
        atlas: &ProxyAtlas,
    ) -> Result<GpuAtlas, RenderError> {
        let mut textures = Vec::with_capacity(4);
        let mut bytes = 0u64;
        let parts = [
            Some(("world.hlod.albedo", &atlas.albedo)),
            Some(("world.hlod.normal", &atlas.normal)),
            Some(("world.hlod.orm", &atlas.orm)),
            atlas.emissive.as_ref().map(|e| ("world.hlod.emissive", e)),
        ];
        let mut result = Ok(());
        for (label, cooked) in parts.into_iter().flatten() {
            match upload_cooked_texture(device, label, cooked, TextureUsage::empty()) {
                Ok(up) => {
                    textures.push(up.texture);
                    bytes += if up.cpu_decoded {
                        // RGBA8 where the adapter has no block compression.
                        (0..cooked.mips.len())
                            .map(|level| cooked.level_size(level))
                            .map(|(w, h)| u64::from(w) * u64::from(h) * 4)
                            .sum::<u64>()
                    } else {
                        cooked.mips.iter().map(|mip| mip.len() as u64).sum()
                    };
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let group = result.and_then(|()| {
            let emissive = textures.get(3).copied().unwrap_or(self.white);
            Self::group(
                device,
                self.layout,
                self.sampler,
                [textures[0], textures[1], textures[2], emissive],
            )
        });
        match group {
            Ok(group) => Ok(GpuAtlas {
                textures,
                group,
                emissive_scale: atlas.emissive_scale,
                bytes,
            }),
            Err(e) => {
                for texture in textures {
                    device.destroy_texture(texture);
                }
                Err(e)
            }
        }
    }

    fn destroy(self, device: &euc_rhi::Device) {
        device.destroy_bind_group(self.untextured);
        device.destroy_texture(self.white);
        device.destroy_sampler(self.sampler);
    }
}

/// What the shadow hook shares with the feature: its depth pipelines, layout and uploaded
/// meshes, and whether proxies are drawn and cast.
struct Shared {
    /// Depth only: whole proxies, and fading ones with the screen door.
    pipelines: Option<(PipelineHandle, PipelineHandle, BindGroupLayout)>,
    meshes: BTreeMap<u64, (Buffer, Buffer)>,
    draw: bool,
    shadows: bool,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A proxy's bounding sphere from `origin`: its descriptor's box from its HLOD origin.
fn proxy_sphere(entry: &Entry, origin: WorldPos) -> (Vec3, f32) {
    let place = entry.origin.relative_to(origin);
    let (lo, hi) = (entry.bounds_min, entry.bounds_max);
    let centre = [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5);
    let radius = [0, 1, 2]
        .map(|i| (hi[i] - lo[i]) * 0.5)
        .iter()
        .map(|h| h * h)
        .sum::<f32>()
        .sqrt();
    (
        Vec3::new(
            place.x + centre[0],
            place.y + centre[1],
            place.z + centre[2],
        ),
        radius,
    )
}

struct Gpu {
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    atlas: AtlasBinding,
    meshes: BTreeMap<u64, GpuMesh>,
    /// This frame's draw records over every view, grown when a frame needs more.
    records: Option<(Buffer, u64)>,
}

/// Counts from the frames so far, and what the proxies hold now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HlodFeatureCounters {
    /// Proxies drawn, summed over views and frames.
    pub drawn: u64,
    /// Proxies outside a view's frustum, summed over views and frames.
    pub culled: u64,
    /// Submesh draws issued, summed over views and frames.
    pub draws: u64,
    /// Proxy meshes uploaded.
    pub uploads: u64,
    /// Proxy meshes that failed to upload, and atlases that did; a proxy whose atlas did is
    /// drawn untextured.
    pub upload_failures: u64,
    /// Bytes the proxies' material atlases take on the GPU now, over every level.
    pub atlas_bytes: u64,
}

/// Draws [`HlodProxies`]' proxy meshes into each main view's G-buffer.
pub struct HlodFeature {
    proxies: HlodProxies,
    shared: Arc<Mutex<Shared>>,
    enabled: bool,
    gpu: Option<Gpu>,
    /// Record bytes written this frame, so views share the buffer.
    cursor: u64,
    /// Bytes the frame's views asked for; the buffer grows to it before the next frame.
    wanted: u64,
    counters: HlodFeatureCounters,
}

impl HlodFeature {
    pub const NAME: &'static str = "world.hlod";

    pub fn new(proxies: HlodProxies) -> Self {
        Self {
            proxies,
            shared: Arc::new(Mutex::new(Shared {
                pipelines: None,
                meshes: BTreeMap::new(),
                draw: true,
                shadows: true,
            })),
            enabled: true,
            gpu: None,
            cursor: 0,
            wanted: 0,
            counters: HlodFeatureCounters::default(),
        }
    }

    pub fn counters(&self) -> HlodFeatureCounters {
        self.counters
    }

    /// The proxy meshes' casters in lighting's shadow maps (WPART-31): give it to
    /// `euc_lighting::LightingFeature::with_casters`. Each map draws each proxy whose bounds it
    /// holds, at its drawn opacity, while `world.hlod_draw` and `world.hlod_shadows` are on.
    /// The proxies' impostors cast through geometry's placement groups
    /// (`LightingFeature::with_impostors`).
    pub fn casters(&self) -> Arc<dyn MapCasters> {
        Arc::new(ProxyCasters {
            proxies: self.proxies.clone(),
            shared: self.shared.clone(),
        })
    }

    fn upload(device: &euc_rhi::Device, mesh: &ProxyMesh) -> Result<GpuMesh, RenderError> {
        let mut vertices = Vec::with_capacity(mesh.vertices.len() * VERTEX_STRIDE as usize);
        for (i, v) in mesh.vertices.iter().enumerate() {
            let uv = mesh.uv0.get(i).copied().unwrap_or([0.0; 2]);
            for c in v.iter().chain(&uv) {
                vertices.extend(c.to_le_bytes());
            }
        }
        let indices: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let vb = device.create_buffer(&BufferDesc::new(
            "world.hlod.vertices",
            vertices.len() as u64,
            BufferUsage::VERTEX | BufferUsage::COPY_DST,
        ))?;
        let ib = match device.create_buffer(&BufferDesc::new(
            "world.hlod.indices",
            indices.len() as u64,
            BufferUsage::INDEX | BufferUsage::COPY_DST,
        )) {
            Ok(ib) => ib,
            Err(e) => {
                device.destroy_buffer(vb);
                return Err(e.into());
            }
        };
        let written = device
            .write_buffer(vb, 0, &vertices)
            .and_then(|()| device.write_buffer(ib, 0, &indices));
        if let Err(e) = written {
            device.destroy_buffer(vb);
            device.destroy_buffer(ib);
            return Err(e.into());
        }
        Ok(GpuMesh {
            vertices: vb,
            indices: ib,
            atlas: None,
        })
    }
}

/// One submesh draw of a view.
struct Draw {
    vertices: Buffer,
    indices: Buffer,
    first_index: u32,
    index_count: u32,
    record: u32,
    atlas: BindGroup,
}

impl RenderFeature for HlodFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the uploaded proxy meshes and atlases and the record buffer, and forgets the
    /// shadow hook's copies of the meshes (REND-55).
    fn destroy(&mut self, device: &euc_rhi::Device) {
        if let Some(gpu) = self.gpu.take() {
            for (_, mesh) in gpu.meshes {
                mesh.destroy(device);
            }
            gpu.atlas.destroy(device);
            if let Some((records, _)) = gpu.records {
                device.destroy_buffer(records);
            }
        }
        let mut shared = lock(&self.shared);
        shared.meshes.clear();
        shared.pipelines = None;
    }

    fn uses(&self) -> Vec<ResourceUse> {
        gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify)
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            HLOD_PASS,
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                BindingType::STORAGE_READ,
            )],
        ))?;
        let atlas = AtlasBinding::new(device)?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{HLOD_WGSL}");
        let mut desc = GraphicsPipelineDesc::new(HLOD_PASS, ctx.shaders.stage(&source, "vs_proxy"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_proxy"));
        desc.vertex_buffers = vec![VertexBufferLayout {
            stride: VERTEX_STRIDE,
            step: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    location: 0,
                    format: VertexFormat::Float32x3,
                    offset: 0,
                },
                VertexAttribute {
                    location: 1,
                    format: VertexFormat::Float32x3,
                    offset: 12,
                },
                VertexAttribute {
                    location: 2,
                    format: VertexFormat::Float32x2,
                    offset: 24,
                },
            ],
        }];
        desc.color_targets = vec![
            ColorTarget::new(Format::Rgba8UnormSrgb),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rg16Float),
            ColorTarget::new(Format::R32Uint),
        ];
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        // A simplified proxy can show a back face through a gap; it is drawn turned to the eye.
        desc.raster = RasterState {
            cull: CullMode::None,
            ..RasterState::default()
        };
        desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        // The shadow pipelines read no atlas.
        let mut shadow = desc.clone();
        desc.layouts.push(atlas.layout);
        let pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        // Depth only into lighting's maps, with the renderer's shadow raster bias (reverse-Z:
        // negative pushes the caster away from the light).
        shadow.label = format!("{HLOD_PASS}.shadow");
        shadow.fragment = None;
        shadow.color_targets = Vec::new();
        shadow.depth = Some(DepthState {
            bias: -SHADOW_CONSTANT_BIAS,
            bias_slope_scale: -SHADOW_SLOPE_BIAS,
            ..DepthState::reverse_z(Format::Depth32Float, true)
        });
        let mut fade = shadow.clone();
        fade.label = format!("{HLOD_PASS}.shadow_fade");
        fade.fragment = Some(ctx.shaders.stage(&source, "fs_proxy_shadow"));
        let shadow = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(shadow))?;
        let fade = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(fade))?;
        lock(&self.shared).pipelines = Some((shadow, fade, layout));
        self.gpu = Some(Gpu {
            pipeline,
            layout,
            atlas,
            meshes: BTreeMap::new(),
            records: None,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        let table = self.proxies.lock();
        let live: BTreeMap<u64, (Arc<ProxyMesh>, Option<Arc<ProxyAtlas>>)> = table
            .entries
            .values()
            .filter_map(|e| {
                let (id, mesh) = e.mesh.clone()?;
                Some((id, (mesh, e.atlas.clone())))
            })
            .collect();
        let submeshes: u64 = live.values().map(|(m, _)| m.submeshes.len() as u64).sum();
        drop(table);
        // Meshes of dropped proxies let go; new ones uploaded.
        for (_, mesh) in gpu.meshes.extract_if(.., |id, _| !live.contains_key(id)) {
            mesh.destroy(device);
        }
        for (id, (mesh, atlas)) in &live {
            if gpu.meshes.contains_key(id) {
                continue;
            }
            match Self::upload(device, mesh) {
                Ok(mut m) => {
                    if let Some(atlas) = atlas {
                        match gpu.atlas.upload(device, atlas) {
                            Ok(atlas) => m.atlas = Some(atlas),
                            Err(_) => self.counters.upload_failures += 1,
                        }
                    }
                    gpu.meshes.insert(*id, m);
                    self.counters.uploads += 1;
                }
                Err(_) => self.counters.upload_failures += 1,
            }
        }
        self.counters.atlas_bytes = gpu
            .meshes
            .values()
            .filter_map(|m| m.atlas.as_ref())
            .map(|a| a.bytes)
            .sum();
        // Room for every submesh in two views, or what the last frame asked for.
        let wanted = self
            .wanted
            .max(submeshes * DRAW_STRIDE * 2)
            .max(DRAW_STRIDE);
        if gpu.records.is_none_or(|(_, size)| size < wanted) {
            if let Some((old, _)) = gpu.records.take() {
                device.destroy_buffer(old);
            }
            let size = wanted.next_power_of_two();
            let buffer = device.create_buffer(&BufferDesc::new(
                "world.hlod.draws",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            gpu.records = Some((buffer, size));
        }
        self.cursor = 0;
        self.wanted = 0;
        lock(&self.shared).meshes = gpu
            .meshes
            .iter()
            .map(|(id, m)| (*id, (m.vertices, m.indices)))
            .collect();
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if !self.enabled || view.kind == ViewKind::Shadow {
            return;
        }
        let Some(gpu) = &self.gpu else {
            return;
        };
        let Some((records, capacity)) = gpu.records else {
            return;
        };
        if graph.texture(GBUFFER_ALBEDO).is_none() {
            return;
        }
        let origin = ctx.scene.origin();
        let planes = (view.jitter_matrix() * view.view_proj(origin)).frustum_planes();
        let table = self.proxies.lock();
        let mut bytes = Vec::new();
        let mut draws = Vec::new();
        let mut culled = 0u64;
        let mut drawn = 0u64;
        for entry in table.entries.values() {
            let Some((id, mesh)) = &entry.mesh else {
                continue;
            };
            if entry.drawn <= 0.0 {
                continue;
            }
            let Some(gpu_mesh) = gpu.meshes.get(id) else {
                continue;
            };
            let place = entry.origin.relative_to(origin);
            let (c, radius) = proxy_sphere(entry, origin);
            if planes
                .iter()
                .any(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] < -radius)
            {
                culled += 1;
                continue;
            }
            drawn += 1;
            for sub in &mesh.submeshes {
                let record = ((self.cursor + bytes.len() as u64) / DRAW_STRIDE) as u32;
                // An atlas proxy's materials are in its textures: the constants they multiply
                // are ones and the emissive scale.
                let (m, textured) = match &gpu_mesh.atlas {
                    Some(atlas) => (
                        MaterialParams {
                            base_color: [1.0; 4],
                            emissive: [atlas.emissive_scale; 3],
                            roughness: 1.0,
                            metallic: 1.0,
                            occlusion: 1.0,
                        },
                        1.0,
                    ),
                    None => (sub.material, 0.0),
                };
                for v in [
                    place.x,
                    place.y,
                    place.z,
                    entry.drawn,
                    m.base_color[0],
                    m.base_color[1],
                    m.base_color[2],
                    m.base_color[3],
                    m.roughness,
                    m.metallic,
                    m.occlusion,
                    textured,
                    m.emissive[0],
                    m.emissive[1],
                    m.emissive[2],
                    0.0,
                ] {
                    bytes.extend(v.to_le_bytes());
                }
                draws.push(Draw {
                    vertices: gpu_mesh.vertices,
                    indices: gpu_mesh.indices,
                    first_index: sub.first_index,
                    index_count: sub.index_count,
                    record,
                    atlas: gpu_mesh
                        .atlas
                        .as_ref()
                        .map_or(gpu.atlas.untextured, |a| a.group),
                });
            }
        }
        drop(table);
        self.counters.culled += culled;
        let total = bytes.len() as u64;
        self.wanted += total;
        if draws.is_empty() || self.cursor + total > capacity {
            return;
        }
        if ctx
            .device
            .write_buffer(records, self.cursor, &bytes)
            .is_err()
        {
            return;
        }
        self.cursor += total;
        self.counters.drawn += drawn;
        self.counters.draws += draws.len() as u64;
        let (pipeline, layout) = (gpu.pipeline, gpu.layout);
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        graph.add_pass(
            HLOD_PASS,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                for (slot, name) in GBUFFER_COLORS.iter().enumerate() {
                    if let Some(target) = pass.texture(name) {
                        pass.color_target(slot as u8, target, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(
                        0,
                        "world.hlod.view",
                        view_layout,
                        [BindingResource::buffer(view)],
                    );
                    ctx.encoder.set_bind_group(1, scene_group);
                    ctx.bind_sequential(2, HLOD_PASS, layout, [BindingResource::buffer(records)]);
                    for d in draws {
                        ctx.encoder.set_bind_group(3, d.atlas);
                        ctx.encoder.set_vertex_buffer(0, d.vertices, 0);
                        ctx.encoder.set_index_buffer(d.indices, 0, IndexFormat::U32);
                        ctx.encoder
                            .draw_indexed(d.index_count, 1, d.first_index, 0, d.record);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[HLOD_DRAW, HLOD_SHADOWS]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let Some(on) = value.as_bool() else {
            return false;
        };
        match key {
            HLOD_DRAW => {
                self.enabled = on;
                lock(&self.shared).draw = on;
                self.proxies.set_enabled(on);
                true
            }
            HLOD_SHADOWS => {
                lock(&self.shared).shadows = on;
                self.proxies.set_shadows(on);
                true
            }
            _ => false,
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("hlod.drawn", self.counters.drawn),
            ("hlod.culled", self.counters.culled),
            ("hlod.draws", self.counters.draws),
            ("hlod.uploads", self.counters.uploads),
            ("hlod.upload_failures", self.counters.upload_failures),
            ("hlod.atlas_bytes", self.counters.atlas_bytes),
        ]
    }
}

/// [`HlodFeature::casters`].
struct ProxyCasters {
    proxies: HlodProxies,
    shared: Arc<Mutex<Shared>>,
}

/// One submesh draw of a proxy in a shadow map.
#[derive(Clone, Copy)]
struct ShadowDraw {
    vertices: Buffer,
    indices: Buffer,
    first_index: u32,
    index_count: u32,
    record: u32,
}

/// One view's proxy casters: per map, the whole proxies' draws and the fading ones'.
struct ProxyDraws {
    pipelines: (PipelineHandle, PipelineHandle, BindGroupLayout),
    maps: Vec<[Vec<ShadowDraw>; 2]>,
    casters: u32,
}

impl MapCasters for ProxyCasters {
    fn cast(&self, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> Option<Arc<dyn MapCasterDraws>> {
        let shared = lock(&self.shared);
        if !shared.draw || !shared.shadows {
            return None;
        }
        let pipelines = shared.pipelines?;
        let table = self.proxies.lock();
        let mut out: Vec<[Vec<ShadowDraw>; 2]> = (0..maps.planes.len())
            .map(|_| [Vec::new(), Vec::new()])
            .collect();
        let mut casters = 0u32;
        for entry in table.entries.values() {
            let Some((id, mesh)) = &entry.mesh else {
                continue;
            };
            if entry.drawn <= 0.0 {
                continue;
            }
            let Some(&(vertices, indices)) = shared.meshes.get(id) else {
                continue;
            };
            let (centre, radius) = proxy_sphere(entry, maps.origin);
            let held: Vec<usize> = (0..maps.planes.len())
                .filter(|&m| sphere_in_planes(&maps.planes[m], centre, radius))
                .collect();
            if held.is_empty() {
                continue;
            }
            // One record for every map: the HLOD origin from the scene origin and the opacity.
            let record = pad_to(data, DRAW_STRIDE as usize);
            let place = entry.origin.relative_to(maps.origin);
            for v in [place.x, place.y, place.z, entry.drawn] {
                data.extend(v.to_le_bytes());
            }
            data.resize(data.len() + DRAW_STRIDE as usize - 16, 0);
            let fading = usize::from(entry.drawn < 1.0);
            for m in held {
                casters += 1;
                for sub in &mesh.submeshes {
                    out[m][fading].push(ShadowDraw {
                        vertices,
                        indices,
                        first_index: sub.first_index,
                        index_count: sub.index_count,
                        record,
                    });
                }
            }
        }
        (casters > 0).then(|| {
            Arc::new(ProxyDraws {
                pipelines,
                maps: out,
                casters,
            }) as Arc<dyn MapCasterDraws>
        })
    }
}

impl MapCasterDraws for ProxyDraws {
    fn casters(&self) -> u32 {
        self.casters
    }

    fn casts_in(&self, map: usize) -> bool {
        self.maps
            .get(map)
            .is_some_and(|lists| lists.iter().any(|l| !l.is_empty()))
    }

    fn record(&self, pass: &mut MapCasterPass<'_, '_>) {
        let Some(lists) = self.maps.get(pass.map) else {
            return;
        };
        let (whole, fade, layout) = self.pipelines;
        for (pipeline, draws) in [(whole, &lists[0]), (fade, &lists[1])] {
            if draws.is_empty() {
                continue;
            }
            pass.ctx.encoder.set_pipeline(pipeline);
            pass.bind_view(0);
            pass.ctx.encoder.set_bind_group(1, pass.scene);
            pass.ctx.bind_sequential(
                2,
                "world.hlod.shadow",
                layout,
                [BindingResource::buffer(pass.data)],
            );
            for d in draws {
                pass.ctx.encoder.set_vertex_buffer(0, d.vertices, 0);
                pass.ctx
                    .encoder
                    .set_index_buffer(d.indices, 0, IndexFormat::U32);
                pass.ctx
                    .encoder
                    .draw_indexed(d.index_count, 1, d.first_index, 0, d.record);
            }
        }
    }
}
