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
mod gpu;
mod grade;
mod ink;
mod interp;
mod light;
mod paint;
mod palette;
mod sheet;
mod stream;
mod ttf;
mod vertices;

pub use blend::CanvasBlend;
pub use font::{BitmapFont, TextBackground, TextEffect, TextStyle};
use gpu::*;
pub use grade::CanvasGrade;
pub use ink::{soft_disc_rgba, InkLayer, MAX_INK_LAYERS, SOFT_DISC_SIZE};
pub use interp::{Pose2d, TickAlphaHold, TickPose2d, TickRecorder2d};
pub use light::{light_at, CanvasLight, CanvasLighting};
pub use paint::{CanvasPaint, PAINTED_FORMAT};
pub use palette::{cycle_palette, CanvasPalette, PALETTE_ENTRIES};
pub use sheet::{
    DirectionOrder, SheetClip, SheetFrame, SpriteSheet, MAX_BOUNDS_COVERAGE, MAX_GRID_FRAMES,
    MAX_SHEET_ANCHOR,
};
pub use ttf::{CanvasFont, FontMetrics, FONT_PAGE_SIZE, MAX_FONT_PAGES};
use vertices::*;

/// Where every canvas pass goes in the graph: after post and before the UI, whatever order the
/// features were added in (REND-23).
const CANVAS_POINT: InsertionPoint = InsertionPoint::Overlay;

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
    /// A mask beside the colour texture, read at the same `src`: its colour times its alpha
    /// times the quad's tint is added to the light buffer under the quad. A white mask draws the
    /// quad at full brightness; a quad that names its own texture is lit by its own colour, so a
    /// channel reaches full brightness only where it is 1. Ignored on HUD quads; a mask whose size
    /// differs from the colour texture's is skipped.
    pub emissive: Option<CanvasTexture>,
    /// Draws an indexed texture with this palette instead of its own; ignored on RGBA textures.
    pub palette: Option<CanvasPalette>,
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
            emissive: None,
            palette: None,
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

    pub fn with_palette(mut self, palette: CanvasPalette) -> Self {
        self.palette = Some(palette);
        self
    }

    pub fn with_emissive(mut self, mask: CanvasTexture) -> Self {
        self.emissive = Some(mask);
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
    /// When set, lit quads (those before the HUD) are multiplied by the light buffer.
    pub lighting: Option<CanvasLighting>,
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
            lighting: None,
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

/// What placing a canvas in a window depends on: its size and scale mode. A game converting the
/// cursor keeps one of these instead of a whole [`CanvasFrame`]; [`Canvas2d::layout`] gives the
/// last submitted frame's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasLayout {
    /// The canvas's size in its own pixels.
    pub width: u32,
    pub height: u32,
    pub scale: CanvasScale,
}

impl CanvasLayout {
    pub fn of(frame: &CanvasFrame) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
            scale: frame.scale,
        }
    }

    /// Where the canvas lands in an output of `out_w` by `out_h`: x, y, width and height in
    /// output pixels.
    pub fn viewport(self, out_w: u32, out_h: u32) -> [f32; 4] {
        let (cw, ch) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let (ow, oh) = (out_w.max(1) as f32, out_h.max(1) as f32);
        let (sx, sy) = match self.scale {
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
    pub fn window_to_canvas(self, out_w: u32, out_h: u32, cursor: [f32; 2]) -> Option<[f32; 2]> {
        let [vx, vy, vw, vh] = self.viewport(out_w, out_h);
        let (cw, ch) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let x = (cursor[0] - vx) * cw / vw;
        let y = (cursor[1] - vy) * ch / vh;
        (x >= 0.0 && y >= 0.0 && x < cw && y < ch).then_some([x, y])
    }

    /// A canvas pixel position as a window position, in output pixels.
    pub fn canvas_to_window(self, out_w: u32, out_h: u32, pixel: [f32; 2]) -> [f32; 2] {
        let [vx, vy, vw, vh] = self.viewport(out_w, out_h);
        let (cw, ch) = (self.width.max(1) as f32, self.height.max(1) as f32);
        [vx + pixel[0] * vw / cw, vy + pixel[1] * vh / ch]
    }
}

/// [`CanvasLayout::viewport`] for a frame.
pub fn canvas_viewport(frame: &CanvasFrame, out_w: u32, out_h: u32) -> [f32; 4] {
    CanvasLayout::of(frame).viewport(out_w, out_h)
}

/// [`CanvasLayout::window_to_canvas`] for a frame.
pub fn window_to_canvas(
    frame: &CanvasFrame,
    out_w: u32,
    out_h: u32,
    cursor: [f32; 2],
) -> Option<[f32; 2]> {
    CanvasLayout::of(frame).window_to_canvas(out_w, out_h, cursor)
}

/// [`CanvasLayout::canvas_to_window`] for a frame.
pub fn canvas_to_window(frame: &CanvasFrame, out_w: u32, out_h: u32, pixel: [f32; 2]) -> [f32; 2] {
    CanvasLayout::of(frame).canvas_to_window(out_w, out_h, pixel)
}

/// A texture to upload: its id, size, texels (RGBA, or one index a texel) and whether it is
/// indexed.
type Upload = (u32, (u32, u32), Arc<Vec<u8>>, bool);

#[derive(Default)]
struct Shared {
    next: u32,
    sizes: HashMap<u32, (u32, u32)>,
    /// The RGBA (or indices) of every live texture, kept after upload so a new device can upload
    /// it again (KERN-17); freed by `remove_texture`.
    copies: HashMap<u32, Arc<Vec<u8>>>,
    /// Indexed textures and the palette each draws with.
    indexed: HashMap<u32, u32>,
    /// Textures to upload before the next frame, each once.
    uploads: Vec<u32>,
    removed: Vec<u32>,
    frame: Option<CanvasFrame>,
    soft_disc: Option<u32>,
    next_palette: u32,
    /// Each live palette's 1024 bytes, kept for a new device like the texture copies.
    palettes: HashMap<u32, Arc<Vec<u8>>>,
    /// Palettes to write before the next frame, each once.
    palette_uploads: Vec<u32>,
    palettes_removed: Vec<u32>,
    /// Streaming textures (REND-27): no CPU copy for device loss, a reused staging buffer.
    streams: HashMap<u32, stream::Stream>,
    /// Streaming textures to create on the device before the next frame, transparent.
    stream_creates: Vec<u32>,
    /// Painted textures (ISO-07c): filled on the GPU each frame by a peer's painter.
    painted: HashMap<u32, paint::Painted>,
    /// Painted textures to create on the device before the next frame.
    paint_creates: Vec<u32>,
}

impl Shared {
    /// What the vertex builders need to know of the live textures.
    fn known(&self) -> Known {
        Known {
            sizes: self.sizes.clone(),
            indexed: self.indexed.clone(),
        }
    }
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
        if s.streams.contains_key(&texture.0) {
            return Err(format!(
                "canvas texture {} is streaming; use write_texture",
                texture.0
            ));
        }
        if s.painted.contains_key(&texture.0) {
            return Err(format!(
                "canvas texture {} is painted on the GPU",
                texture.0
            ));
        }
        if s.indexed.contains_key(&texture.0) {
            return Err(format!(
                "canvas texture {} is indexed; use update_indexed_texture",
                texture.0
            ));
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
            s.indexed.remove(&texture.0);
            s.streams.remove(&texture.0);
            s.painted.remove(&texture.0);
            s.uploads.retain(|&id| id != texture.0);
            s.stream_creates.retain(|&id| id != texture.0);
            s.paint_creates.retain(|&id| id != texture.0);
            s.removed.push(texture.0);
        }
    }

    /// Marks every live texture for upload from its CPU copy (the last `add_texture` or
    /// `update_texture` data), and forgets textures freed on the old device. Streaming textures
    /// have no copy: they come back transparent until their next write. The client calls it
    /// when it rebuilds the features on a new device.
    pub fn reupload_all(&self) {
        if let Ok(mut s) = self.0.lock() {
            let mut ids: Vec<u32> = s
                .sizes
                .keys()
                .copied()
                .filter(|id| !s.streams.contains_key(id) && !s.painted.contains_key(id))
                .collect();
            ids.sort_unstable();
            s.uploads = ids;
            let mut streams: Vec<u32> = s.streams.keys().copied().collect();
            streams.sort_unstable();
            s.stream_creates = streams;
            for stream in s.streams.values_mut() {
                stream.forget();
            }
            let mut painted: Vec<u32> = s.painted.keys().copied().collect();
            painted.sort_unstable();
            s.paint_creates = painted;
            s.removed.clear();
            let mut palettes: Vec<u32> = s.palettes.keys().copied().collect();
            palettes.sort_unstable();
            s.palette_uploads = palettes;
            s.palettes_removed.clear();
        }
    }

    /// A texture's size.
    pub fn texture_size(&self, texture: CanvasTexture) -> Option<(u32, u32)> {
        self.0.lock().ok()?.sizes.get(&texture.0).copied()
    }

    /// The size and scale mode of the frame submitted last, or `None` before the first (and
    /// if the canvas lock is poisoned).
    pub fn layout(&self) -> Option<CanvasLayout> {
        self.0.lock().ok()?.frame.as_ref().map(CanvasLayout::of)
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

/// The canvas's shared state, or the error a poisoned lock gives.
fn lock_canvas(canvas: &Canvas2d) -> Result<std::sync::MutexGuard<'_, Shared>, String> {
    canvas
        .0
        .lock()
        .map_err(|_| "canvas lock poisoned".to_string())
}

fn check_size(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    check_bytes(width, height, rgba, 4)
}

/// `bytes` holds `width` by `height` texels of `per_texel` bytes.
fn check_bytes(width: u32, height: u32, bytes: &[u8], per_texel: usize) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("a canvas texture needs a size above 0".into());
    }
    let need = width as usize * height as usize * per_texel;
    if bytes.len() != need {
        let what = if per_texel == 4 { "RGBA" } else { "indexed" };
        return Err(format!(
            "{width}x{height} {what} needs {need} bytes, got {}",
            bytes.len()
        ));
    }
    Ok(())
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
    /// The light buffer and the pass that fills it, on a lit frame.
    pub const LIGHT: &'static str = "renderer.canvas2d.light";
    /// The pass that runs the painters of painted textures, first among the canvas's passes.
    pub const PAINT: &'static str = "renderer.canvas2d.paint";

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

impl RenderFeature for Canvas2dFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Writes the whole output, before the UI draws over it; over a world, draws on it.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(CANVAS_POINT, OUTPUT, self.use_kind)]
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
        let palette_layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "renderer.canvas2d.palette",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
                BindGroupLayoutEntry::new(
                    1,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
            ],
        ))?;
        let pipelines = pipelines(device, layout, palette_layout, ctx.output_format)?;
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
            palette_layout,
            sampler,
            white,
            textures: HashMap::new(),
            palettes: HashMap::new(),
        })));
        Ok(())
    }

    /// Uploads new and changed textures and palettes and frees removed ones. A changed palette
    /// is written into its existing texture.
    fn prepare(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let (uploads, removed, palette_uploads, palettes_removed) = match self.canvas.0.lock() {
            Ok(mut s) => {
                let ids = std::mem::take(&mut s.uploads);
                let uploads: Vec<Upload> = ids
                    .into_iter()
                    .filter_map(|id| {
                        Some((
                            id,
                            *s.sizes.get(&id)?,
                            s.copies.get(&id)?.clone(),
                            s.indexed.contains_key(&id),
                        ))
                    })
                    .collect();
                let palettes: Vec<(u32, Arc<Vec<u8>>)> = std::mem::take(&mut s.palette_uploads)
                    .into_iter()
                    .filter_map(|id| Some((id, s.palettes.get(&id)?.clone())))
                    .collect();
                (
                    uploads,
                    std::mem::take(&mut s.removed),
                    palettes,
                    std::mem::take(&mut s.palettes_removed),
                )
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
        for (id, (width, height), texels, indexed) in uploads {
            if let Some(old) = gpu.textures.remove(&id) {
                gpu.device.destroy_texture(old);
            }
            let format = if indexed {
                Format::R8Unorm
            } else {
                Format::Rgba8UnormSrgb
            };
            let texture = gpu.device.create_texture(&TextureDesc::d2(
                "renderer.canvas2d.texture",
                width,
                height,
                format,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))?;
            gpu.device.write_texture(
                texture,
                &TextureRegion::full(width, height),
                &texels,
                None,
            )?;
            gpu.textures.insert(id, texture);
        }
        for id in palettes_removed {
            if let Some(texture) = gpu.palettes.remove(&id) {
                gpu.device.destroy_texture(texture);
            }
        }
        let entries = PALETTE_ENTRIES as u32;
        for (id, bytes) in palette_uploads {
            let texture = match gpu.palettes.get(&id) {
                Some(&texture) => texture,
                None => {
                    let texture = gpu.device.create_texture(&TextureDesc::d2(
                        "renderer.canvas2d.palette",
                        entries,
                        1,
                        Format::Rgba8UnormSrgb,
                        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                    ))?;
                    gpu.palettes.insert(id, texture);
                    texture
                }
            };
            gpu.device
                .write_texture(texture, &TextureRegion::full(entries, 1), &bytes, None)?;
        }
        drop(gpu);
        match &self.gpu {
            Some(gpu) => {
                // Both run, so a refused painted texture does not hold back the streams.
                let painted = paint::create(&self.canvas, gpu);
                stream::upload(&self.canvas, gpu).and(painted)
            }
            None => Ok(()),
        }
    }

    /// The painters, the ink layers' coverage passes, the quads into a canvas-sized target,
    /// then the target scaled to the output.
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
        let known = match self.canvas.0.lock() {
            Ok(s) => s.known(),
            Err(_) => return,
        };
        let painters = paint::painters(&self.canvas);
        if !painters.is_empty() {
            paint::add_pass(graph, gpu.clone(), painters);
        }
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
            let (vertices, batches) = coverage_vertices(&frame, &frame.inks[layer], &known);
            let ink_gpu = gpu.clone();
            graph.add_pass(
                &format!("renderer.canvas2d.ink{slot}"),
                CANVAS_POINT,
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
        if let Some(lighting) = &frame.lighting {
            let light = graph.create_texture(
                Self::LIGHT,
                GraphTextureDesc::new(frame.width, frame.height, Format::Rgba16Float),
            );
            let [r, g, b] = light::ambient(lighting).map(f64::from);
            let lights = light_vertices(&frame, lighting);
            let (emissive, emissive_batches) = emissive_vertices(&frame, &known);
            let light_gpu = gpu.clone();
            graph.add_pass(Self::LIGHT, CANVAS_POINT, PassKind::Raster, move |pass| {
                pass.color_target(0, light, LoadOp::Clear([r, g, b, 1.0]), StoreOp::Store);
                Box::new(move |ctx| {
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    if let Ok(gpu) = light_gpu.lock() {
                        if !lights.is_empty() {
                            let batch = [Batch {
                                source: Source::White,
                                draw: Draw::Light,
                                first: 0,
                                count: (lights.len() * 4 / LIGHT_VERTEX_BYTES) as u32,
                            }];
                            record(&gpu, ctx.encoder, false, &lights, &batch, &[], None);
                        }
                        if !emissive.is_empty() {
                            record(
                                &gpu,
                                ctx.encoder,
                                false,
                                &emissive,
                                &emissive_batches,
                                &[],
                                None,
                            );
                        }
                    }
                    ctx.end_render_pass();
                })
            });
            masks.push(light);
        }
        let (vertices, batches) = build_vertices(&frame, &known);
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
        graph.add_pass(Self::NAME, CANVAS_POINT, PassKind::Raster, move |pass| {
            let masks: Vec<_> = masks
                .iter()
                .map(|m| pass.read_texture(pass.latest(*m), TextureRead::Sampled))
                .collect();
            pass.color_target(0, target, LoadOp::Clear(target_clear), StoreOp::Store);
            Box::new(move |ctx| {
                let masks: Vec<Option<Texture>> = masks.iter().map(|m| ctx.texture(*m)).collect();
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
        });
        graph.add_pass(
            Self::SCALE_PASS,
            CANVAS_POINT,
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
        let (verts, batches) = build_vertices(&frame, &sizes.clone().into());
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
        let (verts, batches) = build_vertices(&frame, &sizes.clone().into());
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
        let (verts, batches) = build_vertices(&frame, &sizes.clone().into());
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
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (4, 4))]).into());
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
        let (_, plain) = build_vertices(&frame, &Known::default());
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
        let (_, graded) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]).into());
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
        let (_, graded) = build_vertices(&overlay, &HashMap::from([(0, (1, 1))]).into());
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
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]).into());
        let inks = batches
            .iter()
            .filter(|b| matches!(b.source, Source::Pass(_)))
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
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]).into());
        let order: Vec<_> = batches.iter().map(|b| b.source).collect();
        assert_eq!(
            order,
            [
                Source::White,
                Source::Pass(1),
                Source::Texture(0),
                Source::Pass(0),
                Source::Texture(0),
            ]
        );
    }

    #[test]
    fn hud_and_mismatched_masks_are_ignored() {
        let (sprite, mask, small) = (CanvasTexture(0), CanvasTexture(1), CanvasTexture(2));
        let sizes = HashMap::from([(0, (4, 4)), (1, (4, 4)), (2, (2, 2))]);
        let mut frame = CanvasFrame::new(8, 8);
        frame.push(CanvasQuad::new(sprite, [0, 0, 4, 4], [0, 0]).with_emissive(mask));
        frame.push(CanvasQuad::new(sprite, [0, 0, 4, 4], [4, 0]).with_emissive(small));
        frame.push(CanvasQuad::new(sprite, [0, 0, 4, 4], [0, 4]).with_emissive(CanvasTexture(9)));
        frame.begin_hud();
        frame.push(CanvasQuad::new(sprite, [0, 0, 4, 4], [4, 4]).with_emissive(mask));
        let (_, batches) = emissive_vertices(&frame, &sizes.clone().into());
        // Only the first quad's mask: the others are of another size, missing, or on the HUD.
        assert_eq!(
            batches,
            vec![batch(Source::Texture(1), Draw::Emissive, 0, 6)]
        );
        // Without lighting there is no light multiply; with it, one, before the HUD.
        let (_, unlit) = build_vertices(&frame, &sizes.clone().into());
        assert!(!unlit.iter().any(|b| b.draw == Draw::LightMultiply));
        frame.lighting = Some(CanvasLighting {
            ambient: [0.5; 3],
            lights: Vec::new(),
        });
        let (_, lit) = build_vertices(&frame, &sizes.clone().into());
        let draws: Vec<_> = lit.iter().map(|b| b.draw).collect();
        assert_eq!(
            draws,
            [Draw::Alpha, Draw::Alpha, Draw::LightMultiply, Draw::Alpha]
        );
        assert_eq!(lit[2].source, Source::Pass(0));
    }

    #[test]
    fn a_trailing_ink_layer_is_lit() {
        let t = CanvasTexture(0);
        let mut frame = CanvasFrame::new(8, 8);
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        // An ink layer after the last lit quad still comes before the light multiply.
        frame
            .ink([0.0, 0.0, 0.0, 0.5])
            .stamp(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        frame.begin_hud();
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [1, 0]));
        frame.lighting = Some(CanvasLighting {
            ambient: [0.5; 3],
            lights: Vec::new(),
        });
        let (_, batches) = build_vertices(&frame, &HashMap::from([(0, (1, 1))]).into());
        let order: Vec<_> = batches.iter().map(|b| (b.source, b.draw)).collect();
        let sources: Vec<_> = order.iter().map(|o| o.0).collect();
        assert_eq!(
            sources,
            [
                Source::White,
                Source::Texture(0),
                Source::Pass(0),
                Source::Pass(1),
                Source::Texture(0),
            ]
        );
        assert_eq!(order[3].1, Draw::LightMultiply);
    }

    #[test]
    fn palettes_and_indexed_textures_are_checked() {
        let canvas = Canvas2d::default();
        assert!(canvas.add_palette(&[[0; 4]; PALETTE_ENTRIES + 1]).is_err());
        let palette = canvas.add_palette(&[[255, 0, 0, 255]]).unwrap();
        assert!(canvas.update_palette(palette, &[[0; 4]; 257]).is_err());
        assert!(canvas.update_palette(CanvasPalette(9), &[]).is_err());
        assert!(canvas
            .add_indexed_texture(2, 2, vec![0; 3], palette)
            .is_err());
        assert!(canvas
            .add_indexed_texture(2, 2, vec![0; 4], CanvasPalette(9))
            .is_err());
        let indexed = canvas
            .add_indexed_texture(2, 2, vec![0; 4], palette)
            .unwrap();
        let rgba = canvas.add_texture(1, 1, vec![0; 4]).unwrap();
        assert!(canvas
            .update_indexed_texture(indexed, 2, 1, vec![0; 4])
            .is_err());
        assert!(canvas.update_indexed_texture(rgba, 1, 1, vec![0]).is_err());
        assert!(canvas.update_texture(indexed, 1, 1, vec![0; 4]).is_err());
        canvas
            .update_indexed_texture(indexed, 4, 1, vec![1; 4])
            .unwrap();
        assert_eq!(canvas.texture_size(indexed), Some((4, 1)));
    }

    #[test]
    fn palette_update_queues_one_small_write() {
        let canvas = Canvas2d::default();
        let palette = canvas.add_palette(&[[1, 2, 3, 4]]).unwrap();
        canvas.add_indexed_texture(1, 1, vec![0], palette).unwrap();
        {
            // The device's prepare took the first uploads.
            let mut s = canvas.0.lock().unwrap();
            s.uploads.clear();
            s.palette_uploads.clear();
        }
        canvas.update_palette(palette, &[[9; 4]; 3]).unwrap();
        canvas.update_palette(palette, &[[8; 4]; 3]).unwrap();
        let s = canvas.0.lock().unwrap();
        assert_eq!(s.palette_uploads, [palette.0]);
        assert_eq!(s.palettes[&palette.0].len(), 1024);
        assert_eq!(s.palettes[&palette.0][..4], [8; 4]);
        assert!(s.uploads.is_empty(), "no texture is uploaded again");
        assert!(s.palettes_removed.is_empty(), "the palette texture is kept");
    }

    #[test]
    fn batches_break_on_palette() {
        let canvas = Canvas2d::default();
        let warm = canvas.add_palette(&[[255, 0, 0, 255]]).unwrap();
        let cold = canvas.add_palette(&[[0, 0, 255, 255]]).unwrap();
        let t = canvas.add_indexed_texture(2, 2, vec![0; 4], warm).unwrap();
        let mut frame = CanvasFrame::new(8, 8).over_world();
        frame.push(CanvasQuad::new(t, [0, 0, 2, 2], [0, 0]));
        frame.push(CanvasQuad::new(t, [0, 0, 2, 2], [2, 0]).with_palette(warm));
        frame.push(CanvasQuad::new(t, [0, 0, 2, 2], [4, 0]).with_palette(cold));
        frame.push(
            CanvasQuad::new(t, [0, 0, 2, 2], [6, 0])
                .with_palette(cold)
                .blended(CanvasBlend::Additive),
        );
        let known = canvas.0.lock().unwrap().known();
        let (_, batches) = build_vertices(&frame, &known);
        assert_eq!(
            batches,
            vec![
                batch(Source::Indexed(t.0, warm.0), Draw::IndexedAlpha, 0, 12),
                batch(Source::Indexed(t.0, cold.0), Draw::IndexedAlpha, 12, 6),
                batch(Source::Indexed(t.0, cold.0), Draw::IndexedAdditive, 18, 6),
            ]
        );
    }

    #[test]
    fn reupload_restores_palettes_and_indexed_textures() {
        let canvas = Canvas2d::default();
        let kept = canvas.add_palette(&[[1; 4]]).unwrap();
        let gone = canvas.add_palette(&[[2; 4]]).unwrap();
        let t = canvas.add_indexed_texture(2, 1, vec![0, 1], kept).unwrap();
        {
            let mut s = canvas.0.lock().unwrap();
            s.uploads.clear();
            s.palette_uploads.clear();
        }
        canvas.update_palette(kept, &[[7; 4]]).unwrap();
        canvas.remove_palette(gone);
        canvas.0.lock().unwrap().palette_uploads.clear();
        canvas.reupload_all();
        let s = canvas.0.lock().unwrap();
        assert_eq!(s.palette_uploads, [kept.0]);
        assert_eq!(s.palettes[&kept.0][..4], [7; 4]);
        assert!(!s.palettes.contains_key(&gone.0));
        assert!(s.palettes_removed.is_empty());
        assert_eq!(s.uploads, [t.0]);
        assert_eq!(*s.copies[&t.0], [0, 1]);
        assert_eq!(s.indexed[&t.0], kept.0);
    }

    #[test]
    fn stamps_and_masks_skip_indexed_textures() {
        let canvas = Canvas2d::default();
        let palette = canvas.add_palette(&[[255; 4]]).unwrap();
        let indexed = canvas
            .add_indexed_texture(2, 2, vec![0; 4], palette)
            .unwrap();
        let rgba = canvas.add_texture(2, 2, vec![255; 16]).unwrap();
        let mut frame = CanvasFrame::new(8, 8);
        frame.push(CanvasQuad::new(rgba, [0, 0, 2, 2], [0, 0]).with_emissive(indexed));
        frame.push(CanvasQuad::new(rgba, [0, 0, 2, 2], [2, 0]).with_emissive(rgba));
        frame
            .ink([0.0, 0.0, 0.0, 1.0])
            .stamp(CanvasQuad::new(indexed, [0, 0, 2, 2], [0, 0]));
        let known = canvas.0.lock().unwrap().known();
        let (_, coverage) = coverage_vertices(&frame, &frame.inks[0], &known);
        assert!(coverage.is_empty());
        let (_, emissive) = emissive_vertices(&frame, &known);
        assert_eq!(
            emissive,
            vec![batch(Source::Texture(rgba.0), Draw::Emissive, 0, 6)]
        );
    }

    #[test]
    fn rotated_stamps_keep_their_corners() {
        let t = CanvasTexture(0);
        // A sheet frame's anchor pivot, turned and flipped: the ink keeps the quad's corners.
        let stamp = CanvasQuad::new(t, [0, 0, 4, 2], [5, 3])
            .sized([8, 4])
            .pivoted([1.0, 3.0])
            .flipped_x(true)
            .rotated(0.7);
        let mut frame = CanvasFrame::new(16, 16);
        frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
        frame.ink([0.0, 0.0, 0.0, 1.0]).stamp(stamp);
        let known = HashMap::from([(0, (4, 2))]).into();
        let (verts, _) = coverage_vertices(&frame, &frame.inks[0], &known);
        let want = stamp.corners().map(canvas_clip(&frame));
        assert_ne!(
            want,
            CanvasQuad {
                transform: IDENTITY,
                ..stamp
            }
            .corners()
            .map(canvas_clip(&frame))
        );
        for (k, i) in [0usize, 1, 2, 0, 2, 3].into_iter().enumerate() {
            assert_eq!(verts[k * 8..k * 8 + 2], want[i], "vertex {k}");
        }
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
        let (verts, _) = build_vertices(&frame, &HashMap::from([(0, (3, 5))]).into());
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
    fn canvas_layout_follows_the_last_submitted_frame() {
        let canvas = Canvas2d::default();
        assert_eq!(canvas.layout(), None);
        let mut frame = CanvasFrame::new(320, 180);
        frame.scale = CanvasScale::Fit;
        canvas.submit(frame);
        let layout = canvas.layout().expect("a frame was submitted");
        assert_eq!(
            layout,
            CanvasLayout {
                width: 320,
                height: 180,
                scale: CanvasScale::Fit
            }
        );
        // 1280x800 fits 320x180 at 4x, with 40-pixel bands above and below.
        assert_eq!(
            layout.window_to_canvas(1280, 800, [4.0, 44.0]),
            Some([1.0, 1.0])
        );
        assert_eq!(layout.window_to_canvas(1280, 800, [640.0, 20.0]), None);
    }

    #[test]
    fn window_to_canvas_round_trips() {
        for scale in [CanvasScale::Integer, CanvasScale::Fit, CanvasScale::Stretch] {
            let mut frame = CanvasFrame::new(160, 144);
            frame.scale = scale;
            for (w, h) in [(1280, 720), (160, 144), (333, 1000)] {
                let [vx, vy, vw, vh] = canvas_viewport(&frame, w, h);
                let layout = CanvasLayout::of(&frame);
                assert_eq!(layout.viewport(w, h), [vx, vy, vw, vh]);
                for pixel in [[0.0, 0.0], [12.5, 80.25], [159.5, 143.5]] {
                    let window = canvas_to_window(&frame, w, h, pixel);
                    assert_eq!(layout.canvas_to_window(w, h, pixel), window);
                    let back = window_to_canvas(&frame, w, h, window).expect("inside");
                    assert_eq!(layout.window_to_canvas(w, h, window), Some(back));
                    assert!(
                        (back[0] - pixel[0]).abs() < 1e-3 && (back[1] - pixel[1]).abs() < 1e-3,
                        "{scale:?} {w}x{h} {pixel:?} -> {window:?} -> {back:?}"
                    );
                }
                // The borders, and the far edges, give `None`.
                if vx >= 1.0 {
                    assert_eq!(window_to_canvas(&frame, w, h, [vx - 0.5, vy + 1.0]), None);
                    assert_eq!(layout.window_to_canvas(w, h, [vx - 0.5, vy + 1.0]), None);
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
