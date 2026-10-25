//! Translucent surfaces (REND-07): [`TranslucencyFeature`] blends instances whose material has
//! [`MATERIAL_FLAG_TRANSLUCENT`] over the lit HDR at [`InsertionPoint::Translucency`], sorted
//! back to front on the CPU and tested against the opaque depth without writing it.
//!
//! An instance draws with the [`TranslucentDraw`] a material feature registered for its material
//! on the [`GpuScene`], or with the renderer's default translucent pipelines, which shade the GPU
//! scene's material entry (base colour alpha is the opacity). Both shade with
//! [`crate::shaders::TRANSLUCENT_WGSL`]'s `translucent_shade`, lit by the frame's
//! [`ForwardLight`] ([`crate::shaders::FORWARD_LIGHT_WGSL`]): up to four directional lights and the sky's two hemisphere radiances,
//! unshadowed. [`twin`] is its CPU copy, term for term.
//!
//! Glass draws before later translucent features, such as particles, by feature order: the
//! renderer adds this feature before any a game adds.

use std::collections::BTreeMap;

use euc_math::Vec3;
use euc_rhi::{
    AccessScope, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage,
    ColorTarget, CullMode, DepthState, Format, GraphicsPipelineDesc, IndexFormat, LoadOp,
    PipelineDesc, RasterState, ShaderStages, StoreOp,
};

use crate::deferred::{
    bin_front_face, bin_is_mirrored, bin_is_skinned, bin_of, ready_pipeline, vertex_layout,
    BinPipelines, DRAW_BINS, GBUFFER_DEPTH, SCENE_HDR,
};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::graph::{BufferRead, InsertionPoint, PassKind, RenderGraph};
use crate::math::Mat4Ext;
use crate::scene::{
    GpuScene, InstanceId, MaterialId, FLAG_HIDDEN, FLAG_MIRRORED, MATERIAL_FLAG_TRANSLUCENT,
};
use crate::shaders::{
    FORWARD_LIGHT_WGSL, GBUFFER_WGSL, SCENE_WGSL, TRANSLUCENT_DEFAULT_WGSL, TRANSLUCENT_WGSL,
    VIEW_WGSL,
};
use crate::view::{Projection, View, ViewId, ViewKind};
use crate::RenderError;

/// Most directional lights a forward pass shades, matching euc_lighting's resolve.
pub const MAX_FORWARD_DIRECTIONAL: usize = 4;

/// Bits of a translucent shade's options (materials' `u_mat.header.y`; the fallback's constant).
/// Bit 0 is materials' debug-bins bit. Bits 1..3 match the particle domain's encoding.
pub const OPTION_LIT: u32 = 2;
/// Bits 2..3: 0 alpha, 1 additive.
pub const OPTION_BLEND_SHIFT: u32 = 2;
pub const OPTION_ADDITIVE: u32 = 1 << OPTION_BLEND_SHIFT;
pub const OPTION_PRESERVE_SPECULAR: u32 = 16;
/// Lit, alpha, preserve specular: the default and the fallback's options.
pub const DEFAULT_OPTIONS: u32 = OPTION_LIT | OPTION_PRESERVE_SPECULAR;

/// The graph name of a view's sorted translucent list.
pub const TRANSLUCENT_LIST: &str = "renderer.translucent_list";

/// One directional light for forward passes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ForwardDirectional {
    /// The direction the light travels in (normalised when packed).
    pub direction: Vec3,
    /// Linear colour times illuminance, in the units `scene.hdr` is lit in.
    pub color: [f32; 3],
}

/// What forward passes (translucent surfaces; later lit particles) are lit by this frame: the
/// directional lights and the sky's two hemisphere radiances, as the lighting feature lights
/// the opaque scene. Set in `prepare`; the renderer uploads it after every feature's `prepare`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForwardLight {
    /// In priority order; packing keeps the first [`MAX_FORWARD_DIRECTIONAL`] with a non-zero
    /// direction.
    pub directional: Vec<ForwardDirectional>,
    /// Radiance of the upper (y ≥ 0) and lower hemisphere.
    pub sky_up: [f32; 3],
    pub sky_down: [f32; 3],
}

impl ForwardLight {
    pub const BYTES: u64 = 176;

    /// The lights the shader sees: the first four with a direction, normalised.
    pub fn packed(&self) -> Vec<ForwardDirectional> {
        self.directional
            .iter()
            .filter(|d| d.direction.length() >= 1e-6)
            .take(MAX_FORWARD_DIRECTIONAL)
            .map(|d| ForwardDirectional {
                direction: d.direction.normalize_or_zero(),
                color: d.color,
            })
            .collect()
    }

    /// The uniform block `TRANSLUCENT_WGSL` reads: counts, the two sky radiances, then four
    /// `(direction, colour)` pairs, each a `vec4`.
    pub fn to_bytes(&self) -> [u8; 176] {
        let packed = self.packed();
        let mut words = [0u32; 44];
        words[0] = packed.len() as u32;
        let mut put = |at: usize, v: [f32; 3]| {
            for (i, c) in v.into_iter().enumerate() {
                words[at + i] = c.to_bits();
            }
        };
        put(4, self.sky_up);
        put(8, self.sky_down);
        for (i, d) in packed.iter().enumerate() {
            put(12 + 8 * i, [d.direction.x, d.direction.y, d.direction.z]);
            put(16 + 8 * i, d.color);
        }
        let mut out = [0u8; 176];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

/// Group 2 of every translucent pipeline: binding 0 the sorted visible list (storage, vertex),
/// binding 2 the forward light (uniform, fragment). Binding 1 is reserved for the opaque scene
/// depth (materials' `FORWARD_WGSL` convention, MAT-07), which v1 does not bind: the pass uses
/// `gbuffer.depth` as its read-only depth attachment and samples nothing. Bindings 3 and up
/// are reserved for forward lighting v2 (light lists, cascades, probes), since translucent
/// pipelines already use all four bind groups.
pub fn translucent_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.translucent",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::VERTEX, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::UniformBuffer),
        ],
    )
}

/// One translucent instance to sort.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SortItem {
    pub slot: u32,
    pub id: InstanceId,
    /// World sphere, relative to the scene origin.
    pub centre: Vec3,
    pub radius: f32,
}

/// Keeps the items whose sphere touches the frustum (`planes` from `Mat4Ext::frustum_planes`,
/// inside when a·x + b·y + c·z + d ≥ −radius for all six) and sorts them back to front: by
/// squared distance from `eye` to the centre, largest first, for a perspective view; by view
/// depth `dot(centre − eye, forward)`, largest first, for an orthographic one. Ties go to the
/// lower `InstanceId` first. Returns the number culled.
///
/// Distance, not view depth, for perspective views: it does not change when the camera turns in
/// place, so turning never reorders glass. The order never depends on slot order.
pub fn order(
    eye: Vec3,
    forward: Vec3,
    orthographic: bool,
    planes: &[[f32; 4]; 6],
    items: &mut Vec<SortItem>,
) -> u32 {
    let before = items.len();
    items.retain(|item| {
        let c = item.centre;
        planes
            .iter()
            .all(|p| p[0] * c.x + p[1] * c.y + p[2] * c.z + p[3] >= -item.radius)
    });
    let culled = (before - items.len()) as u32;
    let key = |item: &SortItem| {
        let d = item.centre - eye;
        if orthographic {
            d.dot(forward)
        } else {
            d.dot(d)
        }
    };
    items.sort_by(|a, b| key(b).total_cmp(&key(a)).then(a.id.cmp(&b.id)));
    culled
}

/// What decides whether two sorted items can share one instanced draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawKey {
    /// The registered material, or `None` for the default pipelines.
    pub source: Option<MaterialId>,
    /// The source draws back faces first, so its instances never merge.
    pub two_sided: bool,
    pub bin: u32,
    /// `(first_index, index_count, base_vertex)`.
    pub mesh: (u32, u32, i32),
}

/// Runs of adjacent sorted items that draw as one instanced draw: the same key, from a one-sided
/// source. `(start, len)` in the sorted order.
pub fn runs(keys: &[DrawKey]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < keys.len() {
        let mut end = start + 1;
        if !keys[start].two_sided {
            while end < keys.len() && keys[end] == keys[start] {
                end += 1;
            }
        }
        out.push((start, end - start));
        start = end;
    }
    out
}

/// The CPU copy of `TRANSLUCENT_WGSL`, term for term: the goldens' reference.
pub mod twin {
    use euc_math::Vec3;

    use std::f32::consts::PI;

    use super::{ForwardLight, OPTION_BLEND_SHIFT, OPTION_LIT, OPTION_PRESERVE_SPECULAR};

    fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
    }

    fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
        [a[0] * s, a[1] * s, a[2] * s]
    }

    fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
        [
            a[0] * (1.0 - t) + b[0] * t,
            a[1] * (1.0 - t) + b[1] * t,
            a[2] * (1.0 - t) + b[2] * t,
        ]
    }

    /// `tl_brdf`: euc_lighting's `brdf_cos` split into (diffuse, specular), each times n·l.
    pub fn brdf(
        n: Vec3,
        v: Vec3,
        l: Vec3,
        base: [f32; 3],
        roughness: f32,
        metallic: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let nl = n.dot(l).max(0.0);
        if nl <= 0.0 {
            return ([0.0; 3], [0.0; 3]);
        }
        let nv = n.dot(v).abs().max(1e-4);
        let h = (v + l).normalize_or_zero();
        let nh = n.dot(h).clamp(0.0, 1.0);
        let vh = v.dot(h).clamp(0.0, 1.0);
        let roughness = roughness.clamp(0.045, 1.0);
        let a = roughness * roughness;
        let a2 = a * a;
        let f = (nh * a2 - nh) * nh + 1.0;
        let d = a2 / (PI * f * f);
        let gv = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
        let gl = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
        let vis = 0.5 / (gv + gl).max(1e-5);
        let f0 = mix([0.04; 3], base, metallic);
        let w = (1.0 - vh).powf(5.0);
        let fresnel = add(f0, scale([1.0 - f0[0], 1.0 - f0[1], 1.0 - f0[2]], w));
        (
            scale(base, (1.0 - metallic) / PI * nl),
            scale(fresnel, d * vis * nl),
        )
    }

    /// `tl_env_brdf`: Karis' analytic fit.
    pub fn env_brdf(f0: [f32; 3], roughness: f32, nv: f32) -> [f32; 3] {
        let c0 = [-1.0, -0.0275, -0.572, 0.022];
        let c1 = [1.0, 0.0425, 1.04, -0.04];
        let r: [f32; 4] = std::array::from_fn(|i| roughness * c0[i] + c1[i]);
        let a004 = (r[0] * r[0]).min((-9.28 * nv).exp2()) * r[0] + r[1];
        let ab = [-1.04 * a004 + r[2], 1.04 * a004 + r[3]];
        [
            f0[0] * ab[0] + ab[1],
            f0[1] * ab[0] + ab[1],
            f0[2] * ab[0] + ab[1],
        ]
    }

    pub fn sky_radiance(light: &ForwardLight, d: Vec3) -> [f32; 3] {
        if d.y >= 0.0 {
            light.sky_up
        } else {
            light.sky_down
        }
    }

    pub fn sky_irradiance(light: &ForwardLight, n: Vec3) -> [f32; 3] {
        let t = 0.5 + 0.5 * n.y.clamp(-1.0, 1.0);
        scale(
            add(scale(light.sky_up, t), scale(light.sky_down, 1.0 - t)),
            PI,
        )
    }

    /// A translucent surface at one pixel.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Surface {
        pub base_color: [f32; 3],
        pub roughness: f32,
        pub metallic: f32,
        pub emissive: [f32; 3],
        pub opacity: f32,
        /// Unit; facing the viewer on two-sided back faces.
        pub normal: Vec3,
        /// Unit, from the surface to the camera.
        pub view_dir: Vec3,
    }

    /// `translucent_shade`: premultiplied colour. `light` as packed (the first four non-zero
    /// directions, normalised).
    pub fn shade(light: &ForwardLight, s: &Surface, options: u32) -> [f32; 4] {
        let a = s.opacity.clamp(0.0, 1.0);
        let base = s.base_color.map(|c| c.clamp(0.0, 1.0));
        let emissive = s.emissive.map(|c| c.max(0.0));
        let mut diffuse = base;
        let mut specular = [0.0; 3];
        let mut reflectance = 0.0;
        if options & OPTION_LIT != 0 {
            let (n, v) = (s.normal, s.view_dir);
            let roughness = s.roughness.clamp(0.0, 1.0);
            let metallic = s.metallic.clamp(0.0, 1.0);
            diffuse = [0.0; 3];
            for d in light.packed() {
                let l = Vec3::new(-d.direction.x, -d.direction.y, -d.direction.z);
                let (bd, bs) = brdf(n, v, l, base, roughness, metallic);
                diffuse = add(diffuse, mul(bd, d.color));
                specular = add(specular, mul(bs, d.color));
            }
            let nv = n.dot(v).max(1e-4);
            let f0 = mix([0.04; 3], base, metallic);
            let env = env_brdf(f0, roughness, nv);
            diffuse = add(
                diffuse,
                scale(mul(sky_irradiance(light, n), base), (1.0 - metallic) / PI),
            );
            // reflect(-v, n)
            let r = n * (2.0 * n.dot(v)) - v;
            specular = add(specular, mul(sky_radiance(light, r), env));
            reflectance = ((env[0] + env[1] + env[2]) / 3.0).clamp(0.0, 1.0);
        }
        let all = add(add(diffuse, specular), emissive);
        if (options >> OPTION_BLEND_SHIFT) & 3 == 1 {
            let c = scale(all, a);
            return [c[0], c[1], c[2], 0.0];
        }
        if options & OPTION_PRESERVE_SPECULAR != 0 {
            let c = add(add(scale(diffuse, a), specular), emissive);
            return [c[0], c[1], c[2], a + (1.0 - a) * reflectance];
        }
        let c = scale(all, a);
        [c[0], c[1], c[2], a]
    }

    /// Premultiplied over: (src.rgb + dst.rgb (1 − src.a), src.a + dst.a (1 − src.a)).
    pub fn over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
        std::array::from_fn(|i| src[i] + dst[i] * (1.0 - src[3]))
    }
}

struct TranslucentGpu {
    fallback: BinPipelines,
    layout: BindGroupLayout,
}

/// Blends translucent surfaces over the lit HDR, tested against the opaque depth (REND-07).
#[derive(Default)]
pub struct TranslucencyFeature {
    gpu: Option<TranslucentGpu>,
    /// Per view: the sorted list buffer, its capacity in entries and the frame it was last used.
    lists: BTreeMap<ViewId, (Buffer, u32, u64)>,
    frame: Option<u64>,
    instances: u64,
    fallback: u64,
    culled: u64,
    draws: u64,
}

impl TranslucencyFeature {
    pub const NAME: &'static str = "renderer.translucency";

    pub fn new() -> Self {
        Self::default()
    }
}

/// One instanced draw of the pass.
#[derive(Clone, Copy, Debug)]
struct Run {
    pipelines: BinPipelines,
    back_faces: Option<BinPipelines>,
    group: Option<euc_rhi::BindGroup>,
    bin: u32,
    mesh: (u32, u32, i32),
    first: u32,
    count: u32,
}

impl RenderFeature for TranslucencyFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Blends translucent surfaces over the lit HDR, tested against the opaque depth.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Translucency, SCENE_HDR, UseKind::Modify),
            ResourceUse::new(InsertionPoint::Translucency, GBUFFER_DEPTH, UseKind::Read),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&translucent_layout_desc())?;
        let source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}{FORWARD_LIGHT_WGSL}{TRANSLUCENT_WGSL}{TRANSLUCENT_DEFAULT_WGSL}"
        );
        let layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let make = |bin: u32| {
            let skinned = bin_is_skinned(bin);
            let vertex = if skinned { "vs_skinned" } else { "vs_static" };
            let mirrored = if bin_is_mirrored(bin) {
                ".mirrored"
            } else {
                ""
            };
            let path = if skinned { "skinned" } else { "static" };
            let mut desc = GraphicsPipelineDesc::new(
                format!("renderer.translucent.{path}{mirrored}"),
                ctx.shaders.stage(&source, vertex),
            );
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_translucent_default"));
            desc.vertex_buffers = vec![vertex_layout(skinned)];
            desc.raster = RasterState {
                cull: CullMode::Back,
                front_face: bin_front_face(bin),
                ..RasterState::default()
            };
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, false));
            desc.color_targets = vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )];
            desc.layouts = layouts.clone();
            ready_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let fallback = [make(0)?, make(1)?, make(2)?, make(3)?];
        self.gpu = Some(TranslucentGpu { fallback, layout });
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if self.frame != Some(ctx.frame) {
            self.frame = Some(ctx.frame);
            (self.instances, self.fallback, self.culled, self.draws) = (0, 0, 0, 0);
            // Lists of views not built for two frames go.
            let device = ctx.device;
            self.lists.retain(|_, (buffer, _, used)| {
                let keep = ctx.frame.saturating_sub(*used) <= 2;
                if !keep {
                    device.destroy_buffer(*buffer);
                }
                keep
            });
        }
        let Some(gpu) = &self.gpu else { return };
        if view.kind == ViewKind::Shadow
            || graph.texture(SCENE_HDR).is_none()
            || graph.texture(GBUFFER_DEPTH).is_none()
        {
            return;
        }
        let scene: &GpuScene = ctx.scene;
        let origin = scene.origin();
        let eye = view.position.relative_to(origin);
        let forward = view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        let orthographic = matches!(view.projection, Projection::Orthographic { .. });
        let planes = view.view_proj(origin).frustum_planes();
        let mut items = Vec::new();
        let mut info = BTreeMap::new();
        for (slot, geometry, flags) in scene.draw_items() {
            if flags & FLAG_HIDDEN != 0 {
                continue;
            }
            let Some(material) = scene.slot_material(slot) else {
                continue;
            };
            if scene.uploaded_material_flags(material) & MATERIAL_FLAG_TRANSLUCENT == 0 {
                continue;
            }
            let Some(range) = scene.meshes().lod_range(geometry, 0) else {
                continue;
            };
            let (Some((centre, radius)), Some(id)) =
                (scene.slot_bounds(slot), scene.slot_instance(slot))
            else {
                continue;
            };
            let bin = bin_of(range.skinned, flags & FLAG_MIRRORED != 0);
            let mesh = (range.first_index, range.index_count, range.base_vertex);
            info.insert(slot, (material, bin, mesh));
            items.push(SortItem {
                slot,
                id,
                centre,
                radius,
            });
        }
        self.culled += order(eye, forward, orthographic, &planes, &mut items) as u64;
        if items.is_empty() {
            return;
        }
        let keys: Vec<DrawKey> = items
            .iter()
            .map(|item| {
                let (material, bin, mesh) = info[&item.slot];
                let draw = scene.translucent_draw(material);
                DrawKey {
                    source: draw.map(|_| material),
                    two_sided: draw.is_some_and(|d| d.back_faces.is_some()),
                    bin,
                    mesh,
                }
            })
            .collect();
        let runs: Vec<Run> = runs(&keys)
            .into_iter()
            .map(|(start, len)| {
                let key = keys[start];
                let draw = key.source.and_then(|m| scene.translucent_draw(m));
                Run {
                    pipelines: draw.map_or(gpu.fallback, |d| d.pipelines),
                    back_faces: draw.and_then(|d| d.back_faces),
                    group: draw.map(|d| d.bind_group),
                    bin: key.bin,
                    mesh: key.mesh,
                    first: start as u32,
                    count: len as u32,
                }
            })
            .collect();
        self.instances += items.len() as u64;
        self.fallback += keys.iter().filter(|k| k.source.is_none()).count() as u64;
        self.draws += runs
            .iter()
            .map(|r| 1 + r.back_faces.is_some() as u64)
            .sum::<u64>();

        // This view's list buffer, grown to the next power of two.
        let device = ctx.device;
        let needed = (items.len() as u32).next_power_of_two().max(64);
        let entry = self.lists.get(&view.id).copied();
        let buffer = match entry {
            Some((buffer, capacity, _)) if capacity >= needed => buffer,
            _ => {
                if let Some((old, _, _)) = entry {
                    device.destroy_buffer(old);
                }
                let Ok(buffer) = device.create_buffer(&BufferDesc::new(
                    format!("renderer.translucent_list{}", view.id.0),
                    needed as u64 * 4,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                )) else {
                    self.lists.remove(&view.id);
                    return;
                };
                buffer
            }
        };
        let capacity = entry.map_or(needed, |(_, c, _)| c.max(needed));
        self.lists.insert(view.id, (buffer, capacity, ctx.frame));
        let bytes: Vec<u8> = items.iter().flat_map(|i| i.slot.to_le_bytes()).collect();
        if device.write_buffer(buffer, 0, &bytes).is_err() {
            return;
        }
        graph.import_buffer(TRANSLUCENT_LIST, buffer, AccessScope::COPY_DST);

        let scene_group = ctx.scene_group;
        let view_layout = ctx.view_layout;
        let layout = gpu.layout;
        let light = scene.forward_light_buffer();
        let vertices = [
            scene.meshes().static_vertices(),
            scene.meshes().skinned_vertices(),
        ];
        let indices = scene.meshes().indices();
        graph.add_pass(
            "renderer.translucency",
            InsertionPoint::Translucency,
            PassKind::Raster,
            move |pass| {
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Load, StoreOp::Store);
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_test(depth);
                }
                let list = pass
                    .buffer(TRANSLUCENT_LIST)
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                Box::new(move |ctx| {
                    let (Some(list), Some(view)) =
                        (list.and_then(|b| ctx.buffer(b)), ctx.view_uniforms())
                    else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    for run in &runs {
                        let bin = run.bin as usize;
                        let passes = run
                            .back_faces
                            .map(|b| b[bin])
                            .into_iter()
                            .chain([run.pipelines[bin]]);
                        for pipeline in passes {
                            ctx.encoder.set_pipeline(pipeline);
                            ctx.encoder.bind_transient(
                                0,
                                &BindGroupDesc::sequential(
                                    "renderer.view",
                                    view_layout,
                                    vec![BindingResource::buffer(view)],
                                ),
                            );
                            ctx.encoder.set_bind_group(1, scene_group);
                            ctx.encoder.bind_transient(
                                2,
                                &BindGroupDesc {
                                    label: "renderer.translucent".into(),
                                    layout,
                                    entries: vec![
                                        BindGroupEntry {
                                            binding: 0,
                                            resource: BindingResource::buffer(list),
                                        },
                                        BindGroupEntry {
                                            binding: 2,
                                            resource: BindingResource::buffer(light),
                                        },
                                    ],
                                },
                            );
                            if let Some(group) = run.group {
                                ctx.encoder.set_bind_group(3, group);
                            }
                            ctx.encoder.set_vertex_buffer(
                                0,
                                vertices[bin_is_skinned(run.bin) as usize],
                                0,
                            );
                            ctx.encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                            let (first_index, index_count, base_vertex) = run.mesh;
                            ctx.encoder.draw_indexed(
                                index_count,
                                run.count,
                                first_index,
                                base_vertex,
                                run.first,
                            );
                        }
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("translucent.instances", self.instances),
            ("translucent.fallback", self.fallback),
            ("translucent.culled", self.culled),
            ("translucent.draws", self.draws),
        ]
    }
}

// Every bin has a pipeline.
const _: () = assert!(DRAW_BINS == 4);

#[cfg(test)]
mod tests {
    use super::twin::{self, Surface};
    use super::*;
    use crate::scene::InstanceId;

    fn item(slot: u32, id: InstanceId, centre: Vec3) -> SortItem {
        SortItem {
            slot,
            id,
            centre,
            radius: 0.5,
        }
    }

    /// Ids 0, 1, 2... from a scene, since ids have no public constructor.
    fn ids(n: usize) -> Option<Vec<InstanceId>> {
        let device = euc_rhi::Device::headless().ok()?;
        let mut scene = GpuScene::new(&device, 64).ok()?;
        let mesh = scene
            .meshes_mut()
            .upload(&device, &crate::MeshData::cube(0.5))
            .ok()?;
        let geometry = scene.meshes_mut().single(mesh).ok()?;
        (0..n)
            .map(|_| {
                scene
                    .spawn(crate::InstanceDesc::new(
                        geometry,
                        euc_math::WorldPos::ORIGIN,
                    ))
                    .ok()
            })
            .collect()
    }

    const OPEN: [[f32; 4]; 6] = [[0.0, 0.0, 0.0, 1.0]; 6];

    #[test]
    fn order_is_far_to_near_with_id_ties() {
        let Some(id) = ids(4) else { return };
        let eye = Vec3::new(0.0, 0.0, 0.0);
        let forward = Vec3::new(0.0, 0.0, -1.0);
        // A is farther by distance (√10 > 2) and nearer by view depth (1 < 2).
        let a = item(0, id[0], Vec3::new(3.0, 0.0, -1.0));
        let b = item(1, id[1], Vec3::new(0.0, 0.0, -2.0));
        let mut items = vec![b, a];
        assert_eq!(order(eye, forward, false, &OPEN, &mut items), 0);
        assert_eq!(items, [a, b]);
        // Orthographic views order by view depth.
        let mut items = vec![a, b];
        order(eye, forward, true, &OPEN, &mut items);
        assert_eq!(items, [b, a]);
        // Equal distance: the lower id first, whatever the slot order.
        let c = item(5, id[3], Vec3::new(0.0, 2.0, 0.0));
        let d = item(9, id[2], Vec3::new(0.0, -2.0, 0.0));
        let mut items = vec![c, d];
        order(eye, forward, false, &OPEN, &mut items);
        assert_eq!(items, [d, c]);
        // Turning in place changes no perspective order.
        let turned = Vec3::new(1.0, 0.0, 0.0);
        let mut items = vec![b, a];
        order(eye, turned, false, &OPEN, &mut items);
        assert_eq!(items, [a, b]);
        // x ≥ 1 is inside: a sphere wholly at x < 1 − r is culled, one straddling kept.
        let mut planes = OPEN;
        planes[0] = [1.0, 0.0, 0.0, -1.0];
        let out = item(2, id[2], Vec3::new(0.4, 0.0, -1.0));
        let straddle = item(3, id[3], Vec3::new(0.6, 0.0, -1.0));
        let mut items = vec![out, straddle];
        assert_eq!(order(eye, forward, false, &planes, &mut items), 1);
        assert_eq!(items, [straddle]);
    }

    #[test]
    fn runs_merge_only_adjacent_one_sided_draws() {
        let key = |source: Option<u32>, two_sided: bool, bin: u32, mesh: u32| DrawKey {
            source: source.map(MaterialId),
            two_sided,
            bin,
            mesh: (mesh, 36, 0),
        };
        let a = key(None, false, 0, 0);
        let keys = [
            a,
            a,
            key(None, false, 0, 6), // another mesh
            key(None, false, 2, 6), // another bin
            key(Some(1), true, 0, 0),
            key(Some(1), true, 0, 0), // two-sided: never merged
            a,                        // equal to the first, but not adjacent
        ];
        assert_eq!(
            runs(&keys),
            [(0, 2), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1)]
        );
        assert_eq!(runs(&[]), []);
    }

    fn light() -> ForwardLight {
        crate::DirectionalLight::default().forward_light()
    }

    fn surface(opacity: f32) -> Surface {
        Surface {
            base_color: [0.2, 0.5, 0.9],
            roughness: 0.35,
            metallic: 0.0,
            emissive: [0.04, 0.02, 0.0],
            opacity,
            normal: Vec3::new(0.0, 0.6, 0.8),
            view_dir: Vec3::new(0.0, 0.0, 1.0),
        }
    }

    #[test]
    fn twin_shade_modes() {
        let l = light();
        let s = surface(0.3);
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= 1e-6);
        // Unlit with preserve: (base a + E, a).
        let unlit = twin::shade(&l, &s, OPTION_PRESERVE_SPECULAR);
        assert!(close(
            unlit,
            [0.2 * 0.3 + 0.04, 0.5 * 0.3 + 0.02, 0.9 * 0.3, 0.3]
        ));
        // Additive has alpha 0.
        assert_eq!(twin::shade(&l, &s, OPTION_LIT | OPTION_ADDITIVE)[3], 0.0);
        // Alpha without preserve scales everything by a.
        let full = twin::shade(&l, &surface(1.0), OPTION_LIT);
        let plain = twin::shade(&l, &s, OPTION_LIT);
        assert!(close(
            plain,
            [full[0] * 0.3, full[1] * 0.3, full[2] * 0.3, 0.3]
        ));
        // At a = 1 the default is D + S + E with alpha 1, like the no-preserve shade.
        let opaque = twin::shade(&l, &surface(1.0), DEFAULT_OPTIONS);
        assert!(close(opaque, full), "{opaque:?} {full:?}");
        // Preserve at a = 0 is (S, F̄): only reflection and emission, alpha the reflected share.
        let clear = twin::shade(&l, &surface(0.0), DEFAULT_OPTIONS);
        assert!(clear[3] > 0.0 && clear[3] < 0.2, "{clear:?}");
        assert!(clear[2] > 0.0);
        // env_brdf stays in [0, 1].
        for r in 0..=10 {
            for v in 1..=10 {
                for f0 in [[0.04; 3], [1.0; 3], [0.9, 0.5, 0.1]] {
                    let e = twin::env_brdf(f0, r as f32 / 10.0, v as f32 / 10.0);
                    assert!(e.iter().all(|c| (0.0..=1.0).contains(c)), "{e:?}");
                }
            }
        }
    }

    #[test]
    fn forward_light_packs_like_the_wgsl() {
        let d = |x: f32, c: f32| ForwardDirectional {
            direction: Vec3::new(x, -2.0, 0.0),
            color: [c, c * 2.0, c * 3.0],
        };
        let zero = ForwardDirectional {
            direction: Vec3::new(0.0, 0.0, 0.0),
            color: [9.0; 3],
        };
        let light = ForwardLight {
            directional: vec![
                d(0.0, 1.0),
                zero,
                d(1.0, 2.0),
                d(2.0, 3.0),
                d(3.0, 4.0),
                d(4.0, 5.0),
            ],
            sky_up: [0.1, 0.2, 0.3],
            sky_down: [0.4, 0.5, 0.6],
        };
        let bytes = light.to_bytes();
        assert_eq!(bytes.len() as u64, ForwardLight::BYTES);
        let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        let float = |i: usize| f32::from_bits(word(i));
        // counts.x: at most four, the zero direction skipped.
        assert_eq!((word(0), word(1), word(2), word(3)), (4, 0, 0, 0));
        assert_eq!(
            [float(4), float(5), float(6), float(7)],
            [0.1, 0.2, 0.3, 0.0]
        );
        assert_eq!([float(8), float(9), float(10)], [0.4, 0.5, 0.6]);
        // dirs[0] at byte 48: the first light, normalised; its colour at 64.
        assert_eq!([float(12), float(13), float(14)], [0.0, -1.0, 0.0]);
        assert_eq!([float(16), float(17), float(18)], [1.0, 2.0, 3.0]);
        // dirs[1] is the third given light (the zero one was skipped); dirs[3] the fifth.
        assert_eq!([float(24), float(25), float(26)], [2.0, 4.0, 6.0]);
        assert_eq!([float(40), float(41), float(42)], [4.0, 8.0, 12.0]);
        let empty = ForwardLight::default().to_bytes();
        assert!(empty.iter().all(|&b| b == 0));
    }

    #[test]
    fn deferred_light_maps_to_the_forward_light() {
        let light = crate::DirectionalLight::default();
        let f = light.forward_light();
        assert_eq!(f.directional.len(), 1);
        assert_eq!(f.directional[0].direction, light.direction);
        assert_eq!(
            f.directional[0].color,
            light.color.map(|c| c * light.illuminance)
        );
        let ambient = light.ambient.map(|c| c * light.ambient_intensity);
        assert_eq!((f.sky_up, f.sky_down), (ambient, ambient));
        // Diffuse ambient on a non-metal: irradiance × base / π is ambient × base.
        let n = Vec3::new(0.3, 0.8, 0.5).normalize_or_zero();
        let e = twin::sky_irradiance(&f, n);
        for c in 0..3 {
            assert!((e[c] / std::f32::consts::PI - ambient[c]).abs() < 1e-6);
        }
    }

    #[test]
    fn option_constants_match_the_wgsl() {
        let constant = |name: &str| -> u32 {
            let prefix = format!("const {name}: u32 = ");
            crate::shaders::TRANSLUCENT_WGSL
                .lines()
                .find_map(|l| l.trim().strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{name} is not in TRANSLUCENT_WGSL"))
                .trim_end_matches("u;")
                .parse()
                .unwrap()
        };
        assert_eq!(constant("TRANSLUCENT_LIT"), OPTION_LIT);
        assert_eq!(constant("TRANSLUCENT_BLEND_SHIFT"), OPTION_BLEND_SHIFT);
        assert_eq!(
            constant("TRANSLUCENT_PRESERVE_SPECULAR"),
            OPTION_PRESERVE_SPECULAR
        );
        assert_eq!(constant("TRANSLUCENT_DEFAULT_OPTIONS"), DEFAULT_OPTIONS);
    }
}
