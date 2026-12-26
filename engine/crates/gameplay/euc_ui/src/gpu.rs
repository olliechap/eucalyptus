//! The UI on the GPU.
//!
//! [`UiFrameHandle`] is how a game hands a frame over: the draw list, plus copies of only the
//! glyph atlas pages and images that changed since the last frame. [`UiRenderer`] draws it with
//! the RHI as instanced quads, one instance per draw command, with one instance buffer per
//! screen layer that is rewritten only when that layer's draw list changes. Shapes are signed-distance boxes and discs with
//! the same one pixel of anti-aliasing as [`crate::Canvas`], arcs are signed-distance bands with
//! round ends, glyphs read the coverage atlas, glyph shadows sum a tent of atlas taps, images
//! read their own textures, a polygon is one quad a triangle, and clips are tested per pixel in
//! the shader.
//! Images are uploaded only when they change, and of an atlas page only the box that changed.
//!
//! Colours in the draw list are straight-alpha sRGB. On an sRGB or float target the shader
//! writes linear values, so the stored colour is the one the UI asked for; on a plain `Unorm`
//! target it writes the sRGB values as they are, and blending then matches `Canvas` exactly.
//! On a float (scRGB) target, linear 1.0 is 80 nits, so white is scaled up to the paper white
//! the renderer reports ([`UiRenderer::set_paper_white`]).
//!
//! [`crate::UiFeature`] runs a `UiRenderer` inside the renderer. [`UiRenderer::render`] draws a
//! tree straight into a texture, such as a swapchain image, without the 3D renderer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_renderer::Recorder;
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorAttachment,
    ColorTarget, CommandEncoder, Device, Format, FormatClass, GraphicsPipelineDesc, PipelineDesc,
    PipelineHandle, PipelineStatus, RenderPassDesc, RhiError, ShaderLibrary, ShaderStages, Texture,
    TextureDesc, TextureRegion, TextureUsage, TimestampPool, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStepMode,
};

use crate::draw::{
    arc_frame, box_shadow_area, box_shadow_sigma, line_area, shadow_area, turned_area, DrawCmd,
    DrawList, ImageId, ImageStore, UiImage,
};
use crate::geom::{Color, Rect};
use crate::shape::{gradient_axis, image_lod, triangulate, Clip, Triangle, ROUND_CLIPS};
use crate::text::GlyphAtlas;
use crate::tree::{ScreenLayer, UiTree};

const SHADER: &str = include_str!("ui.wgsl");

/// The scene-depth tap in [`SHADER`]'s `hidden()`, and what the shader has instead on a device
/// without [`euc_rhi::DeviceCaps::shader_depth_loads`] (WebGL2, whose shaders cannot read a
/// depth texture's texels, so the pipeline failed to compile there): world-anchored UI is then
/// never hidden by the scene, and a GL device draws no 3D scene to hide it (RHI-34). The bind
/// group layout is the same either way, since UI materials share it.
const DEPTH_TAP: &str = "    let dims = vec2<f32>(textureDimensions(scene_depth));
    let at = clamp(o.xy / globals.size * dims, vec2<f32>(0.0), dims - vec2<f32>(1.0));
    let scene = textureLoad(scene_depth, vec2<i32>(at), 0);";
const NO_DEPTH_TAP: &str =
    "    // No depth texel reads on this device: nothing hides world-anchored UI.
    let scene = 0.0;";

/// The UI shader for a device that can (`depth_loads`) or cannot read depth texels.
fn shader_for(depth_loads: bool) -> std::borrow::Cow<'static, str> {
    if depth_loads {
        SHADER.into()
    } else {
        SHADER.replace(DEPTH_TAP, NO_DEPTH_TAP).into()
    }
}

/// Bytes per instance: ten `vec4<f32>`.
pub const INSTANCE_BYTES: u64 = 160;

const KIND_RECT: f32 = 0.0;
const KIND_ROUNDED: f32 = 1.0;
const KIND_CIRCLE: f32 = 2.0;
const KIND_GLYPH: f32 = 3.0;
const KIND_IMAGE: f32 = 4.0;
const KIND_GLYPH_SHADOW: f32 = 5.0;
const KIND_ARC: f32 = 6.0;
const KIND_LINE: f32 = 7.0;
const KIND_TURNED_IMAGE: f32 = 8.0;
const KIND_BOX_SHADOW: f32 = 9.0;
/// A material quad (MAT-18): drawn by its material's pipeline, never by the UI's own shader.
/// `euc_materials::UI_KIND_MATERIAL`.
const KIND_MATERIAL: f32 = 10.0;
/// A glyph from its distance field (UI-10).
const KIND_FIELD_GLYPH: f32 = 11.0;
/// UI-46.
const KIND_GRADIENT: f32 = 12.0;
/// One triangle of a polygon (UI-46).
const KIND_TRIANGLE: f32 = 13.0;

/// An image's smooth level when it has none: read nearest.
const NEAREST: f32 = -1.0;

static NEXT_RENDERER: AtomicUsize = AtomicUsize::new(1);

/// Screen layers, each with its own draw list and instance buffer.
const LAYERS: usize = ScreenLayer::ALL.len();

/// Globals bytes: size, mode, white, then the projection terms for occlusion.
const GLOBALS_BYTES: u64 = 32;

/// Linear 1.0 on a float target, in nits (scRGB).
const SCRGB_WHITE_NITS: f32 = 80.0;

/// The clip before any `PushClip`: larger than any target.
const NO_CLIP: Rect = Rect::new(0.0, 0.0, 65_536.0, 65_536.0);

/// Errors from the GPU path.
#[derive(Debug, thiserror::Error)]
pub enum UiRenderError {
    #[error(transparent)]
    Rhi(#[from] RhiError),
    #[error("the target texture does not exist")]
    UnknownTarget,
    #[error("the target is {target:?} but the UI renderer was made for {pipeline:?}")]
    FormatMismatch { target: Format, pipeline: Format },
}

/// What the GPU path did, for tests, overlays and budgets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UiRenderStats {
    /// Frames synced from a [`UiFrameHandle`].
    pub frames: u64,
    /// Quads in the current instance buffer.
    pub instances: u32,
    /// Draw calls per target: one per run of quads that share a glyph page and an image.
    pub draw_calls: u32,
    /// Glyph atlas pages uploaded, ever.
    pub page_uploads: u64,
    /// Images uploaded, ever.
    pub image_uploads: u64,
    /// Times a layer's instance buffer was rebuilt, ever. Unchanged layers reuse theirs.
    pub instance_uploads: u64,
    /// Rebuilds of each screen layer's instances (world, HUD, menu, modal), ever.
    pub layer_rebuilds: [u64; LAYERS],
    /// Glyph atlas bytes uploaded, ever: only the changed box of a page.
    pub page_upload_bytes: u64,
    /// GPU time of the last timed UI pass, when timing is on and the adapter has timestamps.
    pub gpu_ms: Option<f64>,
}

/// The changed box `[x, y, w, h]` of a glyph page, waiting for upload.
struct PageUpload {
    index: u16,
    size: u32,
    /// Bytes a texel: 1 for coverage (R8), 4 for distance fields (RGBA8).
    channels: u32,
    region: [u32; 4],
    pixels: Vec<u8>,
}

#[derive(Default)]
struct FrameSlot {
    /// Each screen layer's draw list and a revision that bumps when it changes.
    layers: [(DrawList, u64); LAYERS],
    // What the game side has handed over.
    sent_generation: Option<u64>,
    sent_atlas_revision: Option<u64>,
    sent_pages: Vec<Option<u64>>,
    sent_images_revision: Option<u64>,
    sent_images: Vec<Option<u64>>,
    /// A new renderer took the handle over: send every page and image again.
    resend: bool,
    /// The renderer that reads this handle.
    reader: Option<usize>,
    // What waits for the renderer.
    generation: u64,
    pages: Vec<PageUpload>,
    images: Vec<(ImageId, UiImage)>,
    stats: UiRenderStats,
}

/// The shared handle a game hands its UI frames to. Clone it freely; one renderer or
/// [`crate::UiFeature`] reads it.
///
/// Each frame, after [`UiTree::update`], call [`UiFrameHandle::submit`]. It copies the draw
/// list (only when it changed) and the atlas pages and images that changed since the last
/// submit. The renderer uploads them on its next frame.
#[derive(Clone, Default)]
pub struct UiFrameHandle(Arc<Mutex<FrameSlot>>);

impl std::fmt::Debug for UiFrameHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiFrameHandle")
            .field("stats", &self.stats())
            .finish()
    }
}

impl UiFrameHandle {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, FrameSlot> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Hands over this frame of `ui`: each layer's draw list, the glyph atlas and images.
    pub fn submit(&self, ui: &UiTree) {
        let layers = ScreenLayer::ALL.map(|layer| ui.layer_list(layer).0);
        self.submit_layers(layers, ui.text().atlas(), ui.images());
    }

    /// Hands over a draw list with the atlas and images it refers to, as one layer.
    pub fn submit_parts(&self, list: &DrawList, atlas: &GlyphAtlas, images: &ImageStore) {
        let empty = DrawList::new();
        self.submit_layers([&empty, list, &empty, &empty], atlas, images);
    }

    fn submit_layers(&self, lists: [&DrawList; LAYERS], atlas: &GlyphAtlas, images: &ImageStore) {
        let mut slot = self.lock();
        let s = &mut *slot;
        if s.resend {
            s.resend = false;
            s.sent_generation = None;
            s.sent_images_revision = None;
            s.sent_images.clear();
        }
        // Glyph pages: all of them after the atlas was cleared, otherwise the changed ones.
        if s.sent_generation != Some(atlas.generation()) {
            s.sent_generation = Some(atlas.generation());
            s.sent_atlas_revision = None;
            s.sent_pages.clear();
            s.pages.clear();
            s.generation = atlas.generation();
        }
        if s.sent_atlas_revision != Some(atlas.revision()) {
            s.sent_atlas_revision = Some(atlas.revision());
            for (i, page) in atlas.pages().iter().enumerate() {
                if s.sent_pages.len() <= i {
                    s.sent_pages.resize(i + 1, None);
                }
                let Some(changed) = page.changed_since(s.sent_pages[i]) else {
                    continue;
                };
                s.sent_pages[i] = Some(page.revision());
                let index = i as u16;
                match s.pages.iter_mut().find(|p| p.index == index) {
                    Some(pending) => {
                        // Still waiting: widen its box and take the texels again.
                        let [ax, ay, aw, ah] = pending.region;
                        let [bx, by, bw, bh] = changed;
                        let (x0, y0) = (ax.min(bx), ay.min(by));
                        let (x1, y1) = ((ax + aw).max(bx + bw), (ay + ah).max(by + bh));
                        pending.region = [x0, y0, x1 - x0, y1 - y0];
                        pending.pixels = page.region_pixels(pending.region);
                    }
                    None => s.pages.push(PageUpload {
                        index,
                        size: page.size,
                        channels: page.channels(),
                        region: changed,
                        pixels: page.region_pixels(changed),
                    }),
                }
            }
        }
        if s.sent_images_revision != Some(images.revision()) {
            s.sent_images_revision = Some(images.revision());
            for i in 0..images.len() {
                let id = ImageId(i as u32);
                let revision = images.image_revision(id);
                if s.sent_images.len() <= i {
                    s.sent_images.resize(i + 1, None);
                }
                if s.sent_images[i] == revision {
                    continue;
                }
                s.sent_images[i] = revision;
                let Some(image) = images.get(id) else {
                    continue;
                };
                match s.images.iter_mut().find(|(pending, _)| *pending == id) {
                    Some((_, pending)) => pending.clone_from(image),
                    None => s.images.push((id, image.clone())),
                }
            }
        }
        for ((draw, revision), list) in s.layers.iter_mut().zip(lists) {
            if draw != list {
                draw.cmds.clone_from(&list.cmds);
                draw.atlas_generation = list.atlas_generation;
                *revision += 1;
            }
        }
    }

    /// Draws nothing from the next frame on.
    pub fn clear(&self) {
        let mut slot = self.lock();
        for (draw, revision) in &mut slot.layers {
            if !draw.is_empty() {
                draw.clear();
                *revision += 1;
            }
        }
    }

    /// What the renderer reading this handle did, as of its last frame.
    pub fn stats(&self) -> UiRenderStats {
        self.lock().stats
    }
}

/// The UI pipeline's groups: the globals, the glyph page and image, the scene depth. A UI
/// material's pipeline has the same three (`euc_materials::ui`, MAT-18), so they stay bound when
/// a run switches to it.
pub fn layout_descs() -> [BindGroupLayoutDesc; 3] {
    [
        BindGroupLayoutDesc::new(
            "euc_ui.globals",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX_FRAGMENT,
                BindingType::UniformBuffer,
            )],
        ),
        BindGroupLayoutDesc::new(
            "euc_ui.textures",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(1, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            ],
        ),
        BindGroupLayoutDesc::new(
            "euc_ui.scene_depth",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX,
                BindingType::DEPTH_2D,
            )],
        ),
    ]
}

/// The instance buffer: one [`INSTANCE_BYTES`] instance a quad, ten `Float32x4`.
pub fn instance_layout() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: INSTANCE_BYTES,
        step: VertexStepMode::Instance,
        attributes: (0..10)
            .map(|i| VertexAttribute {
                location: i,
                format: VertexFormat::Float32x4,
                offset: u64::from(i) * 16,
            })
            .collect(),
    }
}

/// One draw call: a run of one layer's instances that share a glyph page and an image, or a
/// run of one material's quads.
#[derive(Clone, Copy, Debug)]
struct DrawBatch {
    instances: Buffer,
    first: u32,
    count: u32,
    group: BindGroup,
    /// The material that draws this run ([`DrawCmd::Material`], MAT-18).
    material: Option<u32>,
}

/// A batch as recorded: a material run carries its pipeline and group 3 for this frame.
#[derive(Clone, Copy, Debug)]
struct RecordBatch {
    batch: DrawBatch,
    material: Option<(PipelineHandle, BindGroup)>,
}

/// A batch while the instance list is built.
#[derive(Clone, Copy, Debug)]
struct OpenBatch {
    first: u32,
    count: u32,
    page: Option<u16>,
    image: Option<u32>,
    material: Option<u32>,
}

/// Everything needed to record one frame's UI into an open render pass. Cheap to clone and
/// `Send`, so a render-graph pass can carry it.
#[derive(Clone, Debug)]
pub struct UiDraw {
    pipeline: PipelineHandle,
    globals: BindGroup,
    batches: Arc<[RecordBatch]>,
    timing: Option<TimestampPool>,
    /// Group 2 with no scene depth: nothing is hidden.
    no_depth: BindGroup,
    depth_layout: BindGroupLayout,
}

impl UiDraw {
    /// Records the draws into the open render pass.
    pub fn record(&self, encoder: &mut CommandEncoder) {
        if self.batches.is_empty() {
            return;
        }
        encoder.set_pipeline(self.pipeline);
        encoder.set_bind_group(2, self.no_depth);
        self.record_batches(encoder);
    }

    /// Records the draws, hiding the runs under [`DrawCmd::Occlude`] whose anchor `depth` (a
    /// reverse-Z depth texture of the scene, any size) says the scene is in front. Needs a
    /// draw made with the view's projection ([`UiRenderer::draw_layers`]).
    pub fn record_occluded(&self, rec: &mut impl Recorder, depth: Texture) {
        if self.batches.is_empty() {
            return;
        }
        rec.encoder().set_pipeline(self.pipeline);
        rec.bind_sequential(
            2,
            "euc_ui.scene_depth",
            self.depth_layout,
            [BindingResource::Texture(depth)],
        );
        self.record_batches(rec.encoder());
    }

    fn record_batches(&self, encoder: &mut CommandEncoder) {
        encoder.set_bind_group(0, self.globals);
        // A material's pipeline has the UI's groups 0 to 2, so they stay bound across it.
        let mut on_material = false;
        for RecordBatch { batch, material } in self.batches.iter() {
            match material {
                Some((pipeline, group)) => {
                    encoder.set_pipeline(*pipeline);
                    encoder.set_bind_group(3, *group);
                    on_material = true;
                }
                None if on_material => {
                    encoder.set_pipeline(self.pipeline);
                    on_material = false;
                }
                None => {}
            }
            encoder.set_bind_group(1, batch.group);
            encoder.set_vertex_buffer(0, batch.instances, u64::from(batch.first) * INSTANCE_BYTES);
            encoder.draw(6, batch.count, 0, 0);
        }
    }

    /// Writes the start timestamp, outside a render pass, when this draw is timed.
    pub fn begin_timing(&self, encoder: &mut CommandEncoder) {
        if let Some(pool) = self.timing {
            encoder.write_timestamp(pool.at(0));
        }
    }

    /// Writes the end timestamp and resolves both, outside a render pass.
    pub fn end_timing(&self, encoder: &mut CommandEncoder) {
        if let Some(pool) = self.timing {
            encoder.write_timestamp(pool.at(1));
            encoder.resolve_timestamps(pool, 0, 2);
        }
    }

    /// Draw calls [`Self::record`] makes.
    pub fn draw_calls(&self) -> usize {
        self.batches.len()
    }
}

/// One screen layer's instances on the GPU.
#[derive(Default)]
struct LayerInstances {
    buffer: Option<Buffer>,
    capacity: u64,
    count: u32,
    batches: Vec<DrawBatch>,
    /// The slot revision these were built from.
    drawn: Option<u64>,
}

struct ImageTexture {
    texture: Texture,
    width: u32,
    height: u32,
    levels: u32,
}

/// Draws UI frames with the RHI for one target format.
pub struct UiRenderer {
    device: Device,
    format: Format,
    linear: bool,
    pipeline: PipelineHandle,
    globals_layout: BindGroupLayout,
    textures_layout: BindGroupLayout,
    depth_layout: BindGroupLayout,
    /// Uniforms per target size and projection terms.
    globals: Vec<(GlobalsKey, Buffer, BindGroup)>,
    generation: u64,
    pages: Vec<Option<Texture>>,
    /// Bytes a texel of each page's texture.
    page_channels: Vec<u32>,
    images: HashMap<u32, ImageTexture>,
    blank_page: Texture,
    blank_image: Texture,
    blank_depth: Texture,
    no_depth: BindGroup,
    groups: HashMap<(Option<u16>, Option<u32>), BindGroup>,
    layers: [LayerInstances; LAYERS],
    bytes: Vec<u8>,
    clips: Vec<Clip>,
    open: Vec<OpenBatch>,
    /// Linear white on a float target, from the paper white; 1.0 elsewhere.
    white: f32,
    handle: Option<usize>,
    /// Tells handles which renderer reads them.
    id: usize,
    local: UiFrameHandle,
    timing: Option<TimestampPool>,
    timing_handed_out: bool,
    timing_pending: bool,
    stats: UiRenderStats,
    /// The material runtime material quads come from (MAT-18).
    #[cfg(feature = "materials")]
    materials: Option<euc_materials::SharedRuntime>,
}

impl UiRenderer {
    /// A renderer for targets of `format`.
    pub fn new(device: &Device, format: Format) -> Result<Self, UiRenderError> {
        let Quads {
            pipeline,
            globals_layout,
            textures_layout,
            depth_layout,
        } = quads_pipeline(device, format, device.caps().shader_depth_loads)?;
        let blank = |label: &str, format: Format, texel: &[u8]| -> Result<Texture, RhiError> {
            let texture = device.create_texture(&TextureDesc::d2(
                label,
                1,
                1,
                format,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            device.write_texture(texture, &TextureRegion::full(1, 1), texel, None)?;
            Ok(texture)
        };
        let blank_page = blank("euc_ui.blank_page", Format::R8Unorm, &[0])?;
        let blank_image = blank("euc_ui.blank_image", Format::Rgba8Unorm, &[0; 4])?;
        // Never read: a draw without the view's projection hides nothing.
        let blank_depth = device.create_texture(&TextureDesc::d2(
            "euc_ui.blank_depth",
            1,
            1,
            Format::Depth32Float,
            TextureUsage::SAMPLED | TextureUsage::DEPTH_STENCIL,
        ))?;
        let no_depth = device.create_bind_group(&BindGroupDesc::sequential(
            "euc_ui.scene_depth",
            depth_layout,
            vec![BindingResource::Texture(blank_depth)],
        ))?;
        let linear = format.is_srgb()
            || matches!(format.class(), FormatClass::Float16 | FormatClass::Float32);
        Ok(Self {
            device: device.clone(),
            format,
            linear,
            pipeline,
            globals_layout,
            textures_layout,
            depth_layout,
            globals: Vec::new(),
            generation: 0,
            pages: Vec::new(),
            page_channels: Vec::new(),
            images: HashMap::new(),
            blank_page,
            blank_image,
            blank_depth,
            no_depth,
            groups: HashMap::new(),
            layers: Default::default(),
            bytes: Vec::new(),
            clips: Vec::new(),
            open: Vec::new(),
            white: 1.0,
            handle: None,
            id: NEXT_RENDERER.fetch_add(1, Ordering::Relaxed),
            local: UiFrameHandle::new(),
            timing: None,
            timing_handed_out: false,
            timing_pending: false,
            stats: UiRenderStats::default(),
            #[cfg(feature = "materials")]
            materials: None,
        })
    }

    /// Draws [`DrawCmd::Material`] quads with their materials from `runtime` (MAT-18), and
    /// registers this renderer's target format with it. Without it, a material quad draws
    /// its tint.
    #[cfg(feature = "materials")]
    pub fn set_materials(
        &mut self,
        runtime: euc_materials::SharedRuntime,
    ) -> Result<(), UiRenderError> {
        if let Ok(mut rt) = runtime.lock() {
            rt.add_ui_target(self.format)
                .map_err(|e| UiRenderError::Rhi(RhiError::Pipeline(e.to_string())))?;
        }
        self.materials = Some(runtime);
        for layer in &mut self.layers {
            layer.drawn = None;
        }
        Ok(())
    }

    /// Whether material quads are drawn with their materials.
    fn draws_materials(&self) -> bool {
        #[cfg(feature = "materials")]
        {
            self.materials.is_some()
        }
        #[cfg(not(feature = "materials"))]
        {
            false
        }
    }

    /// This frame's pipeline and group 3 for each batch's material; a material batch whose
    /// pipeline is not ready draws nothing.
    fn resolve_materials(&self, batches: Vec<DrawBatch>) -> Vec<RecordBatch> {
        #[cfg(feature = "materials")]
        let mut runtime = self.materials.as_ref().and_then(|r| r.lock().ok());
        batches
            .into_iter()
            .filter_map(|batch| {
                let Some(_id) = batch.material else {
                    return Some(RecordBatch {
                        batch,
                        material: None,
                    });
                };
                #[cfg(feature = "materials")]
                {
                    let draw = runtime
                        .as_mut()
                        .and_then(|rt| rt.ui_draw(euc_renderer::MaterialId(_id), self.format))?;
                    Some(RecordBatch {
                        batch,
                        material: Some((draw.pipeline, draw.bind_group)),
                    })
                }
                #[cfg(not(feature = "materials"))]
                None
            })
            .collect()
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn stats(&self) -> UiRenderStats {
        self.stats
    }

    /// The paper white the renderer reports, in nits, on an HDR output: on a float target the
    /// UI's white is drawn at it. `None` (SDR) draws white at linear 1.0.
    pub fn set_paper_white(&mut self, nits: Option<f32>) {
        let float = matches!(
            self.format.class(),
            FormatClass::Float16 | FormatClass::Float32
        );
        let white = match nits {
            Some(nits) if float && nits.is_finite() && nits > 0.0 => nits / SCRGB_WHITE_NITS,
            _ => 1.0,
        };
        if white != self.white {
            self.white = white;
            for (_, buffer, group) in self.globals.drain(..) {
                self.device.destroy_bind_group(group);
                self.device.destroy_buffer(buffer);
            }
        }
    }

    /// The linear value the UI's white is drawn at: 1.0, or the paper white over 80 nits.
    pub fn white_level(&self) -> f32 {
        self.white
    }

    /// Times the UI pass with GPU timestamps. Reading them waits for the previous frame, so
    /// leave it off outside profiling. Returns false when the adapter has no timestamps.
    pub fn set_gpu_timing(&mut self, on: bool) -> bool {
        if !on {
            if let Some(pool) = self.timing.take() {
                self.device.destroy_timestamp_pool(pool);
            }
            self.stats.gpu_ms = None;
            return true;
        }
        if self.timing.is_some() {
            return true;
        }
        if !self.device.caps().timestamps_in_encoders {
            return false;
        }
        match self.device.create_timestamp_pool(2) {
            Ok(pool) => {
                self.timing = Some(pool);
                true
            }
            Err(_) => false,
        }
    }

    /// The clear value for `color` on this renderer's target.
    pub fn clear_value(&self, color: Color) -> [f64; 4] {
        let c = if self.linear {
            let w = self.white;
            [
                linear(color.r) * w,
                linear(color.g) * w,
                linear(color.b) * w,
            ]
        } else {
            [color.r, color.g, color.b]
        };
        [
            f64::from(c[0]),
            f64::from(c[1]),
            f64::from(c[2]),
            f64::from(color.a),
        ]
    }

    /// Draws `ui`'s current frame into `target` (a swapchain image or any texture of this
    /// renderer's format with `COLOR_TARGET` usage), cleared to `clear` first or drawn over
    /// what is there. Submits the work; present or read the target afterwards.
    pub fn render(
        &mut self,
        ui: &UiTree,
        target: Texture,
        clear: Option<Color>,
    ) -> Result<(), UiRenderError> {
        let local = self.local.clone();
        local.submit(ui);
        self.render_frame(&local, target, clear)
    }

    /// Like [`Self::render`], for a frame handed over through a [`UiFrameHandle`].
    pub fn render_frame(
        &mut self,
        frame: &UiFrameHandle,
        target: Texture,
        clear: Option<Color>,
    ) -> Result<(), UiRenderError> {
        let desc = self
            .device
            .texture_desc(target)
            .ok_or(UiRenderError::UnknownTarget)?;
        if desc.format != self.format {
            return Err(UiRenderError::FormatMismatch {
                target: desc.format,
                pipeline: self.format,
            });
        }
        self.sync(frame)?;
        let draw = self.draw_for(desc.extent[0], desc.extent[1])?;
        let attachment = match clear {
            Some(color) => ColorAttachment::clear(target, self.clear_value(color)),
            None => ColorAttachment::load(target),
        };
        self.device.submit_with("euc_ui.render", |encoder| {
            draw.begin_timing(encoder);
            encoder.begin_render_pass(&RenderPassDesc {
                label: "euc_ui.render".into(),
                color: vec![attachment],
                ..RenderPassDesc::default()
            });
            draw.record(encoder);
            encoder.end_render_pass();
            draw.end_timing(encoder);
        });
        frame.lock().stats = self.stats;
        Ok(())
    }

    /// Takes the frame waiting in `frame`: uploads changed atlas pages and images, and
    /// rebuilds the instance buffer when the draw list changed.
    pub fn sync(&mut self, frame: &UiFrameHandle) -> Result<(), UiRenderError> {
        self.read_timing();
        self.timing_handed_out = false;
        let mut slot = frame.lock();
        let handle = Arc::as_ptr(&frame.0) as usize;
        if self.handle != Some(handle) {
            // A different handle: its pages and images replace the ones held.
            if self.handle.is_some() {
                self.reset_textures();
            }
            self.handle = Some(handle);
            for layer in &mut self.layers {
                layer.drawn = None;
            }
        }
        if slot.reader != Some(self.id) {
            // Another renderer read this handle before: ask for everything again.
            if slot.reader.is_some() {
                slot.resend = true;
            }
            slot.reader = Some(self.id);
        }
        let mut textures_changed = false;
        if slot.generation != self.generation {
            self.generation = slot.generation;
            for texture in self.pages.drain(..).flatten() {
                self.device.destroy_texture(texture);
            }
            self.page_channels.clear();
            self.clear_groups();
            textures_changed = true;
        }
        let uploads = std::mem::take(&mut slot.pages);
        for page in &uploads {
            textures_changed |= self.upload_page(page)?;
        }
        let images = std::mem::take(&mut slot.images);
        for (id, image) in &images {
            textures_changed |= self.upload_image(*id, image)?;
        }
        let mut rebuilt = false;
        for i in 0..LAYERS {
            let (list, revision) = &slot.layers[i];
            if textures_changed || self.layers[i].drawn != Some(*revision) {
                self.layers[i].drawn = Some(*revision);
                self.rebuild(i, list)?;
                rebuilt = true;
            }
        }
        if rebuilt {
            self.stats.instances = self.layers.iter().map(|l| l.count).sum();
            self.stats.draw_calls = self.layers.iter().map(|l| l.batches.len() as u32).sum();
        }
        self.stats.frames += 1;
        slot.stats = self.stats;
        Ok(())
    }

    /// True when `layer` drew nothing in the last synced frame.
    pub fn layer_is_empty(&self, layer: ScreenLayer) -> bool {
        self.layers[layer as usize].batches.is_empty()
    }

    /// The draws of every layer for a `width`×`height` target, ready to record.
    pub fn draw_for(&mut self, width: u32, height: u32) -> Result<UiDraw, UiRenderError> {
        self.draw_layers(width, height, &ScreenLayer::ALL, None)
    }

    /// The draws of `layers` for a `width`×`height` target. With the view's projection matrix
    /// terms `[m[2].z, m[3].z, m[2].w, m[3].w]` (column, row), [`UiDraw::record_occluded`]
    /// hides what [`DrawCmd::Occlude`] puts behind the scene.
    pub fn draw_layers(
        &mut self,
        width: u32,
        height: u32,
        layers: &[ScreenLayer],
        projection: Option<[f32; 4]>,
    ) -> Result<UiDraw, UiRenderError> {
        let key = GlobalsKey {
            width: width.max(1),
            height: height.max(1),
            projection: projection.unwrap_or([0.0; 4]).map(f32::to_bits),
        };
        let globals = self.globals(key)?;
        let batches: Vec<DrawBatch> = layers
            .iter()
            .flat_map(|&l| self.layers[l as usize].batches.iter().copied())
            .collect();
        let batches = self.resolve_materials(batches);
        let timing = if self.timing_handed_out {
            None
        } else {
            self.timing
        };
        if timing.is_some() {
            self.timing_handed_out = true;
            self.timing_pending = true;
        }
        Ok(UiDraw {
            pipeline: self.pipeline,
            globals,
            batches: Arc::from(batches),
            timing,
            no_depth: self.no_depth,
            depth_layout: self.depth_layout,
        })
    }

    fn read_timing(&mut self) {
        if !self.timing_pending {
            return;
        }
        self.timing_pending = false;
        let Some(pool) = self.timing else {
            return;
        };
        if let Ok(times) = self.device.read_timestamps(pool, 0, 2)
            && let [start, end] = times[..]
        {
            self.stats.gpu_ms = Some((end - start).max(0.0) / 1.0e6);
        }
    }

    fn globals(&mut self, key: GlobalsKey) -> Result<BindGroup, UiRenderError> {
        if let Some((_, _, group)) = self.globals.iter().find(|(k, _, _)| *k == key) {
            return Ok(*group);
        }
        // Keep a few sizes and projections (views and windows); drop the oldest.
        if self.globals.len() >= 6 {
            let (_, buffer, group) = self.globals.remove(0);
            self.device.destroy_bind_group(group);
            self.device.destroy_buffer(buffer);
        }
        let mut bytes = Vec::with_capacity(GLOBALS_BYTES as usize);
        bytes.extend((key.width as f32).to_le_bytes());
        bytes.extend((key.height as f32).to_le_bytes());
        bytes.extend(u32::from(self.linear).to_le_bytes());
        bytes.extend(self.white.to_le_bytes());
        for bits in key.projection {
            bytes.extend(bits.to_le_bytes());
        }
        let buffer = self.device.create_buffer_init(
            &BufferDesc::new("euc_ui.globals", GLOBALS_BYTES, BufferUsage::UNIFORM),
            &bytes,
        )?;
        let group = self.device.create_bind_group(&BindGroupDesc::sequential(
            "euc_ui.globals",
            self.globals_layout,
            vec![BindingResource::buffer(buffer)],
        ))?;
        self.globals.push((key, buffer, group));
        Ok(group)
    }

    fn upload_page(&mut self, page: &PageUpload) -> Result<bool, UiRenderError> {
        let index = usize::from(page.index);
        let [x, y, w, h] = page.region;
        let format = match page.channels {
            1 => Format::R8Unorm,
            4 => Format::Rgba8Unorm,
            _ => return Ok(false),
        };
        let bytes = w as usize * h as usize * page.channels as usize;
        if page.size == 0
            || w == 0
            || h == 0
            || x + w > page.size
            || y + h > page.size
            || page.pixels.len() < bytes
        {
            return Ok(false);
        }
        if self.pages.len() <= index {
            self.pages.resize(index + 1, None);
            self.page_channels.resize(index + 1, 0);
        }
        if self.page_channels[index] != page.channels
            && let Some(old) = self.pages[index].take()
        {
            // The page changed kind: a new texture of the other format.
            self.device.destroy_texture(old);
            self.clear_groups();
        }
        let mut created = false;
        let texture = match self.pages[index] {
            Some(texture) => texture,
            None => {
                let texture = self.device.create_texture(&TextureDesc::d2(
                    "euc_ui.glyph_page",
                    page.size,
                    page.size,
                    format,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                ))?;
                self.pages[index] = Some(texture);
                self.page_channels[index] = page.channels;
                created = true;
                texture
            }
        };
        let region = TextureRegion {
            origin: [x, y, 0],
            extent: [w, h, 1],
            ..TextureRegion::full(page.size, page.size)
        };
        self.device
            .write_texture(texture, &region, &page.pixels[..bytes], None)?;
        self.stats.page_uploads += 1;
        self.stats.page_upload_bytes += bytes as u64;
        Ok(created)
    }

    fn upload_image(&mut self, id: ImageId, image: &UiImage) -> Result<bool, UiRenderError> {
        let texels = image.width as usize * image.height as usize * 4;
        if image.width == 0 || image.height == 0 || image.rgba.len() < texels {
            return Ok(false);
        }
        let mut created = false;
        let same = self.images.get(&id.0).is_some_and(|t| {
            t.width == image.width && t.height == image.height && t.levels == image.levels()
        });
        if !same {
            if let Some(old) = self.images.remove(&id.0) {
                self.device.destroy_texture(old.texture);
                self.clear_groups();
            }
            let texture = self.device.create_texture(
                &TextureDesc::d2(
                    "euc_ui.image",
                    image.width,
                    image.height,
                    Format::Rgba8Unorm,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                )
                .with_mips(image.levels() as u16),
            )?;
            self.images.insert(
                id.0,
                ImageTexture {
                    texture,
                    width: image.width,
                    height: image.height,
                    levels: image.levels(),
                },
            );
            created = true;
        }
        if let Some(t) = self.images.get(&id.0) {
            for mip in 0..image.levels() {
                let (width, height, pixels) = image.level(mip as usize);
                let region = TextureRegion {
                    mip,
                    ..TextureRegion::full(width, height)
                };
                let bytes = width as usize * height as usize * 4;
                self.device
                    .write_texture(t.texture, &region, &pixels[..bytes], None)?;
            }
        }
        self.stats.image_uploads += 1;
        Ok(created)
    }

    fn clear_groups(&mut self) {
        for (_, group) in self.groups.drain() {
            self.device.destroy_bind_group(group);
        }
    }

    fn reset_textures(&mut self) {
        for texture in self.pages.drain(..).flatten() {
            self.device.destroy_texture(texture);
        }
        self.page_channels.clear();
        for (_, image) in self.images.drain() {
            self.device.destroy_texture(image.texture);
        }
        self.clear_groups();
    }

    /// Turns layer `layer`'s draw list into instances and batches and uploads them.
    fn rebuild(&mut self, layer: usize, list: &DrawList) -> Result<(), UiRenderError> {
        self.bytes.clear();
        self.open.clear();
        self.clips.clear();
        self.clips.push(Clip::new(NO_CLIP));
        let mut count = 0_u32;
        let mut occluder = [0.0_f32; 4];
        for cmd in &list.cmds {
            let clip = self.clips.last().copied().unwrap_or(Clip::new(NO_CLIP));
            match cmd {
                DrawCmd::Occlude(o) => {
                    occluder = match o {
                        Some(o) if o.depth > 0.0 => [o.anchor.0, o.anchor.1, o.depth, 1.0],
                        _ => [0.0; 4],
                    };
                    continue;
                }
                DrawCmd::PushClip(rect) => {
                    self.clips.push(clip.intersect(*rect));
                    continue;
                }
                DrawCmd::PushRoundedClip { rect, radius } => {
                    self.clips.push(clip.rounded(*rect, *radius));
                    continue;
                }
                DrawCmd::PopClip => {
                    if self.clips.len() > 1 {
                        self.clips.pop();
                    }
                    continue;
                }
                _ => {}
            }
            if let DrawCmd::Polygon { points, color } = cmd {
                for triangle in triangulate(points) {
                    self.add_quad(
                        &triangle_quad(&triangle, *color),
                        &clip,
                        occluder,
                        &mut count,
                    );
                }
                continue;
            }
            if let Some(quad) = self.quad(cmd) {
                self.add_quad(&quad, &clip, occluder, &mut count);
            }
        }

        let mut batches = std::mem::take(&mut self.layers[layer].batches);
        batches.clear();
        self.layers[layer].count = count;
        if self.bytes.is_empty() {
            // Nothing to draw; keep the buffer for when the layer fills again.
            self.layers[layer].batches = batches;
            return Ok(());
        }
        let needed = self.bytes.len() as u64;
        let l = &mut self.layers[layer];
        if needed > l.capacity {
            if let Some(old) = l.buffer.take() {
                self.device.destroy_buffer(old);
            }
            let capacity = needed.next_power_of_two().max(INSTANCE_BYTES * 64);
            l.buffer = Some(self.device.create_buffer(&BufferDesc::new(
                "euc_ui.instances",
                capacity,
                BufferUsage::VERTEX,
            ))?);
            l.capacity = capacity;
        }
        let Some(buffer) = l.buffer else {
            return Ok(());
        };
        self.device.write_buffer(buffer, 0, &self.bytes)?;
        for i in 0..self.open.len() {
            let open = self.open[i];
            let group = self.group(open.page, open.image)?;
            batches.push(DrawBatch {
                instances: buffer,
                first: open.first,
                count: open.count,
                group,
                material: open.material,
            });
        }
        self.layers[layer].batches = batches;
        self.stats.instance_uploads += 1;
        self.stats.layer_rebuilds[layer] += 1;
        Ok(())
    }

    /// Adds one instance to the layer being built, in the open batch or a new one, unless the
    /// clip leaves nothing of it.
    fn add_quad(&mut self, quad: &Quad, clip: &Clip, occluder: [f32; 4], count: &mut u32) {
        let region = clip.rect.intersect(quad.area);
        if region.is_empty() {
            return;
        }
        let fits = self.open.last().is_some_and(|b| {
            (quad.page.is_none() || b.page.is_none() || b.page == quad.page)
                && (quad.image.is_none() || b.image.is_none() || b.image == quad.image)
                && b.material == quad.material
        });
        if !fits {
            self.open.push(OpenBatch {
                first: *count,
                count: 0,
                page: None,
                image: None,
                material: quad.material,
            });
        }
        if let Some(batch) = self.open.last_mut() {
            batch.count += 1;
            batch.page = batch.page.or(quad.page);
            batch.image = batch.image.or(quad.image);
        }
        let region = [region.x, region.y, region.right(), region.bottom()];
        let c = quad.color;
        let c2 = quad.color2;
        let mut rounds = [[0.0_f32; 4]; ROUND_CLIPS];
        let mut radii = [0.0, 0.0, quad.smooth, 0.0];
        for (i, (r, radius)) in clip.rounds().enumerate() {
            rounds[i] = [r.x, r.y, r.w, r.h];
            radii[i] = radius;
        }
        for v in quad
            .a
            .into_iter()
            .chain(quad.b)
            .chain(region)
            .chain([c.r, c.g, c.b, c.a])
            .chain([c2.r, c2.g, c2.b, c2.a])
            .chain(quad.params)
            .chain(occluder)
            .chain(rounds.into_iter().flatten())
            .chain(radii)
        {
            self.bytes.extend(v.to_le_bytes());
        }
        *count += 1;
    }

    /// The level a mipped image is read at, or [`NEAREST`].
    fn smooth_level(&self, image: ImageId, rect: Rect, uv: Rect) -> f32 {
        match self.images.get(&image.0) {
            Some(t) if t.levels > 1 => image_lod(t.width, t.height, t.levels, rect, uv),
            _ => NEAREST,
        }
    }

    fn group(&mut self, page: Option<u16>, image: Option<u32>) -> Result<BindGroup, UiRenderError> {
        if let Some(group) = self.groups.get(&(page, image)) {
            return Ok(*group);
        }
        let page_texture = page
            .and_then(|p| self.pages.get(usize::from(p)).copied().flatten())
            .unwrap_or(self.blank_page);
        let image_texture = image
            .and_then(|i| self.images.get(&i).map(|t| t.texture))
            .unwrap_or(self.blank_image);
        let group = self.device.create_bind_group(&BindGroupDesc::sequential(
            "euc_ui.textures",
            self.textures_layout,
            vec![
                BindingResource::Texture(page_texture),
                BindingResource::Texture(image_texture),
            ],
        ))?;
        self.groups.insert((page, image), group);
        Ok(group)
    }

    /// The instance for one command, or `None` when it draws nothing (as in `Canvas`).
    fn quad(&self, cmd: &DrawCmd) -> Option<Quad> {
        let rect4 = |r: &Rect| [r.x, r.y, r.w, r.h];
        Some(match cmd {
            DrawCmd::Rect { rect, color } => Quad {
                area: *rect,
                a: rect4(rect),
                b: [0.0; 4],
                color: *color,
                color2: Color::TRANSPARENT,
                params: [KIND_RECT, 0.0, 0.0, 0.0],
                page: None,
                image: None,
                material: None,
                smooth: NEAREST,
            },
            DrawCmd::RoundedRect {
                rect,
                radius,
                color,
                border_width,
                border_color,
            } => {
                let radius = radius.clamp(0.0, rect.w.min(rect.h) * 0.5);
                let inner = rect.inset(border_width.max(0.0));
                let inner_radius = (radius - border_width).max(0.0);
                Quad {
                    area: *rect,
                    a: rect4(rect),
                    b: rect4(&inner),
                    color: *color,
                    color2: *border_color,
                    params: [KIND_ROUNDED, radius, inner_radius, *border_width],
                    page: None,
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::BoxShadow {
                rect,
                radius,
                blur,
                color,
            } => Quad {
                area: box_shadow_area(*rect, *blur),
                a: rect4(rect),
                b: [0.0; 4],
                color: *color,
                color2: Color::TRANSPARENT,
                params: [
                    KIND_BOX_SHADOW,
                    radius.clamp(0.0, rect.w.min(rect.h) * 0.5),
                    box_shadow_sigma(*blur),
                    0.0,
                ],
                page: None,
                image: None,
                material: None,
                smooth: NEAREST,
            },
            DrawCmd::Circle {
                center,
                radius,
                color,
                stroke,
            } => {
                let r = radius + stroke * 0.5 + 1.0;
                Quad {
                    area: Rect::new(center.0 - r, center.1 - r, r * 2.0, r * 2.0),
                    a: [center.0, center.1, *radius, *stroke],
                    b: [0.0; 4],
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_CIRCLE, 0.0, 0.0, 0.0],
                    page: None,
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::Glyph {
                rect,
                page,
                uv,
                color,
            } => {
                self.pages.get(usize::from(*page)).copied().flatten()?;
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                Quad {
                    area: *rect,
                    a: rect4(rect),
                    b: rect4(uv),
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_GLYPH, 0.0, 0.0, 0.0],
                    page: Some(*page),
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::FieldGlyph {
                rect,
                page,
                uv,
                color,
                range,
                blur,
            } => {
                self.pages.get(usize::from(*page)).copied().flatten()?;
                if rect.w <= 0.0 || rect.h <= 0.0 || uv.w < 1.0 || uv.h < 1.0 {
                    return None;
                }
                Quad {
                    area: *rect,
                    a: rect4(rect),
                    b: rect4(uv),
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_FIELD_GLYPH, *range, blur.max(0.0), 0.0],
                    page: Some(*page),
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::GlyphShadow {
                rect,
                page,
                uv,
                color,
                blur,
            } => {
                self.pages.get(usize::from(*page)).copied().flatten()?;
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                Quad {
                    area: shadow_area(*rect, *blur),
                    a: rect4(rect),
                    b: rect4(uv),
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_GLYPH_SHADOW, blur.max(0.0), 0.0, 0.0],
                    page: Some(*page),
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::Arc {
                center,
                radius,
                width,
                start,
                sweep,
                color,
            } => {
                if *sweep <= 0.0 || *width <= 0.0 {
                    return None;
                }
                let (frame, full) = arc_frame(*start, *sweep);
                let r = radius + width * 0.5 + 1.0;
                Quad {
                    area: Rect::new(center.0 - r, center.1 - r, r * 2.0, r * 2.0),
                    a: [center.0, center.1, *radius, *width],
                    b: frame,
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_ARC, f32::from(u8::from(full)), 0.0, 0.0],
                    page: None,
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::Image {
                rect,
                image,
                uv,
                tint,
            } => {
                if !self.images.contains_key(&image.0) || rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                Quad {
                    area: *rect,
                    a: rect4(rect),
                    b: rect4(uv),
                    color: *tint,
                    color2: Color::TRANSPARENT,
                    params: [KIND_IMAGE, self.smooth_level(*image, *rect, *uv), 0.0, 0.0],
                    page: None,
                    image: Some(image.0),
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::Line {
                from,
                to,
                width,
                color,
            } => {
                if *width <= 0.0 {
                    return None;
                }
                Quad {
                    area: line_area(*from, *to, *width),
                    a: [from.0, from.1, to.0, to.1],
                    b: [0.0; 4],
                    color: *color,
                    color2: Color::TRANSPARENT,
                    params: [KIND_LINE, *width, 0.0, 0.0],
                    page: None,
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            DrawCmd::TurnedImage {
                rect,
                pivot,
                angle,
                image,
                uv,
                tint,
                mask,
            } => {
                if !self.images.contains_key(&image.0) || rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                let (mask_at, mask_r, masked) = match mask {
                    Some((c, r)) => (*c, *r, 1.0),
                    None => ((0.0, 0.0), 0.0, 0.0),
                };
                Quad {
                    area: turned_area(*rect, *pivot, *angle, *mask),
                    a: rect4(rect),
                    b: rect4(uv),
                    color: *tint,
                    // Not a colour: the mask's centre, radius and whether there is one.
                    color2: Color::rgba(mask_at.0, mask_at.1, mask_r, masked),
                    params: [KIND_TURNED_IMAGE, *angle, pivot.0, pivot.1],
                    page: None,
                    image: Some(image.0),
                    material: None,
                    smooth: self.smooth_level(*image, *rect, *uv),
                }
            }
            // With materials, the quad its material draws; without, its tint.
            DrawCmd::Material {
                rect,
                material,
                uv,
                tint,
            } => {
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                if self.draws_materials() {
                    Quad {
                        area: *rect,
                        a: rect4(rect),
                        b: rect4(uv),
                        color: *tint,
                        color2: Color::TRANSPARENT,
                        params: [KIND_MATERIAL, 0.0, 0.0, 0.0],
                        page: None,
                        image: None,
                        material: Some(*material),
                        smooth: NEAREST,
                    }
                } else {
                    Quad {
                        area: *rect,
                        a: rect4(rect),
                        b: [0.0; 4],
                        color: *tint,
                        color2: Color::TRANSPARENT,
                        params: [KIND_RECT, 0.0, 0.0, 0.0],
                        page: None,
                        image: None,
                        material: None,
                        smooth: NEAREST,
                    }
                }
            }
            DrawCmd::Gradient {
                rect,
                radius,
                from,
                to,
                direction,
            } => {
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                let axis = gradient_axis(*rect, *direction);
                Quad {
                    area: *rect,
                    a: rect4(rect),
                    b: [axis.0, axis.1, 0.0, 0.0],
                    color: *from,
                    color2: *to,
                    params: [
                        KIND_GRADIENT,
                        radius.clamp(0.0, rect.w.min(rect.h) * 0.5),
                        0.0,
                        0.0,
                    ],
                    page: None,
                    image: None,
                    material: None,
                    smooth: NEAREST,
                }
            }
            // A polygon is several quads: `rebuild` makes them.
            DrawCmd::Polygon { .. }
            | DrawCmd::PushClip(_)
            | DrawCmd::PushRoundedClip { .. }
            | DrawCmd::PopClip
            | DrawCmd::Occlude(_) => return None,
        })
    }
}

impl Drop for UiRenderer {
    fn drop(&mut self) {
        self.reset_textures();
        for (_, buffer, group) in self.globals.drain(..) {
            self.device.destroy_bind_group(group);
            self.device.destroy_buffer(buffer);
        }
        self.device.destroy_bind_group(self.no_depth);
        self.device.destroy_texture(self.blank_depth);
        for layer in &mut self.layers {
            if let Some(buffer) = layer.buffer.take() {
                self.device.destroy_buffer(buffer);
            }
        }
        if let Some(pool) = self.timing.take() {
            self.device.destroy_timestamp_pool(pool);
        }
        self.device.destroy_texture(self.blank_page);
        self.device.destroy_texture(self.blank_image);
    }
}

/// What a globals buffer was written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GlobalsKey {
    width: u32,
    height: u32,
    projection: [u32; 4],
}

struct Quad {
    /// The area `Canvas` shades for this command, before clipping.
    area: Rect,
    a: [f32; 4],
    b: [f32; 4],
    color: Color,
    color2: Color,
    params: [f32; 4],
    page: Option<u16>,
    image: Option<u32>,
    /// A material quad's material.
    material: Option<u32>,
    /// The level a mipped image is read at, or [`NEAREST`].
    smooth: f32,
}

/// The instance for one triangle of a polygon.
fn triangle_quad(t: &Triangle, color: Color) -> Quad {
    let [a, b, c] = t.points;
    let shows = t.outer.map(|o| f32::from(u8::from(o)));
    Quad {
        area: t.area(),
        a: [a.0, a.1, b.0, b.1],
        b: [c.0, c.1, 0.0, 0.0],
        color,
        color2: Color::TRANSPARENT,
        params: [KIND_TRIANGLE, shows[0], shows[1], shows[2]],
        page: None,
        image: None,
        material: None,
        smooth: NEAREST,
    }
}

fn linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The quads pipeline for targets of `format`, and its three bind group layouts.
struct Quads {
    pipeline: PipelineHandle,
    globals_layout: BindGroupLayout,
    textures_layout: BindGroupLayout,
    depth_layout: BindGroupLayout,
}

/// Builds [`Quads`], with the scene-depth tap when the device has `depth_loads`.
fn quads_pipeline(
    device: &Device,
    format: Format,
    depth_loads: bool,
) -> Result<Quads, UiRenderError> {
    let [globals_desc, textures_desc, depth_desc] = layout_descs();
    let globals_layout = device.create_bind_group_layout(&globals_desc)?;
    let textures_layout = device.create_bind_group_layout(&textures_desc)?;
    let depth_layout = device.create_bind_group_layout(&depth_desc)?;
    let library = ShaderLibrary::new();
    let shader = shader_for(depth_loads);
    let mut desc = GraphicsPipelineDesc::new("euc_ui.quads", library.stage(&shader, "vs"));
    desc.fragment = Some(library.stage(&shader, "fs"));
    desc.vertex_buffers = vec![instance_layout()];
    desc.color_targets = vec![ColorTarget::blended(format, BlendMode::Alpha)];
    desc.layouts = vec![globals_layout, textures_layout, depth_layout];
    let cache = device.pipeline_cache();
    let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
    // On a WebGPU page a new pipeline is `Pending` until a later poll reads its error scopes
    // (RHI-34); only `Failed` is an error here.
    if cache.status(pipeline) == PipelineStatus::Failed {
        return Err(UiRenderError::Rhi(RhiError::Pipeline(
            cache
                .error(pipeline)
                .unwrap_or_else(|| "UI pipeline failed".into()),
        )));
    }
    Ok(Quads {
        pipeline,
        globals_layout,
        textures_layout,
        depth_layout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RHI-34: without shader depth loads (WebGL2) the UI shader reads no depth texel, which
    /// WebGL2 cannot compile; with them it is the shader as written.
    #[test]
    fn a_device_without_depth_loads_reads_no_scene_depth() {
        assert!(SHADER.contains(DEPTH_TAP), "ui.wgsl's depth tap changed");
        let gl = shader_for(false);
        assert!(!gl.contains("textureLoad(scene_depth"));
        assert!(gl.contains(NO_DEPTH_TAP));
        assert_eq!(shader_for(true), SHADER);
    }

    /// RHI-34 B3: the shader without depth loads builds `euc_ui.quads` with the same layouts,
    /// ready, on the software driver.
    #[test]
    fn the_quads_pipeline_without_depth_loads_is_ready() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let pipeline = quads_pipeline(&device, Format::Rgba8UnormSrgb, false).unwrap();
        assert_eq!(
            device.pipeline_cache().status(pipeline.pipeline),
            PipelineStatus::Ready
        );
    }
}
