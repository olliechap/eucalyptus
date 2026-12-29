//! The built-in features: direct draws, the deferred path (thin G-buffer, one directional light
//! plus ambient into HDR, tonemap), shadow depth for shadow views, debug views and sprites.
//!
//! The G-buffer, at 32 bytes per pixel of colour targets plus depth:
//!
//! | Name | Format | Content |
//! |---|---|---|
//! | [`GBUFFER_ALBEDO`] | `Rgba8UnormSrgb` | base colour; alpha is material occlusion (1 is none) |
//! | [`GBUFFER_NORMAL`] | `Rgba16Float` | octahedral normal (xy), roughness, metallic or the model's slot |
//! | [`GBUFFER_EMISSIVE`] | `Rgba16Float` | emitted radiance; alpha is the model word |
//! | [`GBUFFER_MOTION`] | `Rg16Float` | screen-UV motion since last frame |
//! | [`GBUFFER_IDS`] | `R32Uint` | `slot + 1` in bits 0..28, LOD in bits 28..32 |
//! | [`GBUFFER_DEPTH`] | `Depth32Float` | reverse-Z depth |
//!
//! The model word (CHAR-02) is `gbuffer.emissive` alpha: `id | param << 4`, an integer in
//! `0..=2047`, exact through f16. Bits 0..4 are the shading-model id ([`SHADING_MODEL_STANDARD`]
//! 0, ids 1 to 14 registered through `euc_materials`, [`SHADING_MODEL_EXTENDED`] 15 reserved for
//! the extended target), bits 4..11 the model's parameter. The G-buffer clears emissive to zero,
//! so empty pixels and sky decode as the standard model, and the standard model writes `+0.0`.
//! The standard model's parameter says what the weather may not lay on a pixel that has no
//! instance id, and so no material to ask (ENV-35): bits 0 to 2 the share that refuses water and
//! bits 3 to 5 the share that refuses snow, in sevenths, and bit 6 no puddles
//! ([`crate::refusal_param`], [`crate::PARAM_NO_PUDDLES`]). 0 refuses nothing. Terrain, foliage and
//! impostors write it; where there is an instance id it is not read.
//! Only G-buffer encoders write alpha; decals write emissive RGB only. Readers decode it with
//! [`GBUFFER_MODEL_WGSL`] after a `textureLoad`, and nothing blends, filters, downsamples or
//! averages it: a pass that gathers neighbours decodes each tap. Every model keeps the shading
//! normal in `normal.xy` and roughness in `normal.z`; `normal.w` is metallic unless the model
//! uses it as its slot ([`crate::ShadingModelDesc::uses_metallic_slot`]), and readers that do
//! not evaluate the model read metallic through `gb_metallic` ([`GBUFFER_METALLIC_WGSL`]).
//!
//! Scene draws are indirect. Each view reads three buffers by name: [`DRAW_ARGS`] (indexed
//! indirect args, 20 bytes each, bin `b` starting at entry `b * stride`), [`DRAW_COUNTS`] (one
//! `u32` per bin) and [`DRAW_VISIBLE`] (entry `first_instance + i` is `slot | lod << 28`). The
//! bins are the counts' words, and `stride`, the draws a bin has room for, is the arguments'
//! entries over the bins ([`draw_stride`]): [`crate::GpuScene::capacity`] for
//! [`DirectDrawFeature`]'s lists, fewer for `euc_geometry`'s batched ones (GEOM-30). Bin 0 draws static meshes, bin 1 skinned meshes,
//! and bins 2 and 3 the same for mirrored instances ([`crate::FLAG_MIRRORED`]), whose winding a
//! negative-determinant transform reverses: pipelines that cull or read `front_facing` draw them
//! with clockwise front faces (REND-13). Bins 4 to 7 repeat the four for instances of two-sided
//! materials ([`crate::MATERIAL_FLAG_TWO_SIDED`]), which pipelines that cull draw without culling
//! (REND-16).
//! [`DirectDrawFeature`] fills them on the CPU with no culling, one instanced draw per mesh;
//! `euc_geometry` replaces it with GPU culling and LOD selection.
//!
//! This is the deferred path. The visibility buffer's contract is in [`crate::vis`], and its
//! pipeline in [`crate::visbuffer`].
//!
//! Instances whose material has [`crate::MATERIAL_FLAG_FEATURE_DRAWN`] are left out of the
//! G-buffer pass (shadow depth and overdraw still draw them): a material feature such as
//! `euc_materials` draws them into the G-buffer at [`InsertionPoint::MaterialResolve`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_math::Vec3;
use euc_reflect::settings::SettingValue;
use euc_rhi::{
    AccessScope, BindGroup, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    CullMode, DepthState, Device, Format, FrontFace, GraphicsPipelineDesc, IndexFormat, LoadOp,
    PipelineDesc, PipelineHandle, PipelineStatus, PolygonMode, RasterState, RhiError,
    ShaderLibrary, ShaderStages, SpriteDraw, SpriteRenderer, StoreOp, TextureState,
    VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::graph::{
    BufferRead, GraphBuffer, GraphTextureDesc, InsertionPoint, PassBuilder, PassContext, PassKind,
    RenderGraph, TextureRead,
};
use crate::material_sort::{MaterialRun, SORTED_ARGS, SORTED_COUNTS, SORTED_VISIBLE};
use crate::mesh::{
    SKINNED_STRIDE, SKINNED_UV1_OFFSET, STATIC_STRIDE, STATIC_TANGENT_OFFSET, STATIC_UV1_OFFSET,
};
use crate::scene::{GpuScene, FLAG_HIDDEN, FLAG_MIRRORED, MATERIAL_FLAG_TWO_SIDED};
use crate::shaders::{
    DEBUG_WGSL, FULLSCREEN_WGSL, GBUFFER_WGSL, LIGHTING_WGSL, SCENE_WGSL, TIMINGS_WGSL,
    TONEMAP_WGSL, VIEW_WGSL,
};
use crate::translucency::{ForwardDirectional, ForwardLight};
use crate::view::{View, ViewId, ViewKind};
use crate::RenderError;

pub const GBUFFER_ALBEDO: &str = "gbuffer.albedo";
pub const GBUFFER_NORMAL: &str = "gbuffer.normal";
pub const GBUFFER_EMISSIVE: &str = "gbuffer.emissive";
pub const GBUFFER_MOTION: &str = "gbuffer.motion";
pub const GBUFFER_IDS: &str = "gbuffer.ids";
/// The G-buffer's colour targets, in slot order.
pub const GBUFFER_COLORS: [&str; 5] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
];

/// The standard model's id in the model word: metallic-roughness GGX.
pub const SHADING_MODEL_STANDARD: u8 = 0;
/// Reserved: the pixel's real id and parameter are in the extended target (REND-15). Never
/// registered.
pub const SHADING_MODEL_EXTENDED: u8 = 15;
/// Bits of the model word's parameter.
pub const MODEL_PARAM_BITS: u32 = 7;
/// The largest model word.
pub const MODEL_WORD_MAX: u32 = 2047;

/// The model word of `id` and `param`, each clamped to its field, as [`GBUFFER_MODEL_WGSL`]'s
/// `gb_model_word` writes it.
pub const fn model_word(id: u8, param: u32) -> u32 {
    let id = if id > 15 { 15 } else { id as u32 };
    let param = if param > 127 { 127 } else { param };
    id | param << 4
}

/// `(id, param)` of a model word read back as a float, as the WGSL decode does it.
pub fn decode_model_word(alpha: f32) -> (u8, u32) {
    let alpha = if alpha.is_nan() { 0.0 } else { alpha };
    let word = alpha.clamp(0.0, MODEL_WORD_MAX as f32).round() as u32;
    ((word & 15) as u8, word >> 4)
}

/// The model word's encode and decode. Self-contained; include it only where a shader writes
/// or reads the word.
pub const GBUFFER_MODEL_WGSL: &str = r#"
// The model word in gbuffer.emissive alpha (euc_renderer::deferred): id | param << 4.
fn gb_model_word(id: u32, param: u32) -> f32 {
    return f32(min(id, 15u) | (min(param, 127u) << 4u));
}

fn gb_word(e: vec4<f32>) -> u32 {
    return u32(round(clamp(e.a, 0.0, 2047.0)));
}

fn gb_model_id(e: vec4<f32>) -> u32 {
    return gb_word(e) & 15u;
}

fn gb_model_param(e: vec4<f32>) -> u32 {
    return gb_word(e) >> 4u;
}
"#;

/// `gb_metallic(normal, emissive)`: `normal.w` where the pixel's model reads it as metallic, 0
/// where the model uses the slot or is not registered. Needs [`GBUFFER_MODEL_WGSL`] and a
/// `GB_METALLIC_MODELS` mask; [`crate::ShadingModelTable::metallic_wgsl`] declares both but
/// the first.
pub const GBUFFER_METALLIC_WGSL: &str = r#"
fn gb_metallic(nm: vec4<f32>, e: vec4<f32>) -> f32 {
    let id = gb_model_id(e);
    if (id == 0u) {
        return nm.w;
    }
    return select(0.0, nm.w, ((GB_METALLIC_MODELS >> id) & 1u) != 0u);
}
"#;

/// One [`ResourceUse`] of `kind` at `point` for each G-buffer colour target and its depth.
pub fn gbuffer_uses(point: InsertionPoint, kind: UseKind) -> Vec<ResourceUse> {
    GBUFFER_COLORS
        .iter()
        .chain(std::iter::once(&GBUFFER_DEPTH))
        .map(|name| ResourceUse::new(point, name, kind))
        .collect()
}
pub const GBUFFER_DEPTH: &str = "gbuffer.depth";
/// Lit HDR colour, `Rgba16Float`.
pub const SCENE_HDR: &str = "scene.hdr";
/// The view's final image, in the renderer's output format, at [`crate::View::output_size`]. In a
/// window it is the window's own picture, which a pass can write and not read: a feature that
/// changes the finished picture reads `euc_post`'s `POST_GRADED` instead.
pub const OUTPUT: &str = "scene.output";
/// Overdraw counts, `Rgba16Float` (red counts fragments).
pub const OVERDRAW: &str = "debug.overdraw";
/// A shadow view's depth, `Depth32Float`, exported.
pub const SHADOW_DEPTH: &str = "shadow.depth";
pub const DRAW_ARGS: &str = "geometry.draw_args";
pub const DRAW_COUNTS: &str = "geometry.draw_counts";
pub const DRAW_VISIBLE: &str = "geometry.visible";
/// The second occlusion pass's draw lists, laid out like [`DRAW_ARGS`], [`DRAW_COUNTS`] and
/// [`DRAW_VISIBLE`]: instances last frame's depth hid that this frame's does not. When culling
/// creates them, the G-buffer pass draws them again at [`InsertionPoint::MaterialResolve`],
/// over what it drew first and before material features draw.
pub const LATE_DRAW_ARGS: &str = "geometry.late.draw_args";
pub const LATE_DRAW_COUNTS: &str = "geometry.late.draw_counts";
pub const LATE_DRAW_VISIBLE: &str = "geometry.late.visible";
/// Draw bins: static, skinned, mirrored static and mirrored skinned, then the same four for
/// two-sided materials ([`bin_of`]).
pub const DRAW_BINS: u32 = 8;
/// The bins that differ in winding only, `0..WINDING_BINS`: static and skinned, upright and
/// mirrored. Bin `b + WINDING_BINS` is bin `b` for two-sided materials.
pub const WINDING_BINS: u32 = 4;

/// Bins after [`DRAW_BINS`] that a shadow view's cull fills with the draws of instances in their
/// impostor cross-fade band (GEOM-26): bin `DRAW_BINS` static, `DRAW_BINS + 1` skinned. Shadow
/// pipelines neither cull nor read the winding, so two bins hold every fading draw. They are
/// drawn with [`ScenePipelines::shadow_fade`] ([`SceneDraw::record_fading`]); a shadow view's
/// lists hold them only when it fades.
pub const SHADOW_FADE_BINS: u32 = 2;

/// One pipeline per draw bin, in bin order.
pub type BinPipelines = [PipelineHandle; DRAW_BINS as usize];

/// The draw bin of a mesh: skinned adds 1, a mirrored instance adds 2, a two-sided material
/// ([`crate::MATERIAL_FLAG_TWO_SIDED`]) adds 4.
pub const fn bin_of(skinned: bool, mirrored: bool, two_sided: bool) -> u32 {
    skinned as u32 + 2 * mirrored as u32 + WINDING_BINS * two_sided as u32
}

/// True when draw bin `bin` holds skinned meshes.
pub const fn bin_is_skinned(bin: u32) -> bool {
    bin % 2 == 1
}

/// True when draw bin `bin` holds mirrored instances, drawn with clockwise front faces.
pub const fn bin_is_mirrored(bin: u32) -> bool {
    bin % WINDING_BINS >= 2
}

/// True when draw bin `bin` holds instances of two-sided materials, drawn without culling.
pub const fn bin_is_two_sided(bin: u32) -> bool {
    bin >= WINDING_BINS
}

/// How a pipeline that culls back faces culls draw bin `bin`: not at all for two-sided
/// materials.
pub const fn bin_cull(bin: u32) -> CullMode {
    if bin_is_two_sided(bin) {
        CullMode::None
    } else {
        CullMode::Back
    }
}

/// `[static, skinned]` pipelines for every bin, for pipelines that neither cull nor read
/// `front_facing`, which mirroring and two-sidedness do not change.
pub const fn any_winding(pipelines: [PipelineHandle; 2]) -> BinPipelines {
    let [s, k] = pipelines;
    [s, k, s, k, s, k, s, k]
}

/// The four winding bins' pipelines for both sides as well, for pipelines whose culling does
/// not follow the material's flag (a material graph's own cull state, or a pass that draws
/// back faces itself).
pub const fn either_side(pipelines: [PipelineHandle; WINDING_BINS as usize]) -> BinPipelines {
    let [a, b, c, d] = pipelines;
    [a, b, c, d, a, b, c, d]
}

/// The front face of a draw bin's pipelines.
pub const fn bin_front_face(bin: u32) -> FrontFace {
    if bin_is_mirrored(bin) {
        FrontFace::Cw
    } else {
        FrontFace::Ccw
    }
}
/// Bytes per indexed indirect draw.
pub const DRAW_ARGS_STRIDE: u64 = 20;

/// The draws each bin of a [`DRAW_ARGS`] buffer of `args_bytes` bytes has room for, over `bins`
/// bins: bin `b`'s draws start at entry `b * stride` (GEOM-30). The lists' maker publishes it in
/// the buffer's size, so every reader finds the same bins.
pub fn draw_stride(args_bytes: u64, bins: u32) -> u32 {
    (args_bytes / (u64::from(bins.max(1)) * DRAW_ARGS_STRIDE)).clamp(1, u64::from(u32::MAX)) as u32
}

/// What the debug pass shows (`r.debug_view`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DebugView {
    #[default]
    None,
    Albedo,
    Normals,
    RoughnessMetal,
    Depth,
    MotionVectors,
    Emissive,
    InstanceIds,
    LodIds,
    MaterialIds,
    Overdraw,
    /// The material occlusion in the albedo target's alpha, as grey.
    Occlusion,
    /// The mip a texture of [`MIP_REFERENCE_SIZE`] texels would sample, from the surface's UV
    /// derivatives: blue for mip 0 through red for mip 6 and above.
    MipLevel,
    /// Triangle edges in white over the dimmed albedo. Needs `DeviceCaps::wireframe`; without
    /// it, only the dimmed albedo.
    Wireframe,
    /// The lit frame with a bar per timed pass, up to [`MAX_TIMING_BARS`]: its GPU time against
    /// a 60 Hz frame, green under 1 ms, amber under 4 ms, red above.
    GpuTimings,
    /// The shading model in the model word: one colour per id, brighter for a larger
    /// parameter; the standard model is grey.
    ShadingModel,
    /// Virtual texture residency (REND-45): each pixel that samples a virtual texture,
    /// coloured by how many mips coarser than it asks for the page table makes it sample,
    /// from the material's own sample (the visibility buffer's resolve, or its raster draw).
    /// The legend is [`VT_RESIDENCY_LEGEND`], from the Okabe–Ito palette so it reads with any
    /// colour vision: blue resident, sky blue one mip coarser, yellow two, orange more, and
    /// vermillion the texture's fallback colour (nothing of it resident). Every other pixel
    /// is its albedo's grey, dimmed. A pixel sampling several virtual textures shows the worst.
    /// The renderer draws the grey; the virtual texture feature (`euc_renderer_vt`) draws the
    /// colours over it, so without one the view is grey.
    VtResidency,
}

/// [`DebugView::VtResidency`]'s legend: a class's name and its sRGB colour, by class, from
/// resident (0) to the fallback colour (4). Okabe–Ito's blue, sky blue, yellow, orange and
/// vermillion: distinct in lightness and hue for every common colour vision deficiency.
pub const VT_RESIDENCY_LEGEND: [(&str, [u8; 3]); 5] = [
    ("resident", [0, 114, 178]),
    ("one mip coarser", [86, 180, 233]),
    ("two mips coarser", [240, 228, 66]),
    ("three or more mips coarser", [230, 159, 0]),
    ("fallback colour", [213, 94, 0]),
];

/// The texture size the mip level view measures against, in texels per UV unit.
pub const MIP_REFERENCE_SIZE: u32 = 1024;
/// Passes the GPU timings view draws a bar for, at most.
pub const MAX_TIMING_BARS: usize = 16;
/// What the mip level and wireframe views draw the scene into, `Rgba16Float`.
pub const DEBUG_SCENE: &str = "debug.scene";

impl DebugView {
    pub const ALL: [DebugView; 17] = [
        DebugView::None,
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::RoughnessMetal,
        DebugView::Depth,
        DebugView::MotionVectors,
        DebugView::Emissive,
        DebugView::InstanceIds,
        DebugView::LodIds,
        DebugView::MaterialIds,
        DebugView::Overdraw,
        DebugView::Occlusion,
        DebugView::MipLevel,
        DebugView::Wireframe,
        DebugView::GpuTimings,
        DebugView::ShadingModel,
        DebugView::VtResidency,
    ];

    /// The mode number shaders see in `u_view.info.x`.
    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0) as u32
    }

    /// The `r.debug_view` value.
    pub fn key(self) -> &'static str {
        match self {
            DebugView::None => "none",
            DebugView::Albedo => "albedo",
            DebugView::Normals => "normals",
            DebugView::RoughnessMetal => "roughness_metal",
            DebugView::Depth => "depth",
            DebugView::MotionVectors => "motion_vectors",
            DebugView::Emissive => "emissive",
            DebugView::InstanceIds => "instance_ids",
            DebugView::LodIds => "lod_ids",
            DebugView::MaterialIds => "material_ids",
            DebugView::Overdraw => "overdraw",
            DebugView::Occlusion => "occlusion",
            DebugView::MipLevel => "mip_level",
            DebugView::Wireframe => "wireframe",
            DebugView::GpuTimings => "gpu_timings",
            DebugView::ShadingModel => "shading_model",
            DebugView::VtResidency => "vt_residency",
        }
    }

    /// The view's legend, for a view that has one: each colour's meaning and its sRGB colour.
    pub fn legend(self) -> Option<&'static [(&'static str, [u8; 3])]> {
        match self {
            DebugView::VtResidency => Some(&VT_RESIDENCY_LEGEND),
            _ => None,
        }
    }

    /// Parses an `r.debug_view` value. Values for views not built yet return `None`.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == key)
    }
}

/// One directional light and ambient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalLight {
    /// The direction light travels in.
    pub direction: Vec3,
    pub color: [f32; 3],
    /// Scales `color`.
    pub illuminance: f32,
    pub ambient: [f32; 3],
    pub ambient_intensity: f32,
    /// Radiance where nothing was drawn.
    pub sky: [f32; 3],
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            direction: Vec3::new(-0.4, -1.0, -0.3),
            color: [1.0, 0.98, 0.95],
            illuminance: 3.0,
            ambient: [0.6, 0.7, 0.9],
            ambient_intensity: 0.15,
            sky: [0.05, 0.06, 0.08],
        }
    }
}

impl DirectionalLight {
    /// The forward light this light stands for: itself, and a sky of its ambient on both
    /// hemispheres, so forward diffuse ambient equals the deferred path's `ambient × albedo`
    /// for non-metals.
    pub fn forward_light(&self) -> ForwardLight {
        let mut light = ForwardLight::default();
        self.set_forward_light(&mut light);
        light
    }

    /// Makes `light` [`Self::forward_light`], reusing its list (REND-56).
    pub fn set_forward_light(&self, light: &mut ForwardLight) {
        let sky = self.ambient.map(|c| c * self.ambient_intensity);
        light.directional.clear();
        light.directional.push(ForwardDirectional {
            direction: self.direction,
            color: self.color.map(|c| c * self.illuminance),
        });
        light.sky_up = sky;
        light.sky_down = sky;
    }

    fn to_bytes(self) -> [u8; 64] {
        let d = self.direction.normalize_or_zero();
        let values = [
            d.x,
            d.y,
            d.z,
            0.0,
            self.color[0],
            self.color[1],
            self.color[2],
            self.illuminance,
            self.ambient[0],
            self.ambient[1],
            self.ambient[2],
            self.ambient_intensity,
            self.sky[0],
            self.sky[1],
            self.sky[2],
            1.0,
        ];
        let mut out = [0; 64];
        for (bytes, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            bytes.copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Creates a renderer pipeline in the caller: the one helper every feature's fixed pipelines go
/// through (REND-47). Natively the pipeline is `Ready` on return. On a page it may be `Pending`
/// until a later [`Device::poll`] (RHI-34); the handle is returned either way, and the
/// [`crate::Renderer`] holds a feature whose pipelines have not settled out of the frame whole
/// ([`crate::Renderer::ready`], [`crate::FrameReport::pending_features`]). Only `Failed` is an
/// error, here or when a later frame finds it.
///
/// Every handle is also recorded for the feature whose `register` or `prepare` is running, so
/// readiness is collected per feature with nothing for the feature to keep.
pub fn create_pipeline(
    device: &Device,
    shaders: &ShaderLibrary,
    desc: PipelineDesc,
) -> Result<PipelineHandle, RenderError> {
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, shaders);
    match cache.status(handle) {
        PipelineStatus::Ready | PipelineStatus::Pending => {
            if !record_pipeline(handle) && !device.waits_block() {
                unrecorded_on_page(desc.label());
            }
            Ok(handle)
        }
        PipelineStatus::Failed => Err(failed(desc.label(), cache.error(handle))),
    }
}

/// A pipeline that failed to compile, as the error [`create_pipeline`] and the renderer give.
pub(crate) fn failed(label: &str, error: Option<String>) -> RenderError {
    RenderError::Rhi(RhiError::Pipeline(format!(
        "{label}: {}",
        error.unwrap_or_default()
    )))
}

thread_local! {
    /// The handles [`create_pipeline`] made on this thread while [`recording_pipelines`] runs.
    static RECORDING: std::cell::RefCell<Option<Vec<PipelineHandle>>> =
        const { std::cell::RefCell::new(None) };
}

/// Records `handle` for the running recording; false when none runs.
fn record_pipeline(handle: PipelineHandle) -> bool {
    RECORDING.with(|recording| match recording.borrow_mut().as_mut() {
        Some(handles) => {
            handles.push(handle);
            true
        }
        None => false,
    })
}

/// On a page, a pipeline made outside a feature's `register`, `prepare` or `build` is in no feature's
/// readiness, so its draws are skipped while it is `Pending`: said once per label (REND-47's
/// review, F5).
fn unrecorded_on_page(label: &str) {
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut said) = SAID.lock() else {
        return;
    };
    if said.iter().any(|l| l == label) {
        return;
    }
    said.push(label.to_string());
    euc_rhi::report!(
        "renderer: pipeline {label} made outside a feature's register, prepare or build is not held on a page"
    );
}

/// Runs `f`, whose [`create_pipeline`] calls make replacements for pipelines a feature already
/// draws with (a rebuild after a shading-model, setting or hot-reload change): they are not
/// recorded as the feature's own, so they do not hold it, and not reported as unrecorded. The
/// feature keeps drawing with its old pipelines until [`replacement_status`] is `Ready`, then
/// swaps and [`adopt`]s them (the #908 review's G2, amending Q6).
pub fn replacing<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Option<Vec<PipelineHandle>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take().flatten();
            RECORDING.with(|recording| *recording.borrow_mut() = outer);
        }
    }
    let _restore = Restore(Some(
        RECORDING.with(|recording| recording.replace(Some(Vec::new()))),
    ));
    f()
}

/// Records swapped-in replacements as the running feature's own pipelines.
pub fn adopt(handles: &[PipelineHandle]) {
    for &handle in handles {
        record_pipeline(handle);
    }
}

/// Where a set of replacement pipelines stands: `Ready` when all are, `Failed` when one has
/// failed (with its message), else `Pending`.
pub fn replacement_status(
    device: &Device,
    handles: &[PipelineHandle],
) -> (PipelineStatus, Option<String>) {
    let cache = device.pipeline_cache();
    let mut status = PipelineStatus::Ready;
    for &handle in handles {
        match cache.status(handle) {
            PipelineStatus::Failed => return (PipelineStatus::Failed, cache.error(handle)),
            PipelineStatus::Pending => status = PipelineStatus::Pending,
            PipelineStatus::Ready => {}
        }
    }
    (status, None)
}

/// Runs `f` and returns, with its result, the pipelines [`create_pipeline`] made on this thread
/// while it ran. A call inside another's `f` (a renderer a feature makes) gives its handles to
/// the outer one too.
pub(crate) fn recording_pipelines<R>(f: impl FnOnce() -> R) -> (R, Vec<PipelineHandle>) {
    /// Puts the outer recording back, with this one's handles, even if `f` panics (F5).
    struct Restore {
        outer: Option<Option<Vec<PipelineHandle>>>,
        handles: Vec<PipelineHandle>,
    }
    impl Restore {
        /// Once: the handles recorded, and the outer recording back.
        fn finish(&mut self) {
            let Some(outer) = self.outer.take() else {
                return;
            };
            RECORDING.with(|recording| {
                let handles = recording.replace(None).unwrap_or_default();
                *recording.borrow_mut() = outer.map(|mut outer| {
                    outer.extend_from_slice(&handles);
                    outer
                });
                self.handles = handles;
            });
        }
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            self.finish();
        }
    }
    let mut restore = Restore {
        outer: Some(RECORDING.with(|recording| recording.replace(Some(Vec::new())))),
        handles: Vec::new(),
    };
    let result = f();
    restore.finish();
    (result, std::mem::take(&mut restore.handles))
}

fn layout(
    device: &Device,
    label: &str,
    entries: Vec<(ShaderStages, BindingType)>,
) -> Result<BindGroupLayout, RenderError> {
    let entries = entries
        .into_iter()
        .enumerate()
        .map(|(i, (stages, ty))| BindGroupLayoutEntry::new(i as u32, stages, ty))
        .collect();
    Ok(device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))?)
}

/// Scene re-draw pipelines for a debug view (static and skinned, either winding), culling
/// nothing and depth-tested against the G-buffer depth without writing it: `fragment` of
/// [`GBUFFER_WGSL`] into one `Rgba16Float` target, in `polygon` mode.
fn debug_scene_pipelines(
    device: &Device,
    shaders: &ShaderLibrary,
    layouts: &[BindGroupLayout],
    label: &str,
    fragment: &str,
    polygon: PolygonMode,
) -> Result<BinPipelines, RenderError> {
    let source = format!("{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}");
    let make = |skinned: bool| {
        let path = if skinned { "skinned" } else { "static" };
        let mut desc = GraphicsPipelineDesc::new(
            format!("{label}.{path}"),
            shaders.stage(&source, &format!("vs_{path}")),
        );
        desc.fragment = Some(shaders.stage(&source, fragment));
        desc.vertex_buffers = vec![vertex_layout(skinned)];
        desc.raster = RasterState {
            cull: CullMode::None,
            polygon,
            ..RasterState::default()
        };
        // Lines sit on their own triangles' depth; a nudge towards the camera (reverse-Z)
        // keeps them from losing the test to it.
        let lines = polygon == PolygonMode::Line;
        desc.depth = Some(DepthState {
            bias: if lines { 4 } else { 0 },
            bias_slope_scale: if lines { 1.0 } else { 0.0 },
            ..DepthState::reverse_z(Format::Depth32Float, false)
        });
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
        desc.layouts = layouts.to_vec();
        create_pipeline(device, shaders, PipelineDesc::Graphics(desc))
    };
    Ok(any_winding([make(false)?, make(true)?]))
}

pub(crate) fn vertex_layout(skinned: bool) -> VertexBufferLayout {
    let mut attributes = vec![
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
    ];
    if !skinned {
        attributes.push(VertexAttribute {
            location: 3,
            format: VertexFormat::Float32x4,
            offset: STATIC_TANGENT_OFFSET,
        });
    }
    if skinned {
        attributes.push(VertexAttribute {
            location: 3,
            format: VertexFormat::Uint16x4,
            offset: 32,
        });
        attributes.push(VertexAttribute {
            location: 4,
            format: VertexFormat::Float32x4,
            offset: 40,
        });
    }
    // The second UV set: location 4 on static vertices, 5 on skinned ones.
    attributes.push(VertexAttribute {
        location: if skinned { 5 } else { 4 },
        format: VertexFormat::Float32x2,
        offset: if skinned {
            SKINNED_UV1_OFFSET
        } else {
            STATIC_UV1_OFFSET
        },
    });
    VertexBufferLayout {
        stride: if skinned {
            SKINNED_STRIDE
        } else {
            STATIC_STRIDE
        },
        step: VertexStepMode::Vertex,
        attributes,
    }
}

/// Slope-scaled raster depth bias of shadow pipelines: depth offset per unit of depth slope
/// across a texel. Grazing surfaces get the most.
pub const SHADOW_SLOPE_BIAS: f32 = 2.0;

/// Constant raster depth bias of shadow pipelines, in the depth format's smallest steps.
pub const SHADOW_CONSTANT_BIAS: i32 = 0;

/// Pipelines that draw the GPU scene through the indirect draw buffers.
#[derive(Clone, Copy, Debug)]
pub struct ScenePipelines {
    /// G-buffer pipelines, one per draw bin.
    pub gbuffer: BinPipelines,
    /// Depth only, for the depth prepass.
    pub depth: BinPipelines,
    /// Depth only with slope-scaled raster bias ([`SHADOW_SLOPE_BIAS`]), for shadow views.
    pub shadow: BinPipelines,
    /// [`Self::shadow`] with a fragment stage that leaves an impostor's texels, for the
    /// fading bins of shadow views ([`SHADOW_FADE_BINS`]).
    pub shadow_fade: BinPipelines,
    /// Additive fragment counting into [`OVERDRAW`].
    pub overdraw: BinPipelines,
    /// Group 2: the visible list.
    pub draw_layout: BindGroupLayout,
    pub view_layout: BindGroupLayout,
}

impl ScenePipelines {
    pub fn new(
        device: &Device,
        shaders: &ShaderLibrary,
        view_layout: BindGroupLayout,
        scene_layout: BindGroupLayout,
    ) -> Result<Self, RenderError> {
        let draw_layout = layout(
            device,
            "renderer.visible",
            vec![(ShaderStages::VERTEX, BindingType::STORAGE_READ)],
        )?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_WGSL}");
        let layouts = vec![view_layout, scene_layout, draw_layout];
        let make = |label: &str,
                    bin: u32,
                    fragment: Option<&str>,
                    targets: Vec<ColorTarget>,
                    depth: Option<DepthState>,
                    cull: CullMode| {
            let skinned = bin_is_skinned(bin);
            // The G-buffer pipelines skip instances whose material a feature draws or that are
            // translucent; depth-only and shadow pipelines skip translucent ones; overdraw counts
            // every fragment.
            let path = if skinned { "skinned" } else { "static" };
            let vertex = match fragment {
                Some("fs_gbuffer") => format!("vs_{path}_default"),
                None | Some("fs_shadow_fade") => format!("vs_{path}_opaque"),
                Some(_) => format!("vs_{path}"),
            };
            let mirrored = if bin_is_mirrored(bin) {
                ".mirrored"
            } else {
                ""
            };
            let sides = if bin_is_two_sided(bin) {
                ".two_sided"
            } else {
                ""
            };
            let mut desc = GraphicsPipelineDesc::new(
                format!(
                    "{label}.{}{mirrored}{sides}",
                    if skinned { "skinned" } else { "static" }
                ),
                shaders.stage(&source, &vertex),
            );
            desc.fragment = fragment.map(|entry| shaders.stage(&source, entry));
            desc.vertex_buffers = vec![vertex_layout(skinned)];
            desc.raster = RasterState {
                cull,
                front_face: bin_front_face(bin),
                ..RasterState::default()
            };
            desc.depth = depth;
            desc.color_targets = targets;
            desc.layouts = layouts.clone();
            create_pipeline(device, shaders, PipelineDesc::Graphics(desc))
        };
        let gbuffer_targets = vec![
            ColorTarget::new(Format::Rgba8UnormSrgb),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rgba16Float),
            ColorTarget::new(Format::Rg16Float),
            ColorTarget::new(Format::R32Uint),
        ];
        let depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
        let gbuffer_bin = |bin: u32| {
            make(
                "renderer.gbuffer",
                bin,
                Some("fs_gbuffer"),
                gbuffer_targets.clone(),
                depth,
                bin_cull(bin),
            )
        };
        let gbuffer = [
            gbuffer_bin(0)?,
            gbuffer_bin(1)?,
            gbuffer_bin(2)?,
            gbuffer_bin(3)?,
            gbuffer_bin(4)?,
            gbuffer_bin(5)?,
            gbuffer_bin(6)?,
            gbuffer_bin(7)?,
        ];
        let depth_only = any_winding([
            make("renderer.depth", 0, None, Vec::new(), depth, CullMode::None)?,
            make("renderer.depth", 1, None, Vec::new(), depth, CullMode::None)?,
        ]);
        // Reverse-Z: a negative bias pushes caster depth away from the light, more where the
        // surface is steep to the light, so a lit surface does not shadow itself.
        let shadow_depth = depth.map(|state| DepthState {
            bias: -SHADOW_CONSTANT_BIAS,
            bias_slope_scale: -SHADOW_SLOPE_BIAS,
            ..state
        });
        let shadow = any_winding([
            make(
                "renderer.shadow",
                0,
                None,
                Vec::new(),
                shadow_depth,
                CullMode::None,
            )?,
            make(
                "renderer.shadow",
                1,
                None,
                Vec::new(),
                shadow_depth,
                CullMode::None,
            )?,
        ]);
        let shadow_fade = any_winding([
            make(
                "renderer.shadow_fade",
                0,
                Some("fs_shadow_fade"),
                Vec::new(),
                shadow_depth,
                CullMode::None,
            )?,
            make(
                "renderer.shadow_fade",
                1,
                Some("fs_shadow_fade"),
                Vec::new(),
                shadow_depth,
                CullMode::None,
            )?,
        ]);
        let additive = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Additive,
        )];
        let overdraw = any_winding([
            make(
                "renderer.overdraw",
                0,
                Some("fs_overdraw"),
                additive.clone(),
                None,
                CullMode::None,
            )?,
            make(
                "renderer.overdraw",
                1,
                Some("fs_overdraw"),
                additive,
                None,
                CullMode::None,
            )?,
        ]);
        Ok(Self {
            gbuffer,
            depth: depth_only,
            shadow,
            shadow_fade,
            overdraw,
            draw_layout,
            view_layout,
        })
    }
}

/// Everything a pass needs to draw the scene: resolved in the executor.
#[derive(Clone, Copy, Debug)]
pub struct SceneDraw {
    args: Option<GraphBuffer>,
    counts: Option<GraphBuffer>,
    visible: Option<GraphBuffer>,
    /// Draws a bin has room for ([`draw_stride`]).
    stride: u32,
    /// The draws in each bin, when the lists' maker knows them ([`RenderGraph::set_draw_counts`]).
    known: Option<[u32; DRAW_BINS as usize]>,
    /// Bins the lists hold: [`DRAW_BINS`], or more for a debug view's culled bins or a shadow
    /// view's fading bins.
    bins: u32,
    vertices: [Buffer; 2],
    indices: Buffer,
    scene_group: BindGroup,
    view_layout: BindGroupLayout,
    draw_layout: BindGroupLayout,
}

impl SceneDraw {
    /// Records the scene's draws with `pipelines` (one per draw bin) inside the open render
    /// pass. Draws nothing when the draw buffers were not provided.
    pub fn record(&self, ctx: &mut PassContext<'_>, pipelines: BinPipelines) {
        self.record_bins(ctx, 0..DRAW_BINS, |bin| pipelines[bin as usize]);
    }

    /// The most draws [`Self::record`] records.
    pub fn most_draws(&self) -> u32 {
        match &self.known {
            Some(known) => known.iter().map(|draws| draws.min(&self.stride)).sum(),
            None => self.stride * DRAW_BINS,
        }
    }

    /// Records a shadow view's fading bins ([`SHADOW_FADE_BINS`]) with `pipelines`' static and
    /// skinned entries ([`ScenePipelines::shadow_fade`]). Draws nothing when the lists do not
    /// hold them.
    pub fn record_fading(&self, ctx: &mut PassContext<'_>, pipelines: BinPipelines) {
        if self.bins == DRAW_BINS + SHADOW_FADE_BINS {
            self.record_bins(ctx, DRAW_BINS..self.bins, |bin| {
                pipelines[(bin - DRAW_BINS) as usize]
            });
        }
    }

    /// Records one material's draws, its `runs` in the sorted lists
    /// ([`DrawTemplate::declare_sorted`]), and gives the most draws they can be.
    pub fn record_runs(
        &self,
        ctx: &mut PassContext<'_>,
        pipelines: BinPipelines,
        runs: &[MaterialRun],
    ) -> u32 {
        let (Some(args), Some(counts), Some(visible), Some(view)) = (
            self.args.and_then(|b| ctx.buffer(b)),
            self.counts.and_then(|b| ctx.buffer(b)),
            self.visible.and_then(|b| ctx.buffer(b)),
            ctx.view_uniforms(),
        ) else {
            return 0;
        };
        for run in runs {
            self.bind_bin(ctx, run.bin, pipelines[run.bin as usize], view, visible);
            ctx.encoder.draw_indexed_indirect_count(
                args,
                u64::from(run.first) * DRAW_ARGS_STRIDE,
                counts,
                u64::from(run.run) * 4,
                run.draws,
            );
        }
        runs.iter().map(|run| run.draws).sum()
    }

    /// Sets `pipeline` and what the draws of `bin` read.
    fn bind_bin(
        &self,
        ctx: &mut PassContext<'_>,
        bin: u32,
        pipeline: PipelineHandle,
        view: Buffer,
        visible: Buffer,
    ) {
        ctx.encoder.set_pipeline(pipeline);
        ctx.bind_sequential(
            0,
            "renderer.view",
            self.view_layout,
            [BindingResource::buffer(view)],
        );
        ctx.encoder.set_bind_group(1, self.scene_group);
        ctx.bind_sequential(
            2,
            "renderer.visible",
            self.draw_layout,
            [BindingResource::buffer(visible)],
        );
        ctx.encoder
            .set_vertex_buffer(0, self.vertices[bin_is_skinned(bin) as usize], 0);
        ctx.encoder
            .set_index_buffer(self.indices, 0, IndexFormat::U32);
    }

    fn record_bins(
        &self,
        ctx: &mut PassContext<'_>,
        bins: std::ops::Range<u32>,
        pipeline: impl Fn(u32) -> PipelineHandle,
    ) {
        let (Some(args), Some(counts), Some(visible), Some(view)) = (
            self.args.and_then(|b| ctx.buffer(b)),
            self.counts.and_then(|b| ctx.buffer(b)),
            self.visible.and_then(|b| ctx.buffer(b)),
            ctx.view_uniforms(),
        ) else {
            return;
        };
        for bin in bins {
            let draws = match &self.known {
                Some(known) => known
                    .get(bin as usize)
                    .copied()
                    .unwrap_or(0)
                    .min(self.stride),
                None => self.stride,
            };
            if draws == 0 {
                continue;
            }
            self.bind_bin(ctx, bin, pipeline(bin), view, visible);
            ctx.encoder.draw_indexed_indirect_count(
                args,
                bin as u64 * self.stride as u64 * DRAW_ARGS_STRIDE,
                counts,
                bin as u64 * 4,
                draws,
            );
        }
    }
}

/// Fills the draw buffers on the CPU with every visible instance at LOD 0: one instanced draw
/// per mesh, no culling. `euc_geometry`'s culling feature replaces it.
#[derive(Default)]
pub struct DirectDrawFeature {
    buffers: Option<(Buffer, Buffer, Buffer)>,
    capacity: u32,
    written: [u32; DRAW_BINS as usize],
    draws: [u32; DRAW_BINS as usize],
    /// This frame's `(bin, first_index, base_vertex, index_count, slot)`, kept so a steady
    /// frame refills it without allocating (REND-30).
    items: Vec<(u32, u32, i32, u32, u32)>,
    /// One bin's visible list and draw arguments as bytes, reused bin to bin.
    entries: Vec<u8>,
    args: Vec<u8>,
}

impl DirectDrawFeature {
    pub const NAME: &'static str = "renderer.direct_draws";

    pub fn new() -> Self {
        Self::default()
    }
}

impl RenderFeature for DirectDrawFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the draw arguments, counts and visible lists (REND-52).
    fn destroy(&mut self, device: &Device) {
        if let Some((args, counts, visible)) = self.buffers.take() {
            device.destroy_buffer(args);
            device.destroy_buffer(counts);
            device.destroy_buffer(visible);
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let scene = &*ctx.scene;
        let capacity = scene.capacity();
        if self.buffers.is_none() || self.capacity != capacity {
            if let Some((a, c, v)) = self.buffers.take() {
                device.destroy_buffer(a);
                device.destroy_buffer(c);
                device.destroy_buffer(v);
            }
            let usage = BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::COPY_DST;
            let bins = DRAW_BINS as u64 * capacity as u64;
            self.buffers = Some((
                device.create_buffer(&BufferDesc::new(
                    "renderer.direct.args",
                    bins * DRAW_ARGS_STRIDE,
                    usage,
                ))?,
                device.create_buffer(&BufferDesc::new(
                    "renderer.direct.counts",
                    u64::from(DRAW_BINS) * 4,
                    usage,
                ))?,
                device.create_buffer(&BufferDesc::new(
                    "renderer.direct.visible",
                    bins * 4,
                    usage,
                ))?,
            ));
            self.capacity = capacity;
            self.written = [capacity; DRAW_BINS as usize];
        }
        let Some((args, counts, visible)) = self.buffers else {
            return Ok(());
        };
        // (bin, first_index, base_vertex, index_count, slot)
        let items = &mut self.items;
        items.clear();
        items.extend(
            scene
                .draw_items()
                .filter(|(_, _, flags)| flags & FLAG_HIDDEN == 0)
                .filter_map(|(slot, geometry, flags)| {
                    let range = scene.meshes().lod_range(geometry, 0)?;
                    let two_sided = scene.slot_material(slot).is_some_and(|m| {
                        scene.uploaded_material_flags(m) & MATERIAL_FLAG_TWO_SIDED != 0
                    });
                    Some((
                        bin_of(range.skinned, flags & FLAG_MIRRORED != 0, two_sided),
                        range.first_index,
                        range.base_vertex,
                        range.index_count,
                        slot,
                    ))
                }),
        );
        items.sort_unstable();
        let (entries, arg_bytes) = (&mut self.entries, &mut self.args);
        for bin in 0..DRAW_BINS as usize {
            let base = bin as u32 * capacity;
            // Sorted by bin first, so a bin's items are one run.
            let from = items.partition_point(|i| i.0 < bin as u32);
            let to = items.partition_point(|i| i.0 <= bin as u32);
            let list = &items[from..to];
            entries.clear();
            entries.extend(list.iter().flat_map(|i| i.4.to_le_bytes()));
            arg_bytes.clear();
            let mut start = 0;
            let mut draws = 0u32;
            while start < list.len() {
                let key = (list[start].1, list[start].2, list[start].3);
                let mut end = start + 1;
                while end < list.len() && (list[end].1, list[end].2, list[end].3) == key {
                    end += 1;
                }
                for word in [
                    key.2,
                    (end - start) as u32,
                    key.0,
                    key.1 as u32,
                    base + start as u32,
                ] {
                    arg_bytes.extend(word.to_le_bytes());
                }
                draws += 1;
                start = end;
            }
            // Zero what the last frame wrote past this frame's draws, for devices that draw
            // `capacity` args without the count feature.
            let stale = self.written[bin].saturating_sub(draws) as usize;
            arg_bytes.resize(arg_bytes.len() + stale * DRAW_ARGS_STRIDE as usize, 0);
            if !arg_bytes.is_empty() {
                device.write_buffer(args, base as u64 * DRAW_ARGS_STRIDE, arg_bytes)?;
            }
            if !entries.is_empty() {
                device.write_buffer(visible, base as u64 * 4, entries)?;
            }
            self.written[bin] = draws;
            self.draws[bin] = draws;
        }
        let mut count_bytes = [0u8; DRAW_BINS as usize * 4];
        for (bytes, draws) in count_bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.draws)
        {
            *bytes = draws.to_le_bytes();
        }
        device.write_buffer(counts, 0, &count_bytes)?;
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if let Some((args, counts, visible)) = self.buffers {
            let args = graph.import_buffer(DRAW_ARGS, args, AccessScope::COPY_DST);
            graph.set_draw_counts(args, self.draws);
            graph.import_buffer(DRAW_COUNTS, counts, AccessScope::COPY_DST);
            graph.import_buffer(DRAW_VISIBLE, visible, AccessScope::COPY_DST);
        }
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        // Static and skinned count mirrored and two-sided draws too; `draws.mirrored` and
        // `draws.two_sided` count them alone.
        let sum = |keep: fn(u32) -> bool| {
            (0..DRAW_BINS)
                .filter(|&b| keep(b))
                .map(|b| u64::from(self.draws[b as usize]))
                .sum::<u64>()
        };
        vec![
            ("draws.static", sum(|b| !bin_is_skinned(b))),
            ("draws.skinned", sum(bin_is_skinned)),
            ("draws.mirrored", sum(bin_is_mirrored)),
            ("draws.two_sided", sum(bin_is_two_sided)),
        ]
    }
}

struct DeferredGpu {
    scene: ScenePipelines,
    lighting: PipelineHandle,
    tonemap: PipelineHandle,
    debug: PipelineHandle,
    lighting_layout: BindGroupLayout,
    tonemap_layout: BindGroupLayout,
    debug_layout: BindGroupLayout,
    light_buffer: Buffer,
    tonemap_buffer: Buffer,
    /// The mip level and wireframe views' pipelines, made the first time each is shown; the
    /// wireframe's is `None` on a device without line mode.
    mip_level: Option<BinPipelines>,
    wireframe: Option<Option<BinPipelines>>,
    /// The GPU timings view's pipeline and layout, made the first time it shows.
    timings: Option<(PipelineHandle, BindGroupLayout)>,
    /// Each view's GPU timings bars: a view's bars are its own passes, written as its pass is
    /// built, so views may not share one buffer (REND-52). Freed with the view.
    timing_bars: BTreeMap<ViewId, Buffer>,
    /// The [`crate::ShadingModelTable::generation`] `lighting` and `debug` were made for.
    models: u64,
    /// Replacements for `lighting` and `debug` made for a newer table, drawn once `Ready`.
    replacing: Option<(u64, PipelineHandle, PipelineHandle)>,
}

/// The lighting and debug pipelines, which read metallic through the shading-model table's
/// `gb_metallic`.
#[allow(clippy::too_many_arguments)]
fn model_pipelines(
    device: &Device,
    shaders: &ShaderLibrary,
    models: &crate::ShadingModelTable,
    view: BindGroupLayout,
    scene: BindGroupLayout,
    lighting_layout: BindGroupLayout,
    debug_layout: BindGroupLayout,
    output: Format,
) -> Result<(PipelineHandle, PipelineHandle), RenderError> {
    let metallic = models.metallic_wgsl();
    let lighting = fullscreen(
        device,
        shaders,
        "renderer.lighting",
        &format!("{GBUFFER_MODEL_WGSL}{metallic}{LIGHTING_WGSL}"),
        "fs_lighting",
        vec![view, lighting_layout],
        Format::Rgba16Float,
    )?;
    let debug = fullscreen(
        device,
        shaders,
        "renderer.debug",
        &format!("{GBUFFER_MODEL_WGSL}{metallic}{DEBUG_WGSL}"),
        "fs_debug",
        vec![view, scene, debug_layout],
        output,
    )?;
    Ok((lighting, debug))
}

impl DeferredGpu {
    /// Rebuilds the lighting and debug pipelines for a changed shading model table, once per
    /// table. Run from `prepare`, so on a page the new pipelines are the feature's own and the
    /// frame holds it while they are pending (REND-47; the #908 review's F4).
    fn refresh_models(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        models: &crate::ShadingModelTable,
        view_layout: BindGroupLayout,
        scene_layout: BindGroupLayout,
        output: Format,
    ) {
        let generation = models.generation();
        let asked = self.replacing.is_some_and(|(g, _, _)| g == generation);
        if self.models != generation && !asked {
            let made = replacing(|| {
                model_pipelines(
                    device,
                    shaders,
                    models,
                    view_layout,
                    scene_layout,
                    self.lighting_layout,
                    self.debug_layout,
                    output,
                )
            });
            match made {
                Ok((lighting, debug)) => self.replacing = Some((generation, lighting, debug)),
                Err(err) => {
                    euc_rhi::report!("renderer: shading model pipelines: {err}");
                    (self.models, self.replacing) = (generation, None);
                }
            }
        }
        // The old pipelines draw until the new ones are ready (G2); natively that is now.
        let Some((generation, lighting, debug)) = self.replacing else {
            return;
        };
        match replacement_status(device, &[lighting, debug]) {
            (PipelineStatus::Ready, _) => {
                (self.lighting, self.debug) = (lighting, debug);
                adopt(&[lighting, debug]);
                (self.models, self.replacing) = (generation, None);
            }
            (PipelineStatus::Failed, error) => {
                euc_rhi::report!(
                    "renderer: shading model pipelines: {}; the last ones stay",
                    error.unwrap_or_default()
                );
                (self.models, self.replacing) = (generation, None);
            }
            (PipelineStatus::Pending, _) => {}
        }
    }

    /// The scene re-draw pipelines `view` needs, made on first use. `None` when it needs none,
    /// or they cannot be made here (reported once).
    fn debug_scene(&mut self, view: DebugView, ctx: &BuildContext<'_>) -> Option<BinPipelines> {
        let layouts = [
            self.scene.view_layout,
            ctx.scene.layout(),
            self.scene.draw_layout,
        ];
        let make = |label: &str, fragment: &str, polygon: PolygonMode| {
            debug_scene_pipelines(ctx.device, ctx.shaders, &layouts, label, fragment, polygon)
                .inspect_err(|e| euc_rhi::report!("renderer: the {label} debug view is off: {e}"))
                .ok()
        };
        match view {
            DebugView::MipLevel => {
                if self.mip_level.is_none() {
                    self.mip_level = make("renderer.mip_level", "fs_mip_level", PolygonMode::Fill);
                }
                self.mip_level
            }
            DebugView::Wireframe => *self.wireframe.get_or_insert_with(|| {
                ctx.device
                    .caps()
                    .wireframe
                    .then(|| make("renderer.wireframe", "fs_wireframe", PolygonMode::Line))
                    .flatten()
            }),
            _ => None,
        }
    }

    /// The GPU timings view's pipeline and layout, made on first use.
    fn timings(&mut self, ctx: &BuildContext<'_>) -> Option<(PipelineHandle, BindGroupLayout)> {
        if self.timings.is_none() {
            let made = (|| {
                let layout = layout(
                    ctx.device,
                    "renderer.gpu_timings",
                    vec![(ShaderStages::FRAGMENT, BindingType::UniformBuffer)],
                )?;
                let pipeline = fullscreen(
                    ctx.device,
                    ctx.shaders,
                    "renderer.gpu_timings",
                    TIMINGS_WGSL,
                    "fs_gpu_timings",
                    vec![ctx.view_layout, ctx.scene.layout(), layout],
                    ctx.output_format,
                )?;
                Ok::<_, RenderError>((pipeline, layout))
            })();
            self.timings = made
                .inspect_err(|e| euc_rhi::report!("renderer: the GPU timings view is off: {e}"))
                .ok();
        }
        self.timings
    }

    /// `view`'s GPU timings bar buffer, made the first time the view shows them.
    fn timing_bars(&mut self, device: &Device, view: ViewId) -> Result<Buffer, RenderError> {
        if let Some(buffer) = self.timing_bars.get(&view) {
            return Ok(*buffer);
        }
        let buffer = device.create_buffer(&BufferDesc::new(
            format!("renderer.gpu_timings.view{}", view.0),
            TIMINGS_BYTES,
            BufferUsage::UNIFORM,
        ))?;
        self.timing_bars.insert(view, buffer);
        Ok(buffer)
    }

    /// Destroys the feature's buffers; the pipelines stay in the device's cache.
    fn destroy(&mut self, device: &Device) {
        device.destroy_buffer(self.light_buffer);
        device.destroy_buffer(self.tonemap_buffer);
        for (_, buffer) in std::mem::take(&mut self.timing_bars) {
            device.destroy_buffer(buffer);
        }
    }
}

/// The GPU timings view's uniform: a header and [`MAX_TIMING_BARS`] milliseconds.
const TIMINGS_BYTES: u64 = 16 + MAX_TIMING_BARS as u64 * 4;

/// A 60 Hz frame, the GPU timings view's full bar, in milliseconds.
const TIMING_BUDGET_MS: f32 = 1000.0 / 60.0;

/// The GPU timings view's uniform bytes for `passes`: the first [`MAX_TIMING_BARS`] passes
/// of `view`'s own (named `view<id>/...`), else the first of all.
fn timings_bytes(passes: &[(String, f64)], view: &View) -> Vec<u8> {
    let prefix = format!("view{}/", view.id.0);
    let own: Vec<f32> = passes
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(_, ms)| *ms as f32)
        .collect();
    let mut ms: Vec<f32> = if own.is_empty() {
        passes.iter().map(|(_, ms)| *ms as f32).collect()
    } else {
        own
    };
    ms.truncate(MAX_TIMING_BARS);
    let count = ms.len() as f32;
    ms.resize(MAX_TIMING_BARS, 0.0);
    [count, TIMING_BUDGET_MS, 0.0, 0.0]
        .iter()
        .chain(&ms)
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// The deferred path: G-buffer, lighting, tonemap and debug views for main, capture and editor
/// views; depth only for shadow views.
pub struct DeferredFeature {
    gpu: Option<DeferredGpu>,
    /// The light the lighting pass uses.
    pub light: DirectionalLight,
    /// Multiplies HDR colour before tonemapping.
    pub exposure: f32,
}

impl Default for DeferredFeature {
    fn default() -> Self {
        Self {
            gpu: None,
            light: DirectionalLight::default(),
            exposure: 1.0,
        }
    }
}

impl DeferredFeature {
    pub const NAME: &'static str = "renderer.deferred";

    pub fn new() -> Self {
        Self::default()
    }
}

fn fullscreen(
    device: &Device,
    shaders: &ShaderLibrary,
    label: &str,
    body: &str,
    entry: &str,
    layouts: Vec<BindGroupLayout>,
    target: Format,
) -> Result<PipelineHandle, RenderError> {
    let source = format!("{VIEW_WGSL}{SCENE_WGSL}{FULLSCREEN_WGSL}{body}");
    let mut desc = GraphicsPipelineDesc::new(label, shaders.stage(&source, "vs_fullscreen"));
    desc.fragment = Some(shaders.stage(&source, entry));
    desc.color_targets = vec![ColorTarget::new(target)];
    desc.layouts = layouts;
    create_pipeline(device, shaders, PipelineDesc::Graphics(desc))
}

impl RenderFeature for DeferredFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the gone view's GPU timings bars.
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self
            .gpu
            .as_mut()
            .and_then(|gpu| gpu.timing_bars.remove(&view))
        {
            device.destroy_buffer(buffer);
        }
    }

    /// Frees the light, tonemap and timings buffers (REND-52).
    fn destroy(&mut self, device: &Device) {
        if let Some(mut gpu) = self.gpu.take() {
            gpu.destroy(device);
        }
    }

    fn rebuilding(&self) -> bool {
        self.gpu.as_ref().is_some_and(|gpu| gpu.replacing.is_some())
    }

    /// Creates and clears the G-buffer, shadow depth and lit HDR, and writes stand-in lighting
    /// and tonemapping that a lighting or post feature replaces.
    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Write);
        uses.extend(
            GBUFFER_COLORS
                .iter()
                .chain(&[GBUFFER_DEPTH, SHADOW_DEPTH, SCENE_HDR])
                .map(|name| ResourceUse::creates(name)),
        );
        uses.extend([
            ResourceUse::new(
                InsertionPoint::VisibilityBuffer,
                SHADOW_DEPTH,
                UseKind::Write,
            ),
            ResourceUse::new(InsertionPoint::Lighting, SCENE_HDR, UseKind::Fallback),
            ResourceUse::new(InsertionPoint::Post, SCENE_HDR, UseKind::Read),
            ResourceUse::new(InsertionPoint::Post, OUTPUT, UseKind::Fallback),
        ]);
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let fragment = ShaderStages::FRAGMENT;
        let float = BindingType::TEXTURE_2D_UNFILTERED;
        let scene_layout = ctx.scene.layout();
        let scene = ScenePipelines::new(device, ctx.shaders, ctx.view_layout, scene_layout)?;
        let lighting_layout = layout(
            device,
            "renderer.lighting",
            vec![
                (fragment, float),
                (fragment, float),
                (fragment, float),
                (fragment, BindingType::DEPTH_2D),
                (fragment, BindingType::UniformBuffer),
            ],
        )?;
        let tonemap_layout = layout(
            device,
            "renderer.tonemap",
            vec![(fragment, float), (fragment, BindingType::UniformBuffer)],
        )?;
        let debug_layout = layout(
            device,
            "renderer.debug",
            vec![
                (fragment, float),
                (fragment, float),
                (fragment, float),
                (fragment, float),
                (fragment, BindingType::TEXTURE_2D_UINT),
                (fragment, BindingType::DEPTH_2D),
                (fragment, float),
            ],
        )?;
        let view = ctx.view_layout;
        let models = ctx.scene.shading_models();
        let (lighting, debug) = model_pipelines(
            device,
            ctx.shaders,
            models,
            view,
            scene_layout,
            lighting_layout,
            debug_layout,
            ctx.output_format,
        )?;
        let gpu = DeferredGpu {
            lighting,
            tonemap: fullscreen(
                device,
                ctx.shaders,
                "renderer.tonemap",
                TONEMAP_WGSL,
                "fs_tonemap",
                vec![view, tonemap_layout],
                ctx.output_format,
            )?,
            debug,
            scene,
            lighting_layout,
            tonemap_layout,
            debug_layout,
            light_buffer: device.create_buffer(&BufferDesc::new(
                "renderer.light",
                64,
                BufferUsage::UNIFORM,
            ))?,
            tonemap_buffer: device.create_buffer(&BufferDesc::new(
                "renderer.tonemap",
                16,
                BufferUsage::UNIFORM,
            ))?,
            mip_level: None,
            wireframe: None,
            timings: None,
            timing_bars: BTreeMap::new(),
            models: models.generation(),
            replacing: None,
        };
        self.gpu = Some(gpu);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        // Forward passes' stand-in light; a lighting feature later in the order replaces it.
        self.light.set_forward_light(ctx.scene.forward_light_mut());
        if let Some(gpu) = &mut self.gpu {
            gpu.refresh_models(
                ctx.device,
                ctx.shaders,
                ctx.scene.shading_models(),
                ctx.view_layout,
                ctx.scene.layout(),
                ctx.output_format,
            );
        }
        if let Some(gpu) = &self.gpu {
            ctx.device
                .write_buffer(gpu.light_buffer, 0, &self.light.to_bytes())?;
            let mut tonemap = [0; 16];
            tonemap[..4].copy_from_slice(&self.exposure.to_le_bytes());
            ctx.device.write_buffer(gpu.tonemap_buffer, 0, &tonemap)?;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some(gpu) = &mut self.gpu else { return };
        // Made in `prepare` once the table changes; here only if it changed after that.
        gpu.refresh_models(
            ctx.device,
            ctx.shaders,
            ctx.scene.shading_models(),
            ctx.view_layout,
            ctx.scene.layout(),
            ctx.output_format,
        );
        let (w, h) = (view.width, view.height);
        let scene_group = ctx.scene_group;
        let pipelines = gpu.scene;
        // The scene's buffers and capacity, captured now and declared in setup.
        let draw_template = DrawTemplate::new(ctx.scene, scene_group, &pipelines);

        if view.kind == ViewKind::Shadow {
            let depth = graph.create_texture(
                SHADOW_DEPTH,
                GraphTextureDesc::new(w, h, Format::Depth32Float),
            );
            graph.export_texture(depth, TextureState::ShaderRead);
            graph.add_pass(
                "renderer.shadow_depth",
                InsertionPoint::VisibilityBuffer,
                PassKind::Raster,
                move |pass| {
                    let draw = draw_template.declare(pass);
                    if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                        pass.depth_target(depth, LoadOp::Clear(0.0), StoreOp::Store);
                    }
                    Box::new(move |ctx| {
                        if ctx.begin_render_pass() {
                            draw.record(ctx, pipelines.shadow);
                            // Instances in their impostor cross-fade band (GEOM-26).
                            draw.record_fading(ctx, pipelines.shadow_fade);
                            ctx.end_render_pass();
                        }
                    })
                },
            );
            return;
        }

        let targets = [
            (GBUFFER_ALBEDO, Format::Rgba8UnormSrgb),
            (GBUFFER_NORMAL, Format::Rgba16Float),
            (GBUFFER_EMISSIVE, Format::Rgba16Float),
            (GBUFFER_MOTION, Format::Rg16Float),
            (GBUFFER_IDS, Format::R32Uint),
        ];
        // Render-size targets: allocated at the view's largest render scale and drawn in a
        // rectangle of it, so a dynamic-resolution step allocates nothing (POST-18).
        for (name, format) in targets {
            graph.create_texture(name, view.render_desc(format));
        }
        graph.create_texture(GBUFFER_DEPTH, view.render_desc(Format::Depth32Float));
        graph.create_texture(SCENE_HDR, view.render_desc(Format::Rgba16Float));

        // The `visbuffer` pipeline draws the opaque scene from ids; the G-buffer pass then only
        // clears, and nothing is drawn late.
        let visbuffer = crate::visbuffer::visbuffer_active(ctx);
        graph.add_pass(
            "renderer.gbuffer",
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                let draw = (!visbuffer).then(|| draw_template.declare(pass));
                for (slot, (name, _)) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Clear(0.0), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    if ctx.begin_render_pass() {
                        if let Some(draw) = &draw {
                            draw.record(ctx, pipelines.gbuffer);
                        }
                        ctx.end_render_pass();
                    }
                })
            },
        );

        // Two-pass occlusion: what this frame's depth shows that last frame's hid, drawn over
        // the first pass once culling has re-tested it. Nothing is declared without the lists.
        graph.add_pass(
            "renderer.gbuffer_late",
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |pass| {
                let late = (!visbuffer)
                    .then(|| draw_template.declare_late(pass))
                    .flatten();
                let Some(draw) = late else {
                    return Box::new(|_| {});
                };
                for (slot, (name, _)) in targets.iter().enumerate() {
                    if let Some(t) = pass.texture(name) {
                        pass.color_target(slot as u8, t, LoadOp::Load, StoreOp::Store);
                    }
                }
                if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                    pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    if ctx.begin_render_pass() {
                        draw.record(ctx, pipelines.gbuffer);
                        ctx.end_render_pass();
                    }
                })
            },
        );

        let (lighting, lighting_layout, light_buffer) =
            (gpu.lighting, gpu.lighting_layout, gpu.light_buffer);
        let view_layout = ctx.view_layout;
        graph.add_pass(
            "renderer.lighting",
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pass| {
                let inputs = sampled(
                    pass,
                    [
                        GBUFFER_ALBEDO,
                        GBUFFER_NORMAL,
                        GBUFFER_EMISSIVE,
                        GBUFFER_DEPTH,
                    ],
                );
                if let Some(hdr) = pass.texture(SCENE_HDR) {
                    pass.color_target(0, hdr, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(textures) = resolve(ctx, &inputs) else {
                        return;
                    };
                    let resources = textures.map(BindingResource::Texture);
                    fullscreen_draw(
                        ctx,
                        lighting,
                        view_layout,
                        None,
                        1,
                        lighting_layout,
                        resources
                            .into_iter()
                            .chain([BindingResource::buffer(light_buffer)]),
                    );
                })
            },
        );

        let (tonemap, tonemap_layout, tonemap_buffer) =
            (gpu.tonemap, gpu.tonemap_layout, gpu.tonemap_buffer);
        graph.add_pass(
            "renderer.tonemap",
            InsertionPoint::Post,
            PassKind::Raster,
            move |pass| {
                let inputs = sampled(pass, [SCENE_HDR]);
                if let Some(output) = pass.texture(OUTPUT) {
                    pass.color_target(
                        0,
                        output,
                        LoadOp::Clear([0.0, 0.0, 0.0, 1.0]),
                        StoreOp::Store,
                    );
                }
                Box::new(move |ctx| {
                    let Some([hdr]) = resolve(ctx, &inputs) else {
                        return;
                    };
                    fullscreen_draw(
                        ctx,
                        tonemap,
                        view_layout,
                        None,
                        1,
                        tonemap_layout,
                        [
                            BindingResource::Texture(hdr),
                            BindingResource::buffer(tonemap_buffer),
                        ],
                    );
                })
            },
        );

        if ctx.debug_view == DebugView::None {
            return;
        }
        if ctx.debug_view == DebugView::GpuTimings {
            // The lit frame stays; the bars draw over it.
            let Some((pipeline, timings_layout)) = gpu.timings(ctx) else {
                return;
            };
            let written = gpu.timing_bars(ctx.device, view.id).and_then(|buffer| {
                ctx.device
                    .write_buffer(buffer, 0, &timings_bytes(ctx.pass_timings, view))?;
                Ok(buffer)
            });
            let buffer = match written {
                Ok(buffer) => buffer,
                Err(e) => {
                    euc_rhi::report!("renderer: GPU timings: {e}");
                    return;
                }
            };
            graph.add_pass(
                "renderer.gpu_timings",
                InsertionPoint::Debug,
                PassKind::Raster,
                move |pass| {
                    if let Some(output) = pass.texture(OUTPUT) {
                        pass.color_target(0, output, LoadOp::Load, StoreOp::Store);
                    }
                    Box::new(move |ctx| {
                        fullscreen_draw(
                            ctx,
                            pipeline,
                            view_layout,
                            Some(scene_group),
                            2,
                            timings_layout,
                            [BindingResource::buffer(buffer)],
                        );
                    })
                },
            );
            return;
        }
        // The mip level and wireframe views draw the scene again into `DEBUG_SCENE`, tested
        // against the G-buffer depth so only what is seen counts.
        let scene_view = matches!(ctx.debug_view, DebugView::MipLevel | DebugView::Wireframe);
        if scene_view {
            graph.create_texture(DEBUG_SCENE, view.render_desc(Format::Rgba16Float));
            if let Some(bins) = gpu.debug_scene(ctx.debug_view, ctx) {
                let label = if ctx.debug_view == DebugView::MipLevel {
                    "renderer.mip_level"
                } else {
                    "renderer.wireframe"
                };
                graph.add_pass(
                    label,
                    InsertionPoint::PostOpaque,
                    PassKind::Raster,
                    move |pass| {
                        let draw = draw_template.declare(pass);
                        if let Some(t) = pass.texture(DEBUG_SCENE) {
                            pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                        }
                        if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                            pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                        }
                        Box::new(move |ctx| {
                            if ctx.begin_render_pass() {
                                draw.record(ctx, bins);
                                ctx.end_render_pass();
                            }
                        })
                    },
                );
            } else {
                // Nothing draws it: a cleared texture, so the view shows only its base.
                graph.add_pass(
                    "renderer.debug_scene_clear",
                    InsertionPoint::PostOpaque,
                    PassKind::Raster,
                    move |pass| {
                        if let Some(t) = pass.texture(DEBUG_SCENE) {
                            pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                        }
                        Box::new(move |ctx| {
                            if ctx.begin_render_pass() {
                                ctx.end_render_pass();
                            }
                        })
                    },
                );
            }
        }
        let overdraw = ctx.debug_view == DebugView::Overdraw;
        if overdraw {
            graph.create_texture(OVERDRAW, view.render_desc(Format::Rgba16Float));
            graph.add_pass(
                "renderer.overdraw",
                InsertionPoint::PostOpaque,
                PassKind::Raster,
                move |pass| {
                    let draw = draw_template.declare(pass);
                    if let Some(t) = pass.texture(OVERDRAW) {
                        pass.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                    Box::new(move |ctx| {
                        if ctx.begin_render_pass() {
                            draw.record(ctx, pipelines.overdraw);
                            ctx.end_render_pass();
                        }
                    })
                },
            );
        }
        let (debug, debug_layout) = (gpu.debug, gpu.debug_layout);
        graph.add_pass(
            "renderer.debug",
            InsertionPoint::Debug,
            PassKind::Raster,
            move |pass| {
                let last = if overdraw {
                    OVERDRAW
                } else if scene_view {
                    DEBUG_SCENE
                } else {
                    GBUFFER_ALBEDO
                };
                let inputs = sampled(
                    pass,
                    [
                        GBUFFER_ALBEDO,
                        GBUFFER_NORMAL,
                        GBUFFER_EMISSIVE,
                        GBUFFER_MOTION,
                        GBUFFER_IDS,
                        GBUFFER_DEPTH,
                        last,
                    ],
                );
                if let Some(output) = pass.texture(OUTPUT) {
                    pass.color_target(
                        0,
                        output,
                        LoadOp::Clear([0.0, 0.0, 0.0, 1.0]),
                        StoreOp::Store,
                    );
                }
                Box::new(move |ctx| {
                    let Some(textures) = resolve(ctx, &inputs) else {
                        return;
                    };
                    fullscreen_draw(
                        ctx,
                        debug,
                        view_layout,
                        Some(scene_group),
                        2,
                        debug_layout,
                        textures.map(BindingResource::Texture),
                    );
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &["r.post.exposure"]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        if key == "r.post.exposure"
            && let Some(v) = value.as_f64()
        {
            self.exposure = v as f32;
            return true;
        }
        false
    }
}

/// The scene draw state a feature captures at build time and declares in pass setup.
#[derive(Clone, Copy, Debug)]
pub struct DrawTemplate {
    capacity: u32,
    vertices: [Buffer; 2],
    indices: Buffer,
    scene_group: BindGroup,
    view_layout: BindGroupLayout,
    draw_layout: BindGroupLayout,
}

impl DrawTemplate {
    pub fn new(scene: &GpuScene, scene_group: BindGroup, pipelines: &ScenePipelines) -> Self {
        Self {
            capacity: scene.capacity(),
            vertices: [
                scene.meshes().static_vertices(),
                scene.meshes().skinned_vertices(),
            ],
            indices: scene.meshes().indices(),
            scene_group,
            view_layout: pipelines.view_layout,
            draw_layout: pipelines.draw_layout,
        }
    }

    /// Declares the draw buffers as reads of the pass being set up.
    pub fn declare(self, pass: &mut PassBuilder<'_>) -> SceneDraw {
        self.declare_lists(pass, [DRAW_ARGS, DRAW_COUNTS, DRAW_VISIBLE])
    }

    /// Declares the lists sorted by material ([`crate::material_sort`]) as reads, for
    /// [`SceneDraw::record_runs`]. Only a pass after the sort's has them.
    pub fn declare_sorted(self, pass: &mut PassBuilder<'_>) -> SceneDraw {
        self.declare_lists(pass, [SORTED_ARGS, SORTED_COUNTS, SORTED_VISIBLE])
    }

    /// Declares the second occlusion pass's lists ([`LATE_DRAW_ARGS`]) as reads, or `None` when
    /// culling did not create them this frame.
    pub fn declare_late(self, pass: &mut PassBuilder<'_>) -> Option<SceneDraw> {
        pass.buffer(LATE_DRAW_ARGS)?;
        Some(self.declare_lists(pass, [LATE_DRAW_ARGS, LATE_DRAW_COUNTS, LATE_DRAW_VISIBLE]))
    }

    fn declare_lists(self, pass: &mut PassBuilder<'_>, names: [&str; 3]) -> SceneDraw {
        // The counts buffer holds a word a bin (at least four words).
        let bins = pass
            .buffer(names[1])
            .and_then(|b| pass.buffer_desc(b))
            .map_or(DRAW_BINS, |d| (d.size / 4) as u32);
        // The arguments hold `stride` draws a bin; without a size, the scene's capacity.
        let stride = pass
            .buffer(names[0])
            .and_then(|b| pass.buffer_desc(b))
            .map_or(self.capacity, |d| draw_stride(d.size, bins));
        let known = pass.buffer(names[0]).and_then(|b| pass.draw_counts(b));
        let mut read =
            |name: &str, usage: BufferRead| pass.buffer(name).map(|b| pass.read_buffer(b, usage));
        SceneDraw {
            args: read(names[0], BufferRead::Indirect),
            counts: read(names[1], BufferRead::Indirect),
            visible: read(names[2], BufferRead::Storage),
            stride,
            known,
            bins,
            vertices: self.vertices,
            indices: self.indices,
            scene_group: self.scene_group,
            view_layout: self.view_layout,
            draw_layout: self.draw_layout,
        }
    }
}

fn sampled<const N: usize>(
    pass: &mut PassBuilder<'_>,
    names: [&str; N],
) -> [Option<crate::graph::GraphTexture>; N] {
    names.map(|name| {
        pass.texture(name)
            .map(|t| pass.read_texture(t, TextureRead::Sampled))
    })
}

/// The sampled inputs' textures this frame; `None` when one did not resolve.
fn resolve<const N: usize>(
    ctx: &PassContext<'_>,
    inputs: &[Option<crate::graph::GraphTexture>; N],
) -> Option<[euc_rhi::Texture; N]> {
    let mut out = [None; N];
    for (slot, input) in out.iter_mut().zip(inputs) {
        *slot = Some(ctx.texture((*input)?)?);
    }
    Some(out.map(|t| t.expect("every input resolved")))
}

/// One full-screen triangle with the view at group 0, `scene_group` at 1 when given, and
/// `resources` (bindings 0, 1, 2...) at group `index`.
#[allow(clippy::too_many_arguments)]
fn fullscreen_draw(
    ctx: &mut PassContext<'_>,
    pipeline: PipelineHandle,
    view_layout: BindGroupLayout,
    scene_group: Option<BindGroup>,
    index: u32,
    layout: BindGroupLayout,
    resources: impl IntoIterator<Item = BindingResource>,
) {
    let Some(view) = ctx.view_uniforms() else {
        return;
    };
    if !ctx.begin_render_pass() {
        return;
    }
    ctx.encoder.set_pipeline(pipeline);
    ctx.bind_sequential(
        0,
        "renderer.view",
        view_layout,
        [BindingResource::buffer(view)],
    );
    if let Some(group) = scene_group {
        ctx.encoder.set_bind_group(1, group);
    }
    ctx.bind_sequential(index, "renderer.fullscreen", layout, resources);
    ctx.encoder.draw(3, 1, 0, 0);
    ctx.end_render_pass();
}

/// Shared handle to the sprites [`SpriteFeature`] draws next frame.
#[derive(Clone, Default)]
pub struct SpriteQueue(Arc<Mutex<Option<SpriteDraw>>>);

impl SpriteQueue {
    /// Replaces the sprites to draw.
    pub fn set(&self, draw: SpriteDraw) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(draw);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }
}

/// Draws a sprite batch over each main view's output at the UI insertion point. It is the whole
/// frame in the `forward2d` pipeline.
pub struct SpriteFeature {
    sprites: Option<Arc<SpriteRenderer>>,
    queue: SpriteQueue,
    /// Clear colour when nothing drew the output before the sprites.
    pub clear: [f64; 4],
}

impl Default for SpriteFeature {
    fn default() -> Self {
        Self {
            sprites: None,
            queue: SpriteQueue::default(),
            clear: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

impl SpriteFeature {
    pub const NAME: &'static str = "renderer.sprites";

    pub fn new() -> Self {
        Self::default()
    }

    /// The handle to set sprites through after the feature is added.
    pub fn queue(&self) -> SpriteQueue {
        self.queue.clone()
    }
}

impl RenderFeature for SpriteFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Lets go of the sprite renderer, which frees its sampler once the last pass holding it
    /// has recorded (REND-52).
    fn destroy(&mut self, _device: &Device) {
        self.sprites = None;
    }

    /// Draws over the output, clearing it first when nothing has drawn there.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Ui,
            OUTPUT,
            UseKind::Modify,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.sprites = Some(Arc::new(SpriteRenderer::new(
            ctx.device,
            ctx.output_format,
        )?));
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some(sprites) = self.sprites.clone() else {
            return;
        };
        let draw = self.queue.0.lock().ok().and_then(|d| d.clone());
        let clear = self.clear;
        graph.add_pass(
            "renderer.sprites",
            InsertionPoint::Ui,
            PassKind::Raster,
            move |pass| {
                if let Some(output) = pass.texture(OUTPUT) {
                    let load = if pass.has_contents(output) {
                        LoadOp::Load
                    } else {
                        LoadOp::Clear(clear)
                    };
                    pass.color_target(0, output, load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    if ctx.begin_render_pass() {
                        if let Some(draw) = &draw
                            && let Err(error) = sprites.record(ctx.encoder, draw)
                        {
                            ctx.encoder
                                .insert_marker(&format!("sprites failed: {error}"));
                        }
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }
}

#[cfg(test)]
mod model_word_tests {
    use super::*;

    #[test]
    fn debug_views_round_trip_and_the_vt_residency_view_has_a_legend() {
        for (code, view) in DebugView::ALL.iter().enumerate() {
            assert_eq!(DebugView::from_key(view.key()), Some(*view));
            assert_eq!(view.code(), code as u32);
            assert_eq!(view.legend().is_some(), *view == DebugView::VtResidency);
        }
        // `fs_debug`'s case for it.
        assert_eq!(DebugView::VtResidency.code(), 16);
        let legend = DebugView::VtResidency.legend().unwrap();
        assert_eq!(legend.len(), 5);
        // Every class is far from every other in each channel sum, so they read apart.
        for (i, (_, a)) in legend.iter().enumerate() {
            for (_, b) in &legend[i + 1..] {
                let d: i32 = (0..3)
                    .map(|c| (i32::from(a[c]) - i32::from(b[c])).abs())
                    .sum();
                assert!(d >= 80, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn model_word_round_trips_through_f16() {
        for word in 0..=MODEL_WORD_MAX {
            let half = euc_rhi::f32_to_f16(word as f32);
            let back = euc_rhi::f16_to_f32(half);
            assert_eq!(back, word as f32, "word {word} is not exact in f16");
            let (id, param) = decode_model_word(back);
            assert_eq!(model_word(id, param), word);
            assert_eq!((u32::from(id), param), (word & 15, word >> 4));
        }
        // The standard model's word is +0.0, half bits 0x0000.
        assert_eq!(
            euc_rhi::f32_to_f16(model_word(SHADING_MODEL_STANDARD, 0) as f32),
            0
        );
        assert_eq!(model_word(200, 500), MODEL_WORD_MAX, "fields clamp");
        assert_eq!(decode_model_word(-3.0), (0, 0));
        assert_eq!(decode_model_word(f32::NAN), (0, 0));
        assert_eq!(decode_model_word(1e9), (15, 127));
    }
}
