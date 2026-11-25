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

use std::collections::{HashMap, HashSet};

use crate::binding::{BindGroup, BindGroupDesc};
use crate::pipeline::{CompiledPipeline, PipelineHandle, PipelineStatus};
use crate::query::GpuTimestamp;
use crate::staging::{self, StagingSlice, StagingTextureSlice};
use crate::types::{IndexFormat, LoadOp, StoreOp, TextureAspect, TextureUsage};
use crate::validation::ValidationKind;
use crate::{Buffer, Device, QueueKind, Texture, TextureView, TextureViewDesc};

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

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RenderPassDesc {
    pub label: String,
    pub color: Vec<ColorAttachment>,
    pub depth: Option<DepthAttachment>,
    pub timestamps: Option<PassTimestamps>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ComputePassDesc {
    pub label: String,
    pub timestamps: Option<PassTimestamps>,
}

impl ComputePassDesc {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            timestamps: None,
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
    /// Contents are undefined; any state may follow.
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
    /// `after` starts using memory `before` used.
    Aliasing {
        before: Option<Texture>,
        after: Texture,
    },
}

// ---------- Encoder ----------

/// Counts for one recorded command list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncoderStats {
    pub render_passes: u32,
    pub compute_passes: u32,
    pub draws: u32,
    pub dispatches: u32,
    pub copies: u32,
    /// Draws and dispatches skipped because the pipeline was still compiling or failed.
    pub skipped: u32,
    pub barriers: u32,
    pub validation_errors: u32,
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

enum Pass {
    None,
    Render(Box<wgpu::RenderPass<'static>>),
    Compute(Box<wgpu::ComputePass<'static>>),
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
    texture_states: HashMap<(Texture, u32), TextureState>,
    open_splits: HashSet<(Texture, SubresourceRange)>,
    stats: EncoderStats,
    /// The staging ring's frame at the first `copy_from_staging`.
    staging_frame: Option<u64>,
    passes: Vec<PassMark>,
    /// Readback buffers (`MAP_READ`) it writes, which `Queue::submit` checks against the
    /// in-place reads outstanding then (RHI-27).
    mapped_writes: Vec<wgpu::Buffer>,
}

/// A closed list of commands, ready for [`crate::Queue::submit`].
pub struct CommandList {
    pub(crate) raw: wgpu::CommandBuffer,
    pub(crate) queue: QueueKind,
    stats: EncoderStats,
    /// The staging frame its copies read; `Queue::submit` refuses it in a later frame.
    pub(crate) staging_frame: Option<u64>,
    pub(crate) passes: Vec<PassMark>,
    /// Readback buffers it writes (RHI-27).
    pub(crate) mapped_writes: Vec<wgpu::Buffer>,
}

impl CommandList {
    /// The `wgpu` command buffer, for [`crate::Device::submit_wgpu`] beside a `wgpu` painter's
    /// own buffers.
    pub fn into_wgpu(self) -> wgpu::CommandBuffer {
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
        &self.passes
    }
}

impl CommandEncoder {
    pub(crate) fn new(device: Device, queue: QueueKind, label: &str) -> Self {
        let raw = device
            .raw()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        Self {
            device,
            queue,
            pass: Pass::None,
            raw,
            bound: Bound::None,
            markers: 0,
            pass_markers: 0,
            texture_states: HashMap::new(),
            open_splits: HashSet::new(),
            stats: EncoderStats::default(),
            staging_frame: None,
            passes: Vec::new(),
            mapped_writes: Vec::new(),
        }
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
        if !self.mapped_writes.contains(raw) {
            self.mapped_writes.push(raw.clone());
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
                    if self.device.buffer_desc(buffer).is_none() {
                        self.report(
                            ValidationKind::InvalidHandle,
                            format!("barrier on destroyed buffer {buffer:?}"),
                        );
                    }
                }
                Barrier::Aliasing { before, after } => {
                    for texture in before.into_iter().chain([after]) {
                        if self.device.texture_desc(texture).is_none() {
                            self.report(
                                ValidationKind::InvalidHandle,
                                format!("aliasing barrier on destroyed texture {texture:?}"),
                            );
                        }
                    }
                    for mip in 0..16 {
                        self.texture_states.remove(&(after, mip));
                    }
                }
                Barrier::Texture {
                    texture,
                    range,
                    before,
                    after,
                    split,
                    ..
                } => self.texture_barrier(texture, range, before, after, split),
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
        let Some(desc) = self.device.texture_desc(texture) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("barrier on destroyed texture {texture:?}"),
            );
            return;
        };
        let mips = u32::from(desc.mip_levels.max(1));
        let layers = u32::from(desc.array_layers.max(1)) * desc.extent[2].max(1);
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
            self.report(
                ValidationKind::BarrierMismatch,
                format!(
                    "barrier range {range:?} is outside {} ({mips} mips, {layers} layers)",
                    desc.label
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
        if let Some(usage) = needs
            && !desc.usage.contains(usage)
        {
            self.report(
                ValidationKind::BarrierMismatch,
                format!(
                    "barrier moves {} to {after:?}, but it lacks {usage:?}",
                    desc.label
                ),
            );
        }
        let key = (texture, range);
        match split {
            SplitPhase::Begin => {
                if !self.open_splits.insert(key) {
                    self.report(
                        ValidationKind::BarrierMismatch,
                        format!("split barrier on {} begun twice", desc.label),
                    );
                }
            }
            SplitPhase::End => {
                if !self.open_splits.remove(&key) {
                    self.report(
                        ValidationKind::BarrierMismatch,
                        format!("split barrier on {} ended without a begin", desc.label),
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
            if let Some(current) = self.texture_states.get(&(texture, mip))
                && before != TextureState::Undefined
                && *current != before
            {
                let current = *current;
                self.report(
                    ValidationKind::BarrierMismatch,
                    format!(
                        "barrier on {} mip {mip} expects {before:?} but it is {current:?}",
                        desc.label
                    ),
                );
            }
            self.texture_states.insert((texture, mip), after);
        }
    }

    /// The state the last barrier in this encoder left a mip in.
    pub fn tracked_state(&self, texture: Texture, mip: u32) -> Option<TextureState> {
        self.texture_states.get(&(texture, mip)).copied()
    }

    // ----- passes -----

    /// Starts a render pass. Draw commands go into it until [`Self::end_render_pass`].
    pub fn begin_render_pass(&mut self, desc: &RenderPassDesc) {
        if !self.require_no_pass("begin_render_pass") {
            return;
        }
        self.bound = Bound::None;
        self.pass_markers = 0;
        self.breadcrumb(&desc.label);
        let mut colors = Vec::with_capacity(desc.color.len());
        for attachment in &desc.color {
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
            colors.push((view, resolve, attachment.load, attachment.store));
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
        let color_attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = colors
            .iter()
            .map(|(view, resolve, load, store)| {
                Some(wgpu::RenderPassColorAttachment {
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
                })
            })
            .collect();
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
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.pass = Pass::Render(Box::new(pass.forget_lifetime()));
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
    pub fn begin_compute_pass(&mut self, desc: &ComputePassDesc) {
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
        self.pass = Pass::Compute(Box::new(pass.forget_lifetime()));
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
        let pools: Vec<_> = timestamps
            .begin
            .iter()
            .chain(timestamps.end.iter())
            .map(|ts| ts.pool)
            .collect();
        let Some(pool) = pools.first().copied() else {
            return Ok(None);
        };
        if pools.iter().any(|p| *p != pool) {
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
        let (texture, desc) = match target {
            ViewRef::Texture(texture) => (texture, TextureViewDesc::single(0, 0)),
            ViewRef::Mip {
                texture,
                mip,
                layer,
            } => (texture, TextureViewDesc::single(mip, layer)),
            ViewRef::View(view) => {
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
        let Some(info) = self.device.texture_desc(texture) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("attachment texture {texture:?} was destroyed"),
            );
            return None;
        };
        let usage = if depth {
            TextureUsage::DEPTH_STENCIL
        } else {
            TextureUsage::COLOR_TARGET
        };
        if !info.usage.contains(usage) {
            self.report(
                ValidationKind::EncoderState,
                format!("{} is used as an attachment without {usage:?}", info.label),
            );
            return None;
        }
        self.device.make_view(texture, &desc).ok()
    }

    // ----- state -----

    /// Records a breadcrumb named `name`: every pass records one as it begins, and a list that
    /// only copies can name its work with this. On loss the device reports the passes of the
    /// submits the GPU had not finished.
    pub fn breadcrumb(&mut self, name: &str) {
        self.passes.push(PassMark {
            name: name.to_string(),
            pipelines: Vec::new(),
            dropped: 0,
        });
    }

    /// Binds a pipeline. A pending pipeline skips the following draws or dispatches; a failed
    /// one also logs an error.
    pub fn set_pipeline(&mut self, pipeline: PipelineHandle) {
        if let Some(mark) = self.passes.last_mut()
            && mark.pipelines.last() != Some(&pipeline)
        {
            mark.note(pipeline);
        }
        let result = self.device.pipeline_cache().compiled(pipeline);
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
            (_, Err(PipelineStatus::Pending)) => self.bound = Bound::Skip,
            (_, Err(_)) => {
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
                self.report(
                    ValidationKind::InvalidHandle,
                    format!("transient bind group {}: {err}", desc.label),
                );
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
            Pass::Render(pass) => Some(&mut **pass),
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
        if let Some(pass) = self.draw_pass("draw_indexed_indirect") {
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
        if let Some(pass) = self.draw_pass("multi_draw_indexed_indirect") {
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
            if let Some(pass) = self.draw_pass("draw_indexed_indirect_count") {
                pass.multi_draw_indexed_indirect(&raw, args_offset, max);
            }
            return;
        }
        let Some(count_raw) = self.indirect_buffer(count) else {
            return;
        };
        if let Some(pass) = self.draw_pass("draw_indexed_indirect_count") {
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
        if let Some(pass) = self.draw_pass("draw_indirect") {
            pass.draw_indirect(&raw, offset);
        }
    }

    fn indirect_buffer(&mut self, buffer: Buffer) -> Option<wgpu::Buffer> {
        let Some(desc) = self.device.buffer_desc(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("indirect buffer {buffer:?} was destroyed"),
            );
            return None;
        };
        if !desc.usage.contains(crate::BufferUsage::INDIRECT) {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "{} is used for indirect arguments without INDIRECT",
                    desc.label
                ),
            );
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
            Pass::Compute(pass) => Some(&mut **pass),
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
        let Some(desc) = self.device.buffer_desc(buffer) else {
            return true; // the caller reports the destroyed handle
        };
        let message = if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
            format!("{what}: offset {offset} and size {size} must be multiples of 4")
        } else if offset.checked_add(size).is_none_or(|end| end > desc.size) {
            format!(
                "{what}: {offset}..{} is outside {} ({} bytes)",
                offset.saturating_add(size),
                desc.label,
                desc.size
            )
        } else if !desc.usage.contains(usage) {
            format!("{what}: {} lacks {usage:?}", desc.label)
        } else {
            return true;
        };
        self.report(ValidationKind::EncoderState, message);
        false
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
        let Some(raw) = self.device.buffer_raw(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                "clear_buffer on a destroyed buffer",
            );
            return;
        };
        let capacity = self.device.buffer_desc(buffer).map_or(0, |desc| desc.size);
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
        let Some(src_raw) = self.staging_source(&src.slice()) else {
            return;
        };
        let (Some(desc), Some(texture)) =
            (self.device.texture_desc(dst), self.device.texture_raw(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_staging_to_texture into a destroyed texture",
            );
            return;
        };
        if desc.format != src.format() || region.extent != src.extent() {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "copy_staging_to_texture of {:?} {:?} into {:?} {:?} of {}",
                    src.format(),
                    src.extent(),
                    desc.format,
                    region.extent,
                    desc.label
                ),
            );
            return;
        }
        if let Err(err) = staging::check_texture_upload(&desc, region) {
            self.report(
                ValidationKind::EncoderState,
                format!("copy_staging_to_texture: {err}"),
            );
            return;
        }
        self.staging_frame.get_or_insert(src.slice().frame());
        self.stats.copies += 1;
        self.raw.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &src_raw,
                layout: staging::texel_layout(src),
            },
            staging::raw_image(&texture, region),
            staging::copy_extent(desc.format, region.extent),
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
        if !self.open_splits.is_empty() {
            let open = self.open_splits.len();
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
            passes,
            mapped_writes,
            ..
        } = self;
        CommandList {
            raw: raw.finish(),
            queue,
            stats,
            staging_frame,
            passes,
            mapped_writes,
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
