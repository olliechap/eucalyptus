//! A batch of cards (REND-64): [`Cards::set`] takes one frame's list of small textured cards
//! (sparks, smoke, numbers, tracers, coins), each with its own place, size, turn, atlas cell and
//! colour, and [`CardFeature`] draws them all from one buffer.
//!
//! Cards go through the view's translucency queue ([`crate::translucency`]), so they sort back
//! to front with glass, particles and each other, and take the fog in front of them. Colours
//! are premultiplied in the shader, so additive and blended cards draw with one pipeline and
//! neighbours in the order share a draw. Cards cast no shadow.
//!
//! For effects a designer authors, with emitters, curves and collision, use `euc_vfx`; cards are
//! for a game that already moves its own points.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_asset_format::CookedTexture;
use euc_math::{Quat, Vec3, WorldPos};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage,
    ColorTarget, CompareFunction, CullMode, DepthState, Device, Format, GraphicsPipelineDesc,
    PipelineDesc, PipelineHandle, RasterState, Sampler, SamplerDesc, SamplerKind, ShaderStages,
    Texture, TextureDesc, TextureUsage,
};

use crate::deferred::{create_pipeline, GBUFFER_DEPTH, SCENE_HDR};
use crate::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use crate::forward_light::{ForwardFogReads, ForwardLightReads};
use crate::graph::{InsertionPoint, PassBuilder, PassContext, RenderGraph};
use crate::math::Mat4Ext;
use crate::shaders::{
    FORWARD_FOG_WGSL, FORWARD_LIGHT_WGSL, SCENE_WGSL, TRANSLUCENT_WGSL, VIEW_WGSL,
};
use crate::translucency::{
    translucent_layout_desc, SortView, TranslucentItem, TranslucentLayer, TranslucentRecorder,
    TranslucentSetup, TRANSLUCENT_QUEUE,
};
use crate::view::{View, ViewKind};
use crate::RenderError;

/// Bytes of one card in the GPU's list.
const CARD_BYTES: usize = 64;
/// The most atlases one [`Cards`] holds.
pub const MAX_CARD_ATLASES: usize = 64;
/// Cards on top of the world draw after every other `After` item of the translucency queue.
const ON_TOP_TIE: u64 = 1 << 32;

/// Which way a card faces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CardFacing {
    /// Flat to the screen.
    #[default]
    Camera,
    /// Stands along world up and turns about it to the camera.
    Upright,
    /// Its height runs along this world direction and it turns about it to the camera: a tracer
    /// or a stretched spark.
    Along(Vec3),
    /// Placed by a rotation, facing its +Z, and seen from both sides: a spinning coin, a ring on
    /// the ground.
    Fixed(Quat),
}

/// One card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// Its centre.
    pub position: WorldPos,
    /// Width and height in metres.
    pub size: [f32; 2],
    /// Anticlockwise turn in its own plane, in radians.
    pub turn: f32,
    pub facing: CardFacing,
    /// Its cell of the atlas, counted along each row from the top left.
    pub cell: u32,
    /// Linear RGBA multiplied into the picture; above 1 it glows, as a material's emission does.
    pub color: [f32; 4],
    /// Adds its light to what is behind it (sparks, tracers) instead of covering it (smoke).
    pub additive: bool,
    /// Hidden by what stands in front of it. A card without it draws over the whole world.
    pub depth_test: bool,
    /// Lit by the scene as a matt surface facing up, so its light holds still as the camera
    /// turns. Off, it shows its own colour.
    pub lit: bool,
}

impl Card {
    /// A blended, unlit, depth-tested card facing the camera, showing cell 0 untinted.
    pub fn new(position: WorldPos, size: [f32; 2]) -> Self {
        Self {
            position,
            size,
            turn: 0.0,
            facing: CardFacing::Camera,
            cell: 0,
            color: [1.0; 4],
            additive: false,
            depth_test: true,
            lit: false,
        }
    }

    fn is_drawable(&self) -> bool {
        let p = self.position.0;
        [p.x, p.y, p.z].iter().all(|v| v.is_finite())
            && self.size.iter().all(|v| v.is_finite() && *v > 0.0)
            && self.turn.is_finite()
            && self.color.iter().all(|v| v.is_finite())
            && (self.color[3] > 0.0)
    }

    fn radius(&self) -> f32 {
        0.5 * self.size[0].hypot(self.size[1])
    }
}

/// The picture cards are cut from: a grid of equal cells.
#[derive(Clone, Debug, PartialEq)]
pub struct CardAtlas {
    pub width: u32,
    pub height: u32,
    /// `width * height` sRGB RGBA texels with straight alpha, top row first.
    pub rgba: Vec<u8>,
    pub columns: u32,
    pub rows: u32,
    /// Filtered with mips, or hard texels for pixel art.
    pub smooth: bool,
}

impl CardAtlas {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>, columns: u32, rows: u32) -> Self {
        Self {
            width,
            height,
            rgba,
            columns,
            rows,
            smooth: true,
        }
    }

    /// The atlas of a cooked colour texture, decoded.
    pub fn from_cooked(
        texture: &CookedTexture,
        columns: u32,
        rows: u32,
    ) -> Result<Self, RenderError> {
        let rgba = texture
            .level_rgba8(0)
            .map_err(|e| RenderError::BadTexture(format!("card atlas: {e}")))?;
        Ok(Self::new(
            texture.width,
            texture.height,
            rgba,
            columns,
            rows,
        ))
    }

    fn validate(&self) -> Result<(), RenderError> {
        let bad = |why: String| Err(RenderError::BadTexture(format!("card atlas: {why}")));
        if self.width == 0 || self.height == 0 || self.columns == 0 || self.rows == 0 {
            return bad("no cells".into());
        }
        if !self.width.is_multiple_of(self.columns) || !self.height.is_multiple_of(self.rows) {
            return bad(format!(
                "{}x{} texels do not cut into {}x{} equal cells",
                self.width, self.height, self.columns, self.rows
            ));
        }
        let texels = u64::from(self.width) * u64::from(self.height) * 4;
        if self.rgba.len() as u64 != texels {
            return bad(format!("{} bytes, expected {texels}", self.rgba.len()));
        }
        Ok(())
    }

    /// The levels to upload, premultiplied, down to the last that halves every cell evenly, so
    /// no texel mixes two cells.
    fn levels(&self) -> Vec<Vec<u8>> {
        let (mut w, mut h) = (self.width as usize, self.height as usize);
        let mut level: Vec<[f32; 4]> = self
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|t| {
                let a = f32::from(t[3]) / 255.0;
                let [r, g, b] = [t[0], t[1], t[2]].map(|c| srgb_to_linear(c) * a);
                [r, g, b, a]
            })
            .collect();
        let mut out = vec![encode(&level)];
        let (mut cw, mut ch) = (self.width / self.columns, self.height / self.rows);
        while self.smooth && cw.is_multiple_of(2) && ch.is_multiple_of(2) {
            let half: Vec<[f32; 4]> = (0..h / 2)
                .flat_map(|y| (0..w / 2).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let at = |dx: usize, dy: usize| level[(2 * y + dy) * w + 2 * x + dx];
                    let t = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    std::array::from_fn(|c| t.iter().map(|t| t[c]).sum::<f32>() * 0.25)
                })
                .collect();
            level = half;
            (w, h, cw, ch) = (w / 2, h / 2, cw / 2, ch / 2);
            out.push(encode(&level));
        }
        out
    }
}

fn srgb_to_linear(c: u8) -> f32 {
    euc_asset_format::vt::srgb_to_linear(c)
}

fn encode(level: &[[f32; 4]]) -> Vec<u8> {
    let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let srgb = |v: f32| {
        unorm(if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
    };
    level
        .iter()
        .flat_map(|t| [srgb(t[0]), srgb(t[1]), srgb(t[2]), unorm(t[3])])
        .collect()
}

/// An atlas a [`Cards`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CardAtlasId(u32);

struct AtlasEntry {
    grid: [u32; 2],
    cards: Vec<Card>,
    /// Until it is uploaded.
    pending: Option<CardAtlas>,
    gpu: Option<AtlasGpu>,
}

#[derive(Clone, Copy)]
struct AtlasGpu {
    texture: Texture,
    grid: Buffer,
    group: BindGroup,
}

/// The game's handle to its cards. Clones share one list.
#[derive(Clone, Default)]
pub struct Cards(Arc<Mutex<Vec<AtlasEntry>>>);

impl Cards {
    fn lock(&self) -> MutexGuard<'_, Vec<AtlasEntry>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Adds a picture to cut cards from. Do it once, while loading.
    pub fn add_atlas(&self, atlas: CardAtlas) -> Result<CardAtlasId, RenderError> {
        atlas.validate()?;
        let mut entries = self.lock();
        if entries.len() >= MAX_CARD_ATLASES {
            return Err(RenderError::BadTexture(format!(
                "card atlas: more than {MAX_CARD_ATLASES}"
            )));
        }
        entries.push(AtlasEntry {
            grid: [atlas.columns, atlas.rows],
            cards: Vec::new(),
            pending: Some(atlas),
            gpu: None,
        });
        Ok(CardAtlasId(entries.len() as u32 - 1))
    }

    /// Draws `cards` from `atlas`, in place of the ones it drew before. Call it once a frame
    /// with every card of that atlas; they stay until the next call, and an empty list takes
    /// them away. A card that is not finite, has no size or is fully clear is not drawn.
    pub fn set(&self, atlas: CardAtlasId, cards: &[Card]) {
        if let Some(entry) = self.lock().get_mut(atlas.0 as usize) {
            entry.cards.clear();
            entry
                .cards
                .extend(cards.iter().filter(|c| c.is_drawable()).copied());
        }
    }

    /// How many cards are set, over every atlas.
    pub fn len(&self) -> usize {
        self.lock().iter().map(|e| e.cards.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A card in this frame's buffer.
#[derive(Clone, Copy)]
struct Placed {
    /// Relative to the scene origin.
    centre: Vec3,
    radius: f32,
    atlas: u32,
    depth_test: bool,
}

struct Gpu {
    layout: BindGroupLayout,
    atlas_layout: BindGroupLayout,
    samplers: [Sampler; 2],
    /// Tested against the scene's depth, and not.
    pipelines: [PipelineHandle; 2],
    cards: Option<(Buffer, u32)>,
}

/// Draws a [`Cards`] list.
pub struct CardFeature {
    cards: Cards,
    gpu: Option<Gpu>,
    placed: Vec<Placed>,
    order: Vec<(f32, u32, u32)>,
    bytes: Vec<u8>,
    drawn: u64,
    draws: Arc<std::sync::atomic::AtomicU64>,
    frame: Option<u64>,
}

impl Default for CardFeature {
    fn default() -> Self {
        Self::new()
    }
}

impl CardFeature {
    pub const NAME: &'static str = "renderer.cards";

    pub fn new() -> Self {
        Self::with_cards(Cards::default())
    }

    pub fn with_cards(cards: Cards) -> Self {
        Self {
            cards,
            gpu: None,
            placed: Vec::new(),
            order: Vec::new(),
            bytes: Vec::new(),
            drawn: 0,
            draws: Arc::default(),
            frame: None,
        }
    }

    pub fn cards(&self) -> Cards {
        self.cards.clone()
    }
}

/// Appends the card as the shader's `Card` reads it.
fn write_card(out: &mut Vec<u8>, card: &Card, centre: Vec3, grid: [u32; 2]) {
    let (mode, axis) = match card.facing {
        CardFacing::Camera => (0, [0.0; 4]),
        CardFacing::Upright => (1, [0.0, 1.0, 0.0, 0.0]),
        CardFacing::Along(d) => {
            let d = d.normalize_or_zero();
            let still = d.dot(d) < 0.5 || !d.dot(d).is_finite();
            (
                u32::from(!still),
                if still {
                    [0.0; 4]
                } else {
                    [d.x, d.y, d.z, 0.0]
                },
            )
        }
        CardFacing::Fixed(q) => (2, [q.x, q.y, q.z, q.w]),
    };
    let cell = card.cell % (grid[0] * grid[1]).max(1);
    let flags = mode | u32::from(card.additive) << 2 | u32::from(card.lit) << 3;
    let half = card.size.map(|s| s * 0.5);
    let floats = |out: &mut Vec<u8>, v: [f32; 4]| {
        for f in v {
            out.extend_from_slice(&f.to_le_bytes());
        }
    };
    floats(out, [centre.x, centre.y, centre.z, card.turn]);
    floats(
        out,
        [
            half[0],
            half[1],
            f32::from_bits(cell),
            f32::from_bits(flags),
        ],
    );
    floats(out, card.color.map(|c| c.max(0.0)));
    floats(out, axis);
}

const CARD_WGSL: &str = r#"
struct Card {
    // Centre relative to the scene origin, turn.
    place: vec4<f32>,
    half_size: vec2<f32>,
    cell: u32,
    // Bits 0..1: 0 to the camera, 1 about `axis`, 2 by the rotation `axis`. Bit 2 additive, 3 lit.
    flags: u32,
    color: vec4<f32>,
    axis: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> cards: array<Card>;
struct CardGrid {
    cells: vec2<u32>,
    smooth_texels: u32,
    pad: u32,
};
@group(3) @binding(0) var card_atlas: texture_2d<f32>;
@group(3) @binding(1) var card_sampler: sampler;
@group(3) @binding(2) var<uniform> card_grid: CardGrid;

struct CardOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // 0..1 across the card, from its top left.
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    // The card's cell and flags.
    @location(3) @interpolate(flat) look: vec2<u32>,
};

fn card_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vs_card(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> CardOut {
    let card = cards[index];
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex];
    let view_right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    var right = view_right;
    var up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let facing = card.flags & 3u;
    if (facing == 1u) {
        up = card.axis.xyz;
        let across = cross(up, tl_view_dir(card.place.xyz));
        // Seen end on it has no width to show; any side will do.
        right = select(view_right, across / max(length(across), 1e-6), length(across) > 1e-4);
    } else if (facing == 2u) {
        right = card_rotate(card.axis, vec3<f32>(1.0, 0.0, 0.0));
        up = card_rotate(card.axis, vec3<f32>(0.0, 1.0, 0.0));
    }
    let c = cos(card.place.w);
    let s = sin(card.place.w);
    let p = corner * card.half_size;
    let turned = vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
    var out: CardOut;
    out.world = card.place.xyz + right * turned.x + up * turned.y;
    out.clip = u_view.view_proj * vec4<f32>(out.world, 1.0);
    out.uv = vec2<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);
    out.color = card.color;
    out.look = vec2<u32>(card.cell, card.flags);
    return out;
}

@fragment
fn fs_card(in: CardOut) -> @location(0) vec4<f32> {
    let flags = in.look.y;
    let cells = vec2<f32>(card_grid.cells);
    let size = vec2<f32>(textureDimensions(card_atlas, 0));
    let cell = vec2<f32>(f32(in.look.x % card_grid.cells.x), f32(in.look.x / card_grid.cells.x));
    let texels = in.uv * size / cells;
    let dx = dpdx(texels);
    let dy = dpdy(texels);
    var lod = 0.0;
    if (card_grid.smooth_texels != 0u) {
        let top = f32(textureNumLevels(card_atlas) - 1u);
        lod = clamp(0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-12)), 0.0, top);
    }
    // Half a texel of the coarser level read stays inside the cell, so no neighbour shows.
    let edge = min(vec2<f32>(0.5 * exp2(ceil(lod))), size / cells * 0.5);
    let uv = (cell * size / cells + clamp(texels, edge, size / cells - edge)) / size;
    // Premultiplied.
    let texel = textureSampleLevel(card_atlas, card_sampler, uv, lod);
    var light = vec3<f32>(1.0);
    if ((flags & 8u) != 0u) {
        var s: TranslucentSurface;
        s.base_color = vec3<f32>(1.0);
        s.opacity = 1.0;
        s.emissive = vec3<f32>(0.0);
        s.roughness = 1.0;
        s.metallic = 0.0;
        s.normal = vec3<f32>(0.0, 1.0, 0.0);
        s.view_dir = tl_view_dir(in.world);
        s.position = in.world;
        s.pixel = in.clip.xy;
        light = translucent_shade(s, TRANSLUCENT_LIT).rgb;
    }
    let alpha = clamp(in.color.a, 0.0, 1.0);
    let cover = select(texel.a * alpha, 0.0, (flags & 4u) != 0u);
    return fwd_fog_apply(vec4<f32>(texel.rgb * in.color.rgb * light * alpha, cover), in.world, in.clip.xy);
}
"#;

fn atlas_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.cards.atlas",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            BindGroupLayoutEntry::new(
                1,
                ShaderStages::FRAGMENT,
                BindingType::Sampler(SamplerKind::Filtering),
            ),
            BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::UniformBuffer),
        ],
    )
}

fn upload_atlas(device: &Device, gpu: &Gpu, atlas: &CardAtlas) -> Result<AtlasGpu, RenderError> {
    let levels = atlas.levels();
    let desc = TextureDesc::d2(
        "renderer.cards.atlas",
        atlas.width,
        atlas.height,
        Format::Rgba8UnormSrgb,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    )
    .with_mips(levels.len() as u16);
    let slices: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
    let texture = device.create_texture_with_levels(&desc, &slices)?;
    let grid = device.create_buffer(&BufferDesc::new(
        "renderer.cards.grid",
        16,
        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
    ))?;
    let words = [atlas.columns, atlas.rows, u32::from(atlas.smooth), 0];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    device.write_buffer(grid, 0, &bytes)?;
    let group = device.create_bind_group(&BindGroupDesc::sequential(
        "renderer.cards.atlas",
        gpu.atlas_layout,
        vec![
            BindingResource::Texture(texture),
            BindingResource::Sampler(gpu.samplers[usize::from(atlas.smooth)]),
            BindingResource::buffer(grid),
        ],
    ))?;
    Ok(AtlasGpu {
        texture,
        grid,
        group,
    })
}

impl RenderFeature for CardFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            TRANSLUCENT_QUEUE,
            UseKind::Modify,
        )]
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        vec![
            ("cards", self.drawn),
            (
                "draws",
                self.draws.load(std::sync::atomic::Ordering::Relaxed),
            ),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let layout = device.create_bind_group_layout(&translucent_layout_desc())?;
        let atlas_layout = device.create_bind_group_layout(&atlas_layout_desc())?;
        let source = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{FORWARD_LIGHT_WGSL}{FORWARD_FOG_WGSL}{TRANSLUCENT_WGSL}{CARD_WGSL}"
        );
        let make = |name: &str, tested: bool| {
            let mut desc = GraphicsPipelineDesc::new(name, ctx.shaders.stage(&source, "vs_card"));
            desc.fragment = Some(ctx.shaders.stage(&source, "fs_card"));
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            let mut depth = DepthState::reverse_z(Format::Depth32Float, false);
            if !tested {
                depth.compare = CompareFunction::Always;
            }
            desc.depth = Some(depth);
            desc.color_targets = vec![ColorTarget::blended(
                Format::Rgba16Float,
                BlendMode::Premultiplied,
            )];
            desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout, atlas_layout];
            create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))
        };
        let pipelines = [
            make("renderer.cards", true)?,
            make("renderer.cards.on_top", false)?,
        ];
        let samplers = [
            device.create_sampler(&SamplerDesc::nearest("renderer.cards.nearest"))?,
            device.create_sampler(&SamplerDesc::linear("renderer.cards.linear"))?,
        ];
        self.gpu = Some(Gpu {
            layout,
            atlas_layout,
            samplers,
            pipelines,
            cards: None,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        self.placed.clear();
        self.order.clear();
        self.bytes.clear();
        let mut entries = self.cards.lock();
        for entry in entries.iter_mut() {
            if let Some(atlas) = entry.pending.take() {
                entry.gpu = Some(upload_atlas(device, gpu, &atlas)?);
            }
        }
        // Far to near from the first camera, so its draws take neighbours in the buffer together.
        let origin = ctx.scene.origin();
        let sort = ctx
            .views
            .iter()
            .find(|v| v.kind != ViewKind::Shadow)
            .map(|v| SortView::new(v, ctx.scene));
        for (a, entry) in entries.iter().enumerate() {
            self.order
                .extend(entry.cards.iter().enumerate().map(|(i, card)| {
                    let centre = card.position.relative_to(origin);
                    (
                        sort.as_ref().map_or(0.0, |s| s.depth(centre)),
                        a as u32,
                        i as u32,
                    )
                }));
        }
        if self.order.is_empty() {
            return Ok(());
        }
        self.order
            .sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        for &(_, a, i) in &self.order {
            let entry = &entries[a as usize];
            let card = &entry.cards[i as usize];
            let centre = card.position.relative_to(origin);
            write_card(&mut self.bytes, card, centre, entry.grid);
            self.placed.push(Placed {
                centre,
                radius: card.radius(),
                atlas: a,
                depth_test: card.depth_test,
            });
        }
        drop(entries);
        let count = self.placed.len() as u32;
        let buffer = match gpu.cards {
            Some((buffer, capacity)) if capacity >= count => buffer,
            old => {
                let capacity = count.max(256).next_power_of_two();
                let buffer = device.create_buffer(&BufferDesc::new(
                    "renderer.cards",
                    u64::from(capacity) * CARD_BYTES as u64,
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                gpu.cards = Some((buffer, capacity));
                if let Some((old, _)) = old {
                    device.destroy_buffer(old);
                }
                buffer
            }
        };
        device.write_buffer(buffer, 0, &self.bytes)?;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if self.frame != Some(ctx.frame) {
            self.frame = Some(ctx.frame);
            self.drawn = 0;
            self.draws.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        let Some((gpu, (buffer, _))) = self.gpu.as_ref().and_then(|g| Some((g, g.cards?))) else {
            return;
        };
        if self.placed.is_empty()
            || view.kind == ViewKind::Shadow
            || graph.texture(SCENE_HDR).is_none()
            || graph.texture(GBUFFER_DEPTH).is_none()
        {
            return;
        }
        let planes = (view.jitter_matrix() * view.view_proj(ctx.scene.origin())).frustum_planes();
        let sort = SortView::new(view, ctx.scene);
        // One source an atlas and pipeline: its recorder needs no lookup by card.
        let mut sources: Vec<((u32, bool), Vec<TranslucentItem>)> = Vec::new();
        for (i, card) in self.placed.iter().enumerate() {
            let c = card.centre;
            if planes
                .iter()
                .any(|p| p[0] * c.x + p[1] * c.y + p[2] * c.z + p[3] < -card.radius)
            {
                continue;
            }
            let item = TranslucentItem {
                layer: if card.depth_test {
                    TranslucentLayer::Sorted
                } else {
                    TranslucentLayer::After
                },
                depth: sort.depth(c),
                tie: ON_TOP_TIE + i as u64,
                batch: Some(0),
                payload: i as u32,
            };
            let key = (card.atlas, card.depth_test);
            match sources.iter_mut().find(|(k, _)| *k == key) {
                Some((_, items)) => items.push(item),
                None => sources.push((key, vec![item])),
            }
        }
        let entries = self.cards.lock();
        for ((atlas, tested), items) in sources {
            let Some(atlas) = entries.get(atlas as usize).and_then(|e| e.gpu) else {
                continue;
            };
            self.drawn += items.len() as u64;
            let pipeline = gpu.pipelines[usize::from(!tested)];
            let (layout, view_layout, scene_group) = (gpu.layout, ctx.view_layout, ctx.scene_group);
            let bindings = ctx.scene.forward_bindings();
            let draws = Arc::clone(&self.draws);
            let setup: TranslucentSetup = Box::new(move |pass: &mut PassBuilder<'_>| {
                let light = ForwardLightReads::declare(pass);
                let fog = ForwardFogReads::declare(pass);
                let recorder: TranslucentRecorder =
                    Box::new(move |ctx: &mut PassContext<'_>, span: &[u32]| {
                        let Some(view) = ctx.view_uniforms() else {
                            return;
                        };
                        let light = light.bind_entries(ctx, &bindings);
                        let fog = fog.bind_entries(ctx, &bindings);
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "renderer.view",
                            view_layout,
                            [BindingResource::buffer(view)],
                        );
                        ctx.encoder.set_bind_group(1, scene_group);
                        ctx.bind(
                            2,
                            "renderer.cards",
                            layout,
                            std::iter::once(BindGroupEntry {
                                binding: 0,
                                resource: BindingResource::buffer(buffer),
                            })
                            .chain(light)
                            .chain(fog),
                        );
                        ctx.encoder.set_bind_group(3, atlas.group);
                        // Neighbours in the buffer draw together.
                        for run in span.chunk_by(|a, b| a + 1 == *b) {
                            ctx.encoder.draw(6, run.len() as u32, 0, run[0]);
                            draws.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    });
                recorder
            });
            ctx.translucent.submit(Self::NAME, setup, items);
        }
    }

    fn destroy(&mut self, device: &Device) {
        for entry in self.cards.lock().iter_mut() {
            if let Some(gpu) = entry.gpu.take() {
                device.destroy_bind_group(gpu.group);
                device.destroy_buffer(gpu.grid);
                device.destroy_texture(gpu.texture);
            }
        }
        if let Some(gpu) = self.gpu.take() {
            for sampler in gpu.samplers {
                device.destroy_sampler(sampler);
            }
            if let Some((buffer, _)) = gpu.cards {
                device.destroy_buffer(buffer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_atlas_must_cut_evenly_and_hold_its_texels() {
        let cards = Cards::default();
        assert!(cards
            .add_atlas(CardAtlas::new(4, 4, vec![255; 64], 2, 2))
            .is_ok());
        assert!(cards
            .add_atlas(CardAtlas::new(4, 4, vec![255; 64], 3, 2))
            .is_err());
        assert!(cards
            .add_atlas(CardAtlas::new(4, 4, vec![255; 60], 2, 2))
            .is_err());
    }

    #[test]
    fn mips_stop_before_cells_mix() {
        // Two cells of 4x4: white, then clear black.
        let rgba: Vec<u8> = (0..32)
            .flat_map(|i| if i % 8 < 4 { [255; 4] } else { [0; 4] })
            .collect();
        let levels = CardAtlas::new(8, 4, rgba, 2, 1).levels();
        assert_eq!(levels.len(), 3);
        assert_eq!(levels[2], [255, 255, 255, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn cards_that_cannot_draw_are_left_out() {
        let cards = Cards::default();
        let atlas = cards
            .add_atlas(CardAtlas::new(1, 1, vec![255; 4], 1, 1))
            .unwrap();
        let good = Card::new(WorldPos::default(), [1.0, 1.0]);
        let list = [
            good,
            Card {
                size: [0.0, 1.0],
                ..good
            },
            Card {
                turn: f32::NAN,
                ..good
            },
            Card {
                color: [1.0, 1.0, 1.0, 0.0],
                ..good
            },
        ];
        cards.set(atlas, &list);
        assert_eq!(cards.len(), 1);
        cards.set(atlas, &[]);
        assert!(cards.is_empty());
    }
}
