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
//!
//! The quads draw into a target of the canvas's own size, which a second pass scales to the
//! output, so a rotated or squashed quad still lands on the canvas's pixel grid. An overlay
//! frame draws into a transparent target with premultiplied alpha and composites over the
//! world. [`window_to_canvas`] and [`canvas_to_window`] map the cursor between the two.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, BufferDesc, BufferUsage, ColorTarget, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, PipelineStatus, Sampler,
    SamplerDesc, SamplerKind, ShaderLibrary, ShaderStages, StoreOp, Texture, TextureDesc,
    TextureRegion, TextureUsage, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::deferred::{SpriteFeature, OUTPUT};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::graph::{GraphTextureDesc, InsertionPoint, PassKind, RenderGraph, TextureRead};
use crate::view::{View, ViewKind};
use crate::RenderError;

mod blend;
mod font;
mod ink;
mod sheet;

pub use blend::CanvasBlend;
pub use font::BitmapFont;
pub use ink::{soft_disc_rgba, InkLayer, MAX_INK_LAYERS, SOFT_DISC_SIZE};
pub use sheet::{DirectionOrder, SpriteSheet};

/// A texture the canvas keeps on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanvasTexture(pub u32);

/// The 2x2 identity, column-major.
const IDENTITY: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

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
    /// A 2x2 matrix, column-major (image of the x axis, then of the y axis), applied about
    /// `pivot` in canvas pixels; identity by default.
    pub transform: [f32; 4],
    /// The point `transform` turns about, in pixels from the quad's top-left; its centre by
    /// default. `sized` resets it to the new centre, so call `pivoted` after `sized`; setting
    /// `size` directly leaves it as it was.
    pub pivot: [f32; 2],
    pub blend: CanvasBlend,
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
            transform: IDENTITY,
            pivot: [src[2] as f32 * 0.5, src[3] as f32 * 0.5],
            blend: CanvasBlend::Alpha,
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

    /// Its size on the canvas. The pivot moves to the new centre; set another after.
    pub fn sized(mut self, size: [u32; 2]) -> Self {
        self.size = size;
        self.pivot = [size[0] as f32 * 0.5, size[1] as f32 * 0.5];
        self
    }

    /// Turns by `radians` from +x toward +y: clockwise as seen, since y grows down.
    pub fn rotated(self, radians: f32) -> Self {
        let (sin, cos) = radians.sin_cos();
        self.transformed([cos, sin, -sin, cos])
    }

    pub fn scaled(self, x: f32, y: f32) -> Self {
        self.transformed([x, 0.0, 0.0, y])
    }

    /// Applies `matrix` after the current transform.
    pub fn transformed(mut self, matrix: [f32; 4]) -> Self {
        let [a, b, c, d] = matrix;
        let [e, f, g, h] = self.transform;
        self.transform = [a * e + c * f, b * e + d * f, a * g + c * h, b * g + d * h];
        self
    }

    pub fn pivoted(mut self, pivot: [f32; 2]) -> Self {
        self.pivot = pivot;
        self
    }

    pub fn blended(mut self, blend: CanvasBlend) -> Self {
        self.blend = blend;
        self
    }

    /// The corners in canvas pixels: top-left, top-right, bottom-right and bottom-left of the
    /// untransformed quad, after the transform.
    fn corners(&self) -> [[f32; 2]; 4] {
        let (x0, y0) = (self.dst[0] as f32, self.dst[1] as f32);
        let (w, h) = (self.size[0] as f32, self.size[1] as f32);
        let local = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        if self.transform == IDENTITY {
            return local.map(|[x, y]| [x0 + x, y0 + y]);
        }
        let [a, b, c, d] = self.transform;
        let [px, py] = self.pivot;
        local.map(|[x, y]| {
            let (rx, ry) = (x - px, y - py);
            [x0 + px + a * rx + c * ry, y0 + py + b * rx + d * ry]
        })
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
    pub inks: Vec<InkLayer>,
    /// Quads from this index on are the HUD: drawn after the grade (and REND-20's lighting).
    /// `None` is no HUD.
    pub hud_from: Option<usize>,
    pub grade: Option<CanvasGrade>,
}

/// Multiplies, then adds, the canvas's colour in linear RGB before the HUD quads draw. On an
/// overlay frame only `multiply` applies: an add cannot be kept to the canvas's own pixels. On an
/// 8-bit target a `multiply` above 1 and the add clamp at white; on a float (scRGB) output they do
/// not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasGrade {
    pub multiply: [f32; 3],
    pub add: [f32; 3],
}

impl CanvasGrade {
    /// Multiplies by one and adds nothing.
    pub const IDENTITY: Self = Self {
        multiply: [1.0; 3],
        add: [0.0; 3],
    };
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
            inks: Vec::new(),
            hud_from: None,
            grade: None,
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

    /// Quads pushed from now on are the HUD.
    pub fn begin_hud(&mut self) {
        self.hud_from = Some(self.quads.len());
    }

    /// Adds an ink layer drawn at the current end of the quads, and returns it to stamp into.
    pub fn ink(&mut self, colour: [f32; 4]) -> &mut InkLayer {
        self.inks.push(InkLayer::new(colour, self.quads.len()));
        self.inks.last_mut().expect("just pushed")
    }

    /// The end of the lit quads: the HUD marker, or every quad.
    fn lit_end(&self) -> usize {
        self.hud_from
            .unwrap_or(self.quads.len())
            .min(self.quads.len())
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

/// The cursor (window pixels) as a canvas pixel, or `None` in the borders.
pub fn window_to_canvas(
    frame: &CanvasFrame,
    out_w: u32,
    out_h: u32,
    cursor: [f32; 2],
) -> Option<[f32; 2]> {
    let [vx, vy, vw, vh] = canvas_viewport(frame, out_w, out_h);
    let (cw, ch) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
    let x = (cursor[0] - vx) * cw / vw;
    let y = (cursor[1] - vy) * ch / vh;
    (x >= 0.0 && y >= 0.0 && x < cw && y < ch).then_some([x, y])
}

/// A canvas pixel position as a window position, in output pixels.
pub fn canvas_to_window(frame: &CanvasFrame, out_w: u32, out_h: u32, pixel: [f32; 2]) -> [f32; 2] {
    let [vx, vy, vw, vh] = canvas_viewport(frame, out_w, out_h);
    let (cw, ch) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
    [vx + pixel[0] * vw / cw, vy + pixel[1] * vh / ch]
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
    soft_disc: Option<u32>,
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

    /// The soft disc, an ordinary canvas texture (so a device loss restores it): added on the
    /// first call and the same id after, until the game removes it.
    pub fn soft_disc(&self) -> Result<CanvasTexture, String> {
        let existing = {
            let s = self
                .0
                .lock()
                .map_err(|_| "canvas lock poisoned".to_string())?;
            s.soft_disc.filter(|id| s.sizes.contains_key(id))
        };
        if let Some(id) = existing {
            return Ok(CanvasTexture(id));
        }
        let texture = self.add_texture(SOFT_DISC_SIZE, SOFT_DISC_SIZE, soft_disc_rgba())?;
        if let Ok(mut s) = self.0.lock() {
            s.soft_disc = Some(texture.0);
        }
        Ok(texture)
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

/// How one batch draws: its fragment entry and blend, by the target it draws into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Draw {
    /// A quad with straight alpha (premultiplied into an overlay's target).
    Alpha,
    Additive,
    Multiply,
    /// An ink layer's colour over its coverage mask, in the layer's blend.
    InkAlpha,
    InkAdditive,
    InkMultiply,
    /// A stamp's alpha into an ink layer's coverage mask, by the larger.
    Coverage,
    /// The canvas target to the output, replacing it.
    Scale,
    /// An overlay's target over the output, premultiplied.
    Composite,
}

impl Draw {
    fn quad(blend: CanvasBlend) -> Self {
        match blend {
            CanvasBlend::Alpha => Draw::Alpha,
            CanvasBlend::Additive => Draw::Additive,
            CanvasBlend::Multiply => Draw::Multiply,
        }
    }

    fn ink(blend: CanvasBlend) -> Self {
        match blend {
            CanvasBlend::Alpha => Draw::InkAlpha,
            CanvasBlend::Additive => Draw::InkAdditive,
            CanvasBlend::Multiply => Draw::InkMultiply,
        }
    }
}

/// What a batch samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// The white texel: the background and the grade.
    White,
    /// A canvas texture.
    Texture(u32),
    /// The coverage mask of the frame's `n`th drawn ink layer.
    Ink(usize),
    /// The texture the pass was handed: the canvas target, for the scale pass.
    Input,
}

struct Gpu {
    device: Device,
    pipelines: HashMap<(Draw, bool), PipelineHandle>,
    layout: BindGroupLayout,
    sampler: Sampler,
    /// One white texel, for the solid background.
    white: Texture,
    textures: HashMap<u32, Texture>,
}

impl Gpu {
    /// The pipeline for `draw`, into an overlay's target or not.
    fn pipeline(&self, draw: Draw, overlay: bool) -> Option<PipelineHandle> {
        self.pipelines
            .get(&(draw, overlay))
            .or_else(|| self.pipelines.get(&(draw, false)))
            .copied()
    }
}

/// The canvas as a render feature. On `forward2d` it replaces the sprite feature and is the
/// whole frame; over a 3D pipeline ([`Canvas2dFeature::over_world`]) it draws after post, so a
/// frame with [`CanvasFrame::overlay`] puts its quads over the world.
pub struct Canvas2dFeature {
    canvas: Canvas2d,
    gpu: Option<Arc<Mutex<Gpu>>>,
    use_kind: UseKind,
    /// Whether the ink layer cap has been reported, so it is said once.
    warned_inks: bool,
}

impl Default for Canvas2dFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas2dFeature {
    pub const NAME: &'static str = "renderer.canvas2d";
    /// The pass that scales the canvas target to the output.
    pub const SCALE_PASS: &'static str = "renderer.canvas2d.scale";
    /// The canvas-sized target the quads draw into.
    pub const TARGET: &'static str = "renderer.canvas2d.target";

    pub fn new() -> Self {
        Self {
            canvas: Canvas2d::default(),
            gpu: None,
            use_kind: UseKind::Write,
            warned_inks: false,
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

/// A canvas pipeline: the one shader, its fragment entry `fs` and blend into `format`.
fn pipeline(
    device: &Device,
    library: &ShaderLibrary,
    layout: BindGroupLayout,
    label: &str,
    fs: &str,
    target: ColorTarget,
) -> Result<PipelineHandle, RenderError> {
    let mut desc = GraphicsPipelineDesc::new(label, library.stage(SHADER, "vs"));
    desc.fragment = Some(library.stage(SHADER, fs));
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
    desc.color_targets = vec![target];
    desc.layouts = vec![layout];
    let pipeline = device
        .pipeline_cache()
        .get_or_create_blocking(&PipelineDesc::Graphics(desc), library);
    if device.pipeline_cache().status(pipeline) != PipelineStatus::Ready {
        return Err(RenderError::Rhi(euc_rhi::RhiError::Pipeline(
            device
                .pipeline_cache()
                .error(pipeline)
                .unwrap_or_else(|| "canvas pipeline failed".into()),
        )));
    }
    Ok(pipeline)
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
        let format = ctx.output_format;
        let blended = |blend| ColorTarget::blended(format, blend);
        // (draw, into an overlay's target, label, fragment entry, target state). Additive and
        // multiply outputs are right on an opaque and a premultiplied target alike, so only the
        // alpha draws have overlay variants. Into a transparent target the premultiplied alpha
        // draw equals the plain one under wgpu's alpha blending; it is kept to state the
        // overlay's premultiplied contract.
        let table = [
            (Draw::Alpha, false, "", "fs", blended(BlendMode::Alpha)),
            (
                Draw::Alpha,
                true,
                ".premultiplied",
                "fs_premultiplied",
                blended(BlendMode::Premultiplied),
            ),
            (
                Draw::Additive,
                false,
                ".add",
                "fs_add",
                blended(BlendMode::Additive),
            ),
            (
                Draw::Multiply,
                false,
                ".mul",
                "fs_mul",
                blended(BlendMode::Multiply),
            ),
            (
                Draw::InkAlpha,
                false,
                ".ink",
                "fs_ink",
                blended(BlendMode::Alpha),
            ),
            (
                Draw::InkAlpha,
                true,
                ".ink.premultiplied",
                "fs_ink_premultiplied",
                blended(BlendMode::Premultiplied),
            ),
            (
                Draw::InkAdditive,
                false,
                ".ink.add",
                "fs_ink_add",
                blended(BlendMode::Additive),
            ),
            (
                Draw::InkMultiply,
                false,
                ".ink.mul",
                "fs_ink_mul",
                blended(BlendMode::Multiply),
            ),
            (
                Draw::Coverage,
                false,
                ".coverage",
                "fs_coverage",
                ColorTarget::blended(Format::R8Unorm, BlendMode::Max),
            ),
            (Draw::Scale, false, ".scale", "fs", ColorTarget::new(format)),
            (
                Draw::Composite,
                false,
                ".composite",
                "fs",
                blended(BlendMode::Premultiplied),
            ),
        ];
        let mut pipelines = HashMap::new();
        for (draw, overlay, suffix, fs, target) in table {
            let label = format!("renderer.canvas2d{suffix}");
            pipelines.insert(
                (draw, overlay),
                pipeline(device, &library, layout, &label, fs, target)?,
            );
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
            pipelines,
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

    /// The ink layers' coverage passes, the quads into a canvas-sized target, then the target
    /// scaled to the output.
    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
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
        let layers = drawn_inks(&frame);
        if !self.warned_inks
            && frame.inks.iter().filter(|l| !l.stamps.is_empty()).count() > layers.len()
        {
            eprintln!(
                "renderer: a canvas frame has more than {MAX_INK_LAYERS} ink layers; the rest are skipped"
            );
            self.warned_inks = true;
        }
        let mut masks = Vec::with_capacity(layers.len());
        for (slot, &layer) in layers.iter().enumerate() {
            let mask = graph.create_texture(
                &format!("renderer.canvas2d.ink{slot}"),
                GraphTextureDesc::new(frame.width, frame.height, Format::R8Unorm),
            );
            let (vertices, batches) = coverage_vertices(&frame, &frame.inks[layer], &sizes);
            let ink_gpu = gpu.clone();
            graph.add_pass(
                &format!("renderer.canvas2d.ink{slot}"),
                InsertionPoint::Ui,
                PassKind::Raster,
                move |pass| {
                    pass.color_target(0, mask, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    Box::new(move |ctx| {
                        if !ctx.begin_render_pass() {
                            return;
                        }
                        if let Ok(gpu) = ink_gpu.lock()
                            && !vertices.is_empty()
                        {
                            record(&gpu, ctx.encoder, false, &vertices, &batches, &[], None);
                        }
                        ctx.end_render_pass();
                    })
                },
            );
            masks.push(mask);
        }
        let (vertices, batches) = build_vertices(&frame, &sizes);
        let scale = scale_vertices(&frame, view.output_width, view.output_height);
        let border = frame.border.map(f64::from);
        let overlay = frame.overlay;
        let target = graph.create_texture(
            Self::TARGET,
            GraphTextureDesc::new(frame.width, frame.height, ctx.output_format),
        );
        // An overlay starts transparent; a full frame starts from the border, as the output
        // did when the quads drew into it, so a translucent background blends the same.
        let target_clear = if overlay { [0.0; 4] } else { border };
        let draw_gpu = gpu.clone();
        graph.add_pass(
            Self::NAME,
            InsertionPoint::Ui,
            PassKind::Raster,
            move |pass| {
                let masks: Vec<_> = masks
                    .iter()
                    .map(|m| pass.read_texture(pass.latest(*m), TextureRead::Sampled))
                    .collect();
                pass.color_target(0, target, LoadOp::Clear(target_clear), StoreOp::Store);
                Box::new(move |ctx| {
                    let masks: Vec<Option<Texture>> =
                        masks.iter().map(|m| ctx.texture(*m)).collect();
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Ok(gpu) = draw_gpu.lock()
                        && !vertices.is_empty()
                    {
                        record(
                            &gpu,
                            ctx.encoder,
                            overlay,
                            &vertices,
                            &batches,
                            &masks,
                            None,
                        );
                    }
                    ctx.end_render_pass();
                })
            },
        );
        graph.add_pass(
            Self::SCALE_PASS,
            InsertionPoint::Ui,
            PassKind::Raster,
            move |pass| {
                let source = pass.read_texture(pass.latest(target), TextureRead::Sampled);
                if let Some(output) = pass.texture(OUTPUT) {
                    let load = if overlay && pass.has_contents(output) {
                        LoadOp::Load
                    } else {
                        LoadOp::Clear(border)
                    };
                    pass.color_target(0, output, load, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let Some(source) = ctx.texture(source) else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Ok(gpu) = gpu.lock() {
                        let batch = [Batch {
                            source: Source::Input,
                            draw: if overlay {
                                Draw::Composite
                            } else {
                                Draw::Scale
                            },
                            first: 0,
                            count: 6,
                        }];
                        record(
                            &gpu,
                            ctx.encoder,
                            overlay,
                            &scale,
                            &batch,
                            &[],
                            Some(source),
                        );
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }
}

/// Bytes per vertex: position (2), UV (2) and tint (4) as floats.
const VERTEX_BYTES: usize = 32;

/// A run of vertices that sample one source and draw one way.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Batch {
    source: Source,
    draw: Draw,
    first: u32,
    count: u32,
}

/// Vertices and their batches, built in draw order.
#[derive(Default)]
struct Vertices {
    verts: Vec<f32>,
    batches: Vec<Batch>,
}

impl Vertices {
    fn push(
        &mut self,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        tint: [f32; 4],
        source: Source,
        draw: Draw,
    ) {
        let first = (self.verts.len() / 8) as u32;
        for i in [0usize, 1, 2, 0, 2, 3] {
            self.verts.extend_from_slice(&corners[i]);
            self.verts.extend_from_slice(&uvs[i]);
            self.verts.extend_from_slice(&tint);
        }
        match self.batches.last_mut() {
            Some(b) if b.source == source && b.draw == draw => b.count += 6,
            _ => self.batches.push(Batch {
                source,
                draw,
                first,
                count: 6,
            }),
        }
    }

    /// `quad` in canvas pixels through `to_clip`, if its texture exists.
    fn push_quad(
        &mut self,
        quad: &CanvasQuad,
        sizes: &HashMap<u32, (u32, u32)>,
        to_clip: impl Fn([f32; 2]) -> [f32; 2],
        tint: [f32; 4],
        draw: Draw,
    ) {
        let Some(&(tw, th)) = sizes.get(&quad.texture.0) else {
            return;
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
        self.push(
            quad.corners().map(to_clip),
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
            Source::Texture(quad.texture.0),
            draw,
        );
    }

    fn into_parts(self) -> (Vec<f32>, Vec<Batch>) {
        (self.verts, self.batches)
    }
}

/// Canvas pixels to the canvas target's clip space.
fn canvas_clip(frame: &CanvasFrame) -> impl Fn([f32; 2]) -> [f32; 2] {
    let (cw, ch) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
    move |[px, py]: [f32; 2]| [px / cw * 2.0 - 1.0, 1.0 - py / ch * 2.0]
}

/// The canvas's corners in its own clip space.
fn full_canvas(frame: &CanvasFrame) -> [[f32; 2]; 4] {
    let (w, h) = (frame.width as f32, frame.height as f32);
    [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(canvas_clip(frame))
}

/// The ink layers the frame draws, by index: those with stamps, up to the cap.
fn drawn_inks(frame: &CanvasFrame) -> Vec<usize> {
    frame
        .inks
        .iter()
        .enumerate()
        .filter(|(_, layer)| !layer.stamps.is_empty())
        .map(|(i, _)| i)
        .take(MAX_INK_LAYERS)
        .collect()
}

/// An ink layer's stamps into its coverage mask.
fn coverage_vertices(
    frame: &CanvasFrame,
    layer: &InkLayer,
    sizes: &HashMap<u32, (u32, u32)>,
) -> (Vec<f32>, Vec<Batch>) {
    let to_clip = canvas_clip(frame);
    let mut out = Vertices::default();
    for stamp in &layer.stamps {
        out.push_quad(
            stamp,
            sizes,
            &to_clip,
            [1.0, 1.0, 1.0, stamp.tint[3]],
            Draw::Coverage,
        );
    }
    out.into_parts()
}

/// The frame's vertices in the canvas target's clip space, and the runs that share a source
/// and a draw: the background, the lit quads with each ink layer at its index, the grade, then
/// the HUD quads.
fn build_vertices(frame: &CanvasFrame, sizes: &HashMap<u32, (u32, u32)>) -> (Vec<f32>, Vec<Batch>) {
    let to_clip = canvas_clip(frame);
    let full = full_canvas(frame);
    let whole = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut out = Vertices::default();
    // The background: a solid quad the size of the canvas, drawn with no texture. An overlay
    // has none.
    if !frame.overlay {
        out.push(full, [[0.5; 2]; 4], frame.clear, Source::White, Draw::Alpha);
    }
    let lit = frame.lit_end();
    let layers = drawn_inks(frame);
    let inks_at = |out: &mut Vertices, at: usize| {
        for (slot, &i) in layers.iter().enumerate() {
            let layer = &frame.inks[i];
            if layer.before.min(lit) == at {
                out.push(
                    full,
                    whole,
                    layer.colour,
                    Source::Ink(slot),
                    Draw::ink(layer.blend),
                );
            }
        }
    };
    for (k, quad) in frame.quads[..lit].iter().enumerate() {
        inks_at(&mut out, k);
        out.push_quad(quad, sizes, &to_clip, quad.tint, Draw::quad(quad.blend));
    }
    inks_at(&mut out, lit);
    if let Some(grade) = frame.grade {
        if grade.multiply != [1.0; 3] {
            let [r, g, b] = grade.multiply;
            out.push(
                full,
                [[0.5; 2]; 4],
                [r, g, b, 1.0],
                Source::White,
                Draw::Multiply,
            );
        }
        // An overlay's add would brighten the world below as well, so it is skipped there.
        if grade.add != [0.0; 3] && !frame.overlay {
            let [r, g, b] = grade.add;
            out.push(
                full,
                [[0.5; 2]; 4],
                [r, g, b, 1.0],
                Source::White,
                Draw::Additive,
            );
        }
    }
    for quad in &frame.quads[lit..] {
        out.push_quad(quad, sizes, &to_clip, quad.tint, Draw::quad(quad.blend));
    }
    out.into_parts()
}

/// One quad covering the canvas's viewport in the output's clip space, sampling the whole
/// target.
fn scale_vertices(frame: &CanvasFrame, out_w: u32, out_h: u32) -> Vec<f32> {
    let [vx, vy, vw, vh] = canvas_viewport(frame, out_w, out_h);
    let (ow, oh) = (out_w.max(1) as f32, out_h.max(1) as f32);
    let to_clip = |[x, y]: [f32; 2]| [x / ow * 2.0 - 1.0, 1.0 - y / oh * 2.0];
    let mut out = Vertices::default();
    out.push(
        [[vx, vy], [vx + vw, vy], [vx + vw, vy + vh], [vx, vy + vh]].map(to_clip),
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [1.0; 4],
        Source::Input,
        Draw::Scale,
    );
    out.verts
}

/// Draws `batches` of `vertices`, each with its draw's pipeline. `masks` are the frame's ink
/// coverage masks by slot and `input` the texture a [`Source::Input`] batch samples.
fn record(
    gpu: &Gpu,
    encoder: &mut euc_rhi::CommandEncoder,
    overlay: bool,
    vertices: &[f32],
    batches: &[Batch],
    masks: &[Option<Texture>],
    input: Option<Texture>,
) {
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
    encoder.set_vertex_buffer(0, buffer, 0);
    let mut bound = None;
    for batch in batches {
        let texture = match batch.source {
            Source::White => Some(gpu.white),
            Source::Texture(t) => gpu.textures.get(&t).copied(),
            Source::Ink(slot) => masks.get(slot).copied().flatten(),
            Source::Input => input,
        };
        let (Some(texture), Some(pipeline)) = (texture, gpu.pipeline(batch.draw, overlay)) else {
            continue;
        };
        if bound != Some(pipeline) {
            encoder.set_pipeline(pipeline);
            bound = Some(pipeline);
        }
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
// A quad's colour, and an ink layer's: its colour over the mask's coverage.
fn quad(in: VsOut) -> vec4<f32> {
    return textureSample(tex, samp, in.uv) * in.tint;
}
fn ink(in: VsOut) -> vec4<f32> {
    return vec4<f32>(in.tint.rgb, in.tint.a * textureSample(tex, samp, in.uv).r);
}
// The output of each blend: straight alpha, premultiplied alpha, additive (the canvas's alpha
// kept) and multiply (a factor, white where transparent).
fn premultiplied(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}
fn additive(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, 0.0);
}
fn multiply(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(mix(vec3<f32>(1.0), c.rgb, c.a), 1.0);
}
@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    return quad(in);
}
@fragment
fn fs_premultiplied(in: VsOut) -> @location(0) vec4<f32> {
    return premultiplied(quad(in));
}
@fragment
fn fs_add(in: VsOut) -> @location(0) vec4<f32> {
    return additive(quad(in));
}
@fragment
fn fs_mul(in: VsOut) -> @location(0) vec4<f32> {
    return multiply(quad(in));
}
@fragment
fn fs_ink(in: VsOut) -> @location(0) vec4<f32> {
    return ink(in);
}
@fragment
fn fs_ink_premultiplied(in: VsOut) -> @location(0) vec4<f32> {
    return premultiplied(ink(in));
}
@fragment
fn fs_ink_add(in: VsOut) -> @location(0) vec4<f32> {
    return additive(ink(in));
}
@fragment
fn fs_ink_mul(in: VsOut) -> @location(0) vec4<f32> {
    return multiply(ink(in));
}
@fragment
fn fs_coverage(in: VsOut) -> @location(0) vec4<f32> {
    let a = quad(in).a;
    return vec4<f32>(a, 0.0, 0.0, a);
}
"#;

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

    fn batch(source: Source, draw: Draw, first: u32, count: u32) -> Batch {
        Batch {
            source,
            draw,
            first,
            count,
        }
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
        let (verts, batches) = build_vertices(&frame, &sizes);
        assert_eq!(
            batches,
            vec![
                batch(Source::White, Draw::Alpha, 0, 6),
                batch(Source::Texture(0), Draw::Alpha, 6, 12),
                batch(Source::Texture(1), Draw::Alpha, 18, 6),
            ]
        );
        // The second quad's first corner is at canvas (8, 0): clip (0, 1).
        let v = &verts[12 * 8..12 * 8 + 2];
        assert_eq!(v, [0.0, 1.0]);
    }

    #[test]
    fn overlay_still_draws_only_its_quads() {
        let mut frame = CanvasFrame::new(16, 16).over_world();
        frame.push(CanvasQuad::new(CanvasTexture(0), [0, 0, 8, 8], [0, 0]));
        let sizes = HashMap::from([(0, (8, 8))]);
        let (verts, batches) = build_vertices(&frame, &sizes);
        assert_eq!(batches, vec![batch(Source::Texture(0), Draw::Alpha, 0, 6)]);
        assert_eq!(verts.len(), 6 * 8);
        assert_eq!(
            Canvas2dFeature::over_world().uses()[0].kind,
            UseKind::Modify
        );
        assert_eq!(Canvas2dFeature::new().uses()[0].kind, UseKind::Write);
    }

    #[test]
    fn all_alpha_frame_batches_as_before() {
        // A frame with no blends, inks, grade or HUD: REND-18's batches, one per run of a
        // texture, with the background first.
        let mut frame = CanvasFrame::new(16, 16);
        for (t, x) in [(0, 0), (0, 4), (1, 8), (0, 12)] {
            frame.push(CanvasQuad::new(CanvasTexture(t), [0, 0, 4, 4], [x, 0]));
        }
        frame.grade = Some(CanvasGrade::IDENTITY);
        let sizes = HashMap::from([(0, (4, 4)), (1, (4, 4))]);
        let (verts, batches) = build_vertices(&frame, &sizes);
        assert_eq!(
            batches,
            vec![
                batch(Source::White, Draw::Alpha, 0, 6),
                batch(Source::Texture(0), Draw::Alpha, 6, 12),
                batch(Source::Texture(1), Draw::Alpha, 18, 6),
                batch(Source::Texture(0), Draw::Alpha, 24, 6),
            ]
        );
        assert_eq!(verts.len(), 30 * 8);
    }

    #[test]
    fn batches_break_on_blend() {
        let mut frame = CanvasFrame::new(16, 16).over_world();
        let t = CanvasTexture(0);
        frame.push(CanvasQuad::new(t, [0, 0, 4, 4], [0, 0]));
        frame.push(CanvasQuad::new(t, [0, 0, 4, 4], [4, 0]).blended(CanvasBlend::Additive));
        frame.push(CanvasQuad::new(t, [0, 0, 4, 4], [8, 0]).blended(CanvasBlend::Additive));
        frame.push(CanvasQuad::new(t, [0, 0, 4, 4], [12, 0]).blended(CanvasBlend::Multiply));
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (4, 4))]));
        assert_eq!(
            batches,
            vec![
                batch(Source::Texture(0), Draw::Alpha, 0, 6),
                batch(Source::Texture(0), Draw::Additive, 6, 12),
                batch(Source::Texture(0), Draw::Multiply, 18, 6),
            ]
        );
    }

    #[test]
    fn identity_grade_adds_no_draw() {
        let mut frame = CanvasFrame::new(8, 8);
        frame.grade = Some(CanvasGrade::IDENTITY);
        let (_, plain) = build_vertices(&frame, &HashMap::new());
        assert_eq!(plain, vec![batch(Source::White, Draw::Alpha, 0, 6)]);
        // A real grade multiplies, then adds, after the lit quads and before the HUD.
        let t = CanvasTexture(0);
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        frame.begin_hud();
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [1, 0]));
        frame.grade = Some(CanvasGrade {
            multiply: [0.5; 3],
            add: [0.1, 0.0, 0.0],
        });
        let (_, graded) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]));
        let draws: Vec<_> = graded.iter().map(|b| (b.source, b.draw)).collect();
        assert_eq!(
            draws,
            [
                (Source::White, Draw::Alpha),
                (Source::Texture(0), Draw::Alpha),
                (Source::White, Draw::Multiply),
                (Source::White, Draw::Additive),
                (Source::Texture(0), Draw::Alpha),
            ]
        );
        // An overlay keeps only the multiply.
        let mut overlay = frame.clone().over_world();
        overlay.hud_from = None;
        let (_, graded) = build_vertices(&overlay, &HashMap::from([(0, (1, 1))]));
        assert!(!graded.iter().any(|b| b.draw == Draw::Additive));
        assert!(graded.iter().any(|b| b.draw == Draw::Multiply));
    }

    #[test]
    fn ink_layers_past_the_cap_are_skipped() {
        let mut frame = CanvasFrame::new(8, 8);
        let t = CanvasTexture(0);
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        // An empty layer draws nothing and does not count toward the cap.
        frame.ink([0.0, 0.0, 0.0, 0.5]);
        for i in 0..MAX_INK_LAYERS + 2 {
            frame.ink([0.0, 0.0, 0.0, 0.5]).stamp(CanvasQuad::new(
                t,
                [0, 0, 1, 1],
                [i as i32 % 8, 1],
            ));
        }
        assert_eq!(drawn_inks(&frame), (1..=MAX_INK_LAYERS).collect::<Vec<_>>());
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]));
        let inks = batches
            .iter()
            .filter(|b| matches!(b.source, Source::Ink(_)))
            .count();
        assert_eq!(inks, MAX_INK_LAYERS);
        // An ink layer draws at its index, before the quad there, clamped to the HUD.
        let mut frame = CanvasFrame::new(8, 8);
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        let mut layer = InkLayer::new([0.0; 4], 0);
        layer.stamp(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        let mut late = layer.clone();
        late.before = 99;
        frame.inks = vec![late, layer];
        frame.begin_hud();
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [1, 0]));
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]));
        let order: Vec<_> = batches.iter().map(|b| b.source).collect();
        assert_eq!(
            order,
            [
                Source::White,
                Source::Ink(1),
                Source::Texture(0),
                Source::Ink(0),
                Source::Texture(0),
            ]
        );
    }

    #[test]
    fn soft_disc_is_added_once() {
        let canvas = Canvas2d::default();
        let disc = canvas.soft_disc().unwrap();
        assert_eq!(canvas.soft_disc().unwrap(), disc);
        assert_eq!(
            canvas.texture_size(disc),
            Some((SOFT_DISC_SIZE, SOFT_DISC_SIZE))
        );
        canvas.remove_texture(disc);
        let again = canvas.soft_disc().unwrap();
        assert_ne!(again, disc);
    }

    #[test]
    fn identity_transform_matches_todays_vertices() {
        let quad = CanvasQuad::new(CanvasTexture(0), [0, 0, 3, 5], [-7, 11]).sized([6, 9]);
        assert_eq!(quad.transform, IDENTITY);
        // Today's corners: dst, and dst plus size, in canvas pixels, bit for bit.
        assert_eq!(
            quad.corners(),
            [[-7.0, 11.0], [-1.0, 11.0], [-1.0, 20.0], [-7.0, 20.0]]
        );
        // A frame of axis-aligned quads gives the same clip-space vertices as before: the
        // canvas pixel over the canvas size.
        let mut frame = CanvasFrame::new(32, 32);
        frame.push(quad);
        let (verts, _) = build_vertices(&frame, &HashMap::from([(0, (3, 5))]));
        let first = &verts[6 * 8..6 * 8 + 2];
        assert_eq!(first, [-7.0 / 32.0 * 2.0 - 1.0, 1.0 - 11.0 / 32.0 * 2.0]);
    }

    #[test]
    fn rotated_quad_turns_clockwise_about_its_pivot() {
        let near =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
        // A quarter turn maps +x to +y: clockwise as seen, since y grows down.
        let quad = CanvasQuad::new(CanvasTexture(0), [0, 0, 4, 2], [10, 10])
            .rotated(std::f32::consts::FRAC_PI_2);
        let [a, b, c, d] = quad.transform;
        assert!(near([a, b], [0.0, 1.0]) && near([c, d], [-1.0, 0.0]));
        // About the centre (2, 1) of a 4x2 quad at (10, 10): the top-left corner (10, 10) is
        // (-2, -1) from (12, 11) and turns to (1, -2), so (13, 9).
        let corners = quad.corners();
        assert!(near(corners[0], [13.0, 9.0]), "{corners:?}");
        assert!(near(corners[1], [13.0, 13.0]), "{corners:?}");
        // About its top-left instead, the top-right corner lands below it.
        let quad = CanvasQuad::new(CanvasTexture(0), [0, 0, 4, 2], [10, 10])
            .pivoted([0.0, 0.0])
            .rotated(std::f32::consts::FRAC_PI_2);
        assert!(near(quad.corners()[1], [10.0, 14.0]));
        // Transforms compose: scale, then a turn, applies the scale first.
        let quad = CanvasQuad::new(CanvasTexture(0), [0, 0, 2, 2], [0, 0])
            .pivoted([0.0, 0.0])
            .scaled(2.0, 1.0)
            .rotated(std::f32::consts::FRAC_PI_2);
        assert!(near(quad.corners()[1], [0.0, 4.0]));
    }

    #[test]
    fn window_to_canvas_round_trips() {
        for scale in [CanvasScale::Integer, CanvasScale::Fit, CanvasScale::Stretch] {
            let mut frame = CanvasFrame::new(160, 144);
            frame.scale = scale;
            for (w, h) in [(1280, 720), (160, 144), (333, 1000)] {
                let [vx, vy, vw, vh] = canvas_viewport(&frame, w, h);
                for pixel in [[0.0, 0.0], [12.5, 80.25], [159.5, 143.5]] {
                    let window = canvas_to_window(&frame, w, h, pixel);
                    let back = window_to_canvas(&frame, w, h, window).expect("inside");
                    assert!(
                        (back[0] - pixel[0]).abs() < 1e-3 && (back[1] - pixel[1]).abs() < 1e-3,
                        "{scale:?} {w}x{h} {pixel:?} -> {window:?} -> {back:?}"
                    );
                }
                // The borders, and the far edges, give `None`.
                if vx >= 1.0 {
                    assert_eq!(window_to_canvas(&frame, w, h, [vx - 0.5, vy + 1.0]), None);
                }
                if vy >= 1.0 {
                    assert_eq!(window_to_canvas(&frame, w, h, [vx + 1.0, vy - 0.5]), None);
                }
                assert_eq!(
                    window_to_canvas(&frame, w, h, [vx + vw + 0.01, vy + 1.0]),
                    None
                );
                assert_eq!(
                    window_to_canvas(&frame, w, h, [vx + 1.0, vy + vh + 0.01]),
                    None
                );
            }
        }
        // 1280x720 at 5x: window (240, 0) is canvas (0, 0), and (244, 4) still is.
        let frame = CanvasFrame::new(160, 144);
        assert_eq!(
            window_to_canvas(&frame, 1280, 720, [244.0, 4.0]),
            Some([0.8, 0.8])
        );
        assert_eq!(window_to_canvas(&frame, 1280, 720, [239.0, 4.0]), None);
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
