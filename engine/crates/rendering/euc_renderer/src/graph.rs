//! The render graph: passes declare what they read and write; the graph orders them, culls
//! the ones nothing needs, aliases transient textures with disjoint lifetimes, computes the
//! barrier list each pass needs, and records them into one RHI command encoder.
//!
//! Each frame the renderer builds a new graph. Features call [`RenderGraph::create_texture`],
//! [`RenderGraph::import_texture`] and [`RenderGraph::add_pass`]. Pass setup closures run later,
//! at compile time, in insertion-point order, so a lighting pass can look up the G-buffer by
//! name no matter which feature registered first.
//!
//! Versions: every write makes a new version of a resource. A read must name the newest
//! version, and a write must start from it; anything else is a hazard
//! ([`crate::RenderError::GraphInvalid`] when validation is on).
//!
//! `wgpu` places the real barriers itself. The graph still computes the list the spec asks for
//! (transitions with split begin and end halves, buffer barriers, aliasing barriers) and hands it
//! to [`euc_rhi::CommandEncoder::barriers`], which validates it, so tests and debug views see
//! the same list a native backend would issue.

use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::Hash;
use std::sync::{Arc, OnceLock};

use euc_kernel::{JobDesc, JobSystem, TaskPriority};
use euc_memory::MemTag;
use euc_rhi::{
    AccessScope, Barrier, BindGroupDesc, BindGroupEntry, BindGroupLayout, BindingResource, Buffer,
    BufferDesc, BufferUsage, ColorAttachment, CommandEncoder, CommandList, DepthAttachment, Device,
    Format, GpuTimestamp, LoadOp, QueueKind, RenderPassDesc, SplitPhase, StoreOp, SubresourceRange,
    Texture, TextureDesc, TextureState, TextureUsage,
};

use crate::bind_cache::BindGroupCache;
use crate::view::{View, ViewId};
use crate::{FrameContext, RenderError};

/// Named points of the frame where features add passes, in frame order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InsertionPoint {
    /// Before geometry: G-buffer clears, depth prepass, GPU-scene compute.
    PreDepth,
    /// Geometry rasterises into the G-buffer (the visibility buffer in later versions).
    VisibilityBuffer,
    MaterialClassify,
    MaterialResolve,
    /// The opaque scene's G-buffer is whole, late draws and materials included, and no water is
    /// drawn over it. Passes here only read the G-buffer.
    PostGeometry,
    /// Lighting writes `scene.hdr`.
    Lighting,
    Translucency,
    /// After opaque and translucent work, before post.
    PostOpaque,
    /// Post writes `scene.output` from `scene.hdr`.
    Post,
    /// 2D and screen-space layers composited over the scene and under the UI: the pixel
    /// canvas (REND-23).
    Overlay,
    Ui,
    Debug,
    Present,
}

impl InsertionPoint {
    pub const ALL: [InsertionPoint; 13] = [
        InsertionPoint::PreDepth,
        InsertionPoint::VisibilityBuffer,
        InsertionPoint::MaterialClassify,
        InsertionPoint::MaterialResolve,
        InsertionPoint::PostGeometry,
        InsertionPoint::Lighting,
        InsertionPoint::Translucency,
        InsertionPoint::PostOpaque,
        InsertionPoint::Post,
        InsertionPoint::Overlay,
        InsertionPoint::Ui,
        InsertionPoint::Debug,
        InsertionPoint::Present,
    ];

    pub fn name(self) -> &'static str {
        match self {
            InsertionPoint::PreDepth => "pre_depth",
            InsertionPoint::VisibilityBuffer => "visibility_buffer",
            InsertionPoint::MaterialClassify => "material_classify",
            InsertionPoint::MaterialResolve => "material_resolve",
            InsertionPoint::PostGeometry => "post_geometry",
            InsertionPoint::Lighting => "lighting",
            InsertionPoint::Translucency => "translucency",
            InsertionPoint::PostOpaque => "post_opaque",
            InsertionPoint::Post => "post",
            InsertionPoint::Overlay => "overlay",
            InsertionPoint::Ui => "ui",
            InsertionPoint::Debug => "debug",
            InsertionPoint::Present => "present",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PassKind {
    Raster,
    /// `async_ok` lets a later scheduler move the pass to the async compute queue. On `wgpu`
    /// everything runs on one queue.
    Compute {
        async_ok: bool,
    },
    Copy,
    RayTracing,
}

/// A version of a graph texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphTexture {
    pub(crate) id: u32,
    pub(crate) version: u32,
}

impl GraphTexture {
    pub fn version(self) -> u32 {
        self.version
    }
}

/// A version of a graph buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphBuffer {
    pub(crate) id: u32,
    pub(crate) version: u32,
}

impl GraphBuffer {
    pub fn version(self) -> u32 {
        self.version
    }
}

/// A per-view texture that persists across frames: `previous` holds what `current` held last
/// frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HistoryTexture {
    pub previous: GraphTexture,
    pub current: GraphTexture,
}

/// A transient texture description. Usage comes from the declared accesses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphTextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub mips: u16,
    pub layers: u16,
    /// The top-left rectangle this frame draws, when it is smaller than the texture: a
    /// render-size texture allocated at its view's largest render scale
    /// ([`crate::View::render_desc`]). Render passes on it get this viewport and scissor. Not
    /// part of what the pool, aliasing and history pairs key on ([`Self::physical`]), so a
    /// dynamic-resolution step reuses the same texture.
    pub viewport: Option<[u32; 2]>,
}

impl GraphTextureDesc {
    pub fn new(width: u32, height: u32, format: Format) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            format,
            mips: 1,
            layers: 1,
            viewport: None,
        }
    }

    /// Draws only `[0, viewport[0]) × [0, viewport[1])` this frame; `None` when that is the
    /// whole texture.
    pub fn with_viewport(mut self, viewport: [u32; 2]) -> Self {
        let viewport = [
            viewport[0].clamp(1, self.width),
            viewport[1].clamp(1, self.height),
        ];
        self.viewport = (viewport != [self.width, self.height]).then_some(viewport);
        self
    }

    /// The size this frame draws: the viewport, or the whole texture.
    pub fn drawn_size(&self) -> [u32; 2] {
        self.viewport.unwrap_or([self.width, self.height])
    }

    /// The desc without its viewport: what is allocated.
    pub fn physical(&self) -> Self {
        Self {
            viewport: None,
            ..*self
        }
    }

    pub fn with_mips(mut self, mips: u16) -> Self {
        self.mips = mips.clamp(1, TextureDesc::full_mip_count(self.width, self.height));
        self
    }

    pub fn bytes(&self) -> u64 {
        self.rhi(TextureUsage::SAMPLED).size_bytes()
    }

    pub(crate) fn rhi(&self, usage: TextureUsage) -> TextureDesc {
        TextureDesc::d2("graph", self.width, self.height, self.format, usage)
            .with_mips(self.mips)
            .with_layers(self.layers)
    }
}

/// A transient buffer description. Usage comes from the declared accesses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphBufferDesc {
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureRead {
    Sampled,
    Storage,
    Copy,
    /// Read-only depth attachment.
    DepthTest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureWrite {
    ColorTarget,
    DepthTarget,
    Storage,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferRead {
    Vertex,
    Index,
    Indirect,
    Uniform,
    Storage,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferWrite {
    Storage,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Usage {
    TexRead(TextureRead),
    TexWrite(TextureWrite),
    BufRead(BufferRead),
    BufWrite(BufferWrite),
    /// A colour attachment loaded before it is drawn over: a read that needs only
    /// colour-target usage (sRGB formats cannot be storage textures).
    TargetLoad,
}

impl Usage {
    fn is_write(self) -> bool {
        matches!(self, Usage::TexWrite(_) | Usage::BufWrite(_))
    }

    fn texture_state(self) -> Option<TextureState> {
        Some(match self {
            Usage::TexRead(TextureRead::Sampled) => TextureState::ShaderRead,
            Usage::TexRead(TextureRead::Storage) => TextureState::ShaderRead,
            Usage::TexRead(TextureRead::Copy) => TextureState::CopySrc,
            Usage::TexRead(TextureRead::DepthTest) => TextureState::DepthRead,
            Usage::TexWrite(TextureWrite::ColorTarget) | Usage::TargetLoad => {
                TextureState::ColorTarget
            }
            Usage::TexWrite(TextureWrite::DepthTarget) => TextureState::DepthWrite,
            Usage::TexWrite(TextureWrite::Storage) => TextureState::StorageWrite,
            Usage::TexWrite(TextureWrite::Copy) => TextureState::CopyDst,
            _ => return None,
        })
    }

    fn texture_usage(self) -> TextureUsage {
        match self {
            Usage::TexRead(TextureRead::Sampled) => TextureUsage::SAMPLED,
            Usage::TexRead(TextureRead::Storage) => TextureUsage::STORAGE,
            Usage::TexRead(TextureRead::Copy) => TextureUsage::COPY_SRC,
            Usage::TexRead(TextureRead::DepthTest) => TextureUsage::DEPTH_STENCIL,
            Usage::TexWrite(TextureWrite::ColorTarget) | Usage::TargetLoad => {
                TextureUsage::COLOR_TARGET
            }
            Usage::TexWrite(TextureWrite::DepthTarget) => TextureUsage::DEPTH_STENCIL,
            Usage::TexWrite(TextureWrite::Storage) => TextureUsage::STORAGE,
            Usage::TexWrite(TextureWrite::Copy) => TextureUsage::COPY_DST,
            _ => TextureUsage::empty(),
        }
    }

    fn buffer_scope(self) -> AccessScope {
        match self {
            Usage::BufRead(BufferRead::Vertex) => AccessScope::VERTEX,
            Usage::BufRead(BufferRead::Index) => AccessScope::INDEX,
            Usage::BufRead(BufferRead::Indirect) => AccessScope::INDIRECT,
            Usage::BufRead(BufferRead::Uniform) => AccessScope::UNIFORM,
            Usage::BufRead(BufferRead::Storage) => AccessScope::SHADER_READ,
            Usage::BufRead(BufferRead::Copy) => AccessScope::COPY_SRC,
            Usage::BufWrite(BufferWrite::Storage) => AccessScope::SHADER_WRITE,
            Usage::BufWrite(BufferWrite::Copy) => AccessScope::COPY_DST,
            _ => AccessScope::NONE,
        }
    }

    fn buffer_usage(self) -> BufferUsage {
        match self {
            Usage::BufRead(BufferRead::Vertex) => BufferUsage::VERTEX,
            Usage::BufRead(BufferRead::Index) => BufferUsage::INDEX,
            Usage::BufRead(BufferRead::Indirect) => BufferUsage::INDIRECT,
            Usage::BufRead(BufferRead::Uniform) => BufferUsage::UNIFORM,
            Usage::BufRead(BufferRead::Storage) | Usage::BufWrite(BufferWrite::Storage) => {
                BufferUsage::STORAGE
            }
            Usage::BufRead(BufferRead::Copy) => BufferUsage::COPY_SRC,
            Usage::BufWrite(BufferWrite::Copy) => BufferUsage::COPY_DST,
            _ => BufferUsage::empty(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ResourceKind {
    Texture(GraphTextureDesc),
    /// An imported texture: the description lives with the RHI texture.
    ImportedTexture,
    Buffer(GraphBufferDesc),
    ImportedBuffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Transient,
    ImportedTexture {
        texture: Option<Texture>,
        state: TextureState,
    },
    ImportedBuffer {
        buffer: Buffer,
        access: AccessScope,
    },
    /// One half of a history pair; `previous` holds last frame's contents.
    History {
        view: ViewId,
        previous: bool,
    },
}

struct Resource {
    name: String,
    view: Option<usize>,
    kind: ResourceKind,
    origin: Origin,
    /// The newest version declared so far.
    version: u32,
    export: Option<TextureState>,
}

impl Resource {
    fn is_texture(&self) -> bool {
        matches!(
            self.kind,
            ResourceKind::Texture(_) | ResourceKind::ImportedTexture
        )
    }

    /// Imported, history and exported resources outlive the graph, so their final writes are
    /// kept.
    fn is_external(&self) -> bool {
        !matches!(self.origin, Origin::Transient) || self.export.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Access {
    resource: u32,
    version: u32,
    usage: Usage,
}

/// A declared colour target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorTargetDecl {
    pub slot: u8,
    pub texture: GraphTexture,
    pub load: LoadOp<[f64; 4]>,
    pub store: StoreOp,
}

/// A pass's colour targets as recording holds them: inline up to the RHI's limit, so moving
/// them from the compiled graph into the pass's context allocates nothing (REND-56). A pass
/// that declares more keeps them in a list, and the RHI refuses its render pass as before.
#[derive(Clone, Debug)]
struct ColorTargets {
    inline: [ColorTargetDecl; COLOR_TARGETS_INLINE],
    len: usize,
    /// Every target, when there are more than fit inline; empty (and unallocated) otherwise.
    listed: Vec<ColorTargetDecl>,
}

/// The RHI's colour attachment limit.
const COLOR_TARGETS_INLINE: usize = 8;

impl ColorTargets {
    /// Fills the unused inline slots.
    const UNUSED: ColorTargetDecl = ColorTargetDecl {
        slot: 0,
        texture: GraphTexture { id: 0, version: 0 },
        load: LoadOp::Load,
        store: StoreOp::Store,
    };

    fn new(decls: &[ColorTargetDecl]) -> Self {
        let mut targets = Self::default();
        if decls.len() <= COLOR_TARGETS_INLINE {
            targets.inline[..decls.len()].copy_from_slice(decls);
            targets.len = decls.len();
        } else {
            targets.listed = decls.to_vec();
        }
        targets
    }

    fn as_slice(&self) -> &[ColorTargetDecl] {
        if self.listed.is_empty() {
            &self.inline[..self.len]
        } else {
            &self.listed
        }
    }

    fn as_mut_slice(&mut self) -> &mut [ColorTargetDecl] {
        if self.listed.is_empty() {
            &mut self.inline[..self.len]
        } else {
            &mut self.listed
        }
    }
}

impl Default for ColorTargets {
    fn default() -> Self {
        Self {
            inline: [Self::UNUSED; COLOR_TARGETS_INLINE],
            len: 0,
            listed: Vec::new(),
        }
    }
}

/// A declared depth target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthTargetDecl {
    pub texture: GraphTexture,
    pub load: LoadOp<f32>,
    pub store: StoreOp,
    pub read_only: bool,
}

/// What a pass's executor runs with.
pub type PassExecutor = Box<dyn FnOnce(&mut PassContext<'_>) + Send>;

type PassSetup = Box<dyn FnOnce(&mut PassBuilder<'_>) -> PassExecutor + Send>;

struct PassDecl {
    name: String,
    point: InsertionPoint,
    kind: PassKind,
    view: Option<usize>,
    order: u32,
    setup: Option<PassSetup>,
}

#[derive(Default)]
struct PassInfo {
    accesses: Vec<Access>,
    color: Vec<ColorTargetDecl>,
    depth: Option<DepthTargetDecl>,
    side_effect: bool,
    cost_us: f32,
    executor: Option<PassExecutor>,
}

/// Builds one frame's graph.
pub struct RenderGraph {
    resources: Vec<Resource>,
    /// Resource ids by name: the graph's own scope first, then one per view, so a lookup by
    /// `&str` allocates nothing.
    names: Vec<HashMap<String, u32>>,
    passes: Vec<PassDecl>,
    views: Vec<ViewId>,
    current_view: Option<usize>,
    errors: Vec<String>,
    /// Name strings to reuse: a graph made by [`Self::reusing`] starts with the last frame's,
    /// so declaring the same names again allocates none (REND-53).
    strings: Vec<String>,
    /// The declaration order compile sorts, and the passes' infos, kept with the rest.
    decl_order: Vec<usize>,
    infos: Vec<PassInfo>,
    /// Draws each bin of a list of draw arguments holds, by the arguments' resource id.
    draw_counts: Vec<(u32, [u32; crate::DRAW_BINS as usize])>,
    /// Describes imported textures ([`Self::texture_desc`]).
    device: Option<Device>,
}

/// The capacity a name string starts with, so one reused for a longer name rarely grows.
const NAME_CAPACITY: usize = 64;

impl Default for RenderGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderGraph {
    pub fn new() -> Self {
        Self {
            resources: Vec::new(),
            names: Vec::new(),
            passes: Vec::new(),
            views: Vec::new(),
            current_view: None,
            errors: Vec::new(),
            strings: Vec::new(),
            decl_order: Vec::new(),
            infos: Vec::new(),
            draw_counts: Vec::new(),
            device: None,
        }
    }

    /// A graph that starts with the lists and name strings of the last graph `cache` compiled
    /// (REND-53): a frame that declares what the last one did grows no list and allocates no
    /// name. Declaring through it is the same as through [`Self::new`].
    pub fn reusing(cache: &mut GraphCache) -> Self {
        cache.spare.take().unwrap_or_default()
    }

    /// Lets [`Self::texture_desc`] describe textures imported from `device`. The renderer does it
    /// for every frame's graph.
    pub fn describe_imports(&mut self, device: &Device) {
        self.device = Some(device.clone());
    }

    /// Empties the graph for [`Self::reusing`], keeping its lists' capacity and its strings.
    fn into_spare(mut self) -> Self {
        let mut strings = std::mem::take(&mut self.strings);
        strings.extend(self.resources.drain(..).map(|r| r.name));
        for names in &mut self.names {
            strings.extend(names.drain().map(|(name, _)| name));
        }
        strings.extend(self.passes.drain(..).map(|p| p.name));
        for string in &mut strings {
            string.clear();
        }
        self.strings = strings;
        self.views.clear();
        self.current_view = None;
        self.errors.clear();
        self.decl_order.clear();
        self.draw_counts.clear();
        self.device = None;
        self
    }

    /// An empty string from the spares, or a new one.
    fn string(&mut self) -> String {
        self.strings
            .pop()
            .unwrap_or_else(|| String::with_capacity(NAME_CAPACITY))
    }

    /// Starts declaring for a view: names created or looked up until [`Self::end_view`] are
    /// scoped to it, so every view gets its own `gbuffer.albedo`.
    pub fn begin_view(&mut self, view: ViewId) -> usize {
        let index = self.views.len();
        self.views.push(view);
        self.current_view = Some(index);
        index
    }

    pub fn end_view(&mut self) {
        self.current_view = None;
    }

    /// The view being declared, if any.
    pub fn current_view(&self) -> Option<ViewId> {
        self.current_view.map(|i| self.views[i])
    }

    fn scoped_name(&mut self, view: Option<usize>, name: &str) -> String {
        use std::fmt::Write as _;
        let mut out = self.string();
        match view {
            Some(index) => {
                let _ = write!(out, "view{}/{name}", self.views[index].0);
            }
            None => out.push_str(name),
        }
        out
    }

    fn add_resource(&mut self, name: &str, kind: ResourceKind, origin: Origin) -> u32 {
        let view = self.current_view;
        if let Some(existing) = self.scope(view).and_then(|names| names.get(name)) {
            let existing = *existing;
            let same = self.resources[existing as usize].kind == kind
                && matches!(
                    (self.resources[existing as usize].origin, origin),
                    (Origin::Transient, Origin::Transient)
                );
            if !same {
                let scoped = self.scoped_name(view, name);
                self.errors.push(format!(
                    "{scoped} is declared twice with different descriptions"
                ));
                self.strings.push(scoped);
            }
            return existing;
        }
        let id = self.resources.len() as u32;
        let scoped = self.scoped_name(view, name);
        self.resources.push(Resource {
            name: scoped,
            view,
            kind,
            origin,
            version: 0,
            export: None,
        });
        let scope = view.map_or(0, |v| v + 1);
        if self.names.len() <= scope {
            self.names.resize_with(scope + 1, HashMap::new);
        }
        let mut key = self.string();
        key.push_str(name);
        self.names[scope].insert(key, id);
        id
    }

    /// The names declared in `view`'s scope, or the graph's own for `None`.
    fn scope(&self, view: Option<usize>) -> Option<&HashMap<String, u32>> {
        self.names.get(view.map_or(0, |v| v + 1))
    }

    /// A transient texture, live only while passes use it. Creating the same name twice with the
    /// same description returns the first one.
    pub fn create_texture(&mut self, name: &str, desc: GraphTextureDesc) -> GraphTexture {
        let id = self.add_resource(name, ResourceKind::Texture(desc), Origin::Transient);
        GraphTexture {
            id,
            version: self.resources[id as usize].version,
        }
    }

    pub fn create_buffer(&mut self, name: &str, desc: GraphBufferDesc) -> GraphBuffer {
        let id = self.add_resource(name, ResourceKind::Buffer(desc), Origin::Transient);
        GraphBuffer {
            id,
            version: self.resources[id as usize].version,
        }
    }

    /// A texture that lives outside the graph (a swapchain image, a view's output) in `state`.
    /// The final write to it is never culled.
    pub fn import_texture(
        &mut self,
        name: &str,
        texture: Texture,
        state: TextureState,
    ) -> GraphTexture {
        let id = self.add_resource(
            name,
            ResourceKind::ImportedTexture,
            Origin::ImportedTexture {
                texture: Some(texture),
                state,
            },
        );
        GraphTexture { id, version: 0 }
    }

    /// Gives `texture` another name in the current view, so a reader need not know which of
    /// several textures a feature made. A name the view already has moves to `texture`.
    pub fn alias_texture(&mut self, name: &str, texture: GraphTexture) {
        let scope = self.current_view.map_or(0, |v| v + 1);
        if self.names.len() <= scope {
            self.names.resize_with(scope + 1, HashMap::new);
        }
        if let Some(id) = self.names[scope].get_mut(name) {
            *id = texture.id;
            return;
        }
        let mut key = self.string();
        key.push_str(name);
        self.names[scope].insert(key, texture.id);
    }

    #[cfg(test)]
    pub(crate) fn import_placeholder(&mut self, name: &str) -> GraphTexture {
        let id = self.add_resource(
            name,
            ResourceKind::ImportedTexture,
            Origin::ImportedTexture {
                texture: None,
                state: TextureState::Undefined,
            },
        );
        GraphTexture { id, version: 0 }
    }

    /// A buffer that lives outside the graph (the GPU scene, readback targets).
    pub fn import_buffer(
        &mut self,
        name: &str,
        buffer: Buffer,
        access: AccessScope,
    ) -> GraphBuffer {
        let id = self.add_resource(
            name,
            ResourceKind::ImportedBuffer,
            Origin::ImportedBuffer { buffer, access },
        );
        GraphBuffer { id, version: 0 }
    }

    /// Says how many draws each bin of the draw arguments `args` holds, for lists made on the CPU
    /// (REND-61). Without the count feature a pass must otherwise ask for every draw the list has
    /// room for, and a browser pays for each one, empty or not.
    pub fn set_draw_counts(&mut self, args: GraphBuffer, counts: [u32; crate::DRAW_BINS as usize]) {
        self.draw_counts.retain(|(id, _)| *id != args.id);
        self.draw_counts.push((args.id, counts));
    }

    /// The draws in each bin of `args`, when its maker said ([`Self::set_draw_counts`]).
    pub fn draw_counts(&self, args: GraphBuffer) -> Option<[u32; crate::DRAW_BINS as usize]> {
        self.draw_counts
            .iter()
            .find(|(id, _)| *id == args.id)
            .map(|(_, counts)| *counts)
    }

    /// A per-view texture pair that persists across frames (TAA, GI, HZB). Read `previous`,
    /// write `current`; next frame they swap.
    pub fn history_texture(
        &mut self,
        view: ViewId,
        name: &str,
        desc: GraphTextureDesc,
    ) -> HistoryTexture {
        let mut half = self.string();
        half.push_str(name);
        half.push_str(".previous");
        let previous = self.add_resource(
            &half,
            ResourceKind::Texture(desc),
            Origin::History {
                view,
                previous: true,
            },
        );
        half.clear();
        half.push_str(name);
        half.push_str(".current");
        let current = self.add_resource(
            &half,
            ResourceKind::Texture(desc),
            Origin::History {
                view,
                previous: false,
            },
        );
        half.clear();
        self.strings.push(half);
        HistoryTexture {
            previous: GraphTexture {
                id: previous,
                version: self.resources[previous as usize].version,
            },
            current: GraphTexture {
                id: current,
                version: self.resources[current as usize].version,
            },
        }
    }

    /// Keeps a texture past the graph in `final_state`; its last write is never culled. Get the
    /// physical texture from [`ExecutedGraph::exported`] after execution.
    pub fn export_texture(&mut self, texture: GraphTexture, final_state: TextureState) {
        if let Some(resource) = self.resources.get_mut(texture.id as usize) {
            resource.export = Some(final_state);
        }
    }

    /// The newest declared version of `name` (the current view's scope first, then global).
    pub fn texture(&self, name: &str) -> Option<GraphTexture> {
        let id = self.lookup(name)?;
        let resource = &self.resources[id as usize];
        resource.is_texture().then_some(GraphTexture {
            id,
            version: resource.version,
        })
    }

    pub fn buffer(&self, name: &str) -> Option<GraphBuffer> {
        let id = self.lookup(name)?;
        let resource = &self.resources[id as usize];
        (!resource.is_texture()).then_some(GraphBuffer {
            id,
            version: resource.version,
        })
    }

    fn lookup(&self, name: &str) -> Option<u32> {
        self.scope(self.current_view)
            .and_then(|names| names.get(name))
            .or_else(|| self.scope(None).and_then(|names| names.get(name)))
            .copied()
    }

    /// The description of a texture. For an imported one, such as [`crate::OUTPUT`] in a window,
    /// it is that of the texture it was imported from; `None` when the renderer did not make the
    /// graph ([`Self::describe_imports`]) or the texture is gone.
    pub fn texture_desc(&self, texture: GraphTexture) -> Option<GraphTextureDesc> {
        let resource = self.resources.get(texture.id as usize)?;
        match (resource.kind, resource.origin) {
            (ResourceKind::Texture(desc), _) => Some(desc),
            (_, Origin::ImportedTexture { texture, .. }) => {
                let desc = self.device.as_ref()?.texture_desc(texture?)?;
                let [width, height, _] = desc.extent;
                Some(GraphTextureDesc {
                    mips: desc.mip_levels,
                    layers: desc.array_layers,
                    ..GraphTextureDesc::new(width, height, desc.format)
                })
            }
            _ => None,
        }
    }

    /// The description of a transient buffer; `None` for an imported one.
    pub fn buffer_desc(&self, buffer: GraphBuffer) -> Option<GraphBufferDesc> {
        match self.resources.get(buffer.id as usize)?.kind {
            ResourceKind::Buffer(desc) => Some(desc),
            _ => None,
        }
    }

    /// Declares a pass. `setup` runs at compile time, in insertion-point order, and returns the
    /// closure that records the pass. Inside a view the name gets the view prefix
    /// (`view0/renderer.gbuffer`), like resources.
    pub fn add_pass<F>(&mut self, name: &str, point: InsertionPoint, kind: PassKind, setup: F)
    where
        F: FnOnce(&mut PassBuilder<'_>) -> PassExecutor + Send + 'static,
    {
        let order = self.passes.len() as u32;
        let name = self.scoped_name(self.current_view, name);
        self.passes.push(PassDecl {
            name,
            point,
            kind,
            view: self.current_view,
            order,
            setup: Some(Box::new(setup)),
        });
    }

    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }

    /// Runs every setup, orders, culls, aliases and places barriers. Pure CPU work.
    pub fn compile(self, options: &CompileOptions) -> Result<CompiledGraph, RenderError> {
        self.compile_with(options, None)
    }

    /// As [`Self::compile`], reusing `cache`'s schedule when this graph's topology is the one
    /// it holds (REND-11). The setups run either way: they make this frame's executors.
    pub fn compile_cached(
        self,
        options: &CompileOptions,
        cache: &mut GraphCache,
    ) -> Result<CompiledGraph, RenderError> {
        self.compile_with(options, Some(cache))
    }

    fn compile_with(
        mut self,
        options: &CompileOptions,
        mut cache: Option<&mut GraphCache>,
    ) -> Result<CompiledGraph, RenderError> {
        let mut decl_order = std::mem::take(&mut self.decl_order);
        let mut infos = std::mem::take(&mut self.infos);
        let (schedule, hit) =
            self.compile_parts(options, cache.as_deref_mut(), &mut decl_order, &mut infos)?;
        // Last frame's lists, given back through `GraphCache::recycle` (REND-56).
        let mut lists = cache
            .as_deref_mut()
            .and_then(|cache| cache.lists.take())
            .unwrap_or_default();
        lists.origins.clear();
        lists
            .origins
            .extend(self.resources.iter().map(|r| r.origin));
        let compiled = CompiledGraph::assemble(schedule, lists, &mut infos, hit);
        if let Some(cache) = cache {
            // What is left of this frame's graph starts the next one (REND-53).
            for info in &mut infos {
                info.executor = None;
            }
            (self.decl_order, self.infos) = (decl_order, infos);
            cache.spare = Some(self.into_spare());
        }
        Ok(compiled)
    }

    /// Runs the setups into `infos`, in `decl_order`, and works out or reuses the schedule.
    /// True when the schedule came from `cache`.
    fn compile_parts(
        &mut self,
        options: &CompileOptions,
        cache: Option<&mut GraphCache>,
        decl_order: &mut Vec<usize>,
        infos: &mut Vec<PassInfo>,
    ) -> Result<(Arc<Schedule>, bool), RenderError> {
        decl_order.clear();
        decl_order.extend(0..self.passes.len());
        // The index breaks ties, so the order is total and an unstable sort gives the stable
        // one's result without its buffer.
        decl_order.sort_unstable_by_key(|&i| {
            let pass = &self.passes[i];
            (pass.point, pass.view.map_or(0, |v| v + 1), pass.order, i)
        });
        // Last frame's infos, emptied, keep their access lists' capacity.
        infos.truncate(self.passes.len());
        for info in infos.iter_mut() {
            let (mut accesses, mut color) = (
                std::mem::take(&mut info.accesses),
                std::mem::take(&mut info.color),
            );
            accesses.clear();
            color.clear();
            *info = PassInfo {
                accesses,
                color,
                ..PassInfo::default()
            };
        }
        infos.resize_with(self.passes.len(), PassInfo::default);
        for &index in decl_order.iter() {
            let Some(setup) = self.passes[index].setup.take() else {
                continue;
            };
            let view = self.passes[index].view;
            let previous_view = self.current_view;
            self.current_view = view;
            // The name is lent to the builder for the setup and put back after.
            let pass_name = std::mem::take(&mut self.passes[index].name);
            let info = &mut infos[index];
            let executor = {
                let mut builder = PassBuilder {
                    graph: self,
                    info,
                    pass_name: &pass_name,
                };
                setup(&mut builder)
            };
            self.passes[index].name = pass_name;
            infos[index].executor = Some(executor);
            self.current_view = previous_view;
        }

        let errors = std::mem::take(&mut self.errors);
        if options.validate && !errors.is_empty() {
            return Err(RenderError::GraphInvalid(errors.join("; ")));
        }
        // A graph with declaration errors is never cached.
        let cache = cache.filter(|_| errors.is_empty());
        let Some(cache) = cache else {
            let schedule = Arc::new(self.schedule(decl_order, infos, options)?);
            return Ok((schedule, false));
        };
        cache.key.clear();
        self.write_key(infos, options, &mut cache.key);
        if let Some((key, schedule)) = &cache.kept
            && *key == cache.key
        {
            cache.stats.hits += 1;
            return Ok((Arc::clone(schedule), true));
        }
        let schedule = Arc::new(self.schedule(decl_order, infos, options)?);
        cache.stats.misses += 1;
        let mut key = std::mem::take(&mut cache.key);
        if let Some((old, _)) = cache.kept.take() {
            cache.key = old;
        }
        key.shrink_to_fit();
        cache.kept = Some((key, Arc::clone(&schedule)));
        Ok((schedule, false))
    }

    /// Everything [`Self::schedule`] reads, as exact bytes: two graphs with the same key compile
    /// to the same schedule. Imported handles are left out; they are each frame's.
    fn write_key(&self, infos: &[PassInfo], options: &CompileOptions, key: &mut Vec<u8>) {
        let mut w = KeyWriter(key);
        (
            options.alias_transients,
            options.validate,
            options.transient_budget_bytes,
        )
            .hash(&mut w);
        self.views.hash(&mut w);
        self.resources.len().hash(&mut w);
        for r in &self.resources {
            (&r.name, r.view, r.kind, r.version, r.export).hash(&mut w);
            match r.origin {
                Origin::Transient => 0u8.hash(&mut w),
                Origin::ImportedTexture { texture, state } => {
                    (1u8, texture.is_some(), state).hash(&mut w)
                }
                Origin::ImportedBuffer { access, .. } => (2u8, access).hash(&mut w),
                Origin::History { view, previous } => (3u8, view, previous).hash(&mut w),
            }
        }
        self.passes.len().hash(&mut w);
        for (decl, info) in self.passes.iter().zip(infos) {
            (&decl.name, decl.point, decl.kind, decl.view, decl.order).hash(&mut w);
            (info.side_effect, info.cost_us.to_bits(), &info.accesses).hash(&mut w);
            info.color.len().hash(&mut w);
            for c in &info.color {
                (c.slot, c.texture).hash(&mut w);
            }
            info.depth.map(|d| (d.texture, d.read_only)).hash(&mut w);
        }
    }

    /// Order, culling, lifetimes, aliasing and barriers from the declarations.
    fn schedule(
        &self,
        decl_order: &[usize],
        infos: &[PassInfo],
        options: &CompileOptions,
    ) -> Result<Schedule, RenderError> {
        // Dependency edges: read-after-write, write-after-read, write-after-write.
        let mut producer: HashMap<(u32, u32), usize> = HashMap::new();
        let mut readers: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        let mut edges: HashSet<(usize, usize)> = HashSet::new();
        for &pass in decl_order {
            for access in &infos[pass].accesses {
                let key = (access.resource, access.version);
                if access.usage.is_write() {
                    let before = (access.resource, access.version.saturating_sub(1));
                    if let Some(&p) = producer.get(&before)
                        && p != pass
                    {
                        edges.insert((p, pass));
                    }
                    for &r in readers.get(&before).into_iter().flatten() {
                        if r != pass {
                            edges.insert((r, pass));
                        }
                    }
                    producer.insert(key, pass);
                } else {
                    if let Some(&p) = producer.get(&key)
                        && p != pass
                    {
                        edges.insert((p, pass));
                    }
                    readers.entry(key).or_default().push(pass);
                }
            }
        }

        // Topological order, ties broken by insertion point and declaration.
        let rank: HashMap<usize, usize> = decl_order
            .iter()
            .enumerate()
            .map(|(r, &p)| (p, r))
            .collect();
        let mut indegree = vec![0usize; self.passes.len()];
        let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); self.passes.len()];
        for &(a, b) in &edges {
            indegree[b] += 1;
            outgoing[a].push(b);
        }
        let mut ready: BinaryHeap<std::cmp::Reverse<(usize, usize)>> = BinaryHeap::new();
        for &pass in decl_order {
            if indegree[pass] == 0 {
                ready.push(std::cmp::Reverse((rank[&pass], pass)));
            }
        }
        let mut order = Vec::with_capacity(self.passes.len());
        while let Some(std::cmp::Reverse((_, pass))) = ready.pop() {
            order.push(pass);
            for &next in &outgoing[pass] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    ready.push(std::cmp::Reverse((rank[&next], next)));
                }
            }
        }
        if order.len() != self.passes.len() {
            return Err(RenderError::GraphInvalid(
                "the pass graph has a cycle".into(),
            ));
        }

        // Culling: walk back from passes with side effects and final writes to external
        // resources, keeping every pass whose output a kept pass reads.
        let mut needed_versions: HashSet<(u32, u32)> = HashSet::new();
        let mut keep = vec![false; self.passes.len()];
        for &pass in order.iter().rev() {
            let info = &infos[pass];
            let root = info.side_effect
                || info.accesses.iter().any(|a| {
                    a.usage.is_write() && {
                        let resource = &self.resources[a.resource as usize];
                        resource.is_external() && a.version == resource.version
                    }
                });
            let feeds = info
                .accesses
                .iter()
                .any(|a| a.usage.is_write() && needed_versions.contains(&(a.resource, a.version)));
            if root || feeds {
                keep[pass] = true;
                for access in &info.accesses {
                    if !access.usage.is_write() {
                        needed_versions.insert((access.resource, access.version));
                    }
                }
            }
        }
        let executed: Vec<usize> = order.iter().copied().filter(|&p| keep[p]).collect();

        // Lifetimes and usage of every resource the kept passes touch.
        let mut lifetimes: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
        let mut texture_usage: HashMap<u32, TextureUsage> = HashMap::new();
        let mut buffer_usage: HashMap<u32, BufferUsage> = HashMap::new();
        for (position, &pass) in executed.iter().enumerate() {
            for access in &infos[pass].accesses {
                let entry = lifetimes
                    .entry(access.resource)
                    .or_insert((position, position));
                entry.1 = position;
                if self.resources[access.resource as usize].is_texture() {
                    *texture_usage.entry(access.resource).or_default() |=
                        access.usage.texture_usage() | TextureUsage::COPY_SRC;
                } else {
                    *buffer_usage.entry(access.resource).or_default() |=
                        access.usage.buffer_usage() | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
                }
            }
        }

        // Aliasing: largest first, into the first compatible slot with no overlapping member.
        let mut transients: Vec<u32> = lifetimes
            .keys()
            .copied()
            .filter(|&r| {
                let resource = &self.resources[r as usize];
                matches!(resource.origin, Origin::Transient)
                    && matches!(resource.kind, ResourceKind::Texture(_))
                    && resource.export.is_none()
            })
            .collect();
        let desc_of = |r: u32| match self.resources[r as usize].kind {
            ResourceKind::Texture(desc) => desc.physical(),
            _ => GraphTextureDesc::new(1, 1, Format::Rgba8Unorm),
        };
        transients.sort_by_key(|&r| (std::cmp::Reverse(desc_of(r).bytes()), r));
        let mut slots: Vec<PhysicalSlot> = Vec::new();
        let mut slot_of: HashMap<u32, usize> = HashMap::new();
        for &r in &transients {
            let desc = desc_of(r);
            let (first, last) = lifetimes[&r];
            let fits = |slot: &PhysicalSlot| {
                options.alias_transients
                    && slot.desc == desc
                    && slot
                        .members
                        .iter()
                        .all(|m| lifetimes[m].1 < first || lifetimes[m].0 > last)
            };
            let index = match slots.iter().position(fits) {
                Some(index) => index,
                None => {
                    slots.push(PhysicalSlot {
                        desc,
                        usage: TextureUsage::empty(),
                        members: Vec::new(),
                    });
                    slots.len() - 1
                }
            };
            slots[index].members.push(r);
            slots[index].usage |= texture_usage.get(&r).copied().unwrap_or_default();
            slot_of.insert(r, index);
        }
        for slot in &mut slots {
            slot.members.sort_by_key(|m| lifetimes[m].0);
        }
        let transient_bytes: u64 = transients.iter().map(|&r| desc_of(r).bytes()).sum();
        let allocated_bytes: u64 = slots.iter().map(|s| s.desc.bytes()).sum();
        if allocated_bytes > options.transient_budget_bytes {
            return Err(RenderError::TransientBudget {
                need: allocated_bytes,
                have: options.transient_budget_bytes,
            });
        }

        // Barriers, simulated in execution order.
        let mut barriers: Vec<Vec<GraphBarrier>> = vec![Vec::new(); executed.len()];
        let mut texture_state: HashMap<u32, (TextureState, Option<usize>, bool)> = HashMap::new();
        let mut buffer_state: HashMap<u32, (AccessScope, AccessScope, Option<usize>)> =
            HashMap::new();
        let mut hazards = Vec::new();
        for (position, &pass) in executed.iter().enumerate() {
            let mut per_resource: BTreeMap<u32, Vec<Usage>> = BTreeMap::new();
            for access in &infos[pass].accesses {
                per_resource
                    .entry(access.resource)
                    .or_default()
                    .push(access.usage);
            }
            for (resource_id, usages) in per_resource {
                let resource = &self.resources[resource_id as usize];
                if resource.is_texture() {
                    let writes: Vec<Usage> =
                        usages.iter().copied().filter(|u| u.is_write()).collect();
                    let reads: Vec<Usage> =
                        usages.iter().copied().filter(|u| !u.is_write()).collect();
                    let required = match (writes.first(), reads.first()) {
                        (Some(write), _) => {
                            let write_state = write.texture_state();
                            // Sampling or copying from a texture the same pass writes is a feedback
                            // loop. A load of an attachment, or a storage read-modify-write, is not.
                            let sampled_and_written = reads.iter().any(|r| {
                                matches!(
                                    r,
                                    Usage::TexRead(TextureRead::Sampled | TextureRead::Copy)
                                )
                            });
                            if sampled_and_written {
                                hazards.push(format!(
                                    "pass {} reads and writes {} in one pass",
                                    self.passes[pass].name, resource.name
                                ));
                            }
                            write_state
                        }
                        (None, Some(read)) => read.texture_state(),
                        (None, None) => None,
                    };
                    let Some(required) = required else { continue };
                    let initial = match resource.origin {
                        Origin::ImportedTexture { state, .. } => state,
                        Origin::History { previous: true, .. } => TextureState::ShaderRead,
                        _ => TextureState::Undefined,
                    };
                    let (current, last_position, last_wrote) = texture_state
                        .get(&resource_id)
                        .copied()
                        .unwrap_or((initial, None, false));
                    if let Some(&slot) = slot_of.get(&resource_id)
                        && last_position.is_none()
                    {
                        let members = &slots[slot].members;
                        let at = members.iter().position(|m| *m == resource_id).unwrap_or(0);
                        if at > 0 {
                            barriers[position].push(GraphBarrier::Aliasing {
                                before: Some(members[at - 1]),
                                after: resource_id,
                            });
                        }
                    }
                    let writes_now = !writes.is_empty();
                    let storage_rw = current == TextureState::StorageWrite
                        && required == TextureState::StorageWrite
                        && last_wrote;
                    if current != required || storage_rw {
                        let split_from = last_position
                            .filter(|&p| position > p + 1 && current != TextureState::Undefined);
                        match split_from {
                            Some(p) => {
                                barriers[p + 1].push(GraphBarrier::Texture {
                                    resource: resource_id,
                                    before: current,
                                    after: required,
                                    split: SplitPhase::Begin,
                                });
                                barriers[position].push(GraphBarrier::Texture {
                                    resource: resource_id,
                                    before: current,
                                    after: required,
                                    split: SplitPhase::End,
                                });
                            }
                            None => barriers[position].push(GraphBarrier::Texture {
                                resource: resource_id,
                                before: current,
                                after: required,
                                split: SplitPhase::Full,
                            }),
                        }
                    }
                    texture_state.insert(resource_id, (required, Some(position), writes_now));
                } else {
                    let scope = usages
                        .iter()
                        .fold(AccessScope::NONE, |acc, u| acc.union(u.buffer_scope()));
                    let initial = match resource.origin {
                        Origin::ImportedBuffer { access, .. } => access,
                        _ => AccessScope::NONE,
                    };
                    let (last_write, visible, last_position) = buffer_state
                        .get(&resource_id)
                        .copied()
                        .unwrap_or((initial, initial, None));
                    let writes_now = scope.writes();
                    let needs = if writes_now {
                        last_position.is_some() || !initial.is_empty()
                    } else {
                        !visible.contains(scope) && (last_position.is_some() || initial.writes())
                    };
                    if needs {
                        barriers[position].push(GraphBarrier::Buffer {
                            resource: resource_id,
                            before: if writes_now { visible } else { last_write },
                            after: scope,
                        });
                    }
                    let entry = if writes_now {
                        (scope, scope, Some(position))
                    } else {
                        (last_write, visible.union(scope), Some(position))
                    };
                    buffer_state.insert(resource_id, entry);
                }
            }
        }
        if options.validate && !hazards.is_empty() {
            return Err(RenderError::GraphInvalid(hazards.join("; ")));
        }
        let mut final_barriers = Vec::new();
        for (id, resource) in self.resources.iter().enumerate() {
            if let Some(state) = resource.export
                && let Some((current, _, _)) = texture_state.get(&(id as u32))
                && *current != state
            {
                final_barriers.push(GraphBarrier::Texture {
                    resource: id as u32,
                    before: *current,
                    after: state,
                    split: SplitPhase::Full,
                });
            }
        }

        let passes = decl_order
            .iter()
            .map(|&i| {
                let decl = &self.passes[i];
                CompiledPass {
                    name: decl.name.clone(),
                    point: decl.point,
                    kind: decl.kind,
                    view: decl.view.map(|v| self.views[v]),
                    culled: !keep[i],
                    cost_us: infos[i].cost_us,
                    reads: infos[i]
                        .accesses
                        .iter()
                        .filter(|a| !a.usage.is_write())
                        .map(|a| (a.resource, a.version))
                        .collect(),
                    writes: infos[i]
                        .accesses
                        .iter()
                        .filter(|a| a.usage.is_write())
                        .map(|a| (a.resource, a.version))
                        .collect(),
                    index: i,
                }
            })
            .collect();
        let resources = self
            .resources
            .iter()
            .enumerate()
            .map(|(id, r)| CompiledResource {
                name: r.name.clone(),
                view: r.view.map(|v| self.views[v]),
                desc: match r.kind {
                    ResourceKind::Texture(desc) => Some(desc),
                    _ => None,
                },
                buffer_size: match r.kind {
                    ResourceKind::Buffer(desc) => Some(desc.size),
                    _ => None,
                },
                origin: r.origin,
                lifetime: lifetimes.get(&(id as u32)).copied(),
                slot: slot_of.get(&(id as u32)).copied(),
                texture_usage: texture_usage.get(&(id as u32)).copied().unwrap_or_default(),
                buffer_usage: buffer_usage.get(&(id as u32)).copied().unwrap_or_default(),
                export: r.export,
                is_texture: r.is_texture(),
            })
            .collect();
        let mut sorted_edges: Vec<(usize, usize)> = edges.into_iter().collect();
        sorted_edges.sort_unstable();
        Ok(Schedule {
            passes,
            executed,
            names: self.passes.iter().map(|p| p.name.clone()).collect(),
            pass_views: self.passes.iter().map(|p| p.view).collect(),
            views: self.views.clone(),
            resources,
            slots,
            barriers,
            final_barriers,
            edges: sorted_edges,
            report: Arc::new(AliasReport {
                transient_bytes,
                allocated_bytes,
                slots: Vec::new(),
            }),
            json: OnceLock::new(),
        }
        .with_report())
    }
}

/// Declares one pass's accesses. Given to the setup closure of [`RenderGraph::add_pass`].
pub struct PassBuilder<'g> {
    graph: &'g mut RenderGraph,
    info: &'g mut PassInfo,
    pass_name: &'g str,
}

impl PassBuilder<'_> {
    fn check(&mut self, id: u32, version: u32, texture: bool, write: bool) -> bool {
        let Some(resource) = self.graph.resources.get(id as usize) else {
            self.graph
                .errors
                .push(format!("pass {} uses an unknown resource", self.pass_name));
            return false;
        };
        if resource.is_texture() != texture {
            self.graph.errors.push(format!(
                "pass {} uses {} as the wrong kind of resource",
                self.pass_name, resource.name
            ));
            return false;
        }
        if version != resource.version {
            let what = if write { "writes" } else { "reads" };
            self.graph.errors.push(format!(
                "pass {} {what} {} v{version}, but v{} is newer (stale handle)",
                self.pass_name, resource.name, resource.version
            ));
        }
        if matches!(resource.origin, Origin::History { previous: true, .. }) && write {
            self.graph.errors.push(format!(
                "pass {} writes {}, which holds last frame",
                self.pass_name, resource.name
            ));
        }
        true
    }

    fn write(&mut self, id: u32, usage: Usage) -> u32 {
        let resource = &mut self.graph.resources[id as usize];
        resource.version += 1;
        let version = resource.version;
        self.info.accesses.push(Access {
            resource: id,
            version,
            usage,
        });
        version
    }

    pub fn read_texture(&mut self, texture: GraphTexture, usage: TextureRead) -> GraphTexture {
        if self.check(texture.id, texture.version, true, false) {
            self.info.accesses.push(Access {
                resource: texture.id,
                version: texture.version,
                usage: Usage::TexRead(usage),
            });
        }
        texture
    }

    /// Returns the new version this pass produces.
    pub fn write_texture(&mut self, texture: GraphTexture, usage: TextureWrite) -> GraphTexture {
        if !self.check(texture.id, texture.version, true, true) {
            return texture;
        }
        GraphTexture {
            id: texture.id,
            version: self.write(texture.id, Usage::TexWrite(usage)),
        }
    }

    pub fn read_buffer(&mut self, buffer: GraphBuffer, usage: BufferRead) -> GraphBuffer {
        if self.check(buffer.id, buffer.version, false, false) {
            self.info.accesses.push(Access {
                resource: buffer.id,
                version: buffer.version,
                usage: Usage::BufRead(usage),
            });
        }
        buffer
    }

    pub fn write_buffer(&mut self, buffer: GraphBuffer, usage: BufferWrite) -> GraphBuffer {
        if !self.check(buffer.id, buffer.version, false, true) {
            return buffer;
        }
        GraphBuffer {
            id: buffer.id,
            version: self.write(buffer.id, Usage::BufWrite(usage)),
        }
    }

    /// A colour attachment. `LoadOp::Load` also reads the previous version.
    pub fn color_target(
        &mut self,
        slot: u8,
        texture: GraphTexture,
        load: LoadOp<[f64; 4]>,
        store: StoreOp,
    ) -> GraphTexture {
        if load == LoadOp::Load && self.check(texture.id, texture.version, true, false) {
            self.info.accesses.push(Access {
                resource: texture.id,
                version: texture.version,
                usage: Usage::TargetLoad,
            });
        }
        let written = self.write_texture(texture, TextureWrite::ColorTarget);
        self.info.color.push(ColorTargetDecl {
            slot,
            texture: written,
            load,
            store,
        });
        written
    }

    /// The depth attachment. `LoadOp::Load` also reads the previous version.
    pub fn depth_target(
        &mut self,
        texture: GraphTexture,
        load: LoadOp<f32>,
        store: StoreOp,
    ) -> GraphTexture {
        if load == LoadOp::Load && self.check(texture.id, texture.version, true, false) {
            self.info.accesses.push(Access {
                resource: texture.id,
                version: texture.version,
                usage: Usage::TexRead(TextureRead::DepthTest),
            });
        }
        let written = self.write_texture(texture, TextureWrite::DepthTarget);
        self.info.depth = Some(DepthTargetDecl {
            texture: written,
            load,
            store,
            read_only: false,
        });
        written
    }

    /// A depth attachment that is tested but not written.
    pub fn depth_test(&mut self, texture: GraphTexture) -> GraphTexture {
        let read = self.read_texture(texture, TextureRead::DepthTest);
        self.info.depth = Some(DepthTargetDecl {
            texture: read,
            load: LoadOp::Load,
            store: StoreOp::Store,
            read_only: true,
        });
        read
    }

    /// Estimated GPU time, for the budget and async scheduling.
    pub fn cost_hint(&mut self, gpu_us: f32) {
        self.info.cost_us = gpu_us;
    }

    /// Keeps the pass even if nothing reads its outputs (readbacks, captures, stats).
    pub fn side_effect(&mut self) {
        self.info.side_effect = true;
    }

    /// The newest version of a named texture, from the pass's view scope or the global one.
    pub fn texture(&self, name: &str) -> Option<GraphTexture> {
        self.graph.texture(name)
    }

    pub fn buffer(&self, name: &str) -> Option<GraphBuffer> {
        self.graph.buffer(name)
    }

    /// `texture` at its newest version, after the writes of the passes set up before this one:
    /// for a handle captured at build time, such as a history texture's `current`, that another
    /// pass writes first.
    pub fn latest(&self, texture: GraphTexture) -> GraphTexture {
        let version = self
            .graph
            .resources
            .get(texture.id as usize)
            .map_or(texture.version, |r| r.version);
        GraphTexture {
            id: texture.id,
            version,
        }
    }

    /// True once some earlier pass (or the importer) has given the texture contents.
    pub fn has_contents(&self, texture: GraphTexture) -> bool {
        self.graph
            .resources
            .get(texture.id as usize)
            .is_some_and(|r| {
                r.version > 0
                    || !matches!(
                        r.origin,
                        Origin::Transient
                            | Origin::History {
                                previous: false,
                                ..
                            }
                            | Origin::ImportedTexture {
                                state: TextureState::Undefined,
                                ..
                            }
                    )
            })
    }

    pub fn create_texture(&mut self, name: &str, desc: GraphTextureDesc) -> GraphTexture {
        self.graph.create_texture(name, desc)
    }

    pub fn create_buffer(&mut self, name: &str, desc: GraphBufferDesc) -> GraphBuffer {
        self.graph.create_buffer(name, desc)
    }

    /// [`RenderGraph::texture_desc`].
    pub fn texture_desc(&self, texture: GraphTexture) -> Option<GraphTextureDesc> {
        self.graph.texture_desc(texture)
    }

    pub fn buffer_desc(&self, buffer: GraphBuffer) -> Option<GraphBufferDesc> {
        self.graph.buffer_desc(buffer)
    }

    /// [`RenderGraph::draw_counts`].
    pub fn draw_counts(&self, args: GraphBuffer) -> Option<[u32; crate::DRAW_BINS as usize]> {
        self.graph.draw_counts(args)
    }

    pub fn view(&self) -> Option<ViewId> {
        self.graph.current_view()
    }
}

/// Graph-level barrier: resource ids instead of RHI handles, so it exists before execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBarrier {
    Texture {
        resource: u32,
        before: TextureState,
        after: TextureState,
        split: SplitPhase,
    },
    Buffer {
        resource: u32,
        before: AccessScope,
        after: AccessScope,
    },
    Aliasing {
        before: Option<u32>,
        after: u32,
    },
}

/// Transient textures that share one physical texture.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicalSlot {
    pub desc: GraphTextureDesc,
    pub usage: TextureUsage,
    /// Resource ids, in lifetime order.
    pub members: Vec<u32>,
}

/// What aliasing saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AliasReport {
    /// Bytes if every transient texture had its own memory.
    pub transient_bytes: u64,
    /// Bytes after aliasing.
    pub allocated_bytes: u64,
    /// Names sharing each physical texture.
    pub slots: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompiledPass {
    pub name: String,
    pub point: InsertionPoint,
    pub kind: PassKind,
    pub view: Option<ViewId>,
    pub culled: bool,
    pub cost_us: f32,
    reads: Vec<(u32, u32)>,
    writes: Vec<(u32, u32)>,
    index: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompiledResource {
    pub name: String,
    pub view: Option<ViewId>,
    pub desc: Option<GraphTextureDesc>,
    pub buffer_size: Option<u64>,
    origin: Origin,
    /// First and last position in execution order.
    pub lifetime: Option<(usize, usize)>,
    /// Physical slot for aliased transient textures.
    pub slot: Option<usize>,
    pub texture_usage: TextureUsage,
    pub buffer_usage: BufferUsage,
    pub export: Option<TextureState>,
    pub is_texture: bool,
}

impl CompiledResource {
    pub fn is_transient(&self) -> bool {
        matches!(self.origin, Origin::Transient)
    }
}

/// Options from `r.graph.*` and the transient budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompileOptions {
    pub alias_transients: bool,
    pub validate: bool,
    pub transient_budget_bytes: u64,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            alias_transients: true,
            validate: true,
            transient_budget_bytes: 1200 * 1024 * 1024,
        }
    }
}

/// What compiling works out from a graph's declarations alone: the same for every frame with
/// the same topology, so a [`GraphCache`] keeps it (REND-11).
#[derive(Clone)]
struct Schedule {
    passes: Vec<CompiledPass>,
    executed: Vec<usize>,
    names: Vec<String>,
    pass_views: Vec<Option<usize>>,
    views: Vec<ViewId>,
    resources: Vec<CompiledResource>,
    slots: Vec<PhysicalSlot>,
    barriers: Vec<Vec<GraphBarrier>>,
    final_barriers: Vec<GraphBarrier>,
    edges: Vec<(usize, usize)>,
    /// Shared, so a frame's report takes it without copying its names (REND-53).
    report: Arc<AliasReport>,
    /// [`CompiledGraph::to_json`]'s body, after the frame number, made once.
    json: OnceLock<String>,
}

impl Schedule {
    fn with_report(mut self) -> Self {
        Arc::make_mut(&mut self.report).slots = self
            .slots
            .iter()
            .map(|slot| {
                slot.members
                    .iter()
                    .map(|m| self.resources[*m as usize].name.clone())
                    .collect()
            })
            .collect();
        self
    }
}

/// Compiled schedules kept across frames, keyed by the graph's topology (REND-11). It holds
/// the last topology compiled: a graph with the same declarations reuses its schedule, and
/// any other compiles cold and takes its place.
#[derive(Default)]
pub struct GraphCache {
    kept: Option<(Vec<u8>, Arc<Schedule>)>,
    /// The last executed graph's lists, for the next compile (REND-56).
    lists: Option<GraphLists>,
    /// The last compiled graph, emptied, for [`RenderGraph::reusing`] (REND-53).
    spare: Option<RenderGraph>,
    /// This compile's key, written in place.
    key: Vec<u8>,
    stats: GraphCacheStats,
}

/// What a [`GraphCache`] has done since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphCacheStats {
    /// Compiles that reused the kept schedule.
    pub hits: u64,
    /// Compiles that worked a schedule out and kept it.
    pub misses: u64,
}

impl GraphCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stats(&self) -> GraphCacheStats {
        self.stats
    }

    /// Drops the kept schedule; the next compile is cold.
    pub fn clear(&mut self) {
        self.kept = None;
    }

    /// Takes back `executed`'s per-pass lists, so the next compile fills them in place
    /// (REND-56).
    pub fn recycle(&mut self, executed: &mut ExecutedGraph) {
        if let Some(lists) = executed.lists.0.take() {
            self.lists = Some(lists);
        }
    }
}

/// A compiled graph's per-pass lists, emptied after execution and given back to the
/// [`GraphCache`] for the next compile (REND-56).
#[derive(Default)]
struct GraphLists {
    origins: Vec<Origin>,
    executors: Vec<Option<PassExecutor>>,
    attachments: Vec<(ColorTargets, Option<DepthTargetDecl>)>,
}

/// [`GraphLists`] in an [`ExecutedGraph`]: a clone or a debug print leaves them out.
#[derive(Default)]
struct KeptLists(Option<GraphLists>);

impl Clone for KeptLists {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl std::fmt::Debug for KeptLists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeptLists")
    }
}

/// Writes what is hashed as bytes, so a key compares exactly rather than by a hash.
struct KeyWriter<'a>(&'a mut Vec<u8>);

impl std::hash::Hasher for KeyWriter<'_> {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

/// A compiled graph, ready to run: a schedule, shared with the cache on a hit, and this
/// frame's executors, attachments and resource origins (the imported handles).
pub struct CompiledGraph {
    schedule: Arc<Schedule>,
    origins: Vec<Origin>,
    executors: Vec<Option<PassExecutor>>,
    attachments: Vec<(ColorTargets, Option<DepthTargetDecl>)>,
    cache_hit: bool,
}

impl CompiledGraph {
    fn assemble(
        schedule: Arc<Schedule>,
        lists: GraphLists,
        infos: &mut [PassInfo],
        cache_hit: bool,
    ) -> Self {
        let GraphLists {
            origins,
            mut executors,
            mut attachments,
        } = lists;
        executors.clear();
        attachments.clear();
        for &pass in &schedule.executed {
            let info = &mut infos[pass];
            executors.push(info.executor.take());
            // Copied, so the info keeps its list for the next frame's builder (REND-56).
            attachments.push((ColorTargets::new(&info.color), info.depth));
        }
        Self {
            schedule,
            origins,
            executors,
            attachments,
            cache_hit,
        }
    }

    /// Whether this graph's schedule came from a [`GraphCache`].
    pub fn cache_hit(&self) -> bool {
        self.cache_hit
    }

    /// Every declared pass in declaration order (insertion point, view, registration), culled
    /// ones included.
    pub fn passes(&self) -> &[CompiledPass] {
        &self.schedule.passes
    }

    /// Names of the passes that run, in execution order.
    pub fn execution_order(&self) -> Vec<&str> {
        self.executed_names().collect()
    }

    /// [`Self::execution_order`] without the list (REND-56).
    pub fn executed_names(&self) -> impl ExactSizeIterator<Item = &str> + '_ {
        self.schedule
            .executed
            .iter()
            .map(|&i| self.schedule.names[i].as_str())
    }

    /// Names of culled passes.
    pub fn culled(&self) -> Vec<&str> {
        self.culled_names().collect()
    }

    /// [`Self::culled`] without the list (REND-56).
    pub fn culled_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.schedule
            .passes
            .iter()
            .filter(|p| p.culled)
            .map(|p| p.name.as_str())
    }

    pub fn resources(&self) -> &[CompiledResource] {
        &self.schedule.resources
    }

    pub fn resource_name(&self, id: u32) -> &str {
        self.schedule
            .resources
            .get(id as usize)
            .map_or("?", |r| r.name.as_str())
    }

    pub fn alias_report(&self) -> &AliasReport {
        &self.schedule.report
    }

    /// [`Self::alias_report`], shared with the schedule: what a frame's report holds, the same
    /// on every frame that reuses the schedule (REND-53).
    pub fn alias_report_shared(&self) -> Arc<AliasReport> {
        Arc::clone(&self.schedule.report)
    }

    pub fn physical_slots(&self) -> &[PhysicalSlot] {
        &self.schedule.slots
    }

    /// The barriers issued before the pass at `position` in execution order.
    pub fn barriers(&self, position: usize) -> &[GraphBarrier] {
        self.schedule
            .barriers
            .get(position)
            .map_or(&[], Vec::as_slice)
    }

    /// The barriers before the named pass (first match).
    pub fn barriers_for(&self, pass: &str) -> &[GraphBarrier] {
        self.schedule
            .executed
            .iter()
            .position(|&i| self.schedule.names[i] == pass)
            .map_or(&[], |p| self.barriers(p))
    }

    /// Transitions to exported states after the last pass.
    pub fn final_barriers(&self) -> &[GraphBarrier] {
        &self.schedule.final_barriers
    }

    /// Dependency edges as pass-name pairs.
    pub fn edges(&self) -> Vec<(&str, &str)> {
        self.schedule
            .edges
            .iter()
            .map(|&(a, b)| {
                (
                    self.schedule.names[a].as_str(),
                    self.schedule.names[b].as_str(),
                )
            })
            .collect()
    }

    /// Barrier count over the frame.
    pub fn barrier_count(&self) -> usize {
        self.schedule.barriers.iter().map(Vec::len).sum::<usize>()
            + self.schedule.final_barriers.len()
    }

    /// The render graph dump: passes, resources and barriers as JSON.
    pub fn to_json(&self, frame: u64) -> String {
        let mut out = String::new();
        self.write_json(frame, &mut out);
        out
    }

    /// [`Self::to_json`] into `out`, replacing what it held: a string kept from frame to frame
    /// allocates nothing once it is long enough (REND-53).
    pub fn write_json(&self, frame: u64, out: &mut String) {
        use std::fmt::Write as _;
        // The body depends on the schedule alone, so a cached schedule makes it once.
        let body = self.schedule.json.get_or_init(|| self.json_body());
        out.clear();
        let _ = write!(out, "{{\"frame\":{frame},{body}");
    }

    /// The dump after its frame number.
    fn json_body(&self) -> String {
        let q = euc_rhi::json_quote;
        let mut out = String::from("\"passes\":[");
        for (i, pass) in self.schedule.passes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let position = self.schedule.executed.iter().position(|&e| e == pass.index);
            let names = |list: &[(u32, u32)]| {
                list.iter()
                    .map(|(r, v)| q(&format!("{}@v{v}", self.resource_name(*r))))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let barriers = position
                .map(|p| {
                    self.barriers(p)
                        .iter()
                        .map(|b| q(&self.describe(b)))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            let _ = write!(
                out,
                "{{\"name\":{},\"point\":{},\"queue\":\"graphics\",\"view\":{},\"culled\":{},\"inputs\":[{}],\"outputs\":[{}],\"barriers\":[{}],\"gpu_us\":{}}}",
                q(&pass.name),
                q(pass.point.name()),
                pass.view.map_or("null".to_string(), |v| v.0.to_string()),
                pass.culled,
                names(&pass.reads),
                names(&pass.writes),
                barriers,
                pass.cost_us
            );
        }
        out.push_str("],\"resources\":[");
        for (i, resource) in self.schedule.resources.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let aliased: Vec<String> = resource
                .slot
                .map(|s| {
                    self.schedule.slots[s]
                        .members
                        .iter()
                        .filter(|m| **m as usize != i)
                        .map(|m| q(self.resource_name(*m)))
                        .collect()
                })
                .unwrap_or_default();
            let desc = resource
                .desc
                .map(|d| {
                    format!(
                        "\"{}x{} {:?} mips {}\"",
                        d.width, d.height, d.format, d.mips
                    )
                })
                .or(resource
                    .buffer_size
                    .map(|s| format!("\"buffer {s} bytes\"")))
                .unwrap_or_else(|| "\"imported\"".into());
            let _ = write!(
                out,
                "{{\"name\":{},\"desc\":{},\"first\":{},\"last\":{},\"slot\":{},\"aliased_with\":[{}]}}",
                q(&resource.name),
                desc,
                resource.lifetime.map_or("null".into(), |l| l.0.to_string()),
                resource.lifetime.map_or("null".into(), |l| l.1.to_string()),
                resource.slot.map_or("null".into(), |s| s.to_string()),
                aliased.join(",")
            );
        }
        let _ = write!(
            out,
            "],\"transient_bytes\":{},\"allocated_bytes\":{}}}",
            self.schedule.report.transient_bytes, self.schedule.report.allocated_bytes
        );
        out
    }

    /// One barrier in words, for dumps and debug views.
    pub fn describe(&self, barrier: &GraphBarrier) -> String {
        match *barrier {
            GraphBarrier::Texture {
                resource,
                before,
                after,
                split,
            } => format!(
                "{} {before:?}->{after:?}{}",
                self.resource_name(resource),
                match split {
                    SplitPhase::Full => "",
                    SplitPhase::Begin => " (begin)",
                    SplitPhase::End => " (end)",
                }
            ),
            GraphBarrier::Buffer {
                resource,
                before,
                after,
            } => format!("{} {before:?}->{after:?}", self.resource_name(resource)),
            GraphBarrier::Aliasing { before, after } => format!(
                "alias {} -> {}",
                before.map_or("none", |b| self.resource_name(b)),
                self.resource_name(after)
            ),
        }
    }

    /// Allocates physical resources from `pool` and records every pass into `encoder`.
    pub fn execute(
        self,
        device: &Device,
        encoder: &mut CommandEncoder,
        pool: &mut ResourcePool,
        frame: &FrameContext,
        timestamps: Option<&mut PassTimer>,
    ) -> Result<ExecutedGraph, RenderError> {
        // What execution reuses from frame to frame (REND-56), back in the pool on every path.
        let mut kept = std::mem::take(&mut pool.execution);
        let result = self.execute_kept(device, encoder, pool, frame, timestamps, &mut kept);
        pool.execution = kept;
        result
    }

    /// [`Self::execute`] into the lists `kept` holds from frame to frame: the resolved handle
    /// maps, each pass's barrier list, the recorded names and the exported map (REND-56).
    fn execute_kept(
        mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
        pool: &mut ResourcePool,
        frame: &FrameContext,
        mut timer: Option<&mut PassTimer>,
        kept: &mut ExecutionScratch,
    ) -> Result<ExecutedGraph, RenderError> {
        let ExecutionScratch {
            resolved,
            slots,
            barriers,
            spare,
        } = kept;
        self.resolve_into(device, pool, frame, resolved, slots)?;
        let mut executed = std::mem::take(spare);
        executed.recorded.truncate(1);
        if executed.recorded.is_empty() {
            executed.recorded.push(Vec::new());
        }
        let names = &mut executed.recorded[0];
        let mut recorded = 0;
        let schedule = Arc::clone(&self.schedule);
        let (bind_groups, scratch) = pool.recording(1);
        for (position, &pass) in schedule.executed.iter().enumerate() {
            let item = self.record_item(&schedule, position, pass, resolved, frame, barriers);
            let executor = self.executors[position].take();
            record_pass(
                encoder,
                item,
                executor,
                resolved,
                frame,
                device,
                bind_groups,
                &mut scratch[0],
                timer.as_deref_mut(),
            );
            let name = schedule.names[pass].as_str();
            match names.get_mut(recorded) {
                Some(kept) => {
                    kept.clear();
                    kept.push_str(name);
                }
                None => names.push(name.to_owned()),
            }
            recorded += 1;
        }
        names.truncate(recorded);
        barriers.clear();
        barriers.extend(
            schedule
                .final_barriers
                .iter()
                .filter_map(|b| to_rhi(b, resolved)),
        );
        encoder.barriers(barriers);
        executed.barrier_count = encoder.stats().barriers;
        self.fill_exports(pool, resolved, &mut executed);
        executed.lists = self.into_lists();
        Ok(executed)
    }

    /// [`Self::execute`] with passes recorded on `jobs` into up to `max_lists` command lists,
    /// returned in graph order for one submit. Each list is a run of consecutive passes, cut
    /// only where no split barrier is open, so the lists submitted in order are the same
    /// commands as one serial encoder; which job records which list, and when, changes
    /// nothing.
    pub fn execute_parallel(
        mut self,
        device: &Device,
        pool: &mut ResourcePool,
        frame: &FrameContext,
        jobs: &JobSystem,
        max_lists: usize,
    ) -> Result<(ExecutedGraph, Vec<CommandList>), RenderError> {
        let mut resolved = ResolvedResources::default();
        self.resolve_into(device, pool, frame, &mut resolved, &mut Vec::new())?;
        let starts = self.list_starts(max_lists);
        self.close_splits_across(&starts);
        let mut items = self.record_items(&resolved, frame);
        let finals = self.final_rhi_barriers(&resolved);
        // Split the items at the cuts, last run first so the indices stay valid.
        let mut runs: Vec<Vec<RecordItem<'_>>> = Vec::with_capacity(starts.len());
        for &start in starts.iter().rev() {
            runs.push(items.split_off(start));
        }
        runs.reverse();
        let count = runs.len();
        let mut recorded: Vec<Option<(CommandList, Vec<String>, u32)>> =
            (0..count).map(|_| None).collect();
        let frame_index = frame.frame_index;
        let (bind_groups, scratches) = pool.recording(count);
        jobs.scope(|scope| {
            for (index, ((slot, run), scratch)) in
                recorded.iter_mut().zip(runs).zip(scratches).enumerate()
            {
                let (resolved, finals) = (&resolved, &finals);
                scope.spawn(
                    JobDesc {
                        name: "renderer.record",
                        priority: TaskPriority::High,
                        tag: MemTag::Untagged,
                    },
                    move || {
                        let mut encoder = device.encoder_labeled(
                            QueueKind::Graphics,
                            &format!("renderer.frame{frame_index}.list{index}"),
                        );
                        let names = record_into(
                            &mut encoder,
                            run,
                            resolved,
                            frame,
                            device,
                            bind_groups,
                            scratch,
                            None,
                        );
                        if index + 1 == count {
                            encoder.barriers(finals);
                        }
                        let barriers = encoder.stats().barriers;
                        *slot = Some((encoder.finish(), names, barriers));
                    },
                );
            }
        });
        let mut lists = Vec::with_capacity(count);
        let mut names = Vec::with_capacity(count);
        let mut barrier_count = 0;
        for (list, recorded_names, barriers) in recorded.into_iter().flatten() {
            lists.push(list);
            names.push(recorded_names);
            barrier_count += barriers;
        }
        let mut executed = std::mem::take(&mut pool.execution.spare);
        executed.barrier_count = barrier_count;
        executed.recorded = names;
        self.fill_exports(pool, &resolved, &mut executed);
        executed.lists = self.into_lists();
        Ok((executed, lists))
    }

    /// Where each command list starts: about `max_lists` even runs of consecutive passes.
    pub fn list_starts(&self, max_lists: usize) -> Vec<usize> {
        let n = self.schedule.executed.len();
        let lists = max_lists.clamp(1, n.max(1));
        let mut starts: Vec<usize> = (0..lists).map(|k| k * n / lists).collect();
        starts.dedup();
        starts
    }

    /// A split barrier whose halves land in different command lists becomes one full barrier
    /// where its end half was: an encoder cannot end a split another began.
    fn close_splits_across(&mut self, starts: &[usize]) {
        // A shared schedule is copied before it changes; the copy's dump is made again.
        let schedule = Arc::make_mut(&mut self.schedule);
        schedule.json = OnceLock::new();
        let list_of = |position: usize| starts.partition_point(|&s| s <= position);
        let mut begun: HashMap<u32, usize> = HashMap::new();
        let n = schedule.barriers.len();
        for position in 0..=n {
            let barriers = if position < n {
                &mut schedule.barriers[position]
            } else {
                &mut schedule.final_barriers
            };
            let list = if position < n {
                list_of(position)
            } else {
                usize::MAX
            };
            let mut crossed = Vec::new();
            for barrier in barriers.iter_mut() {
                if let GraphBarrier::Texture {
                    resource, split, ..
                } = barrier
                {
                    match *split {
                        SplitPhase::Begin => {
                            begun.insert(*resource, position);
                        }
                        SplitPhase::End => {
                            if let Some(at) = begun.remove(resource) {
                                let same = position < n && list_of(at) == list;
                                if !same && !(position == n && list_of(at) == starts.len()) {
                                    *split = SplitPhase::Full;
                                    crossed.push((*resource, at));
                                }
                            }
                        }
                        SplitPhase::Full => {}
                    }
                }
            }
            for (resource, at) in crossed {
                schedule.barriers[at].retain(|b| {
                    !matches!(*b, GraphBarrier::Texture { resource: r, split: SplitPhase::Begin, .. } if r == resource)
                });
            }
        }
    }

    /// Resolves the graph's handles into `resolved`, cleared first; `slot_textures` is a list
    /// kept with it (REND-56).
    fn resolve_into(
        &self,
        device: &Device,
        pool: &mut ResourcePool,
        frame: &FrameContext,
        resolved: &mut ResolvedResources,
        slot_textures: &mut Vec<Texture>,
    ) -> Result<(), RenderError> {
        resolved.textures.clear();
        resolved.buffers.clear();
        resolved.valid_history.clear();
        slot_textures.clear();
        for slot in &self.schedule.slots {
            slot_textures.push(pool.acquire_texture(device, &slot.desc, slot.usage)?);
        }
        for (id, resource) in self.schedule.resources.iter().enumerate() {
            if resource.lifetime.is_none() && resource.export.is_none() {
                continue;
            }
            // This frame's origin: the cached schedule's records the frame that filled it.
            match self.origins[id] {
                Origin::Transient => {
                    if resource.is_texture {
                        let texture = match resource.slot {
                            Some(slot) => slot_textures[slot],
                            None => {
                                let desc = resource.desc.unwrap_or(GraphTextureDesc::new(
                                    1,
                                    1,
                                    Format::Rgba8Unorm,
                                ));
                                pool.acquire_texture(
                                    device,
                                    &desc,
                                    resource.texture_usage | TextureUsage::SAMPLED,
                                )?
                            }
                        };
                        resolved.textures.insert(id as u32, texture);
                    } else {
                        let size = resource.buffer_size.unwrap_or(4);
                        let buffer = pool.acquire_buffer(device, size, resource.buffer_usage)?;
                        resolved.buffers.insert(id as u32, buffer);
                    }
                }
                Origin::ImportedTexture { texture, .. } => {
                    if let Some(texture) = texture {
                        resolved.textures.insert(id as u32, texture);
                    }
                }
                Origin::ImportedBuffer { buffer, .. } => {
                    resolved.buffers.insert(id as u32, buffer);
                }
                Origin::History { view, previous } => {
                    let desc =
                        resource
                            .desc
                            .unwrap_or(GraphTextureDesc::new(1, 1, Format::Rgba8Unorm));
                    let base = resource
                        .name
                        .rsplit_once('/')
                        .map_or(resource.name.as_str(), |(_, n)| n)
                        .trim_end_matches(".previous")
                        .trim_end_matches(".current");
                    let pair = pool.history(device, view, base, &desc, frame.frame_index)?;
                    let (texture, valid) = if previous {
                        (pair.previous, pair.previous_valid)
                    } else {
                        (pair.current, true)
                    };
                    resolved.textures.insert(id as u32, texture);
                    if valid {
                        resolved.valid_history.insert(id as u32);
                    }
                }
            }
        }
        Ok(())
    }

    /// What recording needs of each executed pass, in graph order. Takes the executors.
    fn record_items<'f>(
        &mut self,
        resolved: &ResolvedResources,
        frame: &'f FrameContext,
    ) -> Vec<RecordItem<'f>> {
        let schedule = Arc::clone(&self.schedule);
        schedule
            .executed
            .iter()
            .enumerate()
            .map(|(position, &pass)| {
                let mut barriers = Vec::new();
                let PassRecord {
                    name,
                    view,
                    view_buffer,
                    color,
                    depth,
                    viewport,
                    ..
                } = self.record_item(&schedule, position, pass, resolved, frame, &mut barriers);
                let executor = self.executors[position].take();
                RecordItem {
                    barriers,
                    name: name.to_owned(),
                    view,
                    view_buffer,
                    color,
                    depth,
                    viewport,
                    executor,
                }
            })
            .collect()
    }

    /// What recording needs of the pass at `position`, its barriers in `barriers` (cleared
    /// first). Takes the pass's attachment list; the caller takes its executor, which no
    /// borrowed record holds (REND-56 review).
    fn record_item<'s, 'f, 'b>(
        &mut self,
        schedule: &'s Schedule,
        position: usize,
        pass: usize,
        resolved: &ResolvedResources,
        frame: &'f FrameContext,
        barriers: &'b mut Vec<Barrier>,
    ) -> PassRecord<'s, 'f, 'b> {
        let view_id = schedule.pass_views[pass].map(|v| schedule.views[v]);
        // Each pass records once: its attachment list moves into its context (REND-53).
        let color = std::mem::take(&mut self.attachments[position].0);
        let depth = self.attachments[position].1;
        let viewport = color
            .as_slice()
            .iter()
            .map(|c| c.texture.id)
            .chain(depth.map(|d| d.texture.id))
            .find_map(|id| {
                schedule.resources[id as usize]
                    .desc
                    .and_then(|d| d.viewport)
            });
        barriers.clear();
        barriers.extend(
            schedule.barriers[position]
                .iter()
                .filter_map(|b| to_rhi(b, resolved)),
        );
        PassRecord {
            barriers,
            name: &schedule.names[pass],
            view: view_id.and_then(|id| frame.views.iter().find(|v| v.id == id)),
            view_buffer: view_id.and_then(|id| frame.view_buffer(id)),
            color,
            depth,
            viewport,
        }
    }

    fn final_rhi_barriers(&self, resolved: &ResolvedResources) -> Vec<Barrier> {
        self.schedule
            .final_barriers
            .iter()
            .filter_map(|b| to_rhi(b, resolved))
            .collect()
    }

    /// This graph's per-pass lists, emptied, for the next compile (REND-56).
    fn into_lists(self) -> KeptLists {
        let Self {
            mut origins,
            mut executors,
            mut attachments,
            ..
        } = self;
        origins.clear();
        executors.clear();
        attachments.clear();
        KeptLists(Some(GraphLists {
            origins,
            executors,
            attachments,
        }))
    }

    /// Sets `executed`'s exported map to this frame's exports, reusing its keys: an export
    /// this frame does not make stays as `None` (REND-56).
    fn fill_exports(
        &self,
        pool: &mut ResourcePool,
        resolved: &ResolvedResources,
        executed: &mut ExecutedGraph,
    ) {
        for texture in executed.exported.values_mut() {
            *texture = None;
        }
        for (id, resource) in self.schedule.resources.iter().enumerate() {
            if resource.export.is_some()
                && let Some(&texture) = resolved.textures.get(&(id as u32))
            {
                match executed.exported.get_mut(resource.name.as_str()) {
                    Some(kept) => *kept = Some(texture),
                    None => {
                        executed
                            .exported
                            .insert(resource.name.clone(), Some(texture));
                    }
                }
                pool.keep_until_next_frame(texture);
            }
        }
    }
}

/// One executed pass, ready to record.
struct RecordItem<'f> {
    barriers: Vec<Barrier>,
    name: String,
    view: Option<&'f View>,
    view_buffer: Option<Buffer>,
    color: ColorTargets,
    depth: Option<DepthTargetDecl>,
    viewport: Option<[u32; 2]>,
    executor: Option<PassExecutor>,
}

/// One executed pass as recording borrows it: its barriers and name are kept by the caller
/// and the schedule, so recording a pass copies neither (REND-56).
struct PassRecord<'s, 'f, 'b> {
    barriers: &'b [Barrier],
    name: &'s str,
    view: Option<&'f View>,
    view_buffer: Option<Buffer>,
    color: ColorTargets,
    depth: Option<DepthTargetDecl>,
    viewport: Option<[u32; 2]>,
}

/// Records `items` in order into `encoder`; returns their names.
#[allow(clippy::too_many_arguments)]
fn record_into(
    encoder: &mut CommandEncoder,
    items: Vec<RecordItem<'_>>,
    resolved: &ResolvedResources,
    frame: &FrameContext,
    device: &Device,
    bind_groups: &BindGroupCache,
    scratch: &mut RecordScratch,
    mut timer: Option<&mut PassTimer>,
) -> Vec<String> {
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        let RecordItem {
            barriers,
            name,
            view,
            view_buffer,
            color,
            depth,
            viewport,
            executor,
        } = item;
        let record = PassRecord {
            barriers: &barriers,
            name: &name,
            view,
            view_buffer,
            color,
            depth,
            viewport,
        };
        record_pass(
            encoder,
            record,
            executor,
            resolved,
            frame,
            device,
            bind_groups,
            scratch,
            timer.as_deref_mut(),
        );
        names.push(name);
    }
    names
}

/// Records one pass into `encoder`: its barriers, marker, timer slot and executor.
#[allow(clippy::too_many_arguments)]
fn record_pass(
    encoder: &mut CommandEncoder,
    item: PassRecord<'_, '_, '_>,
    executor: Option<PassExecutor>,
    resolved: &ResolvedResources,
    frame: &FrameContext,
    device: &Device,
    bind_groups: &BindGroupCache,
    scratch: &mut RecordScratch,
    timer: Option<&mut PassTimer>,
) {
    let mut timer = timer;
    encoder.barriers(item.barriers);
    if let Some(timer) = timer.as_deref_mut() {
        timer.begin(encoder, item.name);
    }
    encoder.begin_marker(item.name);
    if let Some(executor) = executor {
        let mut context = PassContext {
            encoder,
            resources: resolved,
            frame,
            device,
            view: item.view,
            view_buffer: item.view_buffer,
            color: item.color,
            depth: item.depth,
            viewport: item.viewport,
            name: item.name,
            bind_groups,
            scratch,
        };
        let _zone = frame.zone("euc.render.record");
        executor(&mut context);
    }
    encoder.end_marker();
    if let Some(timer) = timer {
        timer.end(encoder);
    }
}

fn to_rhi(barrier: &GraphBarrier, resolved: &ResolvedResources) -> Option<Barrier> {
    Some(match *barrier {
        GraphBarrier::Texture {
            resource,
            before,
            after,
            split,
        } => Barrier::Texture {
            texture: *resolved.textures.get(&resource)?,
            range: SubresourceRange::ALL,
            before,
            after,
            queue_transfer: None,
            split,
        },
        GraphBarrier::Buffer {
            resource,
            before,
            after,
        } => Barrier::Buffer {
            buffer: *resolved.buffers.get(&resource)?,
            before,
            after,
            queue_transfer: None,
        },
        GraphBarrier::Aliasing { before, after } => Barrier::Aliasing {
            before: before
                .and_then(|b| resolved.textures.get(&b).copied())
                .map(euc_rhi::Placed::Texture),
            after: euc_rhi::Placed::Texture(*resolved.textures.get(&after)?),
        },
    })
}

/// Results of an executed graph.
#[derive(Clone, Debug, Default)]
pub struct ExecutedGraph {
    /// By scoped name; `None` for an export an earlier frame made and this one did not, so the
    /// keys are kept from frame to frame (REND-56).
    exported: HashMap<String, Option<Texture>>,
    pub barrier_count: u32,
    /// The passes each command list recorded, in submit order: one list unless recorded in
    /// parallel.
    pub recorded: Vec<Vec<String>>,
    /// The compiled graph's lists, for [`GraphCache::recycle`].
    lists: KeptLists,
}

impl ExecutedGraph {
    /// The physical texture of an exported resource, by its scoped name (`view0/name`).
    pub fn exported(&self, name: &str) -> Option<Texture> {
        self.exported.get(name).copied().flatten()
    }
}

/// Graph handles resolved to RHI handles for one execution.
#[derive(Default)]
pub struct ResolvedResources {
    textures: HashMap<u32, Texture>,
    buffers: HashMap<u32, Buffer>,
    valid_history: HashSet<u32>,
}

impl ResolvedResources {
    pub fn texture(&self, texture: GraphTexture) -> Option<Texture> {
        self.textures.get(&texture.id).copied()
    }

    pub fn buffer(&self, buffer: GraphBuffer) -> Option<Buffer> {
        self.buffers.get(&buffer.id).copied()
    }

    /// False on the first frame of a history texture (and after a resize): `previous` holds
    /// nothing useful.
    pub fn history_valid(&self, texture: GraphTexture) -> bool {
        self.valid_history.contains(&texture.id)
    }
}

/// What a pass executor records with.
pub struct PassContext<'a> {
    pub encoder: &'a mut CommandEncoder,
    pub resources: &'a ResolvedResources,
    pub frame: &'a FrameContext,
    pub device: &'a Device,
    view: Option<&'a View>,
    view_buffer: Option<Buffer>,
    color: ColorTargets,
    depth: Option<DepthTargetDecl>,
    /// The rectangle the attachments draw, from their descs ([`GraphTextureDesc::viewport`]).
    viewport: Option<[u32; 2]>,
    name: &'a str,
    bind_groups: &'a BindGroupCache,
    scratch: &'a mut RecordScratch,
}

/// What recording reuses from frame to frame, one per recording thread (REND-30): the render
/// pass description's attachment list. Its label borrows the pass name (REND-56).
#[derive(Default)]
pub(crate) struct RecordScratch {
    color: Vec<ColorAttachment>,
}

impl<'a> PassContext<'a> {
    /// The pass's name as the graph holds it, for as long as the context: a pass description
    /// can borrow it while the context records (REND-56).
    pub fn pass_name(&self) -> &'a str {
        self.name
    }

    /// The view this pass was declared for.
    pub fn view(&self) -> Option<&View> {
        self.view
    }

    /// The view's uniform buffer ([`crate::ViewUniforms`]).
    pub fn view_uniforms(&self) -> Option<Buffer> {
        self.view_buffer
    }

    pub fn texture(&self, texture: GraphTexture) -> Option<Texture> {
        self.resources.texture(texture)
    }

    pub fn buffer(&self, buffer: GraphBuffer) -> Option<Buffer> {
        self.resources.buffer(buffer)
    }

    /// Begins a render pass on the colour and depth targets the pass declared. Returns false
    /// (and begins nothing) when a target did not resolve.
    pub fn begin_render_pass(&mut self) -> bool {
        // The attachment list and label come from the thread's scratch and go back to it.
        let mut color = std::mem::take(&mut self.scratch.color);
        color.clear();
        self.color.as_mut_slice().sort_by_key(|c| c.slot);
        for decl in self.color.as_slice() {
            let Some(texture) = self.resources.texture(decl.texture) else {
                self.scratch.color = color;
                return false;
            };
            color.push(ColorAttachment {
                target: texture.into(),
                resolve: None,
                load: decl.load,
                store: decl.store,
            });
        }
        let depth = match self.depth {
            Some(decl) => {
                let Some(texture) = self.resources.texture(decl.texture) else {
                    self.scratch.color = color;
                    return false;
                };
                Some(DepthAttachment {
                    target: texture.into(),
                    load: decl.load,
                    store: decl.store,
                    stencil: None,
                    read_only: decl.read_only,
                })
            }
            None => None,
        };
        // The pass's own name, borrowed: no copy (REND-56).
        let name = self.name;
        let desc = RenderPassDesc {
            label: name.into(),
            color,
            depth,
            timestamps: None,
        };
        self.encoder.begin_render_pass(&desc);
        self.scratch.color = desc.color;
        if let Some([w, h]) = self.viewport {
            self.encoder.set_viewport(0.0, 0.0, w as f32, h as f32);
            self.encoder.set_scissor(0, 0, w, h);
        }
        true
    }

    /// The rectangle this pass's attachments draw this frame, when smaller than they are.
    pub fn viewport(&self) -> Option<[u32; 2]> {
        self.viewport
    }

    pub fn end_render_pass(&mut self) {
        self.encoder.end_render_pass();
    }

    /// Binds `entries` with `layout` at group `index`: a bind group kept across frames, made
    /// the first time these resources are bound together ([`BindGroupCache`]). Use it instead
    /// of [`CommandEncoder::bind_transient`], which builds and creates a group on every call.
    pub fn bind(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        entries: impl IntoIterator<Item = BindGroupEntry>,
    ) {
        self.bind_groups
            .bind(self.device, self.encoder, index, label, layout, entries);
    }

    /// [`Self::bind`] with a description made ahead, such as one a pass's setup built once for
    /// all its draws (REND-53): its label, layout and entries, kept like any other.
    pub fn bind_desc(&mut self, index: u32, desc: &BindGroupDesc) {
        self.bind(
            index,
            &desc.label,
            desc.layout,
            desc.entries.iter().cloned(),
        );
    }

    /// [`Self::bind`] with `resources` at bindings 0, 1, 2... in order.
    pub fn bind_sequential(
        &mut self,
        index: u32,
        label: &str,
        layout: BindGroupLayout,
        resources: impl IntoIterator<Item = BindingResource>,
    ) {
        self.bind(
            index,
            label,
            layout,
            crate::bind_cache::sequential(resources),
        );
    }
}

/// Physical textures and buffers reused across frames, and per-view history pairs. Dropped, it
/// frees all of them and its kept bind groups (REND-52).
#[derive(Default)]
pub struct ResourcePool {
    /// The device the pool made its resources on, from the first call that made one or ended a
    /// frame; dropping the pool frees them on it. `None` while it has made nothing.
    device: Option<Device>,
    textures: Vec<Pooled<Texture>>,
    buffers: Vec<Pooled<Buffer>>,
    history: HashMap<(ViewId, String), HistoryPair>,
    /// A history key being looked up, its string kept from call to call (REND-56).
    history_key: (ViewId, String),
    frame: u64,
    created: u64,
    buffers_created: u64,
    /// Bind groups kept across frames for pass executors (REND-30).
    bind_groups: BindGroupCache,
    /// One recording scratch per command list recorded at once.
    scratch: Vec<RecordScratch>,
    /// What execution keeps from frame to frame (REND-56).
    execution: ExecutionScratch,
}

/// The lists a serial execution fills each frame, kept with the pool (REND-56).
#[derive(Default)]
struct ExecutionScratch {
    resolved: ResolvedResources,
    /// Each slot's texture, while resolving.
    slots: Vec<Texture>,
    /// The barriers of the pass being recorded, then the final ones.
    barriers: Vec<Barrier>,
    /// An [`ExecutedGraph`] given back with [`ResourcePool::recycle`], filled by the next
    /// execution.
    spare: ExecutedGraph,
}

struct Pooled<T> {
    key: (GraphTextureDesc, u32, u64),
    handle: T,
    last_used: u64,
    in_use: bool,
}

struct HistoryPair {
    desc: GraphTextureDesc,
    a: Texture,
    b: Texture,
    /// Frame the pair was last handed out; it flips once per new frame.
    last_frame: Option<u64>,
    /// Whether `previous` holds last frame's contents this frame.
    previous_valid: bool,
    a_is_current: bool,
    /// The pool frame ([`ResourcePool::end_frame`]'s count) the pair was last asked for: a
    /// pair no pass has asked for in [`POOL_KEEP_FRAMES`] is destroyed (POST-17, PR 710 S8).
    last_used: u64,
}

/// One history pair as a frame sees it.
#[derive(Clone, Copy, Debug)]
pub struct HistoryView {
    pub previous: Texture,
    pub current: Texture,
    pub previous_valid: bool,
}

/// Frames a pooled resource may sit unused before it is destroyed.
pub const POOL_KEEP_FRAMES: u64 = 8;

impl Drop for ResourcePool {
    /// Frees every texture, buffer, history pair and kept bind group the pool holds, once the
    /// GPU has finished the work submitted so far (REND-52).
    fn drop(&mut self) {
        let Some(device) = self.device.take() else {
            return;
        };
        self.bind_groups.clear(&device);
        for entry in self.textures.drain(..) {
            device.destroy_texture(entry.handle);
        }
        for entry in self.buffers.drain(..) {
            device.destroy_buffer(entry.handle);
        }
        self.reset_history(&device);
    }
}

impl ResourcePool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives back an executed graph its caller is done with, so the next execution fills its
    /// lists and names in place rather than making new ones (REND-56).
    pub fn recycle(&mut self, executed: ExecutedGraph) {
        self.execution.spare = executed;
    }

    /// Keeps `device`, which the pool's resources are made on, to free them on when dropped.
    fn remember(&mut self, device: &Device) {
        if self.device.is_none() {
            self.device = Some(device.clone());
        }
    }

    /// Physical textures and buffers held now.
    pub fn len(&self) -> usize {
        self.textures.len() + self.buffers.len() + self.history.len() * 2
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes each history texture name holds, both halves of every view's pair, as the RHI
    /// sizes them (POST-17).
    pub fn history_bytes(&self) -> BTreeMap<String, u64> {
        let mut bytes = BTreeMap::new();
        for ((_, name), pair) in &self.history {
            *bytes.entry(name.clone()).or_insert(0) += 2 * pair.desc.bytes();
        }
        bytes
    }

    /// Textures created since the pool was made; stays flat once frames repeat.
    pub fn created(&self) -> u64 {
        self.created
    }

    /// Transient buffers created since the pool was made; stays flat once frames repeat.
    pub fn buffers_created(&self) -> u64 {
        self.buffers_created
    }

    /// The bind groups pass executors keep across frames ([`PassContext::bind`]).
    pub fn bind_groups(&self) -> &BindGroupCache {
        &self.bind_groups
    }

    /// The pool's kept bind groups and `lists` recording scratches, one per command list.
    fn recording(&mut self, lists: usize) -> (&BindGroupCache, &mut [RecordScratch]) {
        if self.scratch.len() < lists {
            self.scratch.resize_with(lists, RecordScratch::default);
        }
        (&self.bind_groups, &mut self.scratch[..lists])
    }

    fn acquire_texture(
        &mut self,
        device: &Device,
        desc: &GraphTextureDesc,
        usage: TextureUsage,
    ) -> Result<Texture, RenderError> {
        self.remember(device);
        let usage = usage | TextureUsage::COPY_SRC;
        let desc = &desc.physical();
        let key = (*desc, usage.bits(), 0);
        if let Some(entry) = self.textures.iter_mut().find(|e| !e.in_use && e.key == key) {
            entry.in_use = true;
            entry.last_used = self.frame;
            return Ok(entry.handle);
        }
        let mut rhi = desc.rhi(usage);
        rhi.label = format!("graph.{:?}.{}x{}", desc.format, desc.width, desc.height);
        let texture = device.create_texture(&rhi)?;
        self.created += 1;
        self.textures.push(Pooled {
            key,
            handle: texture,
            last_used: self.frame,
            in_use: true,
        });
        Ok(texture)
    }

    fn acquire_buffer(
        &mut self,
        device: &Device,
        size: u64,
        usage: BufferUsage,
    ) -> Result<Buffer, RenderError> {
        self.remember(device);
        let size = size.max(4).div_ceil(4) * 4;
        let key = (
            GraphTextureDesc::new(1, 1, Format::R8Unorm),
            usage.bits(),
            size,
        );
        if let Some(entry) = self.buffers.iter_mut().find(|e| !e.in_use && e.key == key) {
            entry.in_use = true;
            entry.last_used = self.frame;
            return Ok(entry.handle);
        }
        let buffer = device.create_buffer(&BufferDesc::new("graph.buffer", size, usage))?;
        self.buffers_created += 1;
        self.buffers.push(Pooled {
            key,
            handle: buffer,
            last_used: self.frame,
            in_use: true,
        });
        Ok(buffer)
    }

    fn keep_until_next_frame(&mut self, texture: Texture) {
        if let Some(entry) = self.textures.iter_mut().find(|e| e.handle == texture) {
            entry.last_used = self.frame + 1;
        }
    }

    /// The history pair for `(view, name)`, flipped once per frame.
    pub fn history(
        &mut self,
        device: &Device,
        view: ViewId,
        name: &str,
        desc: &GraphTextureDesc,
        frame: u64,
    ) -> Result<HistoryView, RenderError> {
        self.remember(device);
        let mut key = std::mem::take(&mut self.history_key);
        key.0 = view;
        key.1.clear();
        key.1.push_str(name);
        let result = self.history_keyed(device, &key, name, desc, frame);
        self.history_key = key;
        result
    }

    /// [`Self::history`] with its key made.
    fn history_keyed(
        &mut self,
        device: &Device,
        key: &(ViewId, String),
        name: &str,
        desc: &GraphTextureDesc,
        frame: u64,
    ) -> Result<HistoryView, RenderError> {
        let desc = &desc.physical();
        let stale = self.history.get(key).is_some_and(|pair| pair.desc != *desc);
        if stale && let Some(pair) = self.history.remove(key) {
            device.destroy_texture(pair.a);
            device.destroy_texture(pair.b);
        }
        if !self.history.contains_key(key) {
            let target = if desc.format.is_depth() {
                TextureUsage::DEPTH_STENCIL
            } else {
                TextureUsage::COLOR_TARGET
            };
            let storage = if desc.format.storage_capable() && !desc.format.is_depth() {
                TextureUsage::STORAGE
            } else {
                TextureUsage::empty()
            };
            let usage = TextureUsage::SAMPLED
                | TextureUsage::COPY_SRC
                | TextureUsage::COPY_DST
                | target
                | storage;
            self.created += 2;
            let mut rhi = desc.rhi(usage);
            rhi.label = format!("history.{name}.a");
            let a = device.create_texture(&rhi)?;
            rhi.label = format!("history.{name}.b");
            let b = device.create_texture(&rhi)?;
            self.history.insert(
                key.clone(),
                HistoryPair {
                    desc: *desc,
                    a,
                    b,
                    last_frame: None,
                    previous_valid: false,
                    a_is_current: true,
                    last_used: self.frame,
                },
            );
        }
        let Some(pair) = self.history.get_mut(key) else {
            return Err(RenderError::GraphInvalid(format!("history {name} missing")));
        };
        pair.last_used = self.frame;
        if pair.last_frame != Some(frame) {
            if pair.last_frame.is_some() {
                pair.a_is_current = !pair.a_is_current;
            }
            pair.previous_valid = pair.last_frame.is_some_and(|last| last + 1 == frame);
            pair.last_frame = Some(frame);
        }
        let (current, previous) = if pair.a_is_current {
            (pair.a, pair.b)
        } else {
            (pair.b, pair.a)
        };
        let previous_valid = pair.previous_valid;
        Ok(HistoryView {
            previous,
            current,
            previous_valid,
        })
    }

    /// Drops `view`'s history pairs: the view is gone (REND-46).
    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        self.history.retain(|(id, _), pair| {
            let keep = *id != view;
            if !keep {
                device.destroy_texture(pair.a);
                device.destroy_texture(pair.b);
            }
            keep
        });
    }

    /// Drops all history (camera cut, resize).
    pub fn reset_history(&mut self, device: &Device) {
        for (_, pair) in self.history.drain() {
            device.destroy_texture(pair.a);
            device.destroy_texture(pair.b);
        }
    }

    /// Releases this frame's resources for reuse and destroys long-unused ones.
    pub fn end_frame(&mut self, device: &Device) {
        self.remember(device);
        self.bind_groups.end_frame(device);
        let frame = self.frame;
        for entry in &mut self.textures {
            entry.in_use = false;
        }
        for entry in &mut self.buffers {
            entry.in_use = false;
        }
        self.textures.retain(|entry| {
            let keep = entry.last_used + POOL_KEEP_FRAMES >= frame;
            if !keep {
                device.destroy_texture(entry.handle);
            }
            keep
        });
        self.buffers.retain(|entry| {
            let keep = entry.last_used + POOL_KEEP_FRAMES >= frame;
            if !keep {
                device.destroy_buffer(entry.handle);
            }
            keep
        });
        // A history pair no pass asks for any more (an effect or setting turned off, a view
        // gone) is freed after the same grace as a transient, not only on a cut or resize.
        self.history.retain(|_, pair| {
            let keep = pair.last_used + POOL_KEEP_FRAMES >= frame;
            if !keep {
                device.destroy_texture(pair.a);
                device.destroy_texture(pair.b);
            }
            keep
        });
        self.frame += 1;
    }
}

/// GPU timestamps around each pass, read back when the frame is done.
pub struct PassTimer {
    pool: euc_rhi::TimestampPool,
    capacity: u32,
    /// Whether the timer made the pool and frees it when read.
    owned: bool,
    next: u32,
    open: Option<(String, u32)>,
    spans: Vec<(String, u32, u32)>,
    /// The read [`Self::resolve`] recorded in the frame's own list (RHI-26).
    read: Option<euc_rhi::TimestampReadback>,
}

impl PassTimer {
    /// Slots a timer of `passes` passes uses: two per pass, 2 to 4096.
    pub fn slots(passes: u32) -> u32 {
        passes.saturating_mul(2).clamp(2, 4096)
    }

    /// A timer with its own pool, freed by [`Self::read`] or [`Self::start_read`]; a timer
    /// dropped without either leaks its pool. `None` when the adapter has no timestamps inside
    /// encoders.
    pub fn new(device: &Device, passes: u32) -> Option<Self> {
        if !device.caps().timestamps_in_encoders {
            return None;
        }
        let capacity = Self::slots(passes);
        let pool = device.create_timestamp_pool(capacity).ok()?;
        Some(Self {
            owned: true,
            ..Self::with_pool(pool, capacity)
        })
    }

    /// A timer over the first `capacity` slots of a pool the caller keeps and frees, such as
    /// one reused every frame. Passes past the capacity are not timed.
    pub fn with_pool(pool: euc_rhi::TimestampPool, capacity: u32) -> Self {
        Self {
            pool,
            capacity,
            owned: false,
            next: 0,
            open: None,
            spans: Vec::new(),
            read: None,
        }
    }

    fn begin(&mut self, encoder: &mut CommandEncoder, name: &str) {
        if self.next + 2 > self.capacity {
            return;
        }
        let index = self.next;
        self.next += 1;
        encoder.write_timestamp(GpuTimestamp {
            pool: self.pool,
            index,
        });
        self.open = Some((name.to_string(), index));
    }

    fn end(&mut self, encoder: &mut CommandEncoder) {
        if let Some((name, begin)) = self.open.take() {
            let index = self.next;
            self.next += 1;
            encoder.write_timestamp(GpuTimestamp {
                pool: self.pool,
                index,
            });
            self.spans.push((name, begin, index));
        }
    }

    /// Resolves the written timestamps and records their read in the same encoder, so the
    /// timings ride in the frame's own submit (RHI-26); call after the last pass.
    pub fn resolve(&mut self, encoder: &mut CommandEncoder) {
        if self.next == 0 {
            return;
        }
        encoder.resolve_timestamps(self.pool, 0, self.next);
        self.read = encoder.read_timestamps(self.pool, 0, self.next).ok();
    }

    /// Starts reading the timings back without blocking; call after the frame's submit.
    /// `None` when nothing was timed or the read could not start. The read copies the slots
    /// out, so the pool can be reused at once; a pool the timer made is freed here. After
    /// [`Self::resolve`] it is the read recorded there and adds no submit; without it, a read
    /// of its own.
    pub fn start_read(mut self, device: &Device) -> Option<PendingPassTimings> {
        let read = self.read.take().or_else(|| {
            (self.next > 0)
                .then(|| device.read_timestamps_async(self.pool, 0, self.next).ok())
                .flatten()
        });
        if self.owned {
            device.destroy_timestamp_pool(self.pool);
        }
        Some(PendingPassTimings {
            spans: self.spans,
            readback: read?,
        })
    }

    /// Per-pass GPU milliseconds. Blocks until the frame is done.
    pub fn read(mut self, device: &Device) -> Vec<(String, f64)> {
        let read = match self.read.take() {
            Some(read) => Some(read),
            None if self.next == 0 => None,
            None => device.read_timestamps_async(self.pool, 0, self.next).ok(),
        };
        let (ticks, period_ns) = match read {
            Some(read) => {
                let period_ns = read.period_ns();
                (read.wait_ticks(device).unwrap_or_default(), period_ns)
            }
            None => (Vec::new(), 0.0),
        };
        if self.owned {
            device.destroy_timestamp_pool(self.pool);
        }
        span_millis(self.spans, &ticks, period_ns)
    }
}

/// Each span's milliseconds from the slots' ticks, subtracted before the conversion to `f64`
/// (REND-52); spans with a slot missing are left out.
fn span_millis(
    spans: Vec<(String, u32, u32)>,
    ticks: &[u64],
    period_ns: f64,
) -> Vec<(String, f64)> {
    spans
        .into_iter()
        .filter_map(|(name, a, b)| {
            let start = *ticks.get(a as usize)?;
            let end = *ticks.get(b as usize)?;
            Some((name, crate::renderer::ticks_to_ms(start, end, period_ns)))
        })
        .collect()
}

/// A frame's pass timings on their way back from the GPU ([`PassTimer::start_read`]). It owns
/// only its copy of the slots: dropping it unread is fine.
pub struct PendingPassTimings {
    spans: Vec<(String, u32, u32)>,
    readback: euc_rhi::TimestampReadback,
}

impl PendingPassTimings {
    /// Per-pass GPU milliseconds once the frame has finished, `None` before. Never blocks;
    /// call [`Device::poll`] between tries. A failed read gives an empty list.
    pub fn try_take(&mut self) -> Option<Vec<(String, f64)>> {
        let period_ns = self.readback.period_ns();
        let ticks = self.readback.try_take_ticks()?.unwrap_or_default();
        Some(span_millis(
            std::mem::take(&mut self.spans),
            &ticks,
            period_ns,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// REND-52: a span's ticks are subtracted as integers before the conversion to `f64`, so a
    /// GPU clock far past 2^53 ticks still times a short pass exactly.
    #[test]
    fn pass_spans_subtract_their_ticks_before_converting() {
        let start = 1u64 << 60;
        let ticks = [start, start + 1_000, start + 3_000];
        let spans = vec![
            ("a".to_string(), 0, 1),
            ("b".to_string(), 1, 2),
            ("missing".to_string(), 2, 3),
        ];
        let ms = span_millis(spans, &ticks, 1.0);
        // 1000 and 2000 ticks of 1 ns; as f64 first, both ends round to the same 2^60 + k·256
        // and the spans read 1024 and 2048 ns, or 0.
        assert_eq!(ms, vec![("a".to_string(), 0.001), ("b".to_string(), 0.002)]);
        // A clock that went backwards reads 0, as before.
        assert_eq!(crate::renderer::ticks_to_ms(start + 5, start, 2.0), 0.0);
        assert_eq!(crate::renderer::ticks_to_ms(start, start + 5, 2.0), 1.0e-5);
    }

    #[test]
    fn insertion_points_are_in_frame_order() {
        let all = InsertionPoint::ALL;
        assert!(all.windows(2).all(|w| w[0] < w[1]));
        let mut names: Vec<&str> = all.iter().map(|p| p.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len());
        // The canvas's point (REND-23): after post, before the UI.
        assert!(InsertionPoint::Post < InsertionPoint::Overlay);
        assert!(InsertionPoint::Overlay < InsertionPoint::Ui);
        assert_eq!(InsertionPoint::Overlay.name(), "overlay");
        // Culling's pyramid (GEOM-33): right after the materials, right before the lighting.
        let i = all
            .iter()
            .position(|p| *p == InsertionPoint::PostGeometry)
            .unwrap();
        assert_eq!(all[i - 1], InsertionPoint::MaterialResolve);
        assert_eq!(all[i + 1], InsertionPoint::Lighting);
        assert_eq!(InsertionPoint::PostGeometry.name(), "post_geometry");
    }

    fn noop() -> PassExecutor {
        Box::new(|_| {})
    }

    fn desc() -> GraphTextureDesc {
        GraphTextureDesc::new(64, 64, Format::Rgba8Unorm)
    }

    fn options() -> CompileOptions {
        CompileOptions::default()
    }

    /// GEOM-33: whatever order the passes are declared in, a reader at `PostGeometry` holds the
    /// depth the geometry left, not the one water writes at `Lighting`.
    #[test]
    fn post_geometry_reads_the_depth_before_water() {
        const PASSES: [&str; 3] = ["geometry", "pyramid", "water"];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut graph = RenderGraph::new();
            graph.create_texture("depth", GraphTextureDesc::new(64, 64, Format::Depth32Float));
            // The depth's version as each pass holds it.
            let held = Arc::new(Mutex::new([None; 3]));
            for pass in order {
                let point = [
                    InsertionPoint::MaterialResolve,
                    InsertionPoint::PostGeometry,
                    InsertionPoint::Lighting,
                ][pass];
                let held = held.clone();
                graph.add_pass(PASSES[pass], point, PassKind::Raster, move |pb| {
                    let depth = pb.texture("depth").unwrap();
                    let version = match pass {
                        0 => pb.depth_target(depth, LoadOp::Clear(0.0), StoreOp::Store),
                        1 => pb.read_texture(depth, TextureRead::Sampled),
                        _ => pb.depth_target(depth, LoadOp::Load, StoreOp::Store),
                    };
                    held.lock().unwrap()[pass] = Some(version.version());
                    pb.side_effect();
                    noop()
                });
            }
            let options = options();
            assert!(options.validate);
            let compiled = graph.compile(&options).unwrap();
            assert_eq!(compiled.execution_order(), PASSES, "declared {order:?}");
            let [geometry, pyramid, water] = held.lock().unwrap().map(Option::unwrap);
            assert_eq!(pyramid, geometry, "declared {order:?}");
            assert!(water > geometry, "declared {order:?}");
        }
    }

    #[test]
    fn a_render_desc_draws_a_rectangle_of_its_allocation() {
        // POST-18: the rectangle is what a frame draws, not what is allocated.
        let full = GraphTextureDesc::new(64, 48, Format::Rgba16Float);
        assert_eq!(
            full.with_viewport([64, 48]).viewport,
            None,
            "the whole texture"
        );
        let part = full.with_viewport([40, 30]);
        assert_eq!(part.viewport, Some([40, 30]));
        assert_eq!(part.drawn_size(), [40, 30]);
        assert_eq!(full.drawn_size(), [64, 48]);
        assert_eq!(part.physical(), full);
        assert_eq!(part.bytes(), full.bytes());
        assert_eq!(
            full.with_viewport([99, 0]).viewport,
            Some([64, 1]),
            "clamped inside"
        );
        // Two transients that differ only in their rectangle share an alias slot.
        let mut graph = RenderGraph::new();
        graph.create_texture("a", part);
        graph.create_texture("b", full.with_viewport([20, 10]));
        for (name, write, point) in [
            ("write_a", true, InsertionPoint::MaterialResolve),
            ("read_a", false, InsertionPoint::Lighting),
            ("write_b", true, InsertionPoint::Translucency),
            ("read_b", false, InsertionPoint::PostOpaque),
        ] {
            let texture = if name.ends_with('a') { "a" } else { "b" };
            graph.add_pass(name, point, PassKind::Raster, move |pb| {
                let t = pb.texture(texture).unwrap();
                if write {
                    pb.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                } else {
                    pb.read_texture(t, TextureRead::Sampled);
                    pb.side_effect();
                }
                noop()
            });
        }
        let compiled = graph
            .compile(&CompileOptions {
                alias_transients: true,
                ..options()
            })
            .unwrap();
        let slots = compiled.physical_slots();
        assert_eq!(slots.len(), 1, "one physical texture for both");
        assert_eq!(slots[0].desc, full);
    }

    /// gbuffer -> lighting -> tonemap -> output, plus an unused pass.
    fn deferred_graph() -> RenderGraph {
        let mut graph = RenderGraph::new();
        let output = graph.import_placeholder("scene.output");
        graph.create_texture("gbuffer", desc());
        graph.create_texture("hdr", GraphTextureDesc::new(64, 64, Format::Rgba16Float));
        graph.create_texture("ldr_temp", desc());
        graph.create_texture("unused", desc());
        // Declared out of frame order on purpose: insertion points decide.
        graph.add_pass("tonemap", InsertionPoint::Post, PassKind::Raster, |pb| {
            let hdr = pb.texture("hdr").unwrap();
            pb.read_texture(hdr, TextureRead::Sampled);
            let temp = pb.texture("ldr_temp").unwrap();
            pb.color_target(0, temp, LoadOp::Clear([0.0; 4]), StoreOp::Store);
            noop()
        });
        graph.add_pass(
            "present_copy",
            InsertionPoint::Present,
            PassKind::Copy,
            move |pb| {
                let temp = pb.texture("ldr_temp").unwrap();
                pb.read_texture(temp, TextureRead::Copy);
                pb.write_texture(output, TextureWrite::Copy);
                noop()
            },
        );
        graph.add_pass(
            "gbuffer",
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            |pb| {
                let g = pb.texture("gbuffer").unwrap();
                pb.color_target(0, g, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        graph.add_pass(
            "lighting",
            InsertionPoint::Lighting,
            PassKind::Compute { async_ok: false },
            |pb| {
                let g = pb.texture("gbuffer").unwrap();
                pb.read_texture(g, TextureRead::Sampled);
                let hdr = pb.texture("hdr").unwrap();
                pb.write_texture(hdr, TextureWrite::Storage);
                noop()
            },
        );
        graph.add_pass("orphan", InsertionPoint::Lighting, PassKind::Raster, |pb| {
            let unused = pb.texture("unused").unwrap();
            pb.color_target(0, unused, LoadOp::Clear([0.0; 4]), StoreOp::Store);
            noop()
        });
        graph
    }

    #[test]
    fn passes_run_in_dependency_order_and_unused_ones_are_culled() {
        let compiled = deferred_graph().compile(&options()).unwrap();
        assert_eq!(
            compiled.execution_order(),
            vec!["gbuffer", "lighting", "tonemap", "present_copy"]
        );
        assert_eq!(compiled.culled(), vec!["orphan"]);
        let edges = compiled.edges();
        assert!(edges.contains(&("gbuffer", "lighting")));
        assert!(edges.contains(&("lighting", "tonemap")));
        assert!(edges.contains(&("tonemap", "present_copy")));
    }

    #[test]
    fn transients_with_disjoint_lifetimes_and_equal_descriptions_alias() {
        let compiled = deferred_graph().compile(&options()).unwrap();
        // gbuffer lives [0, 1]; ldr_temp lives [2, 3]; both 64x64 RGBA8: one physical texture.
        let report = compiled.alias_report();
        assert!(
            report
                .slots
                .iter()
                .any(|s| s == &vec!["gbuffer".to_string(), "ldr_temp".to_string()]),
            "{report:?}"
        );
        assert!(report.allocated_bytes < report.transient_bytes);
        assert_eq!(compiled.physical_slots().len(), 2, "gbuffer+ldr_temp, hdr");
        let tonemap = compiled.barriers_for("tonemap");
        assert!(tonemap.iter().any(|b| matches!(
            b,
            GraphBarrier::Aliasing {
                before: Some(_),
                ..
            }
        )));

        let unaliased = deferred_graph()
            .compile(&CompileOptions {
                alias_transients: false,
                ..options()
            })
            .unwrap();
        assert_eq!(unaliased.physical_slots().len(), 3);
        assert_eq!(
            unaliased.alias_report().allocated_bytes,
            unaliased.alias_report().transient_bytes
        );
    }

    #[test]
    fn a_transient_target_loaded_then_sampled_needs_no_storage_usage() {
        let mut graph = RenderGraph::new();
        graph.create_texture(
            "albedo",
            GraphTextureDesc::new(64, 64, Format::Rgba8UnormSrgb),
        );
        let out = graph.create_texture("out", desc());
        graph.export_texture(out, TextureState::ShaderRead);
        graph.add_pass(
            "clear",
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            |pb| {
                let t = pb.texture("albedo").unwrap();
                pb.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        graph.add_pass(
            "load",
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            |pb| {
                let t = pb.texture("albedo").unwrap();
                pb.color_target(0, t, LoadOp::Load, StoreOp::Store);
                noop()
            },
        );
        graph.add_pass("read", InsertionPoint::Lighting, PassKind::Raster, |pb| {
            let t = pb.texture("albedo").unwrap();
            pb.read_texture(t, TextureRead::Sampled);
            let out = pb.texture("out").unwrap();
            pb.color_target(0, out, LoadOp::Clear([0.0; 4]), StoreOp::Store);
            noop()
        });
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(compiled.execution_order(), ["clear", "load", "read"]);
        let slot = compiled
            .physical_slots()
            .iter()
            .find(|s| s.desc.format == Format::Rgba8UnormSrgb)
            .unwrap();
        assert!(slot.usage.contains(TextureUsage::COLOR_TARGET));
        assert!(
            !slot.usage.contains(TextureUsage::STORAGE),
            "{:?}",
            slot.usage
        );
    }

    #[test]
    fn barriers_follow_state_changes_and_split_across_unrelated_passes() {
        let compiled = deferred_graph().compile(&options()).unwrap();
        let lighting = compiled.barriers_for("lighting");
        assert!(
            lighting.iter().any(|b| matches!(
                b,
                GraphBarrier::Texture {
                    before: TextureState::ColorTarget,
                    after: TextureState::ShaderRead,
                    split: SplitPhase::Full,
                    ..
                }
            )),
            "{lighting:?}"
        );
        assert!(lighting.iter().any(|b| matches!(
            b,
            GraphBarrier::Texture {
                before: TextureState::Undefined,
                after: TextureState::StorageWrite,
                ..
            }
        )));

        // A producer and consumer with an unrelated pass between them get a split barrier.
        let mut graph = RenderGraph::new();
        let out = graph.import_placeholder("out");
        let a = graph.create_texture("a", desc());
        let b = graph.create_texture("b", desc());
        graph.add_pass(
            "write_a",
            InsertionPoint::PreDepth,
            PassKind::Raster,
            move |pb| {
                pb.color_target(0, a, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        graph.add_pass(
            "write_b",
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |pb| {
                pb.color_target(0, b, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        graph.add_pass(
            "read_both",
            InsertionPoint::Post,
            PassKind::Raster,
            move |pb| {
                let a = pb.texture("a").unwrap();
                let b = pb.texture("b").unwrap();
                pb.read_texture(a, TextureRead::Sampled);
                pb.read_texture(b, TextureRead::Sampled);
                pb.write_texture(out, TextureWrite::ColorTarget);
                noop()
            },
        );
        let compiled = graph.compile(&options()).unwrap();
        assert!(compiled.barriers_for("write_b").iter().any(|bar| matches!(
            bar,
            GraphBarrier::Texture {
                split: SplitPhase::Begin,
                before: TextureState::ColorTarget,
                after: TextureState::ShaderRead,
                ..
            }
        )));
        let read = compiled.barriers_for("read_both");
        assert!(read.iter().any(|bar| matches!(
            bar,
            GraphBarrier::Texture {
                split: SplitPhase::End,
                ..
            }
        )));
        assert!(read.iter().any(|bar| matches!(
            bar,
            GraphBarrier::Texture {
                split: SplitPhase::Full,
                before: TextureState::ColorTarget,
                after: TextureState::ShaderRead,
                ..
            }
        )));
        let json = compiled.to_json(7);
        assert!(json.starts_with("{\"frame\":7,\"passes\":["));
        assert!(json.contains("(begin)") && json.contains("\"aliased_with\""));
    }

    #[test]
    fn buffer_barriers_cover_write_then_read() {
        let mut graph = RenderGraph::new();
        let args = graph.create_buffer("args", GraphBufferDesc { size: 64 });
        graph.add_pass(
            "cull",
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pb| {
                pb.write_buffer(args, BufferWrite::Storage);
                noop()
            },
        );
        graph.add_pass(
            "draw",
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            |pb| {
                let args = pb.buffer("args").unwrap();
                pb.read_buffer(args, BufferRead::Indirect);
                pb.side_effect();
                noop()
            },
        );
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(
            compiled.barriers_for("draw"),
            &[GraphBarrier::Buffer {
                resource: 0,
                before: AccessScope::SHADER_WRITE,
                after: AccessScope::INDIRECT
            }]
        );
        let usage = compiled.resources()[0].buffer_usage;
        assert!(usage.contains(BufferUsage::STORAGE) && usage.contains(BufferUsage::INDIRECT));
    }

    #[test]
    fn loading_a_colour_target_needs_no_storage_usage() {
        // A pass that draws over what an earlier pass wrote, as the UI does after tonemapping.
        let mut graph = RenderGraph::new();
        let out = graph.create_texture(
            "scene.output",
            GraphTextureDesc::new(8, 8, Format::Rgba8UnormSrgb),
        );
        graph.export_texture(out, TextureState::CopySrc);
        graph.add_pass("tonemap", InsertionPoint::Post, PassKind::Raster, |pb| {
            let out = pb.texture("scene.output").unwrap();
            pb.color_target(0, out, LoadOp::Clear([0.0; 4]), StoreOp::Store);
            noop()
        });
        graph.add_pass("ui", InsertionPoint::Ui, PassKind::Raster, |pb| {
            let out = pb.texture("scene.output").unwrap();
            pb.color_target(0, out, LoadOp::Load, StoreOp::Store);
            noop()
        });
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(compiled.execution_order(), vec!["tonemap", "ui"]);
        let usage = compiled.resources()[0].texture_usage;
        assert!(usage.contains(TextureUsage::COLOR_TARGET));
        assert!(!usage.contains(TextureUsage::STORAGE), "{usage:?}");
    }

    #[test]
    fn hazards_are_reported() {
        let mut graph = RenderGraph::new();
        let out = graph.import_placeholder("out");
        let t = graph.create_texture("t", desc());
        graph.add_pass(
            "first",
            InsertionPoint::PreDepth,
            PassKind::Raster,
            move |pb| {
                pb.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        // Holds the version from before "first" ran: a stale read.
        graph.add_pass("stale", InsertionPoint::Post, PassKind::Raster, move |pb| {
            pb.read_texture(t, TextureRead::Sampled);
            pb.write_texture(out, TextureWrite::ColorTarget);
            noop()
        });
        let error = graph.compile(&options()).err().unwrap();
        assert!(
            matches!(&error, RenderError::GraphInvalid(m) if m.contains("stale")),
            "{error}"
        );

        let mut graph = RenderGraph::new();
        let out = graph.import_placeholder("out");
        graph.add_pass(
            "feedback",
            InsertionPoint::Post,
            PassKind::Raster,
            move |pb| {
                pb.read_texture(out, TextureRead::Sampled);
                pb.write_texture(out, TextureWrite::ColorTarget);
                noop()
            },
        );
        assert!(
            graph.compile(&options()).is_err(),
            "sampling and writing one texture"
        );

        let mut graph = RenderGraph::new();
        graph.create_texture("x", desc());
        graph.create_texture("x", GraphTextureDesc::new(8, 8, Format::R32Float));
        assert!(
            graph.compile(&options()).is_err(),
            "one name, two descriptions"
        );
    }

    #[test]
    fn budget_and_exports() {
        let mut graph = deferred_graph();
        let error = std::mem::take(&mut graph)
            .compile(&CompileOptions {
                transient_budget_bytes: 1000,
                ..options()
            })
            .err()
            .unwrap();
        assert!(matches!(
            error,
            RenderError::TransientBudget { have: 1000, .. }
        ));

        let mut graph = RenderGraph::new();
        let kept = graph.create_texture("kept", desc());
        graph.add_pass(
            "write",
            InsertionPoint::PreDepth,
            PassKind::Raster,
            move |pb| {
                pb.color_target(0, kept, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                noop()
            },
        );
        graph.export_texture(kept, TextureState::ShaderRead);
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(compiled.execution_order(), vec!["write"]);
        assert_eq!(compiled.final_barriers().len(), 1);
        assert!(
            compiled.physical_slots().is_empty(),
            "exports are not aliased"
        );
    }

    #[test]
    fn views_scope_names_and_history_pairs_read_last_frame() {
        let mut graph = RenderGraph::new();
        for view in [ViewId(3), ViewId(4)] {
            graph.begin_view(view);
            let out = graph.import_placeholder("scene.output");
            graph.create_texture("depth", GraphTextureDesc::new(8, 8, Format::Depth32Float));
            let hzb =
                graph.history_texture(view, "hzb", GraphTextureDesc::new(8, 8, Format::R32Float));
            graph.add_pass(
                "depth",
                InsertionPoint::VisibilityBuffer,
                PassKind::Raster,
                move |pb| {
                    pb.read_texture(hzb.previous, TextureRead::Sampled);
                    let depth = pb.texture("depth").unwrap();
                    pb.depth_target(depth, LoadOp::Clear(0.0), StoreOp::Store);
                    noop()
                },
            );
            graph.add_pass(
                "hzb",
                InsertionPoint::PostOpaque,
                PassKind::Compute { async_ok: false },
                move |pb| {
                    let depth = pb.texture("depth").unwrap();
                    pb.read_texture(depth, TextureRead::Sampled);
                    pb.write_texture(hzb.current, TextureWrite::Storage);
                    pb.write_texture(out, TextureWrite::Storage);
                    noop()
                },
            );
            graph.end_view();
        }
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(
            compiled.execution_order(),
            vec!["view3/depth", "view4/depth", "view3/hzb", "view4/hzb"]
        );
        let names: Vec<&str> = compiled
            .resources()
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert!(names.contains(&"view3/depth") && names.contains(&"view4/depth"));
        assert!(names.contains(&"view4/hzb.previous"));
        let depth_barriers = compiled.barriers(0);
        assert!(
            depth_barriers.is_empty()
                || depth_barriers.iter().all(|b| !matches!(
                    b,
                    GraphBarrier::Texture {
                        before: TextureState::Undefined,
                        after: TextureState::ShaderRead,
                        ..
                    }
                )),
            "the previous history keeps its contents"
        );
    }

    #[test]
    fn drawing_over_an_srgb_target_needs_no_barrier_or_storage_usage() {
        // A second pass drawing over an sRGB target must not ask for storage usage, which sRGB
        // formats do not allow.
        let mut graph = RenderGraph::new();
        let target = graph.create_texture(
            "albedo",
            GraphTextureDesc::new(16, 16, Format::Rgba8UnormSrgb),
        );
        graph.export_texture(target, TextureState::ShaderRead);
        for (name, load) in [("clear", LoadOp::Clear([0.0; 4])), ("over", LoadOp::Load)] {
            graph.add_pass(
                name,
                InsertionPoint::VisibilityBuffer,
                PassKind::Raster,
                move |pb| {
                    let t = pb.texture("albedo").unwrap();
                    pb.color_target(0, t, load, StoreOp::Store);
                    noop()
                },
            );
        }
        let compiled = graph.compile(&options()).unwrap();
        assert_eq!(compiled.execution_order(), vec!["clear", "over"]);
        let albedo = &compiled.resources()[0];
        assert!(albedo.texture_usage.contains(TextureUsage::COLOR_TARGET));
        assert!(!albedo.texture_usage.contains(TextureUsage::STORAGE));
        assert!(compiled.barriers_for("over").is_empty());
    }
}
