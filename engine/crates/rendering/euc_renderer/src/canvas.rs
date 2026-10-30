//! The pixel canvas: a 2D frame drawn at a fixed logical resolution (such as 160 by 144) and
//! scaled up to the window by whole pixels, letterboxed, with nearest sampling, so pixel art
//! stays sharp. It is the frame of a game on the `forward2d` pipeline, and draws before the
//! UI, so the engine's menus (the Settings screen) still go on top. Over a 3D pipeline
//! ([`Canvas2dFeature::over_world`]) it draws after post: a frame marked
//! [`CanvasFrame::overlay`] puts only its quads (text boxes, menus) over the world, and any
//! other frame covers the world as on `forward2d`.
//!
//! Textures are uploaded once ([`Canvas2d::add_texture`]) and kept on the GPU. Each frame the
//! game submits a [`CanvasFrame`]: quads cut from those textures, placed in canvas pixels, in
//! the order they draw. [`BitmapFont`] lays text out as quads from a grid of glyphs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use euc_math::GlyphGrid;
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, BufferDesc, BufferUsage, ColorTarget, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, PipelineStatus, Sampler,
    SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages, StoreOp, Texture, TextureDesc,
    TextureRegion, TextureUsage, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::deferred::{SpriteFeature, OUTPUT};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::graph::{InsertionPoint, PassKind, RenderGraph};
use crate::view::{View, ViewKind};
use crate::RenderError;

/// A texture the canvas keeps on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanvasTexture(pub u32);

/// One rectangle cut from a texture and placed on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasQuad {
    pub texture: CanvasTexture,
    /// Where in the texture, as x, y, width and height in texels.
    pub src: [u32; 4],
    /// The top-left corner on the canvas, in canvas pixels.
    pub dst: [i32; 2],
    /// Its size on the canvas; the source size draws it one texel to a pixel.
    pub size: [u32; 2],
    pub flip_x: bool,
    pub flip_y: bool,
    /// Multiplies the texel colour, in linear RGBA.
    pub tint: [f32; 4],
}

impl CanvasQuad {
    /// `src` drawn one texel to a pixel at `dst`, untinted.
    pub fn new(texture: CanvasTexture, src: [u32; 4], dst: [i32; 2]) -> Self {
        Self {
            texture,
            src,
            dst,
            size: [src[2], src[3]],
            flip_x: false,
            flip_y: false,
            tint: [1.0; 4],
        }
    }

    pub fn flipped_x(mut self, flip: bool) -> Self {
        self.flip_x = flip;
        self
    }

    pub fn tinted(mut self, tint: [f32; 4]) -> Self {
        self.tint = tint;
        self
    }

    pub fn sized(mut self, size: [u32; 2]) -> Self {
        self.size = size;
        self
    }
}

/// How the canvas fills a window of another size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasScale {
    /// The largest whole-number scale that fits, centred, with borders: every canvas pixel is
    /// the same size.
    #[default]
    Integer,
    /// The largest scale that fits, centred, keeping the aspect ratio.
    Fit,
    /// Fills the window, stretching.
    Stretch,
}

/// One frame of the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasFrame {
    /// The canvas's size in its own pixels.
    pub width: u32,
    pub height: u32,
    /// The canvas's background, behind every quad, in linear RGBA.
    pub clear: [f32; 4],
    /// The window around the canvas, in linear RGBA.
    pub border: [f32; 4],
    pub scale: CanvasScale,
    /// Draws only the quads, over what is already in the output (a 3D world drawn before the
    /// canvas): no background and no borders. A canvas that is the whole frame leaves it off.
    pub overlay: bool,
    /// Drawn in order, later on top.
    pub quads: Vec<CanvasQuad>,
}

impl CanvasFrame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            clear: [0.0, 0.0, 0.0, 1.0],
            border: [0.0, 0.0, 0.0, 1.0],
            scale: CanvasScale::Integer,
            overlay: false,
            quads: Vec::new(),
        }
    }

    /// The same frame drawn as an overlay ([`CanvasFrame::overlay`]).
    pub fn over_world(mut self) -> Self {
        self.overlay = true;
        self
    }

    pub fn push(&mut self, quad: CanvasQuad) {
        self.quads.push(quad);
    }
}

/// Where the canvas lands in an output of `out_w` by `out_h`: x, y, width and height in output
/// pixels.
pub fn canvas_viewport(frame: &CanvasFrame, out_w: u32, out_h: u32) -> [f32; 4] {
    let (cw, ch) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
    let (ow, oh) = (out_w.max(1) as f32, out_h.max(1) as f32);
    let (sx, sy) = match frame.scale {
        CanvasScale::Stretch => return [0.0, 0.0, ow, oh],
        CanvasScale::Fit => {
            let s = (ow / cw).min(oh / ch);
            (s, s)
        }
        CanvasScale::Integer => {
            let s = (ow / cw).min(oh / ch).floor().max(1.0);
            (s, s)
        }
    };
    let (w, h) = (cw * sx, ch * sy);
    [((ow - w) * 0.5).floor(), ((oh - h) * 0.5).floor(), w, h]
}

/// A texture to upload: its id, size and RGBA.
type Upload = (u32, (u32, u32), Arc<Vec<u8>>);

#[derive(Default)]
struct Shared {
    next: u32,
    sizes: HashMap<u32, (u32, u32)>,
    /// The RGBA of every live texture, kept after upload so a new device can upload it again
    /// (KERN-17); freed by `remove_texture`.
    copies: HashMap<u32, Arc<Vec<u8>>>,
    /// Textures to upload before the next frame, each once.
    uploads: Vec<u32>,
    removed: Vec<u32>,
    frame: Option<CanvasFrame>,
}

/// The handle a game draws through. Clone it before adding the feature. It keeps a CPU copy of
/// each live texture (RAM equal to the textures' size), so the canvas survives a device loss:
/// the client builds the new feature from the same handle ([`Canvas2dFeature::with_canvas`]) and
/// calls [`Canvas2d::reupload_all`], and the game's textures and ids stay valid.
#[derive(Clone, Default)]
pub struct Canvas2d(Arc<Mutex<Shared>>);

impl Canvas2d {
    /// Adds an RGBA8 texture (sRGB colours, straight alpha) of `width` by `height`. It is
    /// uploaded before the next frame and kept until removed.
    pub fn add_texture(
        &self,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Result<CanvasTexture, String> {
        check_size(width, height, &rgba)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        let id = s.next;
        s.next += 1;
        s.sizes.insert(id, (width, height));
        s.copies.insert(id, Arc::new(rgba));
        s.uploads.push(id);
        Ok(CanvasTexture(id))
    }

    /// Replaces a texture's texels, at the same or a new size (an animated tile page, a
    /// palette swap).
    pub fn update_texture(
        &self,
        texture: CanvasTexture,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Result<(), String> {
        check_size(width, height, &rgba)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        if !s.sizes.contains_key(&texture.0) {
            return Err(format!("canvas texture {} does not exist", texture.0));
        }
        s.sizes.insert(texture.0, (width, height));
        s.copies.insert(texture.0, Arc::new(rgba));
        if !s.uploads.contains(&texture.0) {
            s.uploads.push(texture.0);
        }
        Ok(())
    }

    /// Frees a texture.
    pub fn remove_texture(&self, texture: CanvasTexture) {
        if let Ok(mut s) = self.0.lock()
            && s.sizes.remove(&texture.0).is_some()
        {
            s.copies.remove(&texture.0);
            s.uploads.retain(|&id| id != texture.0);
            s.removed.push(texture.0);
        }
    }

    /// Marks every live texture for upload from its CPU copy (the last `add_texture` or
    /// `update_texture` data), and forgets textures freed on the old device. The client calls
    /// it when it rebuilds the features on a new device.
    pub fn reupload_all(&self) {
        if let Ok(mut s) = self.0.lock() {
            let mut ids: Vec<u32> = s.sizes.keys().copied().collect();
            ids.sort_unstable();
            s.uploads = ids;
            s.removed.clear();
        }
    }

    /// A texture's size.
    pub fn texture_size(&self, texture: CanvasTexture) -> Option<(u32, u32)> {
        self.0.lock().ok()?.sizes.get(&texture.0).copied()
    }

    /// The frame to draw from now on, until the next submit.
    pub fn submit(&self, frame: CanvasFrame) {
        if let Ok(mut s) = self.0.lock() {
            s.frame = Some(frame);
        }
    }

    /// The frame last submitted.
    pub fn frame(&self) -> Option<CanvasFrame> {
        self.0.lock().ok()?.frame.clone()
    }
}

fn check_size(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("a canvas texture needs a size above 0".into());
    }
    let need = width as usize * height as usize * 4;
    if rgba.len() != need {
        return Err(format!(
            "{width}x{height} RGBA needs {need} bytes, got {}",
            rgba.len()
        ));
    }
    Ok(())
}

struct Gpu {
    device: Device,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    sampler: Sampler,
    /// One white texel, for the solid background.
    white: Texture,
    textures: HashMap<u32, Texture>,
}

/// The canvas as a render feature. On `forward2d` it replaces the sprite feature and is the
/// whole frame; over a 3D pipeline ([`Canvas2dFeature::over_world`]) it draws after post, so a
/// frame with [`CanvasFrame::overlay`] puts its quads over the world.
pub struct Canvas2dFeature {
    canvas: Canvas2d,
    gpu: Option<Arc<Mutex<Gpu>>>,
    use_kind: UseKind,
}

impl Default for Canvas2dFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas2dFeature {
    pub const NAME: &'static str = "renderer.canvas2d";

    pub fn new() -> Self {
        Self {
            canvas: Canvas2d::default(),
            gpu: None,
            use_kind: UseKind::Write,
        }
    }

    /// A canvas over a 3D world: it reads and draws on the output post wrote, so overlay
    /// frames keep the world behind their quads. Frames that are not overlays still cover it.
    pub fn over_world() -> Self {
        Self {
            use_kind: UseKind::Modify,
            ..Self::new()
        }
    }

    /// A canvas feature that draws through an existing handle, so a game's clone survives a
    /// device loss. Its textures upload again from the handle's CPU copies once
    /// [`Canvas2d::reupload_all`] marks them.
    pub fn with_canvas(canvas: Canvas2d) -> Self {
        Self {
            canvas,
            ..Self::new()
        }
    }

    /// [`Canvas2dFeature::over_world`] through an existing handle.
    pub fn over_world_with(canvas: Canvas2d) -> Self {
        Self {
            canvas,
            ..Self::over_world()
        }
    }

    /// The handle to draw through.
    pub fn canvas(&self) -> Canvas2d {
        self.canvas.clone()
    }
}

impl RenderFeature for Canvas2dFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Writes the whole output, before the UI draws over it; over a world, draws on it.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(InsertionPoint::Ui, OUTPUT, self.use_kind)]
    }

    fn replaces(&self) -> &'static [&'static str] {
        &[SpriteFeature::NAME]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.canvas2d",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::FRAGMENT,
                    BindingType::Sampler(SamplerKind::Filtering),
                ),
            ],
        ))?;
        let library = ShaderLibrary::new();
        let mut desc = GraphicsPipelineDesc::new("renderer.canvas2d", library.stage(SHADER, "vs"));
        desc.fragment = Some(library.stage(SHADER, "fs"));
        desc.vertex_buffers = vec![VertexBufferLayout {
            stride: VERTEX_BYTES as u64,
            step: VertexStepMode::Vertex,
            attributes: vec![
                VertexAttribute {
                    location: 0,
                    format: VertexFormat::Float32x2,
                    offset: 0,
                },
                VertexAttribute {
                    location: 1,
                    format: VertexFormat::Float32x2,
                    offset: 8,
                },
                VertexAttribute {
                    location: 2,
                    format: VertexFormat::Float32x4,
                    offset: 16,
                },
            ],
        }];
        desc.color_targets = vec![ColorTarget::blended(ctx.output_format, BlendMode::Alpha)];
        desc.layouts = vec![layout];
        let pipeline = device
            .pipeline_cache()
            .get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
        if device.pipeline_cache().status(pipeline) != PipelineStatus::Ready {
            return Err(RenderError::Rhi(euc_rhi::RhiError::Pipeline(
                device
                    .pipeline_cache()
                    .error(pipeline)
                    .unwrap_or_else(|| "canvas pipeline failed".into()),
            )));
        }
        let sampler = device.create_sampler(&SamplerDesc::nearest("renderer.canvas2d"))?;
        let white = device.create_texture(&TextureDesc::d2(
            "renderer.canvas2d.white",
            1,
            1,
            Format::Rgba8UnormSrgb,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(white, &TextureRegion::full(1, 1), &[255; 4], None)?;
        self.gpu = Some(Arc::new(Mutex::new(Gpu {
            device: device.clone(),
            pipeline,
            layout,
            sampler,
            white,
            textures: HashMap::new(),
        })));
        Ok(())
    }

    /// Uploads new and changed textures and frees removed ones.
    fn prepare(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let (uploads, removed) = match self.canvas.0.lock() {
            Ok(mut s) => {
                let ids = std::mem::take(&mut s.uploads);
                let uploads: Vec<Upload> = ids
                    .into_iter()
                    .filter_map(|id| Some((id, *s.sizes.get(&id)?, s.copies.get(&id)?.clone())))
                    .collect();
                (uploads, std::mem::take(&mut s.removed))
            }
            Err(_) => return Ok(()),
        };
        let Ok(mut gpu) = gpu.lock() else {
            return Ok(());
        };
        for id in removed {
            if let Some(texture) = gpu.textures.remove(&id) {
                gpu.device.destroy_texture(texture);
            }
        }
        for (id, (width, height), rgba) in uploads {
            if let Some(old) = gpu.textures.remove(&id) {
                gpu.device.destroy_texture(old);
            }
            let texture = gpu.device.create_texture(&TextureDesc::d2(
                "renderer.canvas2d.texture",
                width,
                height,
                Format::Rgba8UnormSrgb,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            gpu.device
                .write_texture(texture, &TextureRegion::full(width, height), &rgba, None)?;
            gpu.textures.insert(id, texture);
        }
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if view.kind != ViewKind::Main {
            return;
        }
        let Some(gpu) = self.gpu.clone() else {
            return;
        };
        let Some(frame) = self.canvas.frame() else {
            return;
        };
        let sizes = match self.canvas.0.lock() {
            Ok(s) => s.sizes.clone(),
            Err(_) => return,
        };
        let (vertices, batches) =
            build_vertices(&frame, &sizes, view.output_width, view.output_height);
        let border = frame.border.map(f64::from);
        let overlay = frame.overlay;
        graph.add_pass(
            Self::NAME,
            InsertionPoint::Ui,
            PassKind::Raster,
            move |pass| {
                if let Some(output) = pass.texture(OUTPUT) {
                    let load = if overlay && pass.has_contents(output) {
                        LoadOp::Load
                    } else {
                        LoadOp::Clear(border)
                    };
                    pass.color_target(0, output, load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Ok(gpu) = gpu.lock()
                        && !vertices.is_empty()
                    {
                        record(&gpu, ctx.encoder, &vertices, &batches);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

/// Bytes per vertex: position (2), UV (2) and tint (4) as floats.
const VERTEX_BYTES: usize = 32;

/// A run of vertices that sample one texture. `None` is the canvas's solid background.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Batch {
    texture: Option<u32>,
    first: u32,
    count: u32,
}

/// The frame's vertices in clip space, and the runs that share a texture.
fn build_vertices(
    frame: &CanvasFrame,
    sizes: &HashMap<u32, (u32, u32)>,
    out_w: u32,
    out_h: u32,
) -> (Vec<f32>, Vec<Batch>) {
    let [vx, vy, vw, vh] = canvas_viewport(frame, out_w, out_h);
    let (ow, oh) = (out_w.max(1) as f32, out_h.max(1) as f32);
    let (sx, sy) = (
        vw / frame.width.max(1) as f32,
        vh / frame.height.max(1) as f32,
    );
    let to_clip = |px: f32, py: f32| {
        let x = vx + px * sx;
        let y = vy + py * sy;
        [x / ow * 2.0 - 1.0, 1.0 - y / oh * 2.0]
    };
    let mut verts = Vec::with_capacity((frame.quads.len() + 1) * 6 * 8);
    let mut batches: Vec<Batch> = Vec::new();
    let push_quad =
        |verts: &mut Vec<f32>, corners: [[f32; 2]; 4], uvs: [[f32; 2]; 4], tint: [f32; 4]| {
            for i in [0usize, 1, 2, 0, 2, 3] {
                verts.extend_from_slice(&corners[i]);
                verts.extend_from_slice(&uvs[i]);
                verts.extend_from_slice(&tint);
            }
        };
    let add = |batches: &mut Vec<Batch>, texture: Option<u32>, first: u32| match batches.last_mut()
    {
        Some(b) if b.texture == texture => b.count += 6,
        _ => batches.push(Batch {
            texture,
            first,
            count: 6,
        }),
    };
    // The background: a solid quad the size of the canvas, drawn with no texture. An overlay
    // has none.
    if !frame.overlay {
        let (w, h) = (frame.width as f32, frame.height as f32);
        push_quad(
            &mut verts,
            [
                to_clip(0.0, 0.0),
                to_clip(w, 0.0),
                to_clip(w, h),
                to_clip(0.0, h),
            ],
            [[0.5; 2]; 4],
            frame.clear,
        );
        add(&mut batches, None, 0);
    }
    for quad in &frame.quads {
        let Some(&(tw, th)) = sizes.get(&quad.texture.0) else {
            continue;
        };
        let [sx0, sy0, sw, sh] = quad.src;
        // A tiny inset keeps nearest sampling inside the source rectangle.
        let e = 1.0 / 512.0;
        let mut u0 = (sx0 as f32 + e) / tw as f32;
        let mut u1 = ((sx0 + sw) as f32 - e) / tw as f32;
        let mut v0 = (sy0 as f32 + e) / th as f32;
        let mut v1 = ((sy0 + sh) as f32 - e) / th as f32;
        if quad.flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        if quad.flip_y {
            std::mem::swap(&mut v0, &mut v1);
        }
        let (x0, y0) = (quad.dst[0] as f32, quad.dst[1] as f32);
        let (x1, y1) = (x0 + quad.size[0] as f32, y0 + quad.size[1] as f32);
        let first = (verts.len() / 8) as u32;
        push_quad(
            &mut verts,
            [
                to_clip(x0, y0),
                to_clip(x1, y0),
                to_clip(x1, y1),
                to_clip(x0, y1),
            ],
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            quad.tint,
        );
        add(&mut batches, Some(quad.texture.0), first);
    }
    (verts, batches)
}

fn record(gpu: &Gpu, encoder: &mut euc_rhi::CommandEncoder, vertices: &[f32], batches: &[Batch]) {
    let bytes: Vec<u8> = vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
    let Ok(buffer) = gpu.device.create_buffer_init(
        &BufferDesc::new(
            "renderer.canvas2d.vertices",
            bytes.len() as u64,
            BufferUsage::VERTEX,
        ),
        &bytes,
    ) else {
        return;
    };
    encoder.set_pipeline(gpu.pipeline);
    encoder.set_vertex_buffer(0, buffer, 0);
    for batch in batches {
        // The background is the white texel tinted with the clear colour.
        let texture = match batch.texture {
            Some(t) => gpu.textures.get(&t).copied(),
            None => Some(gpu.white),
        };
        let Some(texture) = texture else {
            continue;
        };
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential(
                "renderer.canvas2d",
                gpu.layout,
                vec![
                    BindingResource::Texture(texture),
                    BindingResource::Sampler(gpu.sampler),
                ],
            ),
        );
        encoder.draw(batch.count, 1, batch.first, 0);
    }
    gpu.device.destroy_buffer(buffer);
}

const SHADER: &str = r#"
struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
}
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
}
@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.tint = in.tint;
    return out;
}
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, in.uv) * in.tint;
}
"#;

/// Text drawn from a grid of fixed-size glyphs in one canvas texture.
#[derive(Clone, Debug)]
pub struct BitmapFont {
    pub texture: CanvasTexture,
    pub glyph_width: u32,
    pub glyph_height: u32,
    /// Glyphs per row of the texture.
    pub columns: u32,
    /// Extra pixels between lines.
    pub line_gap: u32,
    glyphs: HashMap<char, u32>,
    /// Drawn for a character with no glyph; `None` skips it.
    pub fallback: Option<u32>,
}

impl BitmapFont {
    pub fn new(texture: CanvasTexture, glyph_width: u32, glyph_height: u32, columns: u32) -> Self {
        Self {
            texture,
            glyph_width,
            glyph_height,
            columns: columns.max(1),
            line_gap: 0,
            glyphs: HashMap::new(),
            fallback: None,
        }
    }

    /// Maps `ch` to glyph `index` (row by row in the texture).
    pub fn map(&mut self, ch: char, index: u32) {
        self.glyphs.insert(ch, index);
    }

    pub fn glyph(&self, ch: char) -> Option<u32> {
        self.glyphs.get(&ch).copied().or(self.fallback)
    }

    /// Whether every character of `text` has a glyph.
    pub fn covers(&self, text: &str) -> bool {
        text.chars()
            .all(|c| c == '\n' || self.glyphs.contains_key(&c))
    }

    /// The grid layout this font shares with the UI's bitmap fonts.
    pub fn grid(&self) -> GlyphGrid {
        GlyphGrid {
            glyph_width: self.glyph_width,
            glyph_height: self.glyph_height,
            columns: self.columns,
            line_gap: self.line_gap,
        }
    }

    /// Quads for `text` with its top-left at `x`, `y`; `\n` starts a new line.
    pub fn quads(&self, text: &str, x: i32, y: i32, tint: [f32; 4]) -> Vec<CanvasQuad> {
        let grid = self.grid();
        grid.place(text, |ch| self.glyph(ch))
            .into_iter()
            .map(|g| {
                CanvasQuad::new(self.texture, grid.cell(g.index), [x + g.x, y + g.y]).tinted(tint)
            })
            .collect()
    }

    /// The width of the longest line of `text`, in pixels.
    pub fn width(&self, text: &str) -> u32 {
        self.grid().width(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canvas_scales_by_whole_pixels_and_centres() {
        let frame = CanvasFrame::new(160, 144);
        // 1280x720: 5x fits 720/144, 8x would fit across, so 5x, centred.
        assert_eq!(
            canvas_viewport(&frame, 1280, 720),
            [240.0, 0.0, 800.0, 720.0]
        );
        // Smaller than the canvas: still 1x.
        assert_eq!(
            canvas_viewport(&frame, 100, 100),
            [-30.0, -22.0, 160.0, 144.0]
        );
        let mut fit = frame.clone();
        fit.scale = CanvasScale::Fit;
        let v = canvas_viewport(&fit, 1280, 720);
        assert_eq!(v[3], 720.0);
        let mut stretch = frame;
        stretch.scale = CanvasScale::Stretch;
        assert_eq!(
            canvas_viewport(&stretch, 300, 200),
            [0.0, 0.0, 300.0, 200.0]
        );
    }

    #[test]
    fn quads_batch_by_texture_in_draw_order_and_place_by_pixel() {
        let mut frame = CanvasFrame::new(16, 16);
        let (a, b) = (CanvasTexture(0), CanvasTexture(1));
        frame.push(CanvasQuad::new(a, [0, 0, 8, 8], [0, 0]));
        frame.push(CanvasQuad::new(a, [8, 0, 8, 8], [8, 0]));
        frame.push(CanvasQuad::new(b, [0, 0, 8, 8], [0, 8]));
        frame.push(CanvasQuad::new(CanvasTexture(9), [0, 0, 8, 8], [0, 8]));
        let sizes = HashMap::from([(0, (16, 8)), (1, (8, 8))]);
        let (verts, batches) = build_vertices(&frame, &sizes, 16, 16);
        assert_eq!(
            batches,
            vec![
                Batch {
                    texture: None,
                    first: 0,
                    count: 6
                },
                Batch {
                    texture: Some(0),
                    first: 6,
                    count: 12
                },
                Batch {
                    texture: Some(1),
                    first: 18,
                    count: 6
                },
            ]
        );
        // The second quad's first corner is at canvas (8, 0): clip (0, 1).
        let v = &verts[12 * 8..12 * 8 + 2];
        assert_eq!(v, [0.0, 1.0]);
    }

    #[test]
    fn an_overlay_draws_only_its_quads() {
        let mut frame = CanvasFrame::new(16, 16).over_world();
        frame.push(CanvasQuad::new(CanvasTexture(0), [0, 0, 8, 8], [0, 0]));
        let sizes = HashMap::from([(0, (8, 8))]);
        let (verts, batches) = build_vertices(&frame, &sizes, 16, 16);
        assert_eq!(
            batches,
            vec![Batch {
                texture: Some(0),
                first: 0,
                count: 6
            }]
        );
        assert_eq!(verts.len(), 6 * 8);
        assert_eq!(
            Canvas2dFeature::over_world().uses()[0].kind,
            UseKind::Modify
        );
        assert_eq!(Canvas2dFeature::new().uses()[0].kind, UseKind::Write);
    }

    #[test]
    fn textures_are_checked_and_tracked() {
        let canvas = Canvas2d::default();
        assert!(canvas.add_texture(2, 2, vec![0; 3]).is_err());
        let t = canvas.add_texture(2, 1, vec![255; 8]).unwrap();
        assert_eq!(canvas.texture_size(t), Some((2, 1)));
        canvas.update_texture(t, 1, 1, vec![0; 4]).unwrap();
        assert_eq!(canvas.texture_size(t), Some((1, 1)));
        canvas.remove_texture(t);
        assert_eq!(canvas.texture_size(t), None);
        assert!(canvas.update_texture(t, 1, 1, vec![0; 4]).is_err());
    }

    #[test]
    fn a_bitmap_font_lays_out_glyphs_and_lines() {
        let mut font = BitmapFont::new(CanvasTexture(3), 8, 8, 16);
        font.map('A', 0);
        font.map('B', 17);
        let quads = font.quads("AB\nA?", 10, 20, [1.0; 4]);
        assert_eq!(quads.len(), 3);
        assert_eq!(quads[1].src, [8, 8, 8, 8]);
        assert_eq!(quads[1].dst, [18, 20]);
        assert_eq!(quads[2].dst, [10, 28]);
        assert_eq!(font.width("AB\nA?"), 16);
        assert!(!font.covers("A?"));
        font.fallback = Some(0);
        assert_eq!(font.quads("?", 0, 0, [1.0; 4]).len(), 1);
    }

    #[test]
    fn canvas_reupload_restores_textures() {
        let canvas = Canvas2d::default();
        let a = canvas.add_texture(1, 1, vec![1, 2, 3, 4]).unwrap();
        let b = canvas.add_texture(1, 1, vec![5, 6, 7, 8]).unwrap();
        let c = canvas.add_texture(2, 1, vec![9; 8]).unwrap();
        canvas.update_texture(a, 1, 1, vec![4, 3, 2, 1]).unwrap();
        // A texture updated before its first upload is uploaded once, with its last data.
        assert_eq!(canvas.0.lock().unwrap().uploads, [a.0, b.0, c.0]);
        // The device's prepare took them, and the game freed one.
        canvas.0.lock().unwrap().uploads.clear();
        canvas.remove_texture(b);
        canvas.reupload_all();
        let s = canvas.0.lock().unwrap();
        // Live textures are queued again from their copies; the freed one is not, and nothing
        // is left to free on the new device.
        assert_eq!(s.uploads, [a.0, c.0]);
        assert!(s.removed.is_empty());
        assert_eq!(*s.copies[&a.0], [4, 3, 2, 1]);
        assert!(!s.copies.contains_key(&b.0));
        assert_eq!(s.copies.len(), 2);
    }

    #[test]
    fn features_on_an_existing_handle_keep_their_kind() {
        let canvas = Canvas2d::default();
        let texture = canvas.add_texture(1, 1, vec![0; 4]).unwrap();
        let over = Canvas2dFeature::over_world_with(canvas.clone());
        assert_eq!(over.uses(), Canvas2dFeature::over_world().uses());
        let whole = Canvas2dFeature::with_canvas(canvas.clone());
        assert_eq!(whole.uses(), Canvas2dFeature::new().uses());
        assert_ne!(over.uses(), whole.uses());
        // Both draw through the game's handle.
        assert_eq!(over.canvas().texture_size(texture), Some((1, 1)));
        assert_eq!(whole.canvas().texture_size(texture), Some((1, 1)));
    }
}
