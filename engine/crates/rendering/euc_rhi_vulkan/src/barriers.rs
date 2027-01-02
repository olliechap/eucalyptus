//! Barriers and image states (RHI-11a): what each [`AccessScope`] and [`TextureState`] means to
//! Vulkan, the state every mip and layer of an image is in, and the barriers that move it.
//!
//! - **Mapping.** [`access_rows`] and [`state_row`] are the whole table: the stages, accesses and
//!   layout of each scope and state. Everything here reads it.
//! - **States.** An image keeps the state each mip and layer rests in between submits
//!   ([`ImageStates`]), read and written under the submit lock. A list cannot know it while it
//!   records, so it notes the state it needs each subresource in first and the one it leaves it
//!   in ([`ImageUse`]). The submit compares them and puts a list of layout moves in front of each
//!   list that needs one ([`plan_moves`]); the new states count only once the submit is made.
//! - **Barriers.** [`CommandEncoder::barriers`] issues what the caller asks for: a barrier's old
//!   layout is the one the list knows, whatever the caller says the state was, so a wrong `before`
//!   is an error in the log and never an invalid layout. A split barrier is an event set at its
//!   begin and waited for at its end.
//! - **Copies, dispatches and passes.** A copy, a dispatch (RHI-12a) or a whole render pass
//!   (RHI-12b) asks for the barrier it needs and no more ([`CommandEncoder::before_uses`]): one for
//!   the first of its kind in a list, one between commands that touch the same bytes, a layout move
//!   where the image is in another state, and one at the list's end for what no barrier of the
//!   caller's covers. A resource the caller moved to the state it is used in needs none.
//! - **No allocations.** What a list tracks lives in buffers that go from list to list
//!   ([`Tracking::clear`]), so recording allocates nothing once frames repeat.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;
use euc_rhi::{
    AccessScope, AliasEvent, Barrier, Buffer, Placed, QueueKind, SplitPhase, SubresourceRange,
    Texture, TextureDesc, TextureDimension, TextureState, TextureUsage, ValidationKind,
};
use vk::{AccessFlags2 as Access, ImageLayout as Layout, PipelineStageFlags2 as Stage};

use crate::command::{CommandEncoder, CommandList, PoolEntry};
use crate::copy::whole_image;
use crate::device::Device;
use crate::swapchain::Presentable;

// ---------- The mapping table ----------

/// The stages and accesses of one side of a barrier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub stages: Stage,
    pub access: Access,
}

impl Scope {
    fn new(stages: Stage, access: Access) -> Self {
        Self { stages, access }
    }

    fn union(self, other: Self) -> Self {
        Self::new(self.stages | other.stages, self.access | other.access)
    }

    /// Everything before a barrier: all stages, with every write made available.
    fn all_before() -> Self {
        Self::new(Stage::ALL_COMMANDS, Access::MEMORY_WRITE)
    }

    /// Everything after a barrier.
    fn all_after() -> Self {
        Self::new(
            Stage::ALL_COMMANDS,
            Access::MEMORY_READ | Access::MEMORY_WRITE,
        )
    }

    /// Every access of the kinds in `kinds` that a queue with the stages `supported` makes. A
    /// barrier there may name no other stage, nor an access only another stage makes.
    fn uses(kinds: Kind, supported: Stage) -> Self {
        kind_rows()
            .into_iter()
            .filter(|(kind, _)| kinds.contains(*kind))
            .map(|(_, row)| Self::new(row.stages & supported, row.access))
            .filter(|row| !row.stages.is_empty())
            .fold(Self::new(Stage::NONE, Access::NONE), Self::union)
    }

    /// The stages of every access of the kinds in `kinds`, and what those write: a read before a
    /// barrier needs only to have finished.
    fn writes(kinds: Kind, supported: Stage) -> Self {
        let written = Access::TRANSFER_WRITE
            | Access::SHADER_STORAGE_WRITE
            | Access::COLOR_ATTACHMENT_WRITE
            | Access::DEPTH_STENCIL_ATTACHMENT_WRITE;
        let all = Self::uses(kinds, supported);
        Self::new(all.stages, all.access & written)
    }
}

/// The shader stages the engine has. Mesh, task and ray stages join with RHI-13's.
fn shaders() -> Stage {
    Stage::VERTEX_SHADER | Stage::FRAGMENT_SHADER | Stage::COMPUTE_SHADER
}

/// What each access flag is on the GPU. `SHADER_WRITE` reads too: a storage binding that is
/// written may be read, and atomics are both.
pub(crate) fn access_rows() -> [(AccessScope, Scope); 10] {
    use AccessScope as A;
    let row = Scope::new;
    [
        (
            A::VERTEX,
            row(Stage::VERTEX_ATTRIBUTE_INPUT, Access::VERTEX_ATTRIBUTE_READ),
        ),
        (A::INDEX, row(Stage::INDEX_INPUT, Access::INDEX_READ)),
        (
            A::INDIRECT,
            row(Stage::DRAW_INDIRECT, Access::INDIRECT_COMMAND_READ),
        ),
        (A::UNIFORM, row(shaders(), Access::UNIFORM_READ)),
        (
            A::SHADER_READ,
            row(
                shaders(),
                Access::SHADER_SAMPLED_READ | Access::SHADER_STORAGE_READ,
            ),
        ),
        (
            A::SHADER_WRITE,
            row(
                shaders(),
                Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE,
            ),
        ),
        (A::COPY_SRC, row(Stage::ALL_TRANSFER, Access::TRANSFER_READ)),
        (
            A::COPY_DST,
            row(Stage::ALL_TRANSFER, Access::TRANSFER_WRITE),
        ),
        (A::HOST_READ, row(Stage::HOST, Access::HOST_READ)),
        (A::HOST_WRITE, row(Stage::HOST, Access::HOST_WRITE)),
    ]
}

/// The kinds of access commands make, as a set: [`AccessScope`]'s flags, and a render pass's
/// attachments, which it has no flags for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Kind(u16);

impl Kind {
    const NONE: Self = Self(0);
    const VERTEX: Self = Self(1);
    const INDEX: Self = Self(1 << 1);
    const INDIRECT: Self = Self(1 << 2);
    const UNIFORM: Self = Self(1 << 3);
    const SHADER_READ: Self = Self(1 << 4);
    const SHADER_WRITE: Self = Self(1 << 5);
    const COPY_SRC: Self = Self(1 << 6);
    const COPY_DST: Self = Self(1 << 7);
    const HOST_READ: Self = Self(1 << 8);
    const HOST_WRITE: Self = Self(1 << 9);
    /// Loading, blending into, storing and resolving a colour target.
    const COLOR: Self = Self(1 << 10);
    const DEPTH_WRITE: Self = Self(1 << 11);
    /// Testing against a depth target no draw of the pass writes.
    const DEPTH_READ: Self = Self(1 << 12);

    /// The kinds of the flags in `access`.
    pub(crate) fn of(access: AccessScope) -> Self {
        use AccessScope as A;
        [
            (A::VERTEX, Self::VERTEX),
            (A::INDEX, Self::INDEX),
            (A::INDIRECT, Self::INDIRECT),
            (A::UNIFORM, Self::UNIFORM),
            (A::SHADER_READ, Self::SHADER_READ),
            (A::SHADER_WRITE, Self::SHADER_WRITE),
            (A::COPY_SRC, Self::COPY_SRC),
            (A::COPY_DST, Self::COPY_DST),
            (A::HOST_READ, Self::HOST_READ),
            (A::HOST_WRITE, Self::HOST_WRITE),
        ]
        .into_iter()
        .filter(|(flag, _)| access.contains(*flag))
        .fold(Self::NONE, |all, (_, kind)| all.union(kind))
    }

    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) const fn writes(self) -> bool {
        self.intersects(
            Self::SHADER_WRITE
                .union(Self::COPY_DST)
                .union(Self::HOST_WRITE)
                .union(Self::COLOR)
                .union(Self::DEPTH_WRITE),
        )
    }
}

/// What each kind of access is on the GPU: the tables' rows.
fn kind_rows() -> [(Kind, Scope); 13] {
    let scope = |state| state_row(state).0;
    let tests = Scope::new(
        Stage::EARLY_FRAGMENT_TESTS | Stage::LATE_FRAGMENT_TESTS,
        Access::DEPTH_STENCIL_ATTACHMENT_READ,
    );
    let flags = access_rows();
    std::array::from_fn(|i| match i {
        0..10 => (Kind::of(flags[i].0), flags[i].1),
        10 => (Kind::COLOR, scope(TextureState::ColorTarget)),
        11 => (Kind::DEPTH_WRITE, scope(TextureState::DepthWrite)),
        _ => (Kind::DEPTH_READ, tests),
    })
}

/// What a texture state is on the GPU: its stages and accesses, the layout, and the usage an
/// image needs to be in that layout.
pub(crate) fn state_row(state: TextureState) -> (Scope, Layout, TextureUsage) {
    let row = Scope::new;
    let depth = Stage::EARLY_FRAGMENT_TESTS | Stage::LATE_FRAGMENT_TESTS;
    match state {
        // Whatever used the memory before, by any name, comes first.
        TextureState::Undefined => (
            Scope::all_before(),
            Layout::UNDEFINED,
            TextureUsage::empty(),
        ),
        // Loads, blending, stores and resolves.
        TextureState::ColorTarget => (
            row(
                Stage::COLOR_ATTACHMENT_OUTPUT,
                Access::COLOR_ATTACHMENT_READ | Access::COLOR_ATTACHMENT_WRITE,
            ),
            Layout::COLOR_ATTACHMENT_OPTIMAL,
            TextureUsage::COLOR_TARGET,
        ),
        TextureState::DepthWrite => (
            row(
                depth,
                Access::DEPTH_STENCIL_ATTACHMENT_READ | Access::DEPTH_STENCIL_ATTACHMENT_WRITE,
            ),
            Layout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            TextureUsage::DEPTH_STENCIL,
        ),
        // Tested against, and sampled in the same pass.
        TextureState::DepthRead => (
            row(
                depth | shaders(),
                Access::DEPTH_STENCIL_ATTACHMENT_READ | Access::SHADER_SAMPLED_READ,
            ),
            Layout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
            TextureUsage::DEPTH_STENCIL,
        ),
        // A storage image a shader only reads is in this state too; see `layout`.
        TextureState::ShaderRead => (
            row(
                shaders(),
                Access::SHADER_SAMPLED_READ | Access::SHADER_STORAGE_READ,
            ),
            Layout::SHADER_READ_ONLY_OPTIMAL,
            TextureUsage::SAMPLED,
        ),
        TextureState::StorageWrite => (
            row(
                shaders(),
                Access::SHADER_STORAGE_READ | Access::SHADER_STORAGE_WRITE,
            ),
            Layout::GENERAL,
            TextureUsage::empty(),
        ),
        TextureState::CopySrc => (
            row(Stage::ALL_TRANSFER, Access::TRANSFER_READ),
            Layout::TRANSFER_SRC_OPTIMAL,
            TextureUsage::COPY_SRC,
        ),
        TextureState::CopyDst => (
            row(Stage::ALL_TRANSFER, Access::TRANSFER_WRITE),
            Layout::TRANSFER_DST_OPTIMAL,
            TextureUsage::COPY_DST,
        ),
        // The presentation engine reads outside any stage: the semaphore orders it. A swapchain's
        // image is in `PRESENT_SRC_KHR` instead (`ImageStates::layout`); that layout needs the
        // swapchain extension on the device, and no other image has a use for it.
        TextureState::Present => (
            row(Stage::ALL_COMMANDS, Access::NONE),
            Layout::GENERAL,
            TextureUsage::empty(),
        ),
    }
}

/// The layout an image of `usage` has in `state`: the table's, or `GENERAL` where that layout
/// needs a usage the image lacks (the log says so, and any image may be in `GENERAL`). A storage
/// image is read in `GENERAL` too, the only layout a storage binding takes, read-only or not. A
/// depth target is sampled in the layout `DepthRead` has, so one descriptor serves both states.
pub(crate) fn layout(state: TextureState, usage: TextureUsage) -> Layout {
    let (_, layout, needs) = state_row(state);
    let storage = state == TextureState::ShaderRead && usage.contains(TextureUsage::STORAGE);
    if storage || !usage.contains(needs) {
        return Layout::GENERAL;
    }
    if state == TextureState::ShaderRead && usage.contains(TextureUsage::DEPTH_STENCIL) {
        return Layout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;
    }
    layout
}

/// The usage `euc_rhi` asks of a texture moved to `state`.
fn needed_usage(state: TextureState) -> TextureUsage {
    match state {
        TextureState::StorageWrite => TextureUsage::STORAGE,
        other => state_row(other).2,
    }
}

/// The scope of `access` on a queue whose stages are `supported`. A flag whose stages the queue
/// lacks widens to all of the queue's work, since no barrier there may name them
/// (VUID-vkCmdPipelineBarrier2-srcStageMask-09673); so does `NONE`, a use the caller does not
/// know.
fn access_scope(access: AccessScope, supported: Stage, side: Side) -> Scope {
    let wide = match side {
        Side::Before => Scope::all_before(),
        Side::After => Scope::all_after(),
    };
    if access.is_empty() {
        return wide;
    }
    let mut out = Scope::new(Stage::NONE, Access::NONE);
    for (flag, row) in access_rows() {
        if access.contains(flag) {
            let stages = row.stages & supported;
            out = out.union(if stages.is_empty() {
                wide
            } else {
                Scope::new(stages, row.access)
            });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

// ---------- Image states ----------

/// The state each mip and layer of an image rests in between submits. Shared by the texture's
/// table entry and whatever may still name the image: lists, pending copies.
#[derive(Debug)]
pub(crate) struct ImageStates {
    pub image: vk::Image,
    usage: TextureUsage,
    whole: vk::ImageSubresourceRange,
    /// Layers as `euc_rhi` counts them for a barrier's range: a volume's slices count.
    counted_layers: u32,
    volume: bool,
    /// Every layer of mip 0, then of mip 1, and so on. Written only under the submit lock.
    rest: Mutex<Vec<TextureState>>,
    /// A swapchain's image: what its submits wait for (RHI-12f).
    pub presentable: Option<Arc<Presentable>>,
}

impl ImageStates {
    /// A new image, in `UNDEFINED`.
    pub(crate) fn new(image: vk::Image, desc: &TextureDesc) -> Arc<Self> {
        Self::of(image, desc, None)
    }

    /// A swapchain's image, in `UNDEFINED`.
    pub(crate) fn presentable(
        image: vk::Image,
        desc: &TextureDesc,
        presentable: Arc<Presentable>,
    ) -> Arc<Self> {
        Self::of(image, desc, Some(presentable))
    }

    fn of(
        image: vk::Image,
        desc: &TextureDesc,
        presentable: Option<Arc<Presentable>>,
    ) -> Arc<Self> {
        let whole = whole_image(desc);
        let count = (whole.level_count * whole.layer_count) as usize;
        let volume = desc.dimension == TextureDimension::D3;
        // Only a volume has slices: a depth in another texture's description means nothing.
        let slices = if volume { desc.extent[2].max(1) } else { 1 };
        Arc::new(Self {
            image,
            usage: desc.usage,
            whole,
            counted_layers: u32::from(desc.array_layers.max(1)) * slices,
            volume,
            rest: Mutex::new(vec![TextureState::Undefined; count]),
            presentable,
        })
    }

    /// The layout the image has in `state`.
    fn layout(&self, state: TextureState) -> Layout {
        if state == TextureState::Present && self.presentable.is_some() {
            return Layout::PRESENT_SRC_KHR;
        }
        layout(state, self.usage)
    }

    /// The image was acquired, so its contents are gone. Under the submit lock.
    pub(crate) fn forget_contents(&self) {
        self.rest().fill(TextureState::Undefined);
    }

    fn rest(&self) -> MutexGuard<'_, Vec<TextureState>> {
        self.rest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn at(&self, mip: u32, layer: u32) -> usize {
        (mip * self.whole.layer_count + layer) as usize
    }

    /// The mips and layers of the image `range` covers, or `None` where it leaves the texture.
    fn covered(&self, range: &SubresourceRange) -> Option<Area> {
        let span = |base: u32, count: Option<u32>, all: u32| {
            let end = match count {
                Some(count) => base.checked_add(count)?,
                None => all,
            };
            (base < all && end <= all).then_some(base..end)
        };
        let mips = span(range.base_mip, range.mip_count, self.whole.level_count)?;
        let layers = span(range.base_layer, range.layer_count, self.counted_layers)?;
        let layers = if self.volume {
            0..1
        } else if range.layer_count.is_none() {
            // A cube has six layers whatever its description says.
            layers.start..self.whole.layer_count
        } else {
            layers
        };
        Some(Area { mips, layers })
    }

    /// The states the image rests in, for tests.
    #[cfg(test)]
    pub(crate) fn resting(&self) -> Vec<TextureState> {
        self.rest().clone()
    }
}

/// A rectangle of an image's mips and layers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub mips: Range<u32>,
    pub layers: Range<u32>,
}

impl Area {
    pub(crate) fn of(layers: &vk::ImageSubresourceLayers) -> Self {
        Self {
            mips: layers.mip_level..layers.mip_level + 1,
            layers: layers.base_array_layer..layers.base_array_layer + layers.layer_count,
        }
    }

    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        let meet = |a: &Range<u32>, b: &Range<u32>| a.start < b.end && b.start < a.end;
        meet(&self.mips, &other.mips) && meet(&self.layers, &other.layers)
    }

    fn each(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.mips
            .clone()
            .flat_map(|mip| self.layers.clone().map(move |layer| (mip, layer)))
    }
}

/// Splits `area` into rectangles whose subresources all have the same `Some` value; those with
/// `None` are left out. Whole mips with the same value are joined. Added to `out`, which starts
/// empty.
fn rectangles<T: Copy + PartialEq>(
    area: &Area,
    out: &mut Vec<(Area, T)>,
    value: impl Fn(u32, u32) -> Option<T>,
) {
    for mip in area.mips.clone() {
        let mut layer = area.layers.start;
        while layer < area.layers.end {
            let start = layer;
            let this = value(mip, layer);
            while layer < area.layers.end && value(mip, layer) == this {
                layer += 1;
            }
            let Some(this) = this else { continue };
            let layers = start..layer;
            let above = out
                .iter_mut()
                .find(|(a, v)| a.mips.end == mip && a.layers == layers && *v == this);
            match above {
                Some((a, _)) => a.mips.end += 1,
                None => out.push((
                    Area {
                        mips: mip..mip + 1,
                        layers,
                    },
                    this,
                )),
            }
        }
    }
}

/// What a list does to one subresource.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sub {
    /// The state it must be in when the list starts; `None` when the list does not mind, because
    /// it does not touch it or discards its contents first.
    first: Option<TextureState>,
    /// The state the list has it in now, and leaves it in; `None` until the list touches it.
    now: Option<TextureState>,
}

/// A list's use of one image.
#[derive(Debug)]
pub(crate) struct ImageUse {
    states: Arc<ImageStates>,
    subs: Vec<Sub>,
}

/// One image barrier, as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Move {
    image: vk::Image,
    aspects: vk::ImageAspectFlags,
    area: Area,
    old: Layout,
    new: Layout,
    src: Scope,
    dst: Scope,
}

impl Move {
    fn new(
        states: &ImageStates,
        area: Area,
        (old, new): (TextureState, TextureState),
        src: Scope,
        dst: Scope,
    ) -> Self {
        Self {
            image: states.image,
            aspects: states.whole.aspect_mask,
            area,
            old: states.layout(old),
            new: states.layout(new),
            src,
            dst,
        }
    }

    fn raw(&self) -> vk::ImageMemoryBarrier2<'static> {
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(self.src.stages)
            .src_access_mask(self.src.access)
            .dst_stage_mask(self.dst.stages)
            .dst_access_mask(self.dst.access)
            .old_layout(self.old)
            .new_layout(self.new)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: self.aspects,
                base_mip_level: self.area.mips.start,
                level_count: self.area.mips.end - self.area.mips.start,
                base_array_layer: self.area.layers.start,
                layer_count: self.area.layers.end - self.area.layers.start,
            })
    }
}

fn memory_barrier(src: Scope, dst: Scope) -> vk::MemoryBarrier2<'static> {
    vk::MemoryBarrier2::default()
        .src_stage_mask(src.stages)
        .src_access_mask(src.access)
        .dst_stage_mask(dst.stages)
        .dst_access_mask(dst.access)
}

// ---------- Uses ----------

/// A box of bytes or texels: a buffer range is `[start, 0, 0]` to `[end, 1, 1]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    lo: [u64; 3],
    hi: [u64; 3],
}

impl Span {
    pub(crate) fn bytes(offset: u64, size: u64) -> Self {
        Self {
            lo: [offset, 0, 0],
            hi: [offset.saturating_add(size), 1, 1],
        }
    }

    pub(crate) fn texels(offset: vk::Offset3D, extent: vk::Extent3D) -> Self {
        // Offsets were checked to lie in the mip, so none is negative.
        let lo = [offset.x, offset.y, offset.z].map(|v| u64::from(v.unsigned_abs()));
        let size = [extent.width, extent.height, extent.depth].map(u64::from);
        Self {
            lo,
            hi: [lo[0] + size[0], lo[1] + size[1], lo[2] + size[2]],
        }
    }

    /// All of a mip and layer, as a shader binding uses it.
    pub(crate) fn everything() -> Self {
        Self {
            lo: [0; 3],
            hi: [u64::MAX; 3],
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|i| self.lo[i] < other.hi[i] && other.lo[i] < self.hi[i])
    }

    /// The box around both. It may hold bytes neither does, which costs a barrier and never misses
    /// one.
    pub(crate) fn join(self, other: Self) -> Self {
        Self {
            lo: std::array::from_fn(|i| other.lo[i].min(self.lo[i])),
            hi: std::array::from_fn(|i| other.hi[i].max(self.hi[i])),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum UseKey {
    Buffer(vk::Buffer),
    Image(vk::Image, u32, u32),
}

/// The accesses commands make, in the classes a barrier orders whole: copies (clears and fills too),
/// shaders with what the GPU reads for them (arguments, vertices and indices), and the attachments
/// of render passes.
const COPIES: Kind = Kind::COPY_SRC.union(Kind::COPY_DST);
const SHADERS: Kind = Kind::UNIFORM
    .union(Kind::SHADER_READ)
    .union(Kind::SHADER_WRITE)
    .union(Kind::INDIRECT)
    .union(Kind::VERTEX)
    .union(Kind::INDEX);
const TARGETS: Kind = Kind::COLOR.union(Kind::DEPTH_WRITE).union(Kind::DEPTH_READ);
const EVERY_USE: Kind = COPIES.union(SHADERS).union(TARGETS);

/// The whole classes `kinds` touches.
fn classes(kinds: Kind) -> Kind {
    [COPIES, SHADERS, TARGETS]
        .into_iter()
        .filter(|class| kinds.intersects(*class))
        .fold(Kind::NONE, Kind::union)
}

/// Bytes a list's commands read or wrote with one kind of access, and what is ordered after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    /// One of `EVERY_USE`'s kinds.
    by: Kind,
    span: Span,
    /// The accesses a barrier has ordered after it, and shown it to if it is a write.
    seen: Kind,
    /// Nothing the caller recorded orders it before what comes after the list.
    open: bool,
}

/// What a list has done to one buffer or subresource.
#[derive(Clone, Debug, Default)]
struct Touched {
    held: Vec<Held>,
    /// The accesses the caller's barriers ordered whatever came before the list ahead of.
    ready: Kind,
}

impl Touched {
    /// Joins what no longer differs and drops what nothing waits for.
    fn compact(&mut self) {
        let mut kept = 0;
        for at in 0..self.held.len() {
            let held = self.held[at];
            if held.seen.contains(EVERY_USE) && !held.open {
                continue;
            }
            let same = |k: &&mut Held| (k.by, k.seen, k.open) == (held.by, held.seen, held.open);
            match self.held[..kept].iter_mut().find(same) {
                Some(k) => k.span = k.span.join(held.span),
                None => {
                    self.held[kept] = held;
                    kept += 1;
                }
            }
        }
        self.held.truncate(kept);
    }

    /// The caller put a barrier from `before` to `after` on it.
    fn ordered(&mut self, before: Kind, after: Kind) {
        for held in &mut self.held {
            // A read needs only to have finished, so any access of its stage covers it.
            let covered = before.is_empty()
                || before.contains(held.by)
                || (!held.by.writes() && before.intersects(stage_of(held.by)));
            if covered {
                let shown = if after.is_empty() { EVERY_USE } else { after };
                held.seen = held.seen.union(shown);
                held.open = false;
            }
        }
        self.compact();
        self.ready = self.ready.union(after);
    }

    /// The kinds of access `access` to `span` must wait for.
    fn conflicts(&self, span: &Span, access: Kind) -> Kind {
        self.held
            .iter()
            .filter(|held| {
                (held.by.writes() || access.writes())
                    && !held.seen.contains(access)
                    && held.span.overlaps(span)
            })
            .fold(Kind::NONE, |all, held| all.union(held.by))
    }

    fn add(&mut self, span: Span, access: Kind) {
        self.held.push(Held {
            by: access,
            span,
            seen: Kind::NONE,
            open: true,
        });
        self.compact();
    }
}

/// The accesses made in the same stages as `access`.
fn stage_of(access: Kind) -> Kind {
    const DEPTH: Kind = Kind::DEPTH_WRITE.union(Kind::DEPTH_READ);
    const STAGES: [Kind; 3] = [
        COPIES,
        Kind::UNIFORM
            .union(Kind::SHADER_READ)
            .union(Kind::SHADER_WRITE),
        DEPTH,
    ];
    STAGES
        .into_iter()
        .find(|stage| stage.contains(access))
        .unwrap_or(access)
}

/// What a list's copies, dispatches and passes have done, as far as barriers go.
#[derive(Debug, Default)]
pub(crate) struct Uses {
    /// Everything before the list, and before the last barrier that set this, is ordered ahead of
    /// these accesses from now on. What the list itself did since is in `done`.
    ready: Kind,
    done: HashMap<UseKey, Touched>,
    /// Emptied lists of `done`'s, for the next entries.
    spare: Vec<Vec<Held>>,
}

impl Uses {
    /// What the list did to `key`, starting with nothing.
    fn touched(&mut self, key: UseKey) -> &mut Touched {
        self.done.entry(key).or_insert_with(|| Touched {
            held: self.spare.pop().unwrap_or_default(),
            ready: Kind::NONE,
        })
    }

    fn clear(&mut self) {
        self.ready = Kind::NONE;
        for (_, mut touched) in self.done.drain() {
            touched.held.clear();
            self.spare.push(touched.held);
        }
    }

    /// A barrier ordered every use so far by one of `by` ahead of every use by one of `ahead_of`.
    fn settle(&mut self, by: Kind, ahead_of: Kind) {
        for touched in self.done.values_mut() {
            for held in touched.held.iter_mut().filter(|h| by.contains(h.by)) {
                held.seen = held.seen.union(ahead_of);
            }
            touched.compact();
        }
    }

    /// The kinds of access no barrier of the caller's covers that must finish before what follows
    /// the list: every copy, and what shaders and passes write.
    fn open(&self) -> Kind {
        self.done
            .values()
            .flat_map(|touched| &touched.held)
            .filter(|held| held.open && (held.by.writes() || COPIES.contains(held.by)))
            .fold(Kind::NONE, |all, held| all.union(held.by))
    }
}

/// One buffer range or image area a command, or a whole render pass, uses in one way.
#[derive(Clone, Debug)]
pub(crate) enum Use {
    Buffer {
        buffer: vk::Buffer,
        span: Span,
        access: AccessScope,
    },
    Image {
        states: Arc<ImageStates>,
        area: Area,
        span: Span,
        access: AccessScope,
    },
    /// An attachment, in the state the pass has it in: `ColorTarget`, `DepthWrite` or `DepthRead`.
    /// Ahead of the pass's other uses, so a depth target it samples as well stays in `DepthRead`.
    Attachment {
        states: Arc<ImageStates>,
        area: Area,
        state: TextureState,
    },
}

impl Use {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Use::Buffer { access, .. } | Use::Image { access, .. } => Kind::of(*access),
            Use::Attachment { state, .. } => match state {
                TextureState::ColorTarget => Kind::COLOR,
                TextureState::DepthRead => Kind::DEPTH_READ,
                _ => Kind::DEPTH_WRITE,
            },
        }
    }

    /// The part of an image it uses, and the state it uses it in.
    pub(crate) fn image(&self) -> Option<(&Arc<ImageStates>, &Area, TextureState)> {
        match self {
            Use::Buffer { .. } => None,
            Use::Image {
                states,
                area,
                access,
                ..
            } => Some((states, area, used_in(*access))),
            Use::Attachment {
                states,
                area,
                state,
            } => Some((states, area, *state)),
        }
    }
}

/// The state an image is used in for `access`.
pub(crate) fn used_in(access: AccessScope) -> TextureState {
    match access {
        AccessScope::COPY_SRC => TextureState::CopySrc,
        AccessScope::COPY_DST => TextureState::CopyDst,
        AccessScope::SHADER_WRITE => TextureState::StorageWrite,
        _ => TextureState::ShaderRead,
    }
}

/// The accesses an image moved to `state` is ready for.
fn readied(state: TextureState) -> Kind {
    match state {
        TextureState::CopySrc => Kind::COPY_SRC,
        TextureState::CopyDst => Kind::COPY_DST,
        TextureState::ShaderRead => Kind::SHADER_READ,
        TextureState::StorageWrite => Kind::SHADER_WRITE,
        TextureState::ColorTarget => Kind::COLOR,
        TextureState::DepthWrite => Kind::DEPTH_WRITE.union(Kind::DEPTH_READ),
        TextureState::DepthRead => Kind::DEPTH_READ.union(Kind::SHADER_READ),
        TextureState::Undefined | TextureState::Present => Kind::NONE,
    }
}

// ---------- The encoder ----------

/// A split barrier begun in a list and not yet ended by the caller.
#[derive(Debug)]
struct Split {
    texture: Texture,
    range: SubresourceRange,
    moves: Vec<Move>,
    /// Set at the begin; `None` when no event could be had, and the end is a whole barrier.
    event: Option<vk::Event>,
    /// Already waited for, because something used the texture before the caller's end.
    settled: bool,
}

/// What an encoder knows of barriers.
#[derive(Default)]
pub(crate) struct Tracking {
    pub images: Vec<ImageUse>,
    /// Where each image is in `images`.
    index: HashMap<vk::Image, usize>,
    pub uses: Uses,
    splits: Vec<Split>,
    /// The state the last barrier left each mip in, for the checks.
    states: HashMap<(Texture, u32), TextureState>,
    /// Emptied buffers, for the next images, splits and barriers.
    spare_subs: Vec<Vec<Sub>>,
    spare_moves: Vec<Vec<Move>>,
    rects: Vec<(Area, Option<TextureState>)>,
    elsewhere: Vec<(Area, TextureState)>,
    batch: Batch,
    /// What was recorded, for tests.
    #[cfg(test)]
    issued: Vec<Issued>,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
enum Issued {
    Barrier(Batch),
    Set(Vec<Move>),
    Wait(Vec<Move>),
}

impl Tracking {
    /// Forgets the list, and keeps what holds nothing for the next one.
    pub(crate) fn clear(&mut self) {
        for mut image in self.images.drain(..) {
            image.subs.clear();
            self.spare_subs.push(image.subs);
        }
        self.index.clear();
        self.uses.clear();
        self.states.clear();
        for split in self.splits.drain(..) {
            self.spare_moves.push(split.moves);
        }
        #[cfg(test)]
        self.issued.clear();
    }

    fn image(&mut self, states: &Arc<ImageStates>) -> &mut ImageUse {
        let at = *self.index.entry(states.image).or_insert_with(|| {
            let count = (states.whole.level_count * states.whole.layer_count) as usize;
            let mut subs = self.spare_subs.pop().unwrap_or_default();
            subs.resize(count, Sub::default());
            self.images.push(ImageUse {
                states: Arc::clone(states),
                subs,
            });
            self.images.len() - 1
        });
        &mut self.images[at]
    }

    /// An empty list of moves.
    fn moves(&mut self) -> Vec<Move> {
        let mut moves = self.spare_moves.pop().unwrap_or_default();
        moves.clear();
        moves
    }

    /// Adds to `moves` the barriers that take `area` to `after`, and takes the list's new view of
    /// it. `before` is what the caller says the state is. The old layout is the one the list knows,
    /// so `before` sets it only for a subresource the list has not touched, and the submit makes
    /// sure of it then.
    fn move_image(
        &mut self,
        states: &Arc<ImageStates>,
        area: &Area,
        before: TextureState,
        after: TextureState,
        moves: &mut Vec<Move>,
    ) {
        let mut rects = std::mem::take(&mut self.rects);
        let image = self.image(states);
        let discard = before == TextureState::Undefined;
        rectangles(area, &mut rects, |mip, layer| {
            Some(image.subs[states.at(mip, layer)].now)
        });
        moves.extend(rects.drain(..).map(|(area, now)| {
            let old = if discard {
                before
            } else {
                now.unwrap_or(before)
            };
            // Every use the list made of it since its last barrier was in the state it knows.
            let mut src = state_row(now.unwrap_or(before)).0;
            if !discard {
                src = src.union(state_row(before).0);
            }
            Move::new(states, area, (old, after), src, state_row(after).0)
        }));
        for (mip, layer) in area.each() {
            let sub = &mut image.subs[states.at(mip, layer)];
            if sub.now.is_none() && !discard {
                sub.first = Some(before);
            }
            sub.now = Some(after);
        }
        self.rects = rects;
        for (mip, layer) in area.each() {
            // What the list did to it is ordered by the move; what comes next is `after`'s.
            let touched = self.uses.touched(UseKey::Image(states.image, mip, layer));
            touched.held.clear();
            touched.ready = readied(after);
        }
    }

    /// The caller activated a placed image: its contents, and its layout, are nobody's.
    fn discard(&mut self, states: &Arc<ImageStates>) {
        for sub in &mut self.image(states).subs {
            sub.now = Some(TextureState::Undefined);
        }
    }
}

/// Barriers of one call, issued together unless one depends on another.
#[derive(Clone, Debug, Default, PartialEq)]
struct Batch {
    global: Option<(Scope, Scope)>,
    buffers: Vec<(vk::Buffer, Scope, Scope)>,
    images: Vec<Move>,
}

/// Barriers of each kind in one command. Vulkan's structures hold pointers, so cannot wait in a
/// list's buffers: they are made on the stack, this many at a time.
const BATCH: usize = 16;

/// Runs `f` on the raw barriers of `moves`, on the stack where they are few.
fn with_raw<R>(moves: &[Move], f: impl FnOnce(&[vk::ImageMemoryBarrier2<'_>]) -> R) -> R {
    if moves.len() > BATCH {
        return f(&moves.iter().map(Move::raw).collect::<Vec<_>>());
    }
    let mut images = [vk::ImageMemoryBarrier2::default(); BATCH];
    for (raw, one) in images.iter_mut().zip(moves) {
        *raw = one.raw();
    }
    f(&images[..moves.len()])
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.global.is_none() && self.buffers.is_empty() && self.images.is_empty()
    }

    fn clear(&mut self) {
        self.global = None;
        self.buffers.clear();
        self.images.clear();
    }

    /// Whether a barrier that waits for `src` must come after one already in the batch: barriers
    /// of one command are not ordered against each other. `resource` says whether one names the
    /// same resource; a global one names them all.
    fn chains(&self, src: Scope, global: bool, resource: bool) -> bool {
        let meets = |dst: &Scope| {
            let all = Stage::ALL_COMMANDS;
            dst.stages.intersects(src.stages)
                || dst.stages.contains(all)
                || src.stages.contains(all)
        };
        resource
            || self.global.as_ref().is_some_and(|(_, dst)| meets(dst))
            || (global
                && (self.buffers.iter().any(|(_, _, dst)| meets(dst))
                    || self.images.iter().any(|m| meets(&m.dst))))
    }
}

impl CommandEncoder {
    /// Issues the render graph's barriers: each `Global`, `Buffer` and `Texture` barrier with the
    /// stages, accesses and layouts of its scopes and states, in one command unless one follows
    /// from another, and `Aliasing` as a full barrier, after which the activated texture's
    /// contents are undefined. With `split`, the begin half sets an event and the end half waits
    /// for it; a texture used in between is waited for there, and a half left open at the end of
    /// its list ends with the list. Such an end recorded alone in a later list is a barrier within
    /// its `after` state.
    ///
    /// `Undefined` as `before` discards the contents. `NONE` as a scope means a use the caller does
    /// not know, and is every use. A `queue_transfer` changes nothing until RHI-11b; until then
    /// only the graphics family moves textures, so a texture barrier on another is reported and is
    /// a full memory barrier.
    ///
    /// Checks are `euc_rhi`'s: with `rhi.validate` on, a `before` the last barrier of this encoder
    /// did not leave, an `after` the texture's usage forbids, a range outside the texture and a
    /// split half with no other are logged as `BarrierMismatch`, and a destroyed resource as
    /// `InvalidHandle`.
    pub fn barriers(&mut self, barriers: &[Barrier]) {
        if !self.require_no_pass("barriers") {
            return;
        }
        self.stats.barriers += barriers.len() as u32;
        let validate = self.device.validation_enabled();
        let supported = self.stages();
        let mut batch = std::mem::take(&mut self.tracking.batch);
        for barrier in barriers {
            match *barrier {
                Barrier::Global { before, after } => {
                    let src = access_scope(before, supported, Side::Before);
                    let dst = access_scope(after, supported, Side::After);
                    if batch.chains(src, true, false) {
                        self.issue(&mut batch);
                    }
                    batch.global = Some(
                        batch
                            .global
                            .map_or((src, dst), |(s, d)| (s.union(src), d.union(dst))),
                    );
                    for touched in self.tracking.uses.done.values_mut() {
                        let ready = touched.ready;
                        touched.ordered(Kind::of(before), Kind::of(after));
                        // It names no resource, so what came before the list may be another use.
                        touched.ready = ready;
                    }
                }
                Barrier::Buffer {
                    buffer,
                    before,
                    after,
                    ..
                } => self.buffer_barrier(&mut batch, buffer, before, after, validate),
                Barrier::Texture {
                    texture,
                    range,
                    before,
                    after,
                    split,
                    ..
                } => {
                    self.texture_barrier(&mut batch, texture, &range, (before, after), split);
                }
                Barrier::Aliasing { before, after } => {
                    self.issue(&mut batch);
                    self.aliasing_barrier(before, after, validate);
                }
            }
        }
        self.issue(&mut batch);
        self.tracking.batch = batch;
    }

    /// The stages this encoder's queue has.
    pub(crate) fn stages(&self) -> Stage {
        let shared = &self.device.shared;
        shared.timeline.queues[shared.plan.for_kind(self.queue())].stages
    }

    fn buffer_barrier(
        &mut self,
        batch: &mut Batch,
        buffer: Buffer,
        before: AccessScope,
        after: AccessScope,
        validate: bool,
    ) {
        let live = self.use_buffer(buffer);
        let raw = self.device.buffer_info(buffer).map(|info| info.raw);
        let (true, Some(raw)) = (live, raw) else {
            if validate {
                self.report(
                    ValidationKind::InvalidHandle,
                    format!("barrier on destroyed buffer {buffer:?}"),
                );
            }
            return;
        };
        let supported = self.stages();
        let src = access_scope(before, supported, Side::Before);
        let dst = access_scope(after, supported, Side::After);
        let again = batch.buffers.iter().any(|(b, _, _)| *b == raw);
        if batch.chains(src, false, again) {
            self.issue(batch);
        }
        batch.buffers.push((raw, src, dst));
        self.tracking
            .uses
            .touched(UseKey::Buffer(raw))
            .ordered(Kind::of(before), Kind::of(after));
    }

    fn texture_barrier(
        &mut self,
        batch: &mut Batch,
        texture: Texture,
        range: &SubresourceRange,
        (before, after): (TextureState, TextureState),
        split: SplitPhase,
    ) {
        let validate = self.device.validation_enabled();
        let live = self.use_texture(texture);
        let (true, Some(states)) = (live, self.device.texture_states(texture)) else {
            if validate {
                self.report(
                    ValidationKind::InvalidHandle,
                    format!("barrier on destroyed texture {texture:?}"),
                );
            }
            return;
        };
        let Some(area) = states.covered(range) else {
            if validate {
                let message = format!(
                    "barrier range {range:?} is outside {} ({} mips, {} layers)",
                    self.label(texture),
                    states.whole.level_count,
                    states.counted_layers
                );
                self.report(ValidationKind::BarrierMismatch, message);
            }
            return;
        };
        if validate {
            self.check_texture_barrier(texture, range, &states, &area, (before, after), split);
        }
        let same = |s: &Split| s.texture == texture && s.range == *range;
        if split == SplitPhase::End
            && let Some(at) = self.tracking.splits.iter().position(same)
        {
            let mut ended = self.tracking.splits.remove(at);
            self.issue(batch);
            self.end_split(&mut ended);
            self.tracking.spare_moves.push(ended.moves);
            return;
        }
        // Splits still open on it first: their moves come before this one's.
        if self.split_open(states.image, &area) {
            self.issue(batch);
            self.settle_splits(Some((states.image, &area)));
        }
        let mut begun = Split {
            texture,
            range: *range,
            moves: Vec::new(),
            event: None,
            settled: true,
        };
        if split == SplitPhase::Begin {
            self.tracking.splits.retain(|s| !same(s));
        }
        // To `Undefined` there is nothing to wait for or move to: the next barrier says what comes.
        // Nor is there over no mips or no layers: an event set and waited for with an empty
        // dependency would be reset by a command nothing orders after the wait.
        let usable = self.may_use_textures("a texture barrier");
        let empty = area.mips.is_empty() || area.layers.is_empty();
        if !usable || empty || after == TextureState::Undefined {
            if !usable {
                self.full_barrier();
            }
            if split == SplitPhase::Begin {
                self.tracking.splits.push(begun);
            }
            return;
        }
        // An end whose begin is in another list: that list finished the move when it ended.
        let before = if split == SplitPhase::End {
            after
        } else {
            before
        };
        let again = batch
            .images
            .iter()
            .any(|m| m.image == states.image && m.area.overlaps(&area));
        let mut moves = self.tracking.moves();
        self.tracking
            .move_image(&states, &area, before, after, &mut moves);
        let src = moves
            .iter()
            .fold(Scope::new(Stage::NONE, Access::NONE), |scope, m| {
                scope.union(m.src)
            });
        if batch.chains(src, false, again) {
            self.issue(batch);
        }
        if split != SplitPhase::Begin {
            batch.images.append(&mut moves);
            self.tracking.spare_moves.push(moves);
            return;
        }
        self.issue(batch);
        begun.event = self.set_event(&moves);
        (begun.moves, begun.settled) = (moves, false);
        self.tracking.splits.push(begun);
    }

    /// `euc_rhi`'s checks of a texture barrier, against the states this encoder's barriers left.
    fn check_texture_barrier(
        &mut self,
        texture: Texture,
        range: &SubresourceRange,
        states: &ImageStates,
        area: &Area,
        (before, after): (TextureState, TextureState),
        split: SplitPhase,
    ) {
        let mut problems = Vec::new();
        let needed = needed_usage(after);
        if !states.usage.contains(needed) {
            problems.push(format!("moves it to {after:?}, but it lacks {needed:?}"));
        }
        let open = self
            .tracking
            .splits
            .iter()
            .any(|s| s.texture == texture && s.range == *range);
        match split {
            SplitPhase::Begin if open => problems.push("is a split begun twice".into()),
            SplitPhase::End if !open => problems.push("is a split ended without a begin".into()),
            _ => {}
        }
        // The begin half checked and moved the state already.
        if split != SplitPhase::End {
            for mip in area.mips.clone() {
                let left = self.tracking.states.insert((texture, mip), after);
                if let Some(left) = left
                    && before != TextureState::Undefined
                    && left != before
                {
                    problems.push(format!(
                        "expects mip {mip} in {before:?}, but it is {left:?}"
                    ));
                }
            }
        }
        if problems.is_empty() {
            return;
        }
        let label = self.label(texture);
        for problem in problems {
            self.report(
                ValidationKind::BarrierMismatch,
                format!("barrier on {label} {problem}"),
            );
        }
    }

    /// `after` takes over memory other placed resources used: everything before is finished and
    /// visible first, and a texture starts again from `UNDEFINED`, moved by whatever uses it next
    /// in this list, so the move never runs while the bytes are another resource's.
    fn aliasing_barrier(&mut self, before: Option<Placed>, after: Placed, validate: bool) {
        self.note(AliasEvent::Activate(after));
        self.keep(after);
        if validate {
            for resource in before.into_iter().chain([after]) {
                let live = match resource {
                    Placed::Buffer(b) => self.device.shared.resources.buffer_live(b.raw()),
                    Placed::Texture(t) => self.device.shared.resources.texture_live(t.raw()),
                };
                if !live {
                    self.report(
                        ValidationKind::InvalidHandle,
                        format!("aliasing barrier on destroyed {resource:?}"),
                    );
                }
            }
        }
        // The memory may be another texture's whose split is still open: its move comes first, not
        // over the new owner's bytes.
        self.settle_splits(None);
        if let Placed::Texture(texture) = after
            && let Some(states) = self.device.texture_states(texture)
        {
            self.tracking.states.retain(|(t, _), _| *t != texture);
            if self.on_graphics_family() {
                self.tracking.discard(&states);
            }
        }
        self.full_barrier();
    }

    /// The state the last barrier in this encoder left a mip in.
    pub fn tracked_state(&self, texture: Texture, mip: u32) -> Option<TextureState> {
        self.tracking.states.get(&(texture, mip)).copied()
    }

    fn label(&self, texture: Texture) -> String {
        self.device
            .texture_desc(texture)
            .map_or_else(|| format!("{texture:?}"), |desc| desc.label)
    }

    // ----- splits, recorded -----

    fn split_open(&self, image: vk::Image, area: &Area) -> bool {
        self.tracking.splits.iter().any(|s| {
            !s.settled
                && s.moves
                    .iter()
                    .any(|m| m.image == image && m.area.overlaps(area))
        })
    }

    /// Ends the open splits on `of`, or all of them, ahead of a use of what they move.
    fn settle_splits(&mut self, of: Option<(vk::Image, &Area)>) {
        let mut splits = std::mem::take(&mut self.tracking.splits);
        for split in &mut splits {
            let named = of.is_none_or(|(image, area)| {
                split
                    .moves
                    .iter()
                    .any(|m| m.image == image && m.area.overlaps(area))
            });
            if named {
                self.end_split(split);
            }
        }
        self.tracking.splits = splits;
    }

    /// Sets an event for the first half of `moves`; `None` when there is no event to be had, and
    /// the end then issues the whole barrier.
    fn set_event(&mut self, moves: &[Move]) -> Option<vk::Event> {
        let raw = &self.device.shared.raw;
        let entry = self.entry.as_mut()?;
        let event = entry.event(raw)?;
        // SAFETY: the buffer is recording and only this encoder has it, outside a render pass
        // (VUID-vkCmdSetEvent2-renderpass), on the graphics family, which has every stage named
        // (VUID-vkCmdSetEvent2-srcStageMask-03827, -dstStageMask-03828; no texture state names
        // `HOST`). The event is this device's, unsignalled (new, or reset by the last buffer that
        // set it) and used once in this buffer. The image barriers are as `issue` says, and there
        // is at least one (`texture_barrier` returns early over an empty range).
        with_raw(moves, |images| unsafe {
            let dependency = vk::DependencyInfo::default().image_memory_barriers(images);
            raw.cmd_set_event2(entry.buffer, event, &dependency);
        });
        #[cfg(test)]
        self.tracking.issued.push(Issued::Set(moves.to_vec()));
        Some(event)
    }

    /// The second half of a split barrier, once.
    fn end_split(&mut self, split: &mut Split) {
        if std::mem::replace(&mut split.settled, true) {
            return;
        }
        let Some(event) = split.event else {
            let mut batch = Batch {
                images: std::mem::take(&mut split.moves),
                ..Batch::default()
            };
            self.issue(&mut batch);
            split.moves = batch.images;
            return;
        };
        let Some(entry) = &self.entry else { return };
        let after = split
            .moves
            .iter()
            .fold(Stage::NONE, |stages, m| stages | m.dst.stages);
        // SAFETY: as `set_event`: the event was set earlier in this same buffer with a dependency
        // equal to this one, built from the same moves (VUID-vkCmdWaitEvents2-pEvents-10788), and
        // nothing touched the subresources in between (`settle_splits` runs before any use). The
        // reset runs once the stages the wait holds back have (there is a move, so there are
        // stages), so after the wait
        // (VUID-vkCmdResetEvent2-event-03832), and leaves the event unsignalled for the next buffer
        // of the pool, which is recorded only when this one has finished. None of the stages is
        // `HOST` (-stageMask-03830).
        with_raw(&split.moves, |images| unsafe {
            let raw = &self.device.shared.raw;
            let dependency = vk::DependencyInfo::default().image_memory_barriers(images);
            raw.cmd_wait_events2(entry.buffer, &[event], &[dependency]);
            raw.cmd_reset_event2(entry.buffer, event, after);
        });
        #[cfg(test)]
        self.tracking.issued.push(Issued::Wait(split.moves.clone()));
    }

    // ----- recording -----

    /// Records `batch`, and empties it.
    fn issue(&mut self, batch: &mut Batch) {
        if batch.is_empty() {
            return;
        }
        #[cfg(test)]
        if self.entry.is_some() {
            self.tracking.issued.push(Issued::Barrier(batch.clone()));
        }
        // None waits for another (`Batch::chains`), so they may go in more than one command.
        let mut buffers = batch.buffers.chunks(BATCH);
        let mut images = batch.images.chunks(BATCH);
        let mut global = batch.global;
        loop {
            let (global, buffers, images) = (
                global.take(),
                buffers.next().unwrap_or_default(),
                images.next().unwrap_or_default(),
            );
            if global.is_none() && buffers.is_empty() && images.is_empty() {
                break;
            }
            self.issue_some(global, buffers, images);
        }
        batch.clear();
    }

    /// Records one barrier command, of at most [`BATCH`] barriers of each kind.
    fn issue_some(
        &self,
        global: Option<(Scope, Scope)>,
        buffers: &[(vk::Buffer, Scope, Scope)],
        images: &[Move],
    ) {
        let Some(entry) = &self.entry else { return };
        let memory = global.map(|(src, dst)| memory_barrier(src, dst));
        let mut raw_buffers = [vk::BufferMemoryBarrier2::default(); BATCH];
        for (raw, (buffer, src, dst)) in raw_buffers.iter_mut().zip(buffers) {
            *raw = vk::BufferMemoryBarrier2::default()
                .src_stage_mask(src.stages)
                .src_access_mask(src.access)
                .dst_stage_mask(dst.stages)
                .dst_access_mask(dst.access)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(*buffer)
                .offset(0)
                .size(vk::WHOLE_SIZE);
        }
        // SAFETY: the buffer is recording (begun in `begin`) and only this encoder has it; no
        // render pass is open: one is recorded whole, after its barriers (`end_render_pass`).
        // Each scope is a row of the table, whose accesses are ones its stages make
        // (VUID-VkMemoryBarrier2-srcAccessMask-03900 and the rules beside it), and names only stages this queue's family has (`access_scope`; image
        // moves are recorded on the graphics family alone: VUID-vkCmdPipelineBarrier2-
        // srcStageMask-09673, -dstStageMask-09674). Buffers and images are live and pinned by this
        // list. Each image range lies inside the image and has every aspect of its format
        // (`ImageStates::covered`, and the copies' checked regions), no two in one command overlap
        // (`Batch::chains`), and nothing changes queue family. An image's old layout is `UNDEFINED`,
        // or the one this list left it in, or the one the list asked for, which its submit puts it
        // in first (`plan_moves`: VUID-VkImageMemoryBarrier2-oldLayout-01197). The new layout is
        // never `UNDEFINED` (-newLayout-01198: `after` is not), and the image has the usage each
        // layout needs (`layout`: -oldLayout-01208 to -01213).
        with_raw(images, |images| unsafe {
            let dependency = vk::DependencyInfo::default()
                .memory_barriers(memory.as_slice())
                .buffer_memory_barriers(&raw_buffers[..buffers.len()])
                .image_memory_barriers(images);
            self.device
                .shared
                .raw
                .cmd_pipeline_barrier2(entry.buffer, &dependency);
        });
    }

    /// Records one full memory barrier: every stage's writes visible to every later stage's reads
    /// and writes, and to the host after a copy into readback memory, which waiting for the submit
    /// does not do.
    pub(crate) fn full_barrier(&mut self) {
        self.everything_after(Scope::all_before());
        self.tracking.uses.ready = EVERY_USE;
        self.tracking.uses.settle(EVERY_USE, EVERY_USE);
    }

    /// A barrier from `src` to everything that follows, which covers every use still open.
    fn everything_after(&mut self, src: Scope) {
        let mut dst = Scope::all_after();
        if std::mem::take(&mut self.host_read) {
            dst = dst.union(Scope::new(Stage::HOST, Access::HOST_READ));
        }
        self.issue(&mut Batch {
            global: Some((src, dst)),
            ..Batch::default()
        });
        for touched in self.tracking.uses.done.values_mut() {
            for held in &mut touched.held {
                held.open = false;
            }
        }
    }

    /// Records the barrier a command, or a render pass, that makes `uses` needs before it, if any,
    /// and notes them:
    /// - what came before the list is ordered ahead of its first use of each class (copies, shaders,
    ///   attachments) once, unless the caller's own barrier readied the resource;
    /// - a command that touches bytes an earlier one of the list wrote, or writes bytes one read,
    ///   waits for it, and so does a pass that renders to what an earlier one did;
    /// - an image is moved to the state it is used in where the list has it in another.
    pub(crate) fn before_uses(&mut self, uses: &[Use]) {
        let mut batch = std::mem::take(&mut self.tracking.batch);
        let mut elsewhere = std::mem::take(&mut self.tracking.elsewhere);
        for (states, area, state) in uses.iter().filter_map(Use::image) {
            self.settle_splits(Some((states.image, area)));
            // A depth target that is only tested is sampled in the layout it is in. Only a
            // depth texture's descriptors name that layout, whatever state a barrier claims.
            let depth = states.usage.contains(TextureUsage::DEPTH_STENCIL);
            let fits = |now: TextureState| {
                now == state
                    || (depth
                        && state == TextureState::ShaderRead
                        && now == TextureState::DepthRead)
            };
            let image = self.tracking.image(states);
            rectangles(area, &mut elsewhere, |mip, layer| {
                image.subs[states.at(mip, layer)]
                    .now
                    .filter(|now| !fits(*now))
            });
            for (mip, layer) in area.each() {
                let sub = &mut image.subs[states.at(mip, layer)];
                if sub.now.is_none() {
                    *sub = Sub {
                        first: Some(state),
                        now: Some(state),
                    };
                }
            }
            for (area, now) in elsewhere.drain(..) {
                self.tracking
                    .move_image(states, &area, now, state, &mut batch.images);
            }
        }
        self.tracking.elsewhere = elsewhere;
        let supported = self.stages();
        let tracked = &mut self.tracking.uses;
        let (mut first, mut conflicts) = (false, Kind::NONE);
        each_used(uses, |key, span, access| {
            let touched = tracked.done.get(&key);
            let readied = touched.is_some_and(|t| t.ready.contains(access));
            first |= !readied && !tracked.ready.contains(access);
            if let Some(touched) = touched {
                conflicts = conflicts.union(touched.conflicts(span, access));
            }
        });
        let after = classes(
            uses.iter()
                .fold(Kind::NONE, |all, one| all.union(one.kind())),
        );
        if first {
            batch.global = Some((Scope::all_before(), Scope::uses(after, supported)));
            tracked.ready = tracked.ready.union(after);
            tracked.settle(EVERY_USE, after);
        } else if !conflicts.is_empty() {
            let before = classes(conflicts);
            batch.global = Some((
                Scope::writes(before, supported),
                Scope::uses(after, supported),
            ));
            tracked.settle(before, after);
        }
        each_used(uses, |key, span, access| {
            tracked.touched(key).add(*span, access);
        });
        self.issue(&mut batch);
        self.tracking.batch = batch;
    }

    /// Notes the whole of an image as used by the list, in `state` where it is given: the submit moves
    /// it there, and waits for its acquire (RHI-12f). The list records nothing.
    pub(crate) fn note_image(&mut self, states: &Arc<ImageStates>, state: Option<TextureState>) {
        let image = self.tracking.image(states);
        image.subs.fill(Sub {
            first: state,
            now: state,
        });
    }

    /// Before the list ends: ends the splits left open (each logged), and orders the copies no
    /// barrier of the caller's covers ahead of whatever follows the list.
    pub(crate) fn close_barriers(&mut self) {
        let open = self.tracking.splits.len();
        if open > 0 && self.device.validation_enabled() {
            self.report(
                ValidationKind::BarrierMismatch,
                format!("{open} split barriers begun but never ended"),
            );
        }
        self.settle_splits(None);
        for split in self.tracking.splits.drain(..) {
            self.tracking.spare_moves.push(split.moves);
        }
        let mut open = classes(self.tracking.uses.open());
        if self.host_read {
            open = open.union(COPIES);
        }
        if !open.is_empty() {
            self.everything_after(Scope::writes(open, self.stages()));
        }
        // The next list to use this list's events starts after it has finished, but the layer
        // counts a reset as done only once a barrier follows it.
        if self.entry.as_ref().is_some_and(PoolEntry::used_events) {
            let all = Scope::new(Stage::ALL_COMMANDS, Access::NONE);
            self.issue(&mut Batch {
                global: Some((all, all)),
                ..Batch::default()
            });
        }
    }
}

fn each_used(uses: &[Use], mut visit: impl FnMut(UseKey, &Span, Kind)) {
    for one in uses {
        let kind = one.kind();
        match one {
            Use::Buffer { buffer, span, .. } => visit(UseKey::Buffer(*buffer), span, kind),
            Use::Image {
                states, area, span, ..
            } => {
                for (mip, layer) in area.each() {
                    visit(UseKey::Image(states.image, mip, layer), span, kind);
                }
            }
            Use::Attachment { states, area, .. } => {
                for (mip, layer) in area.each() {
                    let key = UseKey::Image(states.image, mip, layer);
                    visit(key, &Span::everything(), kind);
                }
            }
        }
    }
}

// ---------- The submit ----------

/// The layout moves a submit makes ahead of its lists, and the states it leaves images in.
#[derive(Default)]
pub(crate) struct LayoutMoves {
    /// Per list of the batch, the moves that run right before it.
    before: Vec<Option<CommandList>>,
    left: Vec<(Arc<ImageStates>, Vec<TextureState>)>,
    /// A list of moves could not be recorded, so the batch cannot run.
    pub unrecorded: bool,
}

impl LayoutMoves {
    /// The command buffers of `batch`, the same lists, each after its moves.
    pub(crate) fn buffers<'a>(
        &self,
        batch: impl Iterator<Item = &'a CommandList>,
    ) -> Vec<vk::CommandBuffer> {
        batch
            .zip(&self.before)
            .flat_map(|(list, moves)| [moves.as_ref().and_then(CommandList::raw), list.raw()])
            .flatten()
            .collect()
    }

    /// The submit was made: images rest in the states its lists left them in. Under the submit
    /// lock it was made under.
    pub(crate) fn commit(&self) {
        for (states, left) in &self.left {
            states.rest().clone_from(left);
        }
    }

    /// The moves ran, or may have, at `serial`.
    pub(crate) fn retire(&mut self, serial: u64) {
        for list in self.before.iter_mut().flatten() {
            list.retire(serial);
        }
    }
}

/// The swapchain images the lists of `batch` that run use, each once.
pub(crate) fn presentables<'a>(
    batch: impl Iterator<Item = &'a CommandList>,
) -> Vec<Arc<Presentable>> {
    let mut out: Vec<Arc<Presentable>> = Vec::new();
    for list in batch.filter(|list| list.raw().is_some()) {
        for used in &list.tracking.images {
            if let Some(image) = &used.states.presentable
                && !out.iter().any(|known| Arc::ptr_eq(known, image))
            {
                out.push(Arc::clone(image));
            }
        }
    }
    out
}

/// Compares the states each list of `batch` needs its images in with the ones they will be in when
/// it starts, and records the moves between them on a queue of `kind`. Changes nothing until
/// [`LayoutMoves::commit`], so a refused submit leaves every image as it was. Under the submit lock.
pub(crate) fn plan_moves<'a>(
    device: &Device,
    kind: QueueKind,
    batch: impl Iterator<Item = &'a CommandList>,
) -> LayoutMoves {
    let mut plan = LayoutMoves::default();
    let mut index: HashMap<vk::Image, usize> = HashMap::new();
    for list in batch {
        let mut moves = Vec::new();
        let mut wrong = Vec::new();
        // A list with no command buffer does not run, so it moves nothing.
        let images = list.raw().map_or(&[][..], |_| &list.tracking.images[..]);
        for used in images {
            let states = &used.states;
            let at = *index.entry(states.image).or_insert_with(|| {
                plan.left.push((Arc::clone(states), states.rest().clone()));
                plan.left.len() - 1
            });
            let now = &mut plan.left[at].1;
            let all = Area {
                mips: 0..states.whole.level_count,
                layers: 0..states.whole.layer_count,
            };
            rectangles(&all, &mut wrong, |mip, layer| {
                let at = states.at(mip, layer);
                let first = used.subs[at].first?;
                (first != now[at]).then_some((now[at], first))
            });
            moves.extend(wrong.drain(..).map(|(area, change)| {
                Move::new(
                    states,
                    area,
                    change,
                    Scope::all_before(),
                    Scope::all_after(),
                )
            }));
            for (now, sub) in now.iter_mut().zip(&used.subs) {
                *now = sub.now.unwrap_or(*now);
            }
        }
        plan.before.push((!moves.is_empty()).then(|| {
            let mut encoder = device.encoder_labeled(kind, "euc_rhi.layouts");
            encoder.issue(&mut Batch {
                images: moves,
                ..Batch::default()
            });
            let list = encoder.finish();
            plan.unrecorded |= list.raw().is_none();
            list
        }));
    }
    plan
}

#[cfg(test)]
mod tests {
    use euc_rhi::{
        BufferDesc, BufferTextureLayout, BufferUsage, DeviceDesc, Format, InstanceDesc,
        QueueTransfer, TextureRegion,
    };

    use super::*;
    use crate::caps::QueueFamily;
    use crate::Instance;

    fn device() -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .ok()?;
        let best = instance.best_adapter()?;
        instance.create_device(best, &DeviceDesc::for_test()).ok()
    }

    fn no_errors(device: &Device) {
        let errors = device.take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    const RW: BufferUsage = BufferUsage::COPY_SRC.union(BufferUsage::COPY_DST);
    const COPIES: TextureUsage = TextureUsage::COPY_SRC.union(TextureUsage::COPY_DST);

    const STATES: [TextureState; 9] = [
        TextureState::Undefined,
        TextureState::ColorTarget,
        TextureState::DepthWrite,
        TextureState::DepthRead,
        TextureState::ShaderRead,
        TextureState::StorageWrite,
        TextureState::CopySrc,
        TextureState::CopyDst,
        TextureState::Present,
    ];

    fn barrier(texture: Texture, before: TextureState, after: TextureState) -> Barrier {
        split(texture, before, after, SplitPhase::Full)
    }

    fn split(
        texture: Texture,
        before: TextureState,
        after: TextureState,
        split: SplitPhase,
    ) -> Barrier {
        Barrier::Texture {
            texture,
            range: SubresourceRange::ALL,
            before,
            after,
            queue_transfer: None,
            split,
        }
    }

    fn texture(device: &Device, format: Format, usage: TextureUsage) -> Texture {
        device
            .create_texture(&TextureDesc::d2("unit", 4, 4, format, usage))
            .unwrap()
    }

    fn buffer(device: &Device, size: u64) -> Buffer {
        device
            .create_buffer(&BufferDesc::new("unit", size, RW))
            .unwrap()
    }

    /// A buffer of four rows of `value`, a 256-byte pitch apart.
    fn rows(device: &Device, value: u8) -> Buffer {
        let desc = BufferDesc::new("rows", 1024, RW);
        device.create_buffer_init(&desc, &[value; 1024]).unwrap()
    }

    const ROWS: BufferTextureLayout = BufferTextureLayout {
        offset: 0,
        bytes_per_row: 256,
        rows_per_image: 4,
    };

    fn whole() -> TextureRegion {
        TextureRegion::full(4, 4)
    }

    fn submit(device: &Device, lists: Vec<CommandList>) {
        device
            .queue(QueueKind::Graphics)
            .submit(lists, &[], &[])
            .unwrap();
    }

    fn resting(device: &Device, texture: Texture) -> Vec<TextureState> {
        device.texture_states(texture).unwrap().resting()
    }

    // ----- the table -----

    #[test]
    fn every_access_scope_and_state_has_a_row_vulkan_allows() {
        let all = access_rows()
            .iter()
            .fold(AccessScope::NONE, |all, (flag, _)| all | *flag);
        assert_eq!(all.names().len(), 10, "each flag once");
        assert!(format!("{all:?}").contains("VERTEX") && all.contains(AccessScope::HOST_WRITE));
        // Which stages may make each access: the specification's table of supported access types.
        let made_by = [
            (Access::INDIRECT_COMMAND_READ, Stage::DRAW_INDIRECT),
            (Access::INDEX_READ, Stage::INDEX_INPUT),
            (Access::VERTEX_ATTRIBUTE_READ, Stage::VERTEX_ATTRIBUTE_INPUT),
            (Access::UNIFORM_READ, shaders()),
            (Access::SHADER_SAMPLED_READ, shaders()),
            (Access::SHADER_STORAGE_READ, shaders()),
            (Access::SHADER_STORAGE_WRITE, shaders()),
            (
                Access::COLOR_ATTACHMENT_READ,
                Stage::COLOR_ATTACHMENT_OUTPUT,
            ),
            (
                Access::COLOR_ATTACHMENT_WRITE,
                Stage::COLOR_ATTACHMENT_OUTPUT,
            ),
            (
                Access::DEPTH_STENCIL_ATTACHMENT_READ,
                Stage::EARLY_FRAGMENT_TESTS | Stage::LATE_FRAGMENT_TESTS,
            ),
            (
                Access::DEPTH_STENCIL_ATTACHMENT_WRITE,
                Stage::EARLY_FRAGMENT_TESTS | Stage::LATE_FRAGMENT_TESTS,
            ),
            (Access::TRANSFER_READ, Stage::ALL_TRANSFER),
            (Access::TRANSFER_WRITE, Stage::ALL_TRANSFER),
            (Access::HOST_READ, Stage::HOST),
            (Access::HOST_WRITE, Stage::HOST),
            (Access::MEMORY_READ, Stage::ALL_COMMANDS),
            (Access::MEMORY_WRITE, Stage::ALL_COMMANDS),
        ];
        let check = |name: String, scope: Scope| {
            assert!(!scope.stages.is_empty(), "{name}");
            let mut left = scope.access;
            for (access, stages) in made_by {
                if scope.access.contains(access) {
                    assert!(
                        scope.stages.contains(stages),
                        "{name}: {access:?} without {stages:?}"
                    );
                    left &= !access;
                }
            }
            assert!(left.is_empty(), "{name}: {left:?} is not in the table");
        };
        for (flag, scope) in access_rows() {
            check(format!("{flag:?}"), scope);
        }
        for state in STATES {
            let (scope, _, _) = state_row(state);
            check(format!("{state:?}"), scope);
            assert_eq!(
                layout(state, TextureUsage::empty()) == Layout::GENERAL,
                state != TextureState::Undefined,
                "an image without the usage is in GENERAL"
            );
        }
        // Writes are the states and flags `euc_rhi` calls writes.
        let writes = Access::SHADER_STORAGE_WRITE
            | Access::COLOR_ATTACHMENT_WRITE
            | Access::DEPTH_STENCIL_ATTACHMENT_WRITE
            | Access::TRANSFER_WRITE
            | Access::HOST_WRITE;
        for (flag, scope) in access_rows() {
            assert_eq!(scope.access.intersects(writes), flag.writes(), "{flag:?}");
        }
        for state in STATES {
            let written = matches!(
                state,
                TextureState::ColorTarget
                    | TextureState::DepthWrite
                    | TextureState::StorageWrite
                    | TextureState::CopyDst
            );
            let (scope, _, _) = state_row(state);
            assert_eq!(scope.access.intersects(writes), written, "{state:?}");
        }
    }

    #[test]
    fn a_storage_image_is_read_in_general() {
        let sampled = TextureUsage::SAMPLED;
        assert_eq!(
            layout(TextureState::ShaderRead, sampled),
            Layout::SHADER_READ_ONLY_OPTIMAL
        );
        assert_eq!(
            layout(TextureState::ShaderRead, sampled | TextureUsage::STORAGE),
            Layout::GENERAL
        );
    }

    #[test]
    fn a_queue_is_never_named_a_stage_it_lacks() {
        let family = |graphics, compute| {
            QueueFamily {
                graphics,
                compute,
                transfer: true,
                count: 1,
            }
            .stages()
        };
        let compute = family(false, true);
        let read = access_scope(AccessScope::SHADER_READ, compute, Side::After);
        assert_eq!(read.stages, Stage::COMPUTE_SHADER);
        // A vertex read happens on another queue: here it is any use.
        assert_eq!(
            access_scope(AccessScope::VERTEX, compute, Side::After),
            Scope::all_after()
        );
        for supported in [family(true, true), compute, family(false, false)] {
            for (flag, _) in access_rows() {
                for side in [Side::Before, Side::After] {
                    let scope = access_scope(flag, supported, side);
                    assert!(supported.contains(scope.stages), "{flag:?} {supported:?}");
                    assert!(!scope.stages.is_empty() && !scope.access.is_empty());
                }
            }
        }
        // A use the caller does not know is every use.
        assert_eq!(
            access_scope(AccessScope::NONE, compute, Side::Before),
            Scope::all_before()
        );
    }

    #[test]
    fn rectangles_join_what_is_alike_and_cover_the_rest_once() {
        let all = Area {
            mips: 0..3,
            layers: 0..4,
        };
        let rectangles = |area: &Area, value: &dyn Fn(u32, u32) -> Option<u32>| {
            let mut out = Vec::new();
            super::rectangles(area, &mut out, value);
            out
        };
        assert_eq!(rectangles(&all, &|_, _| Some(1)), [(all.clone(), 1)]);
        let odd = |mip, layer| (mip != 2).then_some(u32::from(mip == 1 && layer == 2));
        let split = rectangles(&all, &odd);
        let mut seen = Vec::new();
        for (area, value) in &split {
            for (mip, layer) in area.each() {
                assert_eq!(odd(mip, layer), Some(*value));
                seen.push((mip, layer));
            }
        }
        seen.sort_unstable();
        let two: Vec<_> = (0..2).flat_map(|m| (0..4).map(move |l| (m, l))).collect();
        assert_eq!(seen, two);
        assert_eq!(split.len(), 4, "{split:?}");
    }

    // ----- states -----

    /// Every pair of states, whole and split, in one list and across two, on colour, storage and
    /// depth images: the texels stay, and the layer finds no wrong layout and no hazard.
    #[test]
    fn every_pair_of_states_keeps_the_contents() {
        let Some(device) = device() else { return };
        let sampled = COPIES | TextureUsage::SAMPLED;
        let kinds = [
            (Format::R32Uint, sampled | TextureUsage::COLOR_TARGET),
            (Format::R32Uint, sampled | TextureUsage::STORAGE),
            (Format::Depth16Unorm, sampled | TextureUsage::DEPTH_STENCIL),
        ];
        let source = rows(&device, 0);
        for (format, usage) in kinds {
            let fits = |state: &TextureState| {
                *state != TextureState::Undefined && usage.contains(needed_usage(*state))
            };
            let states: Vec<_> = STATES.into_iter().filter(fits).collect();
            assert!(states.len() >= 5, "{states:?}");
            let target = texture(&device, format, usage);
            let mut value = 0;
            for &a in &states {
                for &b in &states {
                    for way in 0..3 {
                        value = value % 60 + 1;
                        device.write_buffer(source, 0, &[value; 1024]).unwrap();
                        let mut first = device.encoder(QueueKind::Graphics);
                        first.copy_buffer_to_texture(source, &ROWS, target, &whole());
                        first.barriers(&[barrier(target, TextureState::CopyDst, a)]);
                        let mut lists = Vec::new();
                        match way {
                            0 => first.barriers(&[barrier(target, a, b)]),
                            1 => {
                                first.barriers(&[split(target, a, b, SplitPhase::Begin)]);
                                first.barriers(&[split(target, a, b, SplitPhase::End)]);
                            }
                            _ => {
                                lists.push(first.finish());
                                first = device.encoder(QueueKind::Graphics);
                                first.barriers(&[barrier(target, a, b)]);
                            }
                        }
                        lists.push(first.finish());
                        no_errors(&device);
                        submit(&device, lists);
                        no_errors(&device);
                        assert_eq!(resting(&device, target), [b]);
                        let texels = device.read_texture(target, 0, 0).unwrap().bytes;
                        assert!(texels.len() >= 32, "{} bytes", texels.len());
                        assert!(
                            texels.iter().all(|t| *t == value),
                            "{a:?} to {b:?}, way {way}: {texels:?}"
                        );
                        no_errors(&device);
                    }
                }
            }
        }
    }

    /// A barrier names its states' stages, accesses and layouts, and nothing more.
    #[test]
    fn a_barrier_is_as_precise_as_its_states() {
        let Some(device) = device() else { return };
        let usage = COPIES | TextureUsage::SAMPLED | TextureUsage::COLOR_TARGET;
        let target = texture(&device, Format::Rgba8Unorm, usage);
        let data = buffer(&device, 64);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.barriers(&[
            barrier(target, TextureState::ColorTarget, TextureState::ShaderRead),
            Barrier::Buffer {
                buffer: data,
                before: AccessScope::COPY_DST,
                after: AccessScope::INDEX | AccessScope::INDIRECT,
                queue_transfer: Some(QueueTransfer {
                    from: QueueKind::Graphics,
                    to: QueueKind::Graphics,
                }),
            },
            Barrier::Global {
                before: AccessScope::HOST_WRITE,
                after: AccessScope::UNIFORM,
            },
        ]);
        let [Issued::Barrier(batch)] = &encoder.tracking.issued[..] else {
            panic!("{:?}", encoder.tracking.issued);
        };
        let [image] = &batch.images[..] else {
            panic!("{batch:?}")
        };
        assert_eq!(image.src.stages, Stage::COLOR_ATTACHMENT_OUTPUT);
        assert_eq!(image.dst.stages, shaders());
        assert_eq!(image.old, Layout::COLOR_ATTACHMENT_OPTIMAL);
        assert_eq!(image.new, Layout::SHADER_READ_ONLY_OPTIMAL);
        let (_, src, dst) = batch.buffers[0];
        assert_eq!(src, Scope::writes(super::COPIES, Stage::ALL_TRANSFER));
        assert_eq!(dst.stages, Stage::INDEX_INPUT | Stage::DRAW_INDIRECT);
        assert_eq!(
            dst.access,
            Access::INDEX_READ | Access::INDIRECT_COMMAND_READ
        );
        assert_eq!(batch.global.unwrap().0.stages, Stage::HOST);
        submit(&device, vec![encoder.finish()]);
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// Barriers of one command are not ordered against each other, so one that follows from
    /// another is issued after it.
    #[test]
    fn barriers_that_follow_from_each_other_are_issued_in_turn() {
        let Some(device) = device() else { return };
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        let data = buffer(&device, 64);
        let on = |before, after| Barrier::Buffer {
            buffer: data,
            before,
            after,
            queue_transfer: None,
        };
        let global = |before, after| Barrier::Global { before, after };
        use AccessScope as A;
        use TextureState as T;
        let cases = [
            (
                vec![on(A::COPY_DST, A::VERTEX), on(A::VERTEX, A::COPY_DST)],
                2,
            ),
            (
                vec![
                    barrier(target, T::Undefined, T::CopyDst),
                    barrier(target, T::CopyDst, T::ShaderRead),
                ],
                2,
            ),
            (
                vec![global(A::COPY_DST, A::VERTEX), on(A::VERTEX, A::COPY_DST)],
                2,
            ),
            (
                vec![on(A::COPY_DST, A::VERTEX), global(A::VERTEX, A::COPY_DST)],
                2,
            ),
            (
                vec![
                    global(A::COPY_DST, A::VERTEX),
                    global(A::COPY_DST, A::INDEX),
                ],
                1,
            ),
            (
                vec![
                    on(A::COPY_DST, A::VERTEX),
                    barrier(target, T::Undefined, T::CopyDst),
                ],
                1,
            ),
        ];
        for (n, (barriers, commands)) in cases.iter().enumerate() {
            let mut encoder = device.encoder(QueueKind::Graphics);
            encoder.barriers(barriers);
            assert_eq!(encoder.tracking.issued.len(), *commands, "case {n}");
            submit(&device, vec![encoder.finish()]);
        }
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// Lists run in the order they are submitted, not recorded: a list whose images another list
    /// has moved since gets them moved back first.
    #[test]
    fn a_list_recorded_before_another_that_moves_the_image() {
        let Some(device) = device() else { return };
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        device
            .write_texture(target, &whole(), &[5; 64], None)
            .unwrap();
        let out = buffer(&device, 1024);
        let mut early = device.encoder(QueueKind::Graphics);
        early.barriers(&[barrier(
            target,
            TextureState::ShaderRead,
            TextureState::CopySrc,
        )]);
        early.copy_texture_to_buffer(target, &whole(), out, &ROWS);
        let early = early.finish();
        let mut late = device.encoder(QueueKind::Graphics);
        late.barriers(&[barrier(
            target,
            TextureState::ShaderRead,
            TextureState::CopyDst,
        )]);
        let late = late.finish();
        // One batch, and the image leaves it as its last list does.
        submit(&device, vec![late, early]);
        assert_eq!(resting(&device, target), [TextureState::CopySrc]);
        assert_eq!(device.read_buffer(out, 0, 16).unwrap(), [5; 16]);
        no_errors(&device);
    }

    /// Mips and layers move alone, and a list that touches some leaves the others as they rest.
    #[test]
    fn each_mip_and_layer_has_its_own_state() {
        let Some(device) = device() else { return };
        let mut desc = TextureDesc::d2("unit", 4, 4, Format::R32Uint, COPIES).with_mips(3);
        desc.array_layers = 2;
        let target = device.create_texture(&desc).unwrap();
        use TextureState as T;
        let one = |mip, layer, after| Barrier::Texture {
            texture: target,
            range: SubresourceRange {
                base_mip: mip,
                mip_count: Some(1),
                base_layer: layer,
                layer_count: Some(1),
            },
            before: T::Undefined,
            after,
            queue_transfer: None,
            split: SplitPhase::Full,
        };
        device.submit_with("unit", |e| {
            e.barriers(&[one(1, 0, T::CopyDst), one(2, 1, T::CopySrc)]);
        });
        use T::{CopyDst as D, CopySrc as S, Undefined as U};
        assert_eq!(resting(&device, target), [U, U, D, U, U, S]);
        // A copy moves the subresource it touches; a whole-image barrier, all of them, each from
        // the state it is in.
        device.submit_with("unit", |e| {
            e.copy_texture(
                target,
                &TextureRegion {
                    mip: 1,
                    ..TextureRegion::full(2, 2)
                },
                target,
                &TextureRegion {
                    mip: 1,
                    origin: [0, 0, 1],
                    ..TextureRegion::full(2, 2)
                },
            );
        });
        assert_eq!(resting(&device, target), [U, U, S, D, U, S]);
        device.submit_with("unit", |e| e.barriers(&[barrier(target, S, D)]));
        assert_eq!(resting(&device, target), [D; 6]);
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// A wrong `before` is logged and never becomes a wrong layout, with the checks off too.
    #[test]
    fn a_wrong_before_state_never_reaches_the_driver() {
        let Some(device) = device() else { return };
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        for checks in [true, false] {
            device.set_validation(checks);
            device
                .write_texture(target, &whole(), &[6; 64], None)
                .unwrap();
            device.submit_with("unit", |e| {
                e.barriers(&[barrier(
                    target,
                    TextureState::CopyDst,
                    TextureState::ShaderRead,
                )]);
                e.barriers(&[barrier(
                    target,
                    TextureState::CopySrc,
                    TextureState::CopyDst,
                )]);
            });
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), usize::from(checks), "{errors:?}");
            assert_eq!(device.read_texture(target, 0, 0).unwrap().bytes, [6; 64]);
            no_errors(&device);
        }
    }

    /// A copy moves an image out of the state the caller last gave it. The caller's next barrier
    /// says that state, and still waits for the copy: the layer reports a hazard if not.
    #[test]
    fn a_barrier_after_a_copy_the_caller_forgot_waits_for_it() {
        let Some(device) = device() else { return };
        use TextureState as T;
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        let (source, out) = (rows(&device, 8), buffer(&device, 1024));
        let mut e = device.encoder(QueueKind::Graphics);
        e.barriers(&[barrier(target, T::Undefined, T::ShaderRead)]);
        e.copy_buffer_to_texture(source, &ROWS, target, &whole());
        e.barriers(&[barrier(target, T::ShaderRead, T::CopySrc)]);
        e.copy_texture_to_buffer(target, &whole(), out, &ROWS);
        submit(&device, vec![e.finish()]);
        assert_eq!(device.read_buffer(out, 0, 16).unwrap(), [8; 16]);
        no_errors(&device);
    }

    // ----- splits -----

    #[test]
    fn a_split_barrier_sets_an_event_and_waits_for_it() {
        let Some(device) = device() else { return };
        use TextureState as T;
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        let (a, b) = (rows(&device, 3), buffer(&device, 1024));
        // More rounds than pools in flight, so events are reused.
        for round in 0..12 {
            let mut e = device.encoder(QueueKind::Graphics);
            e.copy_buffer_to_texture(a, &ROWS, target, &whole());
            e.barriers(&[split(target, T::CopyDst, T::CopySrc, SplitPhase::Begin)]);
            e.copy_buffer(a, 0, b, 0, 1024);
            e.barriers(&[split(target, T::CopyDst, T::CopySrc, SplitPhase::End)]);
            e.copy_texture_to_buffer(target, &whole(), b, &ROWS);
            let halves: Vec<_> = e
                .tracking
                .issued
                .iter()
                .filter(|i| !matches!(i, Issued::Barrier(_)))
                .collect();
            assert!(
                matches!(halves[..], [Issued::Set(s), Issued::Wait(w)] if s == w && s.len() == 1),
                "{halves:?}"
            );
            let list = e.finish();
            no_errors(&device);
            submit(&device, vec![list]);
            no_errors(&device);
            if round % 3 == 0 {
                device.wait_idle().unwrap();
            }
        }
        assert_eq!(device.read_buffer(b, 0, 16).unwrap(), [3; 16]);
        no_errors(&device);
    }

    /// The move of a split still open comes before another resource takes the memory over.
    #[test]
    fn an_aliasing_barrier_ends_every_open_split_first() {
        use TextureState as T;
        let Some(device) = device() else { return };
        let usage = COPIES | TextureUsage::SAMPLED;
        let mut desc = TextureDesc::d2("placed", 4, 4, Format::R32Uint, usage);
        let size = device.texture_placement(&desc).unwrap().size;
        let heap = device.create_transient_heap(size).unwrap();
        let first = device.place_texture(heap, 0, &desc).unwrap();
        desc.label = "over".into();
        let second = device.place_texture(heap, 0, &desc).unwrap();
        let activate = |after: Texture| Barrier::Aliasing {
            before: None,
            after: after.into(),
        };
        let source = rows(&device, 3);
        let mut e = device.encoder(QueueKind::Graphics);
        e.barriers(&[activate(first)]);
        e.copy_buffer_to_texture(source, &ROWS, first, &whole());
        e.barriers(&[split(first, T::CopyDst, T::ShaderRead, SplitPhase::Begin)]);
        let set = e.tracking.issued.len();
        assert!(matches!(e.tracking.issued[set - 1], Issued::Set(_)));
        e.barriers(&[activate(second)]);
        assert!(matches!(
            e.tracking.issued[set..],
            [Issued::Wait(_), Issued::Barrier(_)]
        ));
        e.copy_buffer_to_texture(source, &ROWS, second, &whole());
        let recorded = e.tracking.issued.len();
        e.barriers(&[split(first, T::CopyDst, T::ShaderRead, SplitPhase::End)]);
        assert_eq!(e.tracking.issued.len(), recorded, "the end adds nothing");
        submit(&device, vec![e.finish()]);
        device.wait_idle().unwrap();
        // The late end is the caller's mistake, and logged.
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ValidationKind::Aliasing);
    }

    /// A list may end with a split's wait and nothing after it; the next to use the event is as
    /// clean.
    #[test]
    fn lists_that_end_with_a_split_reuse_their_events() {
        use TextureState as T;
        let Some(device) = device() else { return };
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        for (before, after) in [(T::CopyDst, T::ShaderRead), (T::ShaderRead, T::CopyDst)].repeat(4)
        {
            let mut e = device.encoder(QueueKind::Graphics);
            e.barriers(&[split(target, before, after, SplitPhase::Begin)]);
            e.barriers(&[split(target, before, after, SplitPhase::End)]);
            submit(&device, vec![e.finish()]);
            device.wait_idle().unwrap();
            device.collect_garbage();
            no_errors(&device);
        }
    }

    /// Over no mips or no layers there is nothing to move, so nothing is recorded: no event either.
    #[test]
    fn a_barrier_over_an_empty_range_records_nothing() {
        use TextureState as T;
        let Some(device) = device() else { return };
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        let no_mips = SubresourceRange {
            mip_count: Some(0),
            ..SubresourceRange::ALL
        };
        let no_layers = SubresourceRange {
            layer_count: Some(0),
            ..SubresourceRange::ALL
        };
        for range in [no_mips, no_layers].repeat(2) {
            for phases in [
                &[SplitPhase::Full][..],
                &[SplitPhase::Begin, SplitPhase::End],
            ] {
                let mut e = device.encoder(QueueKind::Graphics);
                for &split in phases {
                    e.barriers(&[Barrier::Texture {
                        texture: target,
                        range,
                        before: T::CopyDst,
                        after: T::ShaderRead,
                        queue_transfer: None,
                        split,
                    }]);
                }
                assert!(e.tracking.issued.is_empty(), "{:?}", e.tracking.issued);
                submit(&device, vec![e.finish()]);
            }
            device.wait_idle().unwrap();
            device.collect_garbage();
            no_errors(&device);
            assert_eq!(resting(&device, target), [T::Undefined]);
        }
    }

    /// A 2D texture has no slices, whatever depth its description gives.
    #[test]
    fn a_flat_textures_depth_adds_no_layers() {
        let Some(device) = device() else { return };
        let desc = TextureDesc {
            extent: [4, 4, 5],
            mip_levels: 3,
            ..TextureDesc::d2("flat", 4, 4, Format::R32Uint, COPIES)
        };
        let target = device.create_texture(&desc).unwrap();
        for layers in [3, 5] {
            let mut e = device.encoder(QueueKind::Graphics);
            e.barriers(&[Barrier::Texture {
                texture: target,
                range: SubresourceRange {
                    layer_count: Some(layers),
                    ..SubresourceRange::ALL
                },
                before: TextureState::Undefined,
                after: TextureState::CopyDst,
                queue_transfer: None,
                split: SplitPhase::Full,
            }]);
            assert!(e.tracking.issued.is_empty(), "{:?}", e.tracking.issued);
            submit(&device, vec![e.finish()]);
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert_eq!(errors[0].kind, ValidationKind::BarrierMismatch);
            assert_eq!(resting(&device, target), [TextureState::Undefined; 3]);
        }
    }

    #[test]
    fn a_use_between_the_halves_waits_and_the_end_adds_nothing() {
        let Some(device) = device() else { return };
        use TextureState as T;
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        let (a, b) = (rows(&device, 4), buffer(&device, 1024));
        let mut e = device.encoder(QueueKind::Graphics);
        e.copy_buffer_to_texture(a, &ROWS, target, &whole());
        e.barriers(&[split(target, T::CopyDst, T::ShaderRead, SplitPhase::Begin)]);
        e.copy_texture_to_buffer(target, &whole(), b, &ROWS);
        let before = e.tracking.issued.len();
        e.barriers(&[split(target, T::CopyDst, T::ShaderRead, SplitPhase::End)]);
        assert_eq!(e.tracking.issued.len(), before);
        submit(&device, vec![e.finish()]);
        assert_eq!(device.read_buffer(b, 0, 16).unwrap(), [4; 16]);
        no_errors(&device);
    }

    /// Halves in two lists: each is reported, the move ends with the first list, and the contents
    /// stay.
    #[test]
    fn halves_in_two_lists_still_move_the_image_once() {
        let Some(device) = device() else { return };
        use TextureState as T;
        let target = texture(&device, Format::R32Uint, COPIES | TextureUsage::SAMPLED);
        device
            .write_texture(target, &whole(), &[7; 64], None)
            .unwrap();
        let half = |phase| {
            let mut e = device.encoder(QueueKind::Graphics);
            e.barriers(&[split(target, T::CopyDst, T::ShaderRead, phase)]);
            e.finish()
        };
        let lists = vec![half(SplitPhase::Begin), half(SplitPhase::End)];
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(
            lists[1].tracking.images[0].subs[0].first,
            Some(T::ShaderRead)
        );
        submit(&device, lists);
        assert_eq!(resting(&device, target), [T::ShaderRead]);
        assert_eq!(device.read_texture(target, 0, 0).unwrap().bytes, [7; 64]);
        no_errors(&device);
    }

    // ----- aliasing -----

    /// A placed texture's first move waits for the aliasing barrier: the resource whose memory it
    /// takes is still read before it in the same list, and nothing moves the image ahead of that.
    #[test]
    fn an_aliasing_barrier_spares_what_is_still_read() {
        let Some(device) = device() else { return };
        let mut desc = TextureDesc::d2("placed", 4, 4, Format::R32Uint, COPIES);
        let size = device.texture_placement(&desc).unwrap().size;
        let heap = device.create_transient_heap(size).unwrap();
        let first = device.place_texture(heap, 0, &desc).unwrap();
        desc.label = "over".into();
        let second = device.place_texture(heap, 0, &desc).unwrap();
        let (x, y) = (rows(&device, 11), rows(&device, 22));
        let out = [buffer(&device, 1024), buffer(&device, 1024)];
        let activate = |after: Texture| Barrier::Aliasing {
            before: None,
            after: after.into(),
        };
        for _ in 0..3 {
            let mut e = device.encoder(QueueKind::Graphics);
            for (texture, source, out) in [(first, x, out[0]), (second, y, out[1])] {
                e.barriers(&[activate(texture)]);
                e.copy_buffer_to_texture(source, &ROWS, texture, &whole());
                e.copy_texture_to_buffer(texture, &whole(), out, &ROWS);
            }
            let list = e.finish();
            for image in &list.tracking.images {
                assert_eq!(
                    image.subs[0].first, None,
                    "nothing moves it ahead of the list"
                );
            }
            submit(&device, vec![list]);
            assert_eq!(device.read_buffer(out[0], 0, 16).unwrap(), [11; 16]);
            assert_eq!(device.read_buffer(out[1], 0, 16).unwrap(), [22; 16]);
        }
        no_errors(&device);
    }

    // ----- copies -----

    /// How many barriers `record` issues.
    fn issued(device: &Device, record: impl FnOnce(&mut CommandEncoder)) -> usize {
        let mut e = device.encoder(QueueKind::Graphics);
        record(&mut e);
        let issued = e.tracking.issued.len();
        submit(device, vec![e.finish()]);
        device.wait_idle().unwrap();
        no_errors(device);
        issued
    }

    #[test]
    fn copies_ask_only_for_the_barriers_they_need() {
        let Some(device) = device() else { return };
        let (a, b, c) = (
            buffer(&device, 256),
            buffer(&device, 256),
            buffer(&device, 256),
        );
        // One for the list's first copy; none between copies that share no bytes.
        let apart = issued(&device, |e| {
            for n in 0..8 {
                e.copy_buffer(a, n * 16, b, n * 16, 16);
            }
        });
        assert_eq!(apart, 1);
        // Read after write, write after write, write after read.
        for (n, (from, to)) in [(b, c), (a, b), (c, a)].into_iter().enumerate() {
            let touching = issued(&device, |e| {
                e.copy_buffer(a, 0, b, 0, 64);
                e.copy_buffer(from, 32, to, 32, 64);
            });
            assert_eq!(touching, 2, "case {n}");
        }
        // Reads alone never wait for each other.
        let reads = issued(&device, |e| {
            e.copy_buffer(a, 0, b, 0, 64);
            e.copy_buffer(a, 0, c, 0, 64);
        });
        assert_eq!(reads, 1);
        // A full barrier orders the copies before it ahead of those after it.
        let full = issued(&device, |e| {
            e.copy_buffer(a, 0, b, 0, 64);
            e.full_barrier();
            e.copy_buffer(b, 0, c, 0, 64);
        });
        assert_eq!(full, 2);
        // The caller's barriers do it all: the copies add nothing.
        let on = |buffer, before, after| Barrier::Buffer {
            buffer,
            before,
            after,
            queue_transfer: None,
        };
        use AccessScope as A;
        let mut e = device.encoder(QueueKind::Graphics);
        e.barriers(&[
            on(a, A::COPY_DST, A::COPY_SRC),
            on(b, A::COPY_DST | A::COPY_SRC, A::COPY_DST),
            on(c, A::COPY_DST | A::COPY_SRC, A::COPY_DST),
        ]);
        e.copy_buffer(a, 0, b, 0, 64);
        e.barriers(&[on(b, A::COPY_DST, A::COPY_SRC)]);
        e.copy_buffer(b, 0, c, 0, 64);
        e.barriers(&[
            on(a, A::COPY_SRC, A::COPY_DST),
            on(b, A::COPY_SRC, A::COPY_DST),
            on(c, A::COPY_DST, A::VERTEX),
        ]);
        e.close_barriers();
        assert_eq!(e.tracking.issued.len(), 3, "{:?}", e.tracking.issued);
        submit(&device, vec![e.finish()]);
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// An array's layers land in as many slices of a volume, and each slice counts as written.
    #[test]
    fn a_copy_into_one_slice_waits_for_the_array_copied_into_them_all() {
        let Some(device) = device() else { return };
        let mut desc = TextureDesc::d2("array", 4, 4, Format::R32Uint, COPIES);
        desc.array_layers = 4;
        let array = device.create_texture(&desc).unwrap();
        (desc.array_layers, desc.extent) = (1, [4, 4, 4]);
        desc.dimension = TextureDimension::D3;
        let volume = device.create_texture(&desc).unwrap();
        let all = TextureRegion {
            extent: [4, 4, 4],
            ..whole()
        };
        // Zeroes in every layer, so what lands last shows.
        for z in 0..4 {
            let layer = TextureRegion {
                origin: [0, 0, z],
                ..whole()
            };
            device.write_texture(array, &layer, &[0; 64], None).unwrap();
        }
        for z in [0, 2] {
            let source = rows(&device, 7);
            let slice = TextureRegion {
                origin: [0, 0, z],
                ..whole()
            };
            let mut e = device.encoder(QueueKind::Graphics);
            e.copy_texture(array, &all, volume, &all);
            e.copy_buffer_to_texture(source, &ROWS, volume, &slice);
            let barriers = &e.tracking.issued;
            assert_eq!(barriers.len(), 2, "slice {z}: {barriers:?}");
            let out = buffer(&device, 1024);
            e.copy_texture_to_buffer(volume, &slice, out, &ROWS);
            submit(&device, vec![e.finish()]);
            assert_eq!(device.read_buffer(out, 0, 16).unwrap(), [7; 16]);
            no_errors(&device);
        }
    }

    #[test]
    fn copies_no_barrier_covers_end_their_list_with_one() {
        let Some(device) = device() else { return };
        let (a, b) = (buffer(&device, 64), buffer(&device, 64));
        let mut e = device.encoder(QueueKind::Graphics);
        e.copy_buffer(a, 0, b, 0, 64);
        e.barriers(&[Barrier::Buffer {
            buffer: b,
            before: AccessScope::COPY_DST,
            after: AccessScope::VERTEX,
            queue_transfer: None,
        }]);
        e.close_barriers();
        // `a` was read, and nothing orders a later write after that.
        let Some(Issued::Barrier(last)) = e.tracking.issued.last() else {
            panic!()
        };
        assert_eq!(
            last.global,
            Some((
                Scope::writes(super::COPIES, Stage::ALL_TRANSFER),
                Scope::all_after()
            ))
        );
        let ended = e.tracking.issued.len();
        e.close_barriers();
        assert_eq!(e.tracking.issued.len(), ended, "once");
        submit(&device, vec![e.finish()]);
        device.wait_idle().unwrap();
        no_errors(&device);
    }

    /// A pass waits, in the stages that read them, for the copies that wrote its vertices, its
    /// indices and its draws' arguments; the layer in use reports none of these when missing.
    #[test]
    fn a_pass_waits_for_its_vertices_indices_and_arguments() {
        let Some(device) = device() else { return };
        const SHADER: &str = "\
@vertex fn vs(@location(0) at: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(at, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
";
        let library = euc_rhi::ShaderLibrary::new();
        let mut desc = euc_rhi::GraphicsPipelineDesc::new("waits", library.stage(SHADER, "vs"));
        desc.fragment = Some(library.stage(SHADER, "fs"));
        desc.color_targets = vec![euc_rhi::ColorTarget::new(Format::Rgba8Unorm)];
        desc.vertex_buffers = vec![euc_rhi::VertexBufferLayout {
            stride: 8,
            step: euc_rhi::VertexStepMode::Vertex,
            attributes: vec![euc_rhi::VertexAttribute {
                location: 0,
                format: euc_rhi::VertexFormat::Float32x2,
                offset: 0,
            }],
        }];
        let cache = device.pipeline_cache();
        let desc = euc_rhi::PipelineDesc::Graphics(desc);
        let pipeline = cache.get_or_create_blocking(&desc, &library);
        assert_eq!(cache.error(pipeline), None);
        let target = texture(&device, Format::Rgba8Unorm, TextureUsage::COLOR_TARGET);
        let usage = BufferUsage::COPY_DST
            | BufferUsage::VERTEX
            | BufferUsage::INDEX
            | BufferUsage::INDIRECT;
        let make = || {
            let desc = BufferDesc::new("waits", 64, usage);
            device.create_buffer_init(&desc, &[0; 64]).unwrap()
        };
        let buffers = [make(), make(), make()];
        let reads = [
            (Stage::VERTEX_ATTRIBUTE_INPUT, Access::VERTEX_ATTRIBUTE_READ),
            (Stage::INDEX_INPUT, Access::INDEX_READ),
            (Stage::DRAW_INDIRECT, Access::INDIRECT_COMMAND_READ),
        ];
        for (written, (stage, access)) in buffers.into_iter().zip(reads) {
            let mut e = device.encoder(QueueKind::Graphics);
            let draw = |e: &mut CommandEncoder| {
                e.begin_render_pass(&euc_rhi::RenderPassDesc {
                    label: "waits".into(),
                    color: vec![euc_rhi::ColorAttachment::clear(target, [0.0; 4])],
                    ..euc_rhi::RenderPassDesc::default()
                });
                e.set_pipeline(pipeline);
                e.set_vertex_buffer(0, buffers[0], 0);
                e.set_index_buffer(buffers[1], 0, euc_rhi::IndexFormat::U32);
                e.draw_indexed_indirect(buffers[2], 0);
                e.end_render_pass();
            };
            // The first of a list waits for everything before it, whatever it reads.
            draw(&mut e);
            e.clear_buffer(written, 0, None);
            let before = e.tracking.issued.len();
            draw(&mut e);
            let waits = e.tracking.issued[before..].iter().any(|issued| {
                let Issued::Barrier(batch) = issued else {
                    return false;
                };
                let buffers = batch.buffers.iter().map(|(_, from, to)| (*from, *to));
                batch.global.into_iter().chain(buffers).any(|(from, to)| {
                    from.access.contains(Access::TRANSFER_WRITE)
                        && to.stages.contains(stage)
                        && to.access.contains(access)
                })
            });
            assert!(waits, "{access:?}: {:?}", &e.tracking.issued[before..]);
            submit(&device, vec![e.finish()]);
            device.wait_idle().unwrap();
            no_errors(&device);
        }
    }

    /// Uploads into the same bytes land in the order they were made, in one submit.
    #[test]
    fn uploads_over_each_other_land_in_order() {
        let Some(device) = device() else { return };
        let data = buffer(&device, 64 << 10);
        let target = texture(&device, Format::R32Uint, COPIES);
        for value in 1..=40 {
            device.write_buffer(data, 0, &[value; 32 << 10]).unwrap();
            device
                .write_texture(target, &whole(), &[value; 64], None)
                .unwrap();
        }
        let bytes = device.read_buffer(data, 0, 32 << 10).unwrap();
        assert!(bytes.iter().all(|b| *b == 40));
        assert_eq!(device.read_texture(target, 0, 0).unwrap().bytes, [40; 64]);
        no_errors(&device);
    }

    #[test]
    fn another_familys_texture_barrier_is_reported_and_moves_nothing() {
        let Some(device) = device() else { return };
        use std::sync::atomic::Ordering::Relaxed;
        let target = texture(&device, Format::R32Uint, COPIES);
        let compute = device.shared.plan.for_kind(QueueKind::AsyncCompute);
        let foreign = &device.shared.timeline.queues[compute].foreign;
        foreign.store(true, Relaxed);
        let mut e = device.encoder(QueueKind::AsyncCompute);
        use TextureState::{CopyDst, Undefined};
        e.barriers(&[split(target, Undefined, CopyDst, SplitPhase::Begin)]);
        e.barriers(&[split(target, Undefined, CopyDst, SplitPhase::End)]);
        let list = e.finish();
        assert!(list.tracking.images.is_empty());
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ValidationKind::Unsupported);
        foreign.store(false, Relaxed);
    }
}
