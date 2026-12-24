//! Command recording.
//!
//! A [`CommandEncoder`] records render passes, compute passes, copies, timestamps and debug
//! markers, then [`CommandEncoder::finish`] closes it into a [`CommandList`] for
//! [`crate::Queue::submit`]. Recording never panics on bad input: a stale handle, a draw outside a
//! render pass, or a barrier that does not match the tracked state is skipped and logged as a
//! [`crate::RhiValidationError`].
//!
//! Barriers are explicit in the API. `wgpu` tracks resource states itself, so on this backend
//! [`CommandEncoder::barriers`] validates the list against what this encoder has seen and then
//! drops it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use crate::binding::{BindGroup, BindGroupDesc};
use crate::pipeline::{CompiledPipeline, ListEnd, PipelineHandle, PipelineUses};
use crate::pipeline_core::Unbound;
use crate::query::GpuTimestamp;
use crate::readback::PendingRead;
use crate::readback_core::READ_UNSUBMITTED;
use crate::staging::{self, StagingSlice, StagingTextureSlice};
use crate::types::{IndexFormat, LoadOp, StoreOp, TextureAspect, TextureUsage};
use crate::validation::{RhiValidationError, ValidationKind};
use crate::{
    Buffer, Device, QueueKind, Readback, RhiError, Texture, TextureView, TimestampPool,
    TimestampReadback,
};

/// Largest push-constant block, as in the spec.
pub const MAX_PUSH_CONSTANT_BYTES: u32 = 128;

/// A texture as a render target or copy region: the whole texture, one mip/layer, or a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewRef {
    /// Mip 0, layer 0.
    Texture(Texture),
    Mip {
        texture: Texture,
        mip: u32,
        layer: u32,
    },
    View(TextureView),
}

impl From<Texture> for ViewRef {
    fn from(texture: Texture) -> Self {
        ViewRef::Texture(texture)
    }
}

impl From<TextureView> for ViewRef {
    fn from(view: TextureView) -> Self {
        ViewRef::View(view)
    }
}

/// A colour attachment of a render pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorAttachment {
    pub target: ViewRef,
    pub resolve: Option<ViewRef>,
    pub load: LoadOp<[f64; 4]>,
    pub store: StoreOp,
}

impl ColorAttachment {
    pub fn clear(target: impl Into<ViewRef>, color: [f64; 4]) -> Self {
        Self {
            target: target.into(),
            resolve: None,
            load: LoadOp::Clear(color),
            store: StoreOp::Store,
        }
    }

    pub fn load(target: impl Into<ViewRef>) -> Self {
        Self {
            target: target.into(),
            resolve: None,
            load: LoadOp::Load,
            store: StoreOp::Store,
        }
    }
}

/// The depth (and optional stencil) attachment of a render pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthAttachment {
    pub target: ViewRef,
    pub load: LoadOp<f32>,
    pub store: StoreOp,
    pub stencil: Option<(LoadOp<u32>, StoreOp)>,
    /// Depth is tested but not written, so it may also be sampled.
    pub read_only: bool,
}

impl DepthAttachment {
    pub fn clear(target: impl Into<ViewRef>, depth: f32) -> Self {
        Self {
            target: target.into(),
            load: LoadOp::Clear(depth),
            store: StoreOp::Store,
            stencil: None,
            read_only: false,
        }
    }

    pub fn load(target: impl Into<ViewRef>) -> Self {
        Self {
            target: target.into(),
            load: LoadOp::Load,
            store: StoreOp::Store,
            stencil: None,
            read_only: false,
        }
    }
}

/// Timestamps written at the start and end of a pass. Both must come from one pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassTimestamps {
    pub begin: Option<GpuTimestamp>,
    pub end: Option<GpuTimestamp>,
}

/// A render pass to begin. The label is borrowed where it can be (REND-56): a pass name the
/// graph already holds costs no allocation; an owned `String` still works through `.into()`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RenderPassDesc<'a> {
    pub label: Cow<'a, str>,
    pub color: Vec<ColorAttachment>,
    pub depth: Option<DepthAttachment>,
    pub timestamps: Option<PassTimestamps>,
}

/// A compute pass to begin; its label is borrowed where it can be, as [`RenderPassDesc`]'s.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ComputePassDesc<'a> {
    pub label: Cow<'a, str>,
    pub timestamps: Option<PassTimestamps>,
}

impl<'a> ComputePassDesc<'a> {
    pub fn new(label: impl Into<Cow<'a, str>>) -> Self {
        Self {
            label: label.into(),
            timestamps: None,
        }
    }

    /// The same description with its label owned, to keep past the borrow it was made from.
    pub fn into_owned(self) -> ComputePassDesc<'static> {
        ComputePassDesc {
            label: Cow::Owned(self.label.into_owned()),
            timestamps: self.timestamps,
        }
    }
}

impl RenderPassDesc<'_> {
    /// The same description with its label owned, to keep past the borrow it was made from.
    pub fn into_owned(self) -> RenderPassDesc<'static> {
        RenderPassDesc {
            label: Cow::Owned(self.label.into_owned()),
            color: self.color,
            depth: self.depth,
            timestamps: self.timestamps,
        }
    }
}

/// Buffer layout of a texture copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferTextureLayout {
    pub offset: u64,
    /// Must be a multiple of 256 for buffer-texture copies.
    pub bytes_per_row: u32,
    pub rows_per_image: u32,
}

/// A box of texels in one mip of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRegion {
    pub mip: u32,
    /// x, y and z (or array layer).
    pub origin: [u32; 3],
    pub extent: [u32; 3],
    pub aspect: TextureAspect,
}

impl TextureRegion {
    /// The whole of mip 0, layer 0 of a `width`×`height` texture.
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            mip: 0,
            origin: [0; 3],
            extent: [width, height, 1],
            aspect: TextureAspect::All,
        }
    }
}

// ---------- Barriers ----------

macro_rules! access_flags {
    ($($flag:ident = $bit:expr,)*) => {
        /// Ways a buffer or the whole GPU memory is accessed, for barriers.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub struct AccessScope(u32);

        impl AccessScope {
            $(pub const $flag: Self = Self(1 << $bit);)*
            pub const NONE: Self = Self(0);

            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn intersects(self, other: Self) -> bool {
                self.0 & other.0 != 0
            }

            pub const fn union(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// True when any bit is a write.
            pub const fn writes(self) -> bool {
                self.0 & (Self::SHADER_WRITE.0 | Self::COPY_DST.0 | Self::HOST_WRITE.0) != 0
            }

            pub fn names(self) -> Vec<&'static str> {
                let mut out = Vec::new();
                $(if self.contains(Self::$flag) { out.push(stringify!($flag)); })*
                out
            }
        }

        impl std::ops::BitOr for AccessScope {
            type Output = Self;
            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }

        impl std::fmt::Debug for AccessScope {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                if self.is_empty() {
                    return f.write_str("NONE");
                }
                f.write_str(&self.names().join("|"))
            }
        }
    };
}

access_flags! {
    VERTEX = 0,
    INDEX = 1,
    INDIRECT = 2,
    UNIFORM = 3,
    SHADER_READ = 4,
    SHADER_WRITE = 5,
    COPY_SRC = 6,
    COPY_DST = 7,
    HOST_READ = 8,
    HOST_WRITE = 9,
}

/// The layout-like state of a texture subresource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureState {
    /// Contents are undefined; any state may follow. As the `before` of a barrier it lets a native
    /// backend discard them, and Vulkan does; `wgpu` keeps them, so code that wants them kept must
    /// name the state the texture is in.
    Undefined,
    ColorTarget,
    DepthWrite,
    DepthRead,
    ShaderRead,
    StorageWrite,
    CopySrc,
    CopyDst,
    Present,
}

/// Mips and layers a barrier covers. `None` counts reach the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubresourceRange {
    pub base_mip: u32,
    pub mip_count: Option<u32>,
    pub base_layer: u32,
    pub layer_count: Option<u32>,
}

impl SubresourceRange {
    pub const ALL: Self = Self {
        base_mip: 0,
        mip_count: None,
        base_layer: 0,
        layer_count: None,
    };

    pub fn mip(mip: u32) -> Self {
        Self {
            base_mip: mip,
            mip_count: Some(1),
            ..Self::ALL
        }
    }
}

/// Which half of a split barrier this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SplitPhase {
    #[default]
    Full,
    Begin,
    End,
}

/// Ownership moving from one queue to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QueueTransfer {
    pub from: QueueKind,
    pub to: QueueKind,
}

/// One synchronisation step, as the render graph computes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Barrier {
    Global {
        before: AccessScope,
        after: AccessScope,
    },
    Buffer {
        buffer: Buffer,
        before: AccessScope,
        after: AccessScope,
        queue_transfer: Option<QueueTransfer>,
    },
    Texture {
        texture: Texture,
        range: SubresourceRange,
        before: TextureState,
        after: TextureState,
        queue_transfer: Option<QueueTransfer>,
        split: SplitPhase,
    },
    /// `after` starts using memory `before` used: the aliasing barrier between two placed
    /// resources that share memory (RHI-10b). `after`'s contents are undefined until written.
    Aliasing {
        before: Option<crate::Placed>,
        after: crate::Placed,
    },
}

// ---------- Encoder ----------

/// Counts for one recorded command list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncoderStats {
    pub render_passes: u32,
    pub compute_passes: u32,
    pub draws: u32,
    /// Indirect draws asked for, at most: the `max` of each multi-draw. A browser runs each as a
    /// call of its own, empty or not (REND-61).
    pub indirect_draws: u32,
    pub dispatches: u32,
    pub copies: u32,
    /// Draws and dispatches skipped because the pipeline was still compiling or failed.
    pub skipped: u32,
    pub barriers: u32,
    pub validation_errors: u32,
    /// Commands skipped because the backend refused a resource they needed, such as a
    /// transient bind group it would not create (REND-54); the first is
    /// [`CommandList::refusal`].
    pub refused: u32,
}

/// The first resource the backend refused while a list was recorded, so the commands that
/// needed it were skipped (REND-54): the pass it was refused in, the resource's label and the
/// backend's message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackendRefusal {
    /// The pass being recorded, or empty outside a pass.
    pub pass: String,
    pub label: String,
    pub message: String,
}

/// The pipelines a [`PassMark`] keeps: the most recently bound ones, the oldest dropped and
/// counted in [`PassMark::dropped`].
pub const MAX_MARK_PIPELINES: usize = 16;

/// A breadcrumb: one pass a command list recorded, with the pipelines it bound, kept by the
/// device per submit so a device loss can say which passes were on the GPU (RHI-08).
/// Recording one costs the pass's label and a handle per pipeline; labels are looked up only
/// when the device is lost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassMark {
    pub name: String,
    /// The last [`MAX_MARK_PIPELINES`] distinct pipelines bound in the pass, oldest first: a
    /// pipeline bound again moves to the end, and the oldest is dropped when a new one would
    /// pass the cap, since the newest are the likeliest to have been running at a loss.
    pub pipelines: Vec<PipelineHandle>,
    /// How many pipelines the cap dropped from [`Self::pipelines`]; 0 when it lists every
    /// distinct pipeline the pass bound (RHI-30).
    pub dropped: u32,
}

impl PassMark {
    /// Makes this mark a copy of `other`, reusing its own name and list (RHI-32).
    pub(crate) fn copy_from(&mut self, other: &PassMark) {
        self.name.clear();
        self.name.push_str(&other.name);
        self.pipelines.clear();
        self.pipelines.extend_from_slice(&other.pipelines);
        self.dropped = other.dropped;
    }

    /// Records a bind of `pipeline`: it becomes the newest, and the oldest goes past the cap.
    /// Allocates only the first [`MAX_MARK_PIPELINES`] times per pass.
    pub(crate) fn note(&mut self, pipeline: PipelineHandle) {
        if let Some(at) = self.pipelines.iter().position(|&p| p == pipeline) {
            self.pipelines.remove(at);
        } else if self.pipelines.len() >= MAX_MARK_PIPELINES {
            self.pipelines.remove(0);
            self.dropped = self.dropped.saturating_add(1);
        }
        self.pipelines.push(pipeline);
    }
}

/// A pass's query set with its begin and end slots.
type PassQueries = Option<(wgpu::QuerySet, Option<u32>, Option<u32>)>;

// Unboxed, so a pass costs no allocation of the RHI's own (RHI-32). The render variant is
// about 1 KiB inline; there is one per encoder, moved only as a pass begins and ends.
#[allow(clippy::large_enum_variant)]
enum Pass {
    None,
    Render(wgpu::RenderPass<'static>),
    Compute(wgpu::ComputePass<'static>),
    /// A pass whose begin failed validation; its commands are skipped.
    Skipped {
        render: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bound {
    None,
    Ready { push_bytes: u32 },
    Skip,
}

/// Most colour attachments a render pass takes: WebGPU's and every backend's limit. A pass
/// with more is a validation error and is skipped.
pub const MAX_COLOR_ATTACHMENTS: usize = 8;

/// An encoder's lists, kept by the device between command lists so recording reuses their
/// memory instead of growing new ones each frame (RHI-32). A list hands its scratch back when
/// it is submitted; one dropped unsubmitted takes its scratch with it.
#[derive(Default)]
pub(crate) struct EncoderScratch {
    /// Breadcrumbs: the first `marks` are this list's passes, the rest are kept from an
    /// earlier list for their names' and pipeline lists' memory.
    passes: Vec<PassMark>,
    marks: usize,
    texture_states: HashMap<(Texture, u32), TextureState>,
    open_splits: HashSet<(Texture, SubresourceRange)>,
    /// Readback buffers (`MAP_READ`) it writes, which `Queue::submit` checks against the
    /// in-place reads outstanding then (RHI-27).
    pub(crate) mapped_writes: Vec<wgpu::Buffer>,
    /// The pipelines it bound, which the pipeline cache keeps until its submit completes
    /// (RHI-25).
    pub(crate) pipelines: PipelineUses,
    /// Its in-stream reads (RHI-26), which its submit settles with its serial; dropped
    /// unsettled, each marks its read abandoned.
    pub(crate) reads: Vec<PendingRead>,
    /// The placed resources it used and the aliasing barriers it recorded, in order, while
    /// the device has placed resources (RHI-10b); `Queue::submit` checks them.
    pub(crate) aliases: Vec<crate::AliasEvent>,
}

impl EncoderScratch {
    /// The passes recorded into it, in order.
    pub(crate) fn marks(&self) -> &[PassMark] {
        &self.passes[..self.marks]
    }

    /// Empties it for the next encoder, keeping its memory. The marks stay as spares, and the
    /// readback buffers are let go so the pool keeps no buffer alive.
    pub(crate) fn reset(&mut self) {
        self.marks = 0;
        self.texture_states.clear();
        self.open_splits.clear();
        self.mapped_writes.clear();
        self.reads.clear();
        self.aliases.clear();
    }
}

/// Records GPU commands. Not `Sync`; one per recording thread.
pub struct CommandEncoder {
    device: Device,
    queue: QueueKind,
    // Field order matters: the pass must drop before the encoder it records into.
    pass: Pass,
    raw: wgpu::CommandEncoder,
    bound: Bound,
    markers: u32,
    pass_markers: u32,
    stats: EncoderStats,
    /// The staging ring's frame at the first `copy_from_staging`.
    staging_frame: Option<u64>,
    scratch: EncoderScratch,
    /// The device had placed resources, and `rhi.validate` was on, when recording began: uses
    /// are noted for the aliasing check (RHI-10b).
    alias_tracking: bool,
    /// The first resource the backend refused (REND-54).
    refusal: Option<Box<BackendRefusal>>,
}

/// A closed list of commands, ready for [`crate::Queue::submit`].
pub struct CommandList {
    pub(crate) raw: wgpu::CommandBuffer,
    pub(crate) queue: QueueKind,
    stats: EncoderStats,
    /// The staging frame its copies read; `Queue::submit` refuses it in a later frame.
    pub(crate) staging_frame: Option<u64>,
    /// Its breadcrumbs and readback writes, returned to the device's pool on submit.
    pub(crate) scratch: EncoderScratch,
    refusal: Option<Box<BackendRefusal>>,
}

impl CommandList {
    /// The first resource the backend refused while this list was recorded, whose commands
    /// were skipped; `None` when [`EncoderStats::refused`] is 0 (REND-54).
    pub fn refusal(&self) -> Option<&BackendRefusal> {
        self.refusal.as_deref()
    }

    /// The `wgpu` command buffer, for [`crate::Device::submit_wgpu`] beside a `wgpu` painter's
    /// own buffers. Submit it next: a pipeline it binds that is released meanwhile is kept
    /// only until the device's next submit completes (RHI-25), and its in-stream reads
    /// ([`CommandEncoder::read_buffer`]) take the device's next submit as theirs (RHI-26).
    pub fn into_wgpu(mut self) -> wgpu::CommandBuffer {
        self.scratch.pipelines.settle(ListEnd::Handed);
        // Its reads' chunks wait for that next submit too, so none is mapped under it (RHI-26).
        for read in self.scratch.reads.drain(..) {
            read.hand();
        }
        self.raw
    }

    pub fn stats(&self) -> EncoderStats {
        self.stats
    }

    pub fn queue(&self) -> QueueKind {
        self.queue
    }

    /// The passes it recorded, in order.
    pub fn passes(&self) -> &[PassMark] {
        self.scratch.marks()
    }
}

impl CommandEncoder {
    pub(crate) fn new(device: Device, queue: QueueKind, label: &str) -> Self {
        let raw = device
            .raw()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        let mut scratch = device.take_encoder_scratch();
        scratch.pipelines.begin(device.pipeline_cache());
        let alias_tracking = device.has_placed() && device.validation_enabled();
        Self {
            alias_tracking,
            device,
            queue,
            pass: Pass::None,
            raw,
            bound: Bound::None,
            markers: 0,
            pass_markers: 0,
            stats: EncoderStats::default(),
            staging_frame: None,
            scratch,
            refusal: None,
        }
    }

    /// The first resource the backend refused so far (REND-54).
    pub fn refusal(&self) -> Option<&BackendRefusal> {
        self.refusal.as_deref()
    }

    /// Notes that the backend refused `label`, so the commands that need it are skipped: counted
    /// in [`EncoderStats::refused`], the first kept with the pass it was refused in, and logged
    /// as `kind` (REND-54).
    fn refuse(&mut self, kind: ValidationKind, label: &str, message: String) {
        self.stats.refused += 1;
        if self.refusal.is_none() {
            let pass = if self.in_pass() {
                self.scratch
                    .marks()
                    .last()
                    .map(|mark| mark.name.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            self.refusal = Some(Box::new(BackendRefusal {
                pass,
                label: label.to_string(),
                message: message.clone(),
            }));
        }
        self.report(kind, format!("transient bind group {label}: {message}"));
    }

    /// Whether a command may write `raw` (RHI-27): not while an in-place read of it is
    /// outstanding, which would fail the whole submit. Refused, it is logged as `EncoderState`
    /// and the command skipped; allowed, a readback buffer is noted for the submit's own check.
    fn writable(&mut self, raw: &wgpu::Buffer, what: &str) -> bool {
        if !raw.usage().contains(wgpu::BufferUsages::MAP_READ) {
            return true;
        }
        if self.device.reading_in_place(raw) {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} writes a buffer with an in-place read outstanding; take or drop the read first"),
            );
            return false;
        }
        if !self.scratch.mapped_writes.contains(raw) {
            self.scratch.mapped_writes.push(raw.clone());
        }
        true
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn stats(&self) -> EncoderStats {
        self.stats
    }

    fn report(&mut self, kind: ValidationKind, message: impl Into<String>) {
        self.stats.validation_errors += 1;
        self.device.report(kind, message);
    }

    fn in_pass(&self) -> bool {
        !matches!(self.pass, Pass::None)
    }

    fn require_no_pass(&mut self, what: &str) -> bool {
        if self.in_pass() {
            self.report(
                ValidationKind::EncoderState,
                format!("{what} inside a pass; end the pass first"),
            );
            return false;
        }
        true
    }

    /// Notes a use of `resource` for the aliasing check, while the device has placed
    /// resources (RHI-10b); otherwise does nothing, so recording without them pays one branch.
    fn alias_use(&mut self, resource: impl Into<crate::Placed>) {
        if self.alias_tracking {
            self.scratch
                .aliases
                .push(crate::AliasEvent::Use(resource.into()));
        }
    }

    // ----- barriers -----

    /// Validates barriers from the render graph. `wgpu` inserts the real barriers itself, so
    /// valid barriers are counted and dropped.
    pub fn barriers(&mut self, barriers: &[Barrier]) {
        if !self.require_no_pass("barriers") {
            return;
        }
        self.stats.barriers += barriers.len() as u32;
        if !self.device.validation_enabled() {
            return;
        }
        for barrier in barriers {
            match *barrier {
                Barrier::Global { .. } => {}
                Barrier::Buffer { buffer, .. } => {
                    self.alias_use(buffer);
                    if self.device.with_buffer_desc(buffer, |_| ()).is_none() {
                        self.report(
                            ValidationKind::InvalidHandle,
                            format!("barrier on destroyed buffer {buffer:?}"),
                        );
                    }
                }
                Barrier::Aliasing { before, after } => {
                    for resource in before.into_iter().chain([after]) {
                        let live = match resource {
                            crate::Placed::Texture(t) => self.device.with_texture_desc(t, |_| ()),
                            crate::Placed::Buffer(b) => self.device.with_buffer_desc(b, |_| ()),
                        };
                        if live.is_none() {
                            self.report(
                                ValidationKind::InvalidHandle,
                                format!("aliasing barrier on destroyed {resource:?}"),
                            );
                        }
                    }
                    if self.alias_tracking {
                        self.scratch
                            .aliases
                            .push(crate::AliasEvent::Activate(after));
                    }
                    if let crate::Placed::Texture(after) = after {
                        for mip in 0..16 {
                            self.scratch.texture_states.remove(&(after, mip));
                        }
                    }
                }
                Barrier::Texture {
                    texture,
                    range,
                    before,
                    after,
                    split,
                    ..
                } => {
                    self.alias_use(texture);
                    self.texture_barrier(texture, range, before, after, split);
                }
            }
        }
    }

    fn texture_barrier(
        &mut self,
        texture: Texture,
        range: SubresourceRange,
        before: TextureState,
        after: TextureState,
        split: SplitPhase,
    ) {
        // What the checks read, without copying the description (its label is a `String`);
        // the label is looked up only for a message.
        let Some((mips, layers, usage)) = self.device.with_texture_desc(texture, |desc| {
            (
                u32::from(desc.mip_levels.max(1)),
                u32::from(desc.array_layers.max(1)) * desc.extent[2].max(1),
                desc.usage,
            )
        }) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("barrier on destroyed texture {texture:?}"),
            );
            return;
        };
        let mip_end = range.base_mip + range.mip_count.unwrap_or(mips - range.base_mip.min(mips));
        let layer_end = range.base_layer
            + range
                .layer_count
                .unwrap_or(layers - range.base_layer.min(layers));
        if range.base_mip >= mips
            || mip_end > mips
            || range.base_layer >= layers
            || layer_end > layers
        {
            let label = self.texture_label(texture);
            self.report(
                ValidationKind::BarrierMismatch,
                format!(
                    "barrier range {range:?} is outside {label} ({mips} mips, {layers} layers)"
                ),
            );
            return;
        }
        let needs = match after {
            TextureState::ColorTarget => Some(TextureUsage::COLOR_TARGET),
            TextureState::DepthWrite | TextureState::DepthRead => Some(TextureUsage::DEPTH_STENCIL),
            TextureState::ShaderRead => Some(TextureUsage::SAMPLED),
            TextureState::StorageWrite => Some(TextureUsage::STORAGE),
            TextureState::CopySrc => Some(TextureUsage::COPY_SRC),
            TextureState::CopyDst => Some(TextureUsage::COPY_DST),
            TextureState::Undefined | TextureState::Present => None,
        };
        if let Some(needed) = needs
            && !usage.contains(needed)
        {
            let label = self.texture_label(texture);
            self.report(
                ValidationKind::BarrierMismatch,
                format!("barrier moves {label} to {after:?}, but it lacks {needed:?}"),
            );
        }
        let key = (texture, range);
        match split {
            SplitPhase::Begin => {
                if !self.scratch.open_splits.insert(key) {
                    let label = self.texture_label(texture);
                    self.report(
                        ValidationKind::BarrierMismatch,
                        format!("split barrier on {label} begun twice"),
                    );
                }
            }
            SplitPhase::End => {
                if !self.scratch.open_splits.remove(&key) {
                    let label = self.texture_label(texture);
                    self.report(
                        ValidationKind::BarrierMismatch,
                        format!("split barrier on {label} ended without a begin"),
                    );
                }
            }
            SplitPhase::Full => {}
        }
        if split == SplitPhase::End {
            // The begin half already checked and moved the state.
            return;
        }
        for mip in range.base_mip..mip_end {
            if let Some(current) = self.scratch.texture_states.get(&(texture, mip))
                && before != TextureState::Undefined
                && *current != before
            {
                let current = *current;
                let label = self.texture_label(texture);
                self.report(
                    ValidationKind::BarrierMismatch,
                    format!(
                        "barrier on {label} mip {mip} expects {before:?} but it is {current:?}"
                    ),
                );
            }
            self.scratch.texture_states.insert((texture, mip), after);
        }
    }

    /// A texture's label for a validation message; only error paths pay for the copy.
    fn texture_label(&self, texture: Texture) -> String {
        self.device
            .with_texture_desc(texture, |desc| desc.label.clone())
            .unwrap_or_else(|| format!("{texture:?}"))
    }

    /// The state the last barrier in this encoder left a mip in.
    pub fn tracked_state(&self, texture: Texture, mip: u32) -> Option<TextureState> {
        self.scratch.texture_states.get(&(texture, mip)).copied()
    }

    // ----- passes -----

    /// Starts a render pass. Draw commands go into it until [`Self::end_render_pass`].
    ///
    /// Records without allocating in the RHI (RHI-32): each attachment's view is the one kept
    /// with its texture ([`crate::Device`] makes it the first time a pass targets that mip and
    /// layer), and the attachment lists live on the stack, up to `MAX_COLOR_ATTACHMENTS`.
    pub fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        if !self.require_no_pass("begin_render_pass") {
            return;
        }
        self.bound = Bound::None;
        self.pass_markers = 0;
        self.breadcrumb(&desc.label);
        if desc.color.len() > MAX_COLOR_ATTACHMENTS {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "render pass {} has {} colour attachments; the limit is {MAX_COLOR_ATTACHMENTS}",
                    desc.label,
                    desc.color.len()
                ),
            );
            self.pass = Pass::Skipped { render: true };
            return;
        }
        type Color = (
            wgpu::TextureView,
            Option<wgpu::TextureView>,
            LoadOp<[f64; 4]>,
            StoreOp,
        );
        let mut colors: [Option<Color>; MAX_COLOR_ATTACHMENTS] = Default::default();
        for (slot, attachment) in colors.iter_mut().zip(&desc.color) {
            let view = match self.attachment_view(attachment.target, false) {
                Some(view) => view,
                None => {
                    self.pass = Pass::Skipped { render: true };
                    return;
                }
            };
            let resolve = match attachment.resolve {
                Some(target) => match self.attachment_view(target, false) {
                    Some(view) => Some(view),
                    None => {
                        self.pass = Pass::Skipped { render: true };
                        return;
                    }
                },
                None => None,
            };
            *slot = Some((view, resolve, attachment.load, attachment.store));
        }
        let depth = match &desc.depth {
            Some(attachment) => match self.attachment_view(attachment.target, true) {
                Some(view) => Some((view, *attachment)),
                None => {
                    self.pass = Pass::Skipped { render: true };
                    return;
                }
            },
            None => None,
        };
        let timestamps = self.pass_timestamps(desc.timestamps).unwrap_or_default();
        let mut color_attachments: [Option<wgpu::RenderPassColorAttachment<'_>>;
            MAX_COLOR_ATTACHMENTS] = Default::default();
        for (raw, color) in color_attachments.iter_mut().zip(&colors) {
            let Some((view, resolve, load, store)) = color else {
                break;
            };
            *raw = Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: resolve.as_ref(),
                ops: wgpu::Operations {
                    load: match load {
                        LoadOp::Load => wgpu::LoadOp::Load,
                        LoadOp::Clear(c) => wgpu::LoadOp::Clear(wgpu::Color {
                            r: c[0],
                            g: c[1],
                            b: c[2],
                            a: c[3],
                        }),
                        LoadOp::DontCare => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    },
                    store: store.to_wgpu(),
                },
            });
        }
        let depth_stencil_attachment =
            depth.as_ref().map(
                |(view, attachment)| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: (!attachment.read_only).then(|| wgpu::Operations {
                        load: match attachment.load {
                            LoadOp::Load => wgpu::LoadOp::Load,
                            LoadOp::Clear(d) => wgpu::LoadOp::Clear(d),
                            LoadOp::DontCare => wgpu::LoadOp::Clear(0.0),
                        },
                        store: attachment.store.to_wgpu(),
                    }),
                    stencil_ops: attachment.stencil.and_then(|(load, store)| {
                        (!attachment.read_only).then(|| wgpu::Operations {
                            load: match load {
                                LoadOp::Load => wgpu::LoadOp::Load,
                                LoadOp::Clear(s) => wgpu::LoadOp::Clear(s),
                                LoadOp::DontCare => wgpu::LoadOp::Clear(0),
                            },
                            store: store.to_wgpu(),
                        })
                    }),
                },
            );
        let timestamp_writes =
            timestamps
                .as_ref()
                .map(|(set, begin, end)| wgpu::RenderPassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: *begin,
                    end_of_pass_write_index: *end,
                });
        let pass = self.raw.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&desc.label),
            color_attachments: &color_attachments[..desc.color.len()],
            depth_stencil_attachment,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.pass = Pass::Render(pass.forget_lifetime());
        self.stats.render_passes += 1;
    }

    pub fn end_render_pass(&mut self) {
        match std::mem::replace(&mut self.pass, Pass::None) {
            Pass::Render(mut pass) => {
                for _ in 0..self.pass_markers {
                    pass.pop_debug_group();
                }
                drop(pass);
            }
            Pass::Skipped { render: true } => {}
            other => {
                self.pass = other;
                self.report(
                    ValidationKind::EncoderState,
                    "end_render_pass without a render pass",
                );
            }
        }
        self.pass_markers = 0;
        self.bound = Bound::None;
    }

    /// Starts a compute pass. Dispatches go into it until [`Self::end_compute_pass`].
    pub fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        if !self.require_no_pass("begin_compute_pass") {
            return;
        }
        self.bound = Bound::None;
        self.pass_markers = 0;
        self.breadcrumb(&desc.label);
        let timestamps = self.pass_timestamps(desc.timestamps).unwrap_or(None);
        let timestamp_writes =
            timestamps
                .as_ref()
                .map(|(set, begin, end)| wgpu::ComputePassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: *begin,
                    end_of_pass_write_index: *end,
                });
        let pass = self.raw.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(&desc.label),
            timestamp_writes,
        });
        self.pass = Pass::Compute(pass.forget_lifetime());
        self.stats.compute_passes += 1;
    }

    pub fn end_compute_pass(&mut self) {
        match std::mem::replace(&mut self.pass, Pass::None) {
            Pass::Compute(mut pass) => {
                for _ in 0..self.pass_markers {
                    pass.pop_debug_group();
                }
                drop(pass);
            }
            Pass::Skipped { render: false } => {}
            other => {
                self.pass = other;
                self.report(
                    ValidationKind::EncoderState,
                    "end_compute_pass without a compute pass",
                );
            }
        }
        self.pass_markers = 0;
        self.bound = Bound::None;
    }

    fn pass_timestamps(&mut self, timestamps: Option<PassTimestamps>) -> Result<PassQueries, ()> {
        let Some(timestamps) = timestamps else {
            return Ok(None);
        };
        if !self.device.caps().timestamps {
            return Ok(None);
        }
        let Some(pool) = timestamps.begin.or(timestamps.end).map(|ts| ts.pool) else {
            return Ok(None);
        };
        if [timestamps.begin, timestamps.end]
            .iter()
            .flatten()
            .any(|ts| ts.pool != pool)
        {
            self.report(
                ValidationKind::EncoderState,
                "pass timestamps must come from one pool",
            );
            return Err(());
        }
        match self.device.query_set(pool) {
            Some((set, count)) => {
                let in_range = |ts: Option<GpuTimestamp>| ts.is_none_or(|ts| ts.index < count);
                if !in_range(timestamps.begin) || !in_range(timestamps.end) {
                    self.report(
                        ValidationKind::InvalidHandle,
                        "timestamp index out of range",
                    );
                    return Err(());
                }
                Ok(Some((
                    set,
                    timestamps.begin.map(|t| t.index),
                    timestamps.end.map(|t| t.index),
                )))
            }
            None => {
                self.report(
                    ValidationKind::InvalidHandle,
                    "timestamp pool was destroyed",
                );
                Err(())
            }
        }
    }

    fn attachment_view(&mut self, target: ViewRef, depth: bool) -> Option<wgpu::TextureView> {
        let (texture, mip, layer) = match target {
            ViewRef::Texture(texture) => (texture, 0, 0),
            ViewRef::Mip {
                texture,
                mip,
                layer,
            } => (texture, mip, layer),
            ViewRef::View(view) => {
                if self.alias_tracking
                    && let Some(texture) = self.device.view_texture(view)
                {
                    self.alias_use(texture);
                }
                return match self.device.view_raw(view) {
                    Some(raw) => Some(raw),
                    None => {
                        self.report(
                            ValidationKind::InvalidHandle,
                            format!("attachment view {view:?} was destroyed"),
                        );
                        None
                    }
                };
            }
        };
        self.alias_use(texture);
        let usage = if depth {
            TextureUsage::DEPTH_STENCIL
        } else {
            TextureUsage::COLOR_TARGET
        };
        let Some(has_usage) = self
            .device
            .with_texture_desc(texture, |info| info.usage.contains(usage))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("attachment texture {texture:?} was destroyed"),
            );
            return None;
        };
        if !has_usage {
            let label = self.texture_label(texture);
            self.report(
                ValidationKind::EncoderState,
                format!("{label} is used as an attachment without {usage:?}"),
            );
            return None;
        }
        self.device.attachment_view(texture, mip, layer).ok()
    }

    // ----- state -----

    /// Records a breadcrumb named `name`: every pass records one as it begins, and a list that
    /// only copies can name its work with this. On loss the device reports the passes of the
    /// submits the GPU had not finished.
    ///
    /// A mark kept from an earlier list is reused, so a steady frame's breadcrumbs allocate
    /// nothing once their names and pipeline lists have grown to fit (RHI-32).
    pub fn breadcrumb(&mut self, name: &str) {
        let scratch = &mut self.scratch;
        match scratch.passes.get_mut(scratch.marks) {
            Some(mark) => {
                mark.name.clear();
                mark.name.push_str(name);
                mark.pipelines.clear();
                mark.dropped = 0;
            }
            None => scratch.passes.push(PassMark {
                name: name.to_owned(),
                pipelines: Vec::new(),
                dropped: 0,
            }),
        }
        scratch.marks += 1;
    }

    /// Binds a pipeline. A pending pipeline skips the following draws or dispatches; a failed
    /// one also logs an error.
    pub fn set_pipeline(&mut self, pipeline: PipelineHandle) {
        let marks = self.scratch.marks;
        if let Some(mark) = self.scratch.passes[..marks].last_mut()
            && mark.pipelines.last() != Some(&pipeline)
        {
            mark.note(pipeline);
        }
        let result = self
            .device
            .pipeline_cache()
            .compiled(pipeline, &mut self.scratch.pipelines);
        match (&mut self.pass, result) {
            (Pass::Render(pass), Ok((CompiledPipeline::Render(raw), push))) => {
                pass.set_pipeline(&raw);
                self.bound = Bound::Ready { push_bytes: push };
            }
            (Pass::Compute(pass), Ok((CompiledPipeline::Compute(raw), push))) => {
                pass.set_pipeline(&raw);
                self.bound = Bound::Ready { push_bytes: push };
            }
            (Pass::Skipped { .. }, _) => self.bound = Bound::Skip,
            (Pass::None, _) => {
                self.report(ValidationKind::EncoderState, "set_pipeline outside a pass");
            }
            (_, Ok(_)) => {
                self.bound = Bound::Skip;
                self.report(
                    ValidationKind::EncoderState,
                    "pipeline kind does not match the open pass",
                );
            }
            (_, Err(Unbound::Pending)) => self.bound = Bound::Skip,
            (_, Err(Unbound::Released)) => {
                self.bound = Bound::Skip;
                self.report(
                    ValidationKind::InvalidHandle,
                    format!("set_pipeline on released pipeline {pipeline:?}"),
                );
            }
            (_, Err(Unbound::Failed)) => {
                self.bound = Bound::Skip;
                let label = self
                    .device
                    .pipeline_cache()
                    .label(pipeline)
                    .unwrap_or_else(|| format!("{pipeline:?}"));
                self.report(
                    ValidationKind::PipelineNotReady,
                    format!("pipeline {label} failed to compile and was bound"),
                );
            }
        }
    }

    pub fn set_bind_group(&mut self, index: u32, group: BindGroup) {
        let Some(raw) = self.device.bind_group_raw(group) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("bind group {group:?} was destroyed"),
            );
            self.bound = Bound::Skip;
            return;
        };
        self.set_raw_bind_group(index, &raw);
    }

    /// Creates a bind group for this pass only and binds it. Use it for per-frame resources
    /// such as render-graph transients; nothing needs destroying afterwards.
    pub fn bind_transient(&mut self, index: u32, desc: &BindGroupDesc) {
        match self.device.create_raw_bind_group(desc) {
            Ok(raw) => self.set_raw_bind_group(index, &raw),
            Err(err) => {
                self.bound = Bound::Skip;
                // A handle that was never made or was destroyed stays `InvalidHandle`; anything
                // else is the backend refusing the group (REND-54).
                let kind = match err {
                    crate::RhiError::InvalidHandle(_) => ValidationKind::InvalidHandle,
                    _ => ValidationKind::Backend,
                };
                self.refuse(kind, &desc.label, err.to_string());
            }
        }
    }

    fn set_raw_bind_group(&mut self, index: u32, raw: &wgpu::BindGroup) {
        match &mut self.pass {
            Pass::Render(pass) => pass.set_bind_group(index, raw, &[]),
            Pass::Compute(pass) => pass.set_bind_group(index, raw, &[]),
            Pass::Skipped { .. } => {}
            Pass::None => self.report(
                ValidationKind::EncoderState,
                "set_bind_group outside a pass",
            ),
        }
    }

    pub fn push_constants(&mut self, data: &[u8]) {
        let Bound::Ready { push_bytes } = self.bound else {
            return;
        };
        if data.len() as u32 > push_bytes
            || data.len() as u32 > MAX_PUSH_CONSTANT_BYTES
            || !data.len().is_multiple_of(4)
        {
            self.report(
                ValidationKind::PushConstants,
                format!(
                    "{} push-constant bytes; the pipeline declares {push_bytes} (max 128, multiple of 4)",
                    data.len()
                ),
            );
            return;
        }
        match &mut self.pass {
            Pass::Render(pass) => pass.set_immediates(0, data),
            Pass::Compute(pass) => pass.set_immediates(0, data),
            _ => {}
        }
    }

    pub fn set_vertex_buffer(&mut self, slot: u32, buffer: Buffer, offset: u64) {
        let Some(raw) = self.render_buffer(buffer, "set_vertex_buffer") else {
            return;
        };
        if let Pass::Render(pass) = &mut self.pass {
            pass.set_vertex_buffer(slot, raw.slice(offset..));
        }
    }

    pub fn set_index_buffer(&mut self, buffer: Buffer, offset: u64, format: IndexFormat) {
        let Some(raw) = self.render_buffer(buffer, "set_index_buffer") else {
            return;
        };
        if let Pass::Render(pass) = &mut self.pass {
            pass.set_index_buffer(raw.slice(offset..), format.to_wgpu());
        }
    }

    pub fn set_viewport(&mut self, x: f32, y: f32, width: f32, height: f32) {
        if let Pass::Render(pass) = &mut self.pass {
            pass.set_viewport(x, y, width, height, 0.0, 1.0);
        }
    }

    pub fn set_scissor(&mut self, x: u32, y: u32, width: u32, height: u32) {
        if let Pass::Render(pass) = &mut self.pass {
            pass.set_scissor_rect(x, y, width, height);
        }
    }

    fn render_buffer(&mut self, buffer: Buffer, what: &str) -> Option<wgpu::Buffer> {
        match &self.pass {
            Pass::Render(_) => {}
            Pass::Skipped { render: true } => return None,
            _ => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} outside a render pass"),
                );
                return None;
            }
        }
        match self.device.buffer_raw(buffer) {
            Some(raw) => Some(raw),
            None => {
                self.bound = Bound::Skip;
                self.report(
                    ValidationKind::InvalidHandle,
                    format!("{what}: buffer {buffer:?} was destroyed"),
                );
                None
            }
        }
    }

    /// The open render pass, if draws may be recorded into it now.
    fn draw_pass(&mut self, what: &str) -> Option<&mut wgpu::RenderPass<'static>> {
        match (&self.pass, self.bound) {
            (Pass::Render(_), Bound::Ready { .. }) => {}
            (Pass::Render(_), Bound::None) => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} without a pipeline"),
                );
                return None;
            }
            (Pass::Render(_), Bound::Skip) | (Pass::Skipped { render: true }, _) => {
                self.stats.skipped += 1;
                return None;
            }
            _ => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} outside a render pass"),
                );
                return None;
            }
        }
        self.stats.draws += 1;
        match &mut self.pass {
            Pass::Render(pass) => Some(pass),
            _ => None,
        }
    }

    /// [`Self::draw_pass`] for up to `max` indirect draws.
    fn indirect_pass(&mut self, what: &str, max: u32) -> Option<&mut wgpu::RenderPass<'static>> {
        self.draw_pass(what)?;
        self.stats.indirect_draws += max;
        match &mut self.pass {
            Pass::Render(pass) => Some(pass),
            _ => None,
        }
    }

    // ----- draws -----

    pub fn draw(
        &mut self,
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    ) {
        if let Some(pass) = self.draw_pass("draw") {
            pass.draw(
                first_vertex..first_vertex + vertex_count,
                first_instance..first_instance + instance_count,
            );
        }
    }

    pub fn draw_indexed(
        &mut self,
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        base_vertex: i32,
        first_instance: u32,
    ) {
        if let Some(pass) = self.draw_pass("draw_indexed") {
            pass.draw_indexed(
                first_index..first_index + index_count,
                base_vertex,
                first_instance..first_instance + instance_count,
            );
        }
    }

    /// One indexed draw whose arguments (`index_count, instance_count, first_index,
    /// base_vertex, first_instance`, 20 bytes) come from `args`.
    pub fn draw_indexed_indirect(&mut self, args: Buffer, offset: u64) {
        let Some(raw) = self.indirect_buffer(args) else {
            return;
        };
        if let Some(pass) = self.indirect_pass("draw_indexed_indirect", 1) {
            pass.draw_indexed_indirect(&raw, offset);
        }
    }

    /// `count` indexed draws with tightly packed 20-byte arguments.
    pub fn multi_draw_indexed_indirect(&mut self, args: Buffer, offset: u64, count: u32) {
        let Some(raw) = self.indirect_buffer(args) else {
            return;
        };
        if count == 0 {
            return;
        }
        if let Some(pass) = self.indirect_pass("multi_draw_indexed_indirect", count) {
            pass.multi_draw_indexed_indirect(&raw, offset, count);
        }
    }

    /// Up to `max` indexed draws; the GPU reads the real count from `count` at `count_offset`.
    /// Without `DeviceCaps::multi_draw_indirect_count` this issues all `max` draws, so callers
    /// must leave unused argument slots with zero instances (GPU culling does).
    pub fn draw_indexed_indirect_count(
        &mut self,
        args: Buffer,
        args_offset: u64,
        count: Buffer,
        count_offset: u64,
        max: u32,
    ) {
        let Some(raw) = self.indirect_buffer(args) else {
            return;
        };
        if max == 0 {
            return;
        }
        if !self.device.caps().multi_draw_indirect_count {
            if let Some(pass) = self.indirect_pass("draw_indexed_indirect_count", max) {
                pass.multi_draw_indexed_indirect(&raw, args_offset, max);
            }
            return;
        }
        let Some(count_raw) = self.indirect_buffer(count) else {
            return;
        };
        if let Some(pass) = self.indirect_pass("draw_indexed_indirect_count", max) {
            pass.multi_draw_indexed_indirect_count(
                &raw,
                args_offset,
                &count_raw,
                count_offset,
                max,
            );
        }
    }

    pub fn draw_indirect(&mut self, args: Buffer, offset: u64) {
        let Some(raw) = self.indirect_buffer(args) else {
            return;
        };
        if let Some(pass) = self.indirect_pass("draw_indirect", 1) {
            pass.draw_indirect(&raw, offset);
        }
    }

    fn indirect_buffer(&mut self, buffer: Buffer) -> Option<wgpu::Buffer> {
        let Some(problem) = self.device.with_buffer_desc(buffer, |desc| {
            (!desc.usage.contains(crate::BufferUsage::INDIRECT)).then(|| {
                format!(
                    "{} is used for indirect arguments without INDIRECT",
                    desc.label
                )
            })
        }) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("indirect buffer {buffer:?} was destroyed"),
            );
            return None;
        };
        if let Some(message) = problem {
            self.report(ValidationKind::EncoderState, message);
            return None;
        }
        self.device.buffer_raw(buffer)
    }

    // ----- compute -----

    fn compute_pass(&mut self, what: &str) -> Option<&mut wgpu::ComputePass<'static>> {
        match (&self.pass, self.bound) {
            (Pass::Compute(_), Bound::Ready { .. }) => {}
            (Pass::Compute(_), Bound::None) => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} without a pipeline"),
                );
                return None;
            }
            (Pass::Compute(_), Bound::Skip) | (Pass::Skipped { render: false }, _) => {
                self.stats.skipped += 1;
                return None;
            }
            _ => {
                self.report(
                    ValidationKind::EncoderState,
                    format!("{what} outside a compute pass"),
                );
                return None;
            }
        }
        self.stats.dispatches += 1;
        match &mut self.pass {
            Pass::Compute(pass) => Some(pass),
            _ => None,
        }
    }

    pub fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        if x == 0 || y == 0 || z == 0 {
            return;
        }
        if let Some(pass) = self.compute_pass("dispatch") {
            pass.dispatch_workgroups(x, y, z);
        }
    }

    /// A dispatch whose group counts (three `u32`) come from `args`.
    pub fn dispatch_indirect(&mut self, args: Buffer, offset: u64) {
        let Some(raw) = self.indirect_buffer(args) else {
            return;
        };
        if let Some(pass) = self.compute_pass("dispatch_indirect") {
            pass.dispatch_workgroups_indirect(&raw, offset);
        }
    }

    // ----- copies -----

    /// Checks a buffer range a copy or clear touches: 4-byte aligned, inside the buffer, with
    /// `usage`. A bad range is logged and the command skipped, so the rest of the submit runs.
    fn check_buffer_range(
        &mut self,
        what: &str,
        buffer: Buffer,
        offset: u64,
        size: u64,
        usage: crate::BufferUsage,
    ) -> bool {
        // A destroyed buffer (`None`) is the caller's to report.
        let Some(message) = self.buffer_range_problem(what, buffer, offset, size, usage) else {
            return true;
        };
        self.report(ValidationKind::EncoderState, message);
        false
    }

    /// What is wrong with a buffer range, as [`Self::check_buffer_range`] checks it.
    fn buffer_range_problem(
        &self,
        what: &str,
        buffer: Buffer,
        offset: u64,
        size: u64,
        usage: crate::BufferUsage,
    ) -> Option<String> {
        let problem = self.device.with_buffer_desc(buffer, |desc| {
            if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
                Some(format!(
                    "{what}: offset {offset} and size {size} must be multiples of 4"
                ))
            } else if offset.checked_add(size).is_none_or(|end| end > desc.size) {
                Some(format!(
                    "{what}: {offset}..{} is outside {} ({} bytes)",
                    offset.saturating_add(size),
                    desc.label,
                    desc.size
                ))
            } else if !desc.usage.contains(usage) {
                Some(format!("{what}: {} lacks {usage:?}", desc.label))
            } else {
                None
            }
        });
        problem.flatten()
    }

    // ----- readback (RHI-26) -----

    /// Logs a refused read as a validation error, counts it, and returns it.
    fn refuse_read(&mut self, kind: ValidationKind, message: String) -> RhiError {
        self.report(kind, message.clone());
        RhiError::Validation(RhiValidationError::new(kind, message))
    }

    /// Copies `size` bytes of `buffer` from `offset` to the CPU at this point in the stream:
    /// the read sees every command recorded before it in this encoder, and every earlier
    /// submit, and nothing recorded after it. It adds no submit: the copy rides in this list,
    /// and the bytes land once the list's submit has finished (take them with
    /// [`Readback::try_take`], calling [`Device::poll`] between tries, or await the read).
    /// [`Readback::serial`] is 0 until the list is submitted; a read whose list is dropped or
    /// refused gives an error at once. Reads recorded in lists before either is submitted can
    /// share a chunk of the ring, which maps once every such list is submitted or dropped: a
    /// read lands after that, and [`Readback::wait`] before it is refused, not a hang.
    ///
    /// `offset` and `size` must be 4-byte aligned and the range inside a `COPY_SRC` buffer,
    /// with no pass open. A `MemoryLocation::Readback` buffer has no `COPY_SRC`: read it with
    /// [`Device::read_buffer_async`]. Misuse is logged as a validation error and returned.
    pub fn read_buffer(
        &mut self,
        buffer: Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        self.device.alive()?;
        self.alias_use(buffer);
        if self.in_pass() {
            return Err(self.refuse_read(
                ValidationKind::EncoderState,
                "read_buffer inside a pass; end the pass first".into(),
            ));
        }
        let Some(raw) = self.device.buffer_raw(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("read_buffer on destroyed buffer {buffer:?}"),
            );
            return Err(RhiError::InvalidHandle(buffer.raw()));
        };
        let problem = if size == 0 {
            Some("read_buffer of 0 bytes".to_string())
        } else {
            self.buffer_range_problem(
                "read_buffer",
                buffer,
                offset,
                size,
                crate::BufferUsage::COPY_SRC,
            )
        };
        if let Some(message) = problem {
            return Err(self.refuse_read(ValidationKind::EncoderState, message));
        }
        self.read_in_stream(&raw, offset, size)
    }

    /// The same as [`Self::read_buffer`] for `count` resolved timestamp slots from `first`, as
    /// nanoseconds on the GPU clock. Resolve them first, earlier in this encoder
    /// ([`Self::resolve_timestamps`]) or in an earlier submit.
    pub fn read_timestamps(
        &mut self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<TimestampReadback, RhiError> {
        self.device.alive()?;
        if self.in_pass() {
            return Err(self.refuse_read(
                ValidationKind::EncoderState,
                "read_timestamps inside a pass; end the pass first".into(),
            ));
        }
        let Some((_, resolve, slots)) = self.device.query_resolve(pool) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("read_timestamps on destroyed pool {pool:?}"),
            );
            return Err(RhiError::InvalidHandle(pool.raw()));
        };
        if count == 0 || first.checked_add(count).is_none_or(|end| end > slots) {
            return Err(self.refuse_read(
                ValidationKind::EncoderState,
                format!("read_timestamps of {count} slots from {first} in a {slots}-slot pool"),
            ));
        }
        let read = self.read_in_stream(&resolve, u64::from(first) * 8, u64::from(count) * 8)?;
        Ok(self.device.timestamp_readback(read))
    }

    /// Places an in-stream slice and records the copy into it here; the list keeps the read
    /// pending until its submit.
    fn read_in_stream(
        &mut self,
        raw: &wgpu::Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        let ring = Arc::clone(self.device.readback_ring());
        let slice = ring.alloc(size, Some(&mut self.raw), |encoder, dst, at| {
            encoder.copy_buffer_to_buffer(raw, offset, dst, at, size);
        })?;
        let serial = Arc::new(AtomicU64::new(READ_UNSUBMITTED));
        self.scratch.reads.push(PendingRead {
            chunk: slice.chunk,
            generation: slice.generation,
            serial: Arc::clone(&serial),
            ring: Some(ring),
        });
        self.stats.copies += 1;
        Ok(self.device.in_stream_readback(slice, size, serial))
    }

    /// Copies `size` bytes between buffers. Offsets and size must be multiples of 4, the
    /// ranges inside `src` (`COPY_SRC`) and `dst` (`COPY_DST`), and the buffers different; a bad
    /// copy is logged as `EncoderState` and skipped.
    pub fn copy_buffer(
        &mut self,
        src: Buffer,
        src_offset: u64,
        dst: Buffer,
        dst_offset: u64,
        size: u64,
    ) {
        if !self.require_no_pass("copy_buffer") || size == 0 {
            return;
        }
        self.alias_use(src);
        self.alias_use(dst);
        let (Some(src_raw), Some(dst_raw)) =
            (self.device.buffer_raw(src), self.device.buffer_raw(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_buffer on a destroyed buffer",
            );
            return;
        };
        if !self.check_buffer_range(
            "copy_buffer source",
            src,
            src_offset,
            size,
            crate::BufferUsage::COPY_SRC,
        ) || !self.check_buffer_range(
            "copy_buffer destination",
            dst,
            dst_offset,
            size,
            crate::BufferUsage::COPY_DST,
        ) {
            return;
        }
        if src == dst {
            self.report(
                ValidationKind::EncoderState,
                "copy_buffer source and destination must be different buffers",
            );
            return;
        }
        if !self.writable(&dst_raw, "copy_buffer") {
            return;
        }
        self.stats.copies += 1;
        self.raw
            .copy_buffer_to_buffer(&src_raw, src_offset, &dst_raw, dst_offset, size);
    }

    pub fn copy_buffer_to_texture(
        &mut self,
        src: Buffer,
        layout: &BufferTextureLayout,
        dst: Texture,
        region: &TextureRegion,
    ) {
        if !self.require_no_pass("copy_buffer_to_texture") {
            return;
        }
        self.alias_use(src);
        self.alias_use(dst);
        let (Some(buffer), Some(texture)) =
            (self.device.buffer_raw(src), self.device.texture_raw(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_buffer_to_texture on a destroyed resource",
            );
            return;
        };
        self.stats.copies += 1;
        self.raw.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: raw_layout(layout),
            },
            raw_image(&texture, region),
            raw_extent(region),
        );
    }

    pub fn copy_texture_to_buffer(
        &mut self,
        src: Texture,
        region: &TextureRegion,
        dst: Buffer,
        layout: &BufferTextureLayout,
    ) {
        if !self.require_no_pass("copy_texture_to_buffer") {
            return;
        }
        self.alias_use(src);
        self.alias_use(dst);
        let (Some(texture), Some(buffer)) =
            (self.device.texture_raw(src), self.device.buffer_raw(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_texture_to_buffer on a destroyed resource",
            );
            return;
        };
        if !self.writable(&buffer, "copy_texture_to_buffer") {
            return;
        }
        self.stats.copies += 1;
        self.raw.copy_texture_to_buffer(
            raw_image(&texture, region),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: raw_layout(layout),
            },
            raw_extent(region),
        );
    }

    /// Copies a region between textures of the same format; `dst_region.extent` is ignored.
    pub fn copy_texture(
        &mut self,
        src: Texture,
        src_region: &TextureRegion,
        dst: Texture,
        dst_region: &TextureRegion,
    ) {
        if !self.require_no_pass("copy_texture") {
            return;
        }
        self.alias_use(src);
        self.alias_use(dst);
        let (Some(src_raw), Some(dst_raw)) =
            (self.device.texture_raw(src), self.device.texture_raw(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_texture on a destroyed texture",
            );
            return;
        };
        self.stats.copies += 1;
        self.raw.copy_texture_to_texture(
            raw_image(&src_raw, src_region),
            raw_image(&dst_raw, dst_region),
            raw_extent(src_region),
        );
    }

    /// Zeroes `size` bytes (to the end with `None`). Offset and size must be multiples of 4 and
    /// inside a `COPY_DST` buffer; a bad clear is logged as `EncoderState` and skipped.
    pub fn clear_buffer(&mut self, buffer: Buffer, offset: u64, size: Option<u64>) {
        if !self.require_no_pass("clear_buffer") {
            return;
        }
        self.alias_use(buffer);
        let Some(raw) = self.device.buffer_raw(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                "clear_buffer on a destroyed buffer",
            );
            return;
        };
        let capacity = self
            .device
            .with_buffer_desc(buffer, |desc| desc.size)
            .unwrap_or(0);
        if offset > capacity {
            self.report(
                ValidationKind::EncoderState,
                "clear_buffer offset is past the buffer's end",
            );
            return;
        }
        let length = size.unwrap_or(capacity - offset);
        if !self.check_buffer_range(
            "clear_buffer",
            buffer,
            offset,
            length,
            crate::BufferUsage::COPY_DST,
        ) {
            return;
        }
        if !self.writable(&raw, "clear_buffer") {
            return;
        }
        self.stats.copies += 1;
        self.raw.clear_buffer(&raw, offset, size);
    }

    /// Writes bytes into a buffer at this point of the command stream, through a staging copy.
    /// The length and offset must be multiples of 4.
    pub fn update_buffer(&mut self, buffer: Buffer, offset: u64, data: &[u8]) {
        if data.is_empty() || !self.require_no_pass("update_buffer") {
            return;
        }
        self.alias_use(buffer);
        if !data.len().is_multiple_of(4) || !offset.is_multiple_of(4) {
            self.report(
                ValidationKind::EncoderState,
                "update_buffer offset and length must be multiples of 4",
            );
            return;
        }
        if self.device.buffer_raw(buffer).is_none() {
            self.report(
                ValidationKind::InvalidHandle,
                "update_buffer on a destroyed buffer",
            );
            return;
        }
        match self.device.staging().write(data, 4) {
            Ok(slice) => self.copy_from_staging(&slice, buffer, offset),
            Err(err) => self.report(ValidationKind::Backend, format!("update_buffer: {err}")),
        }
    }

    /// Copies `src` (its size rounded up to 4) to `dst` at `dst_offset` here in the stream.
    pub fn copy_from_staging(&mut self, src: &StagingSlice, dst: Buffer, dst_offset: u64) {
        if !self.require_no_pass("copy_from_staging") {
            return;
        }
        self.alias_use(dst);
        let Some(src_raw) = self.staging_source(src) else {
            return;
        };
        let Some(dst_raw) = self.device.buffer_raw(dst) else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_from_staging into a destroyed buffer",
            );
            return;
        };
        let size = src.copy_size();
        // Checked (RHI-28): an offset near `u64::MAX` is refused, not wrapped.
        if !dst_offset.is_multiple_of(4)
            || dst_offset
                .checked_add(size)
                .is_none_or(|end| end > dst_raw.size())
        {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "copy_from_staging of {size} bytes at {dst_offset} into a {}-byte buffer \
                     (offset a multiple of 4)",
                    dst_raw.size()
                ),
            );
            return;
        }
        if !self.writable(&dst_raw, "copy_from_staging") {
            return;
        }
        self.staging_frame.get_or_insert(src.frame());
        self.stats.copies += 1;
        self.raw
            .copy_buffer_to_buffer(&src_raw, src.offset(), &dst_raw, dst_offset, size);
    }

    /// Copies a texture slice into `region` of `dst` (the extents must match) here in the stream.
    pub fn copy_staging_to_texture(
        &mut self,
        src: &StagingTextureSlice,
        dst: Texture,
        region: &TextureRegion,
    ) {
        if !self.require_no_pass("copy_staging_to_texture") {
            return;
        }
        self.alias_use(dst);
        let Some(src_raw) = self.staging_source(&src.slice()) else {
            return;
        };
        let checked = self.device.with_texture_desc(dst, |desc| {
            if desc.format != src.format() || region.extent != src.extent() {
                return Err(format!(
                    "copy_staging_to_texture of {:?} {:?} into {:?} {:?} of {}",
                    src.format(),
                    src.extent(),
                    desc.format,
                    region.extent,
                    desc.label
                ));
            }
            staging::check_texture_upload(desc, region)
                .map(|()| desc.format)
                .map_err(|err| format!("copy_staging_to_texture: {err}"))
        });
        let (Some(checked), Some(texture)) = (checked, self.device.texture_raw(dst)) else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_staging_to_texture into a destroyed texture",
            );
            return;
        };
        let format = match checked {
            Ok(format) => format,
            Err(message) => {
                self.report(ValidationKind::EncoderState, message);
                return;
            }
        };
        self.staging_frame.get_or_insert(src.slice().frame());
        self.stats.copies += 1;
        self.raw.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &src_raw,
                layout: staging::texel_layout(src),
            },
            staging::raw_image(&texture, region),
            staging::copy_extent(format, region.extent),
        );
    }

    /// The chunk behind a slice of this frame, or an error recorded.
    fn staging_source(&mut self, slice: &StagingSlice) -> Option<wgpu::Buffer> {
        let frame = self.device.staging().frame();
        if slice.frame() != frame {
            self.report(
                ValidationKind::InvalidHandle,
                format!(
                    "staging slice from frame {} used in frame {frame}",
                    slice.frame()
                ),
            );
            return None;
        }
        let buffer = self.device.staging().slice_buffer(slice);
        if buffer.is_none() {
            self.report(ValidationKind::InvalidHandle, "stale staging slice");
        }
        buffer
    }

    // ----- timestamps and markers -----

    /// Writes a GPU timestamp between passes. Needs `DeviceCaps::timestamps_in_encoders`;
    /// without it the call does nothing.
    pub fn write_timestamp(&mut self, timestamp: GpuTimestamp) {
        if !self.device.caps().timestamps_in_encoders || !self.require_no_pass("write_timestamp") {
            return;
        }
        match self.device.query_set(timestamp.pool) {
            Some((set, count)) if timestamp.index < count => {
                self.raw.write_timestamp(&set, timestamp.index)
            }
            _ => self.report(
                ValidationKind::InvalidHandle,
                "timestamp pool or index is invalid",
            ),
        }
    }

    /// Resolves `count` timestamps from `first` into the pool's buffer for
    /// [`crate::Device::read_timestamps`].
    /// Any `first` works: one that is not a multiple of 32 resolves through the pool's scratch.
    pub fn resolve_timestamps(&mut self, pool: crate::TimestampPool, first: u32, count: u32) {
        if !self.require_no_pass("resolve_timestamps") || count == 0 {
            return;
        }
        match self.device.query_resolve(pool) {
            Some((set, buffer, size))
                if first.checked_add(count).is_some_and(|end| end <= size) =>
            {
                let offset = u64::from(first) * 8;
                if offset.is_multiple_of(wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT) {
                    self.raw
                        .resolve_query_set(&set, first..first + count, &buffer, offset);
                } else if let Some(scratch) = self.device.query_scratch(pool) {
                    // `wgpu` resolves only to 256-byte offsets: resolve to the scratch's start and
                    // copy the values into place.
                    self.raw
                        .resolve_query_set(&set, first..first + count, &scratch, 0);
                    self.raw.copy_buffer_to_buffer(
                        &scratch,
                        0,
                        &buffer,
                        offset,
                        u64::from(count) * 8,
                    );
                }
            }
            _ => self.report(
                ValidationKind::InvalidHandle,
                "resolve_timestamps range is invalid",
            ),
        }
    }

    pub fn begin_marker(&mut self, name: &str) {
        match &mut self.pass {
            Pass::Render(pass) => {
                pass.push_debug_group(name);
                self.pass_markers += 1;
            }
            Pass::Compute(pass) => {
                pass.push_debug_group(name);
                self.pass_markers += 1;
            }
            Pass::Skipped { .. } => {}
            Pass::None => {
                self.raw.push_debug_group(name);
                self.markers += 1;
            }
        }
    }

    pub fn end_marker(&mut self) {
        match &mut self.pass {
            Pass::Render(pass) if self.pass_markers > 0 => {
                pass.pop_debug_group();
                self.pass_markers -= 1;
            }
            Pass::Compute(pass) if self.pass_markers > 0 => {
                pass.pop_debug_group();
                self.pass_markers -= 1;
            }
            Pass::None if self.markers > 0 => {
                self.raw.pop_debug_group();
                self.markers -= 1;
            }
            Pass::Skipped { .. } => {}
            _ => self.report(
                ValidationKind::EncoderState,
                "end_marker without begin_marker",
            ),
        }
    }

    pub fn insert_marker(&mut self, name: &str) {
        match &mut self.pass {
            Pass::Render(pass) => pass.insert_debug_marker(name),
            Pass::Compute(pass) => pass.insert_debug_marker(name),
            Pass::Skipped { .. } => {}
            Pass::None => self.raw.insert_debug_marker(name),
        }
    }

    /// Closes the encoder. An open pass is ended and open markers popped, each with an error.
    pub fn finish(mut self) -> CommandList {
        if self.in_pass() {
            self.report(
                ValidationKind::EncoderState,
                "finish with a pass still open",
            );
            self.pass = Pass::None;
        }
        if !self.scratch.open_splits.is_empty() {
            let open = self.scratch.open_splits.len();
            self.report(
                ValidationKind::BarrierMismatch,
                format!("{open} split barriers begun but never ended"),
            );
        }
        while self.markers > 0 {
            self.raw.pop_debug_group();
            self.markers -= 1;
            self.report(ValidationKind::EncoderState, "marker left open at finish");
        }
        let Self {
            raw,
            stats,
            queue,
            staging_frame,
            scratch,
            refusal,
            ..
        } = self;
        CommandList {
            raw: raw.finish(),
            queue,
            stats,
            staging_frame,
            scratch,
            refusal,
        }
    }

    /// Runs `f` on the open render pass's `wgpu` pass, for a painter written against `wgpu`
    /// itself, such as the studio's `egui` overlay. Does nothing outside a render pass. What
    /// `f` records is not tracked: it must leave the pass's targets as it found their states.
    pub fn with_wgpu_render_pass(&mut self, f: impl FnOnce(&mut wgpu::RenderPass<'static>)) {
        if let Pass::Render(pass) = &mut self.pass {
            f(pass);
        }
    }

    /// The `wgpu` encoder underneath, for a `wgpu` painter's uploads outside any pass (the
    /// studio's `egui` buffers). Commands recorded on it are not tracked.
    pub fn wgpu_encoder_mut(&mut self) -> &mut wgpu::CommandEncoder {
        &mut self.raw
    }
}

fn raw_layout(layout: &BufferTextureLayout) -> wgpu::TexelCopyBufferLayout {
    wgpu::TexelCopyBufferLayout {
        offset: layout.offset,
        bytes_per_row: Some(layout.bytes_per_row),
        rows_per_image: Some(layout.rows_per_image),
    }
}

fn raw_image<'a>(
    texture: &'a wgpu::Texture,
    region: &TextureRegion,
) -> wgpu::TexelCopyTextureInfo<'a> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: region.mip,
        origin: wgpu::Origin3d {
            x: region.origin[0],
            y: region.origin[1],
            z: region.origin[2],
        },
        aspect: match region.aspect {
            TextureAspect::All => wgpu::TextureAspect::All,
            TextureAspect::DepthOnly => wgpu::TextureAspect::DepthOnly,
            TextureAspect::StencilOnly => wgpu::TextureAspect::StencilOnly,
        },
    }
}

fn raw_extent(region: &TextureRegion) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: region.extent[0],
        height: region.extent[1],
        depth_or_array_layers: region.extent[2].max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, TextureDesc};

    fn clear(target: ViewRef, byte: u8) -> RenderPassDesc<'static> {
        let c = f64::from(byte) / 255.0;
        RenderPassDesc {
            label: "clear".into(),
            color: vec![ColorAttachment::clear(target, [c, c, c, 1.0])],
            ..RenderPassDesc::default()
        }
    }

    /// RHI-32: a pass on a mip and layer it targeted before makes no view, and each kept view
    /// still draws into its own mip and layer.
    #[test]
    fn attachment_views_are_kept_per_mip_and_layer() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let texture = device
            .create_texture(
                &TextureDesc::d2(
                    "target",
                    8,
                    8,
                    Format::Rgba8Unorm,
                    TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
                )
                .with_mips(2)
                .with_layers(2),
            )
            .unwrap();
        let mip = |mip, layer| ViewRef::Mip {
            texture,
            mip,
            layer,
        };
        // The whole texture is mip 0, layer 0: one view with `mip(0, 0)`.
        let passes = [
            (ViewRef::Texture(texture), 51),
            (mip(0, 0), 102),
            (mip(1, 1), 153),
            (mip(1, 1), 204),
            (mip(1, 0), 255),
        ];
        for (target, byte) in passes {
            device.submit_with("clear", |encoder| {
                encoder.begin_render_pass(&clear(target, byte));
                encoder.end_render_pass();
            });
        }
        assert_eq!(
            device.attachment_view_count(texture),
            3,
            "one view each for (0, 0), (1, 1) and (1, 0)"
        );
        let first = |mip, layer| device.read_texture(texture, mip, layer).unwrap().bytes[0];
        assert_eq!(first(0, 0), 102);
        assert_eq!(first(1, 1), 204);
        assert_eq!(first(1, 0), 255);
        assert!(device.take_validation_errors().is_empty());
        device.destroy_texture(texture);
        device.wait_idle().unwrap();
        device.collect_garbage();
        assert_eq!(device.attachment_view_count(texture), 0);
    }

    /// POST-32: a copy-only texture gets no view, which Vulkan forbids for it
    /// (VUID-VkImageViewCreateInfo-image-04441), and still takes copies in and out.
    #[test]
    fn a_copy_only_texture_gets_no_view_and_still_copies() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let source = device
            .create_texture(&TextureDesc::d2(
                "source",
                4,
                4,
                Format::Rgba8Unorm,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
            ))
            .unwrap();
        let copy = device
            .create_texture(&TextureDesc::d2(
                "copy",
                4,
                4,
                Format::Rgba8Unorm,
                TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
            ))
            .unwrap();
        assert!(device.has_default_view(source));
        assert!(!device.has_default_view(copy));
        device.submit_with("fill and copy", |encoder| {
            encoder.begin_render_pass(&clear(ViewRef::Texture(source), 153));
            encoder.end_render_pass();
            let region = crate::TextureRegion::full(4, 4);
            encoder.copy_texture(source, &region, copy, &region);
        });
        assert_eq!(device.read_texture(copy, 0, 0).unwrap().bytes[0], 153);
        assert!(device.take_validation_errors().is_empty());
        device.destroy_texture(copy);
        device.destroy_texture(source);
    }

    /// RHI-32: a submitted list's breadcrumbs go back to the device, and the next encoder's
    /// passes take their memory with their own names and no stale pipelines.
    #[test]
    fn reused_breadcrumbs_carry_only_their_own_pass() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let queue = device.queue(QueueKind::Graphics);
        let mut first = device.encoder(QueueKind::Graphics);
        first.breadcrumb("a longer first pass");
        // Not a pipeline the cache knows: logged, and still noted on the breadcrumb.
        first.set_pipeline(PipelineHandle(7));
        first.breadcrumb("second");
        let list = first.finish();
        let names: Vec<&str> = list.passes().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a longer first pass", "second"]);
        assert_eq!(list.passes()[0].pipelines, [PipelineHandle(7)]);
        queue.submit(vec![list], &[], &[]).unwrap();

        let mut next = device.encoder(QueueKind::Graphics);
        next.breadcrumb("b");
        let list = next.finish();
        assert_eq!(
            list.passes(),
            [PassMark {
                name: "b".into(),
                pipelines: Vec::new(),
                dropped: 0,
            }]
        );
        assert_eq!(
            list.scratch.passes.len(),
            2,
            "the first list's marks came back, the second kept as a spare"
        );
        assert!(
            list.scratch.passes[0].name.capacity() >= "a longer first pass".len(),
            "the reused mark kept its name's memory"
        );
        queue.submit(vec![list], &[], &[]).unwrap();
        device.take_validation_errors();
    }

    /// More colour attachments than any backend takes is a validation error: the pass and its
    /// draws are skipped, nothing panics.
    #[test]
    fn too_many_colour_attachments_skip_the_pass() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let texture = device
            .create_texture(&TextureDesc::d2(
                "target",
                4,
                4,
                Format::Rgba8Unorm,
                TextureUsage::COLOR_TARGET,
            ))
            .unwrap();
        let desc = RenderPassDesc {
            label: "wide".into(),
            color: vec![ColorAttachment::load(texture); MAX_COLOR_ATTACHMENTS + 1],
            ..RenderPassDesc::default()
        };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_render_pass(&desc);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
        let list = encoder.finish();
        assert_eq!(list.stats().render_passes, 0);
        assert_eq!(list.stats().skipped, 1);
        let errors = device.take_validation_errors();
        assert!(
            errors.iter().any(|e| e.kind == ValidationKind::EncoderState
                && e.message.contains("colour attachments")),
            "{errors:?}"
        );
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
    }
}
