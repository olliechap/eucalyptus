//! Instancing at volume (GEOM-15): instanced draws, per-instance cull data and instance batches.
//!
//! The instance cull keeps an instance by appending one entry, its visible-list word and its
//! draw bin, to a scratch list. Before anything draws, the batcher regroups the entries into one
//! instanced draw per bin, mesh and LOD, so a forest of a few tree meshes draws in a few dozen
//! indirect draws however many trees it has. It runs on the GPU in four compute passes with no
//! CPU work per instance:
//!
//! 1. `batch_count`: each entry counts itself against its `(bin, geometry, LOD)` key.
//! 2. `batch_scan`: per bin, one workgroup turns the counts into each key's first entry and draw
//!    index within the bin, keys in order, so the draws of a bin come out sorted by geometry and
//!    LOD, and the bin's entry and draw totals.
//! 3. `batch_scatter`: each entry writes its `slot | lod << 28` word to its key's run in the
//!    visible list, after the entries of every bin before its own (the global scan).
//! 4. `batch_draws`: each key with entries writes one draw, `instance_count` entries from its
//!    run, and the bin's count becomes its number of draws.
//!
//! The lists scale with draws, not with instances times bins (GEOM-30, [`DrawListLayout`]): the
//! draw arguments hold [`DrawListLayout::stride`] draws a bin (the batch keys, or the scene's
//! capacity where that is smaller), and the visible list is one list of the scene's capacity,
//! partitioned by bin, followed by the scratch (two words a slot). Every per-slot list is at most
//! 12 bytes a slot, below the scene's own 32-byte records, so whatever capacity the scene admits
//! on a device, its lists fit the same storage binding.
//!
//! The renderer's contract is unchanged: entry `first_instance + i` of the visible list names
//! the instance a draw's `i`th instance is, and bin `b`'s draws start at entry `b * stride` of
//! the arguments ([`euc_renderer::draw_stride`]). The batcher runs on both culling passes'
//! lists, the debug view's occlusion-culled bins and shadow views; a frozen view replays the
//! batched lists.
//!
//! [`InstanceCulling`] gives instances a LOD bias and a draw distance range
//! ([`InstanceCullData`]), read by the cull from a per-slot buffer that is written only when the
//! scene's slots or the table change. [`InstanceBatch`] spawns one mesh at many transforms and
//! gives them all one [`InstanceCullData`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::impostor::{Handover, ImpostorId, Impostors};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::PassContext;
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, MaterialId, PrepareContext, RenderError,
    StaticCellId,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindingResource, BindingType, Buffer, ComputePassDesc, Device,
    Format, PipelineHandle, Texture, TextureDesc, TextureRegion, TextureUsage,
};

/// How the culls read the cull table, a `texture_2d<u32>` bound as `cull_table`: entry `i` is
/// texel `(i % width, i / width)`, the width being the texture's own ([`CullDataBuffer`] takes it
/// from the device's 2D texture limit). A texture, not a storage buffer, so the culls stay within
/// WebGPU's 8 storage buffers a stage (GEOM-28).
pub(crate) const CULL_TABLE_WGSL: &str = r#"
fn cull_entry(i: u32) -> vec4<u32> {
    let width = textureDimensions(cull_table).x;
    return textureLoad(cull_table, vec2<i32>(i32(i % width), i32(i / width)), 0);
}
// Slot `slot`'s `crate::InstanceCullData`: the LOD bias, the least and the greatest draw
// distance (0 for none) and the impostor distance.
fn cull_data(slot: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(cull_entry(slot));
}
"#;

/// Words before the per-key entries of the batch table: four per bin, for up to
/// [`crate::DEBUG_DRAW_BINS`] bins.
pub(crate) const TABLE_HEADER_WORDS: u64 = 64;
/// LODs a geometry can have in the cull (`geometries[g].lods`).
const LODS: u32 = 4;

const BATCH_WGSL: &str = r#"
struct BatchParams {
    capacity: u32,
    bins: u32,
    // Geometry slots times four LODs.
    keys: u32,
    // The draws of bins 0 to `count_draws - 1` are counted into `stats[12]`.
    count_draws: u32,
    // Draw arguments a bin: bin `b`'s draws start at entry `b * stride` (`crate::DrawListLayout`).
    stride: u32,
    // The stats word counting the entries in the scratch: 14 for the first pass, 15 the late.
    entries: u32,
    pad0: u32,
    pad1: u32,
};
struct DrawArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};
@group(2) @binding(0) var<uniform> bp: BatchParams;
@group(2) @binding(1) var<storage, read_write> args: array<DrawArgs>;
@group(2) @binding(2) var<storage, read_write> counts: array<u32>;
// The visible list, `capacity` words, then the cull's scratch: two words an entry, its word and
// its bin.
@group(2) @binding(3) var<storage, read_write> visible: array<u32>;
// Four words a bin (entries, draws), then four a key of each bin (count, first entry in the
// bin, draw, entries placed).
@group(2) @binding(4) var<storage, read_write> table: array<atomic<u32>>;
@group(2) @binding(5) var<storage, read_write> stats: array<atomic<u32>>;

const HEADER: u32 = 64u;

fn entry_of(bin: u32, key: u32) -> u32 {
    return HEADER + (bin * bp.keys + key) * 4u;
}

fn key_of(word: u32) -> u32 {
    let g = instance_geometry(draw_slot(word));
    return min(g, bp.keys / 4u - 1u) * 4u + ((word >> 28u) & 3u);
}

// The scratch entry `i`, `(word, bin)`, or a bin of `bp.bins` past the last entry.
fn scratch(i: u32) -> vec2<u32> {
    if (i >= atomicLoad(&stats[bp.entries])) {
        return vec2<u32>(0u, bp.bins);
    }
    let at = bp.capacity + 2u * i;
    return vec2<u32>(visible[at], min(visible[at + 1u], bp.bins));
}

// The first entry of `bin` in the visible list: the entries of every bin before it.
fn bin_base(bin: u32) -> u32 {
    var base = 0u;
    for (var b = 0u; b < bin; b = b + 1u) {
        base = base + atomicLoad(&table[b * 4u]);
    }
    return base;
}

@compute @workgroup_size(64)
fn batch_count(@builtin(global_invocation_id) gid: vec3<u32>) {
    let e = scratch(gid.x);
    if (e.y >= bp.bins) {
        return;
    }
    atomicAdd(&table[entry_of(e.y, key_of(e.x))], 1u);
}

var<workgroup> sums: array<vec2<u32>, 64>;

@compute @workgroup_size(64)
fn batch_scan(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) t: u32) {
    let b = wid.x;
    let chunk = (bp.keys + 63u) / 64u;
    let start = min(t * chunk, bp.keys);
    let end = min(start + chunk, bp.keys);
    var own = vec2<u32>(0u);
    for (var k = start; k < end; k = k + 1u) {
        let n = atomicLoad(&table[entry_of(b, k)]);
        own = own + vec2<u32>(n, min(n, 1u));
    }
    sums[t] = own;
    workgroupBarrier();
    if (t == 0u) {
        var acc = vec2<u32>(0u);
        for (var j = 0u; j < 64u; j = j + 1u) {
            let s = sums[j];
            sums[j] = acc;
            acc = acc + s;
        }
        atomicStore(&table[b * 4u], acc.x);
        atomicStore(&table[b * 4u + 1u], acc.y);
    }
    workgroupBarrier();
    var acc = sums[t];
    for (var k = start; k < end; k = k + 1u) {
        let e = entry_of(b, k);
        let n = atomicLoad(&table[e]);
        if (n > 0u) {
            atomicStore(&table[e + 1u], acc.x);
            atomicStore(&table[e + 2u], acc.y);
            acc = acc + vec2<u32>(n, 1u);
        }
    }
}

// Each entry goes to its key's run in the visible list: the bins one after another, each bin's
// keys in order.
@compute @workgroup_size(64)
fn batch_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let s = scratch(gid.x);
    if (s.y >= bp.bins) {
        return;
    }
    let e = entry_of(s.y, key_of(s.x));
    let first = bin_base(s.y) + atomicLoad(&table[e + 1u]);
    visible[first + atomicAdd(&table[e + 3u], 1u)] = s.x;
}

@compute @workgroup_size(64)
fn batch_draws(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    let b = gid.y;
    if (k >= bp.keys || b >= bp.bins) {
        return;
    }
    if (k == 0u) {
        let draws = atomicLoad(&table[b * 4u + 1u]);
        counts[b] = draws;
        if (b < bp.count_draws) {
            atomicAdd(&stats[12], draws);
        }
    }
    let e = entry_of(b, k);
    let n = atomicLoad(&table[e]);
    if (n == 0u) {
        return;
    }
    let range = geometries[k / 4u].lods[k % 4u];
    let first = bin_base(b) + atomicLoad(&table[e + 1u]);
    let at = b * bp.stride + atomicLoad(&table[e + 2u]);
    args[at] = DrawArgs(range.x, n, range.y, bitcast<i32>(range.z), first);
}
"#;

/// The batcher's pipelines and layout ([`crate::CullingFeature`] runs it).
#[derive(Clone, Copy)]
pub(crate) struct Batcher {
    count: PipelineHandle,
    scan: PipelineHandle,
    scatter: PipelineHandle,
    draws: PipelineHandle,
    pub(crate) layout: BindGroupLayout,
}

/// One run of the batcher over a set of draw lists.
#[derive(Clone, Copy)]
pub(crate) struct BatchRun {
    pub params: Buffer,
    pub args: Buffer,
    pub counts: Buffer,
    pub visible: Buffer,
    pub table: Buffer,
    pub stats: Buffer,
    pub capacity: u32,
    pub bins: u32,
    pub keys: u32,
    /// Draw arguments a bin ([`DrawListLayout::stride`]).
    pub stride: u32,
    /// Threads per entry pass: at least the entries over all bins (each instance is in at most
    /// one bin of a set of lists).
    pub entries: u32,
    /// The stats word counting the scratch's entries: the first pass's, or the late pass's.
    pub late: bool,
    /// The leading bins whose draws are counted into the view's draw count: the
    /// [`euc_renderer::DRAW_BINS`] bins drawn, plus a shadow view's fading bins
    /// ([`euc_renderer::SHADOW_FADE_BINS`]), but never the debug view's culled bins.
    pub count_draws: u32,
}

/// Bytes of the batch table for `bins` bins of `keys` keys.
pub(crate) fn table_size(bins: u32, keys: u32) -> u64 {
    (TABLE_HEADER_WORDS + bins as u64 * keys as u64 * 4) * 4
}

/// Bytes of the batcher's parameters.
pub(crate) const BATCH_PARAMS_BYTES: u64 = 32;

/// The stats word counting the first pass's scratch entries; the late pass counts in the next.
pub(crate) const ENTRY_COUNT_WORD: u32 = 14;

/// Bytes of an indexed indirect draw.
const ARGS_STRIDE: u64 = euc_renderer::DRAW_ARGS_STRIDE;

/// The size of one set of per-view draw lists (GEOM-30): what the cull, the batcher and every
/// pass that draws them bind. With batching the draw arguments hold [`Self::stride`] draws a bin
/// and the visible list is one list of the scene's capacity, then the cull's scratch; without
/// it each kept instance has its own draw, and every bin room for every slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawListLayout {
    /// Draw bins: [`euc_renderer::DRAW_BINS`], or more for a shadow view's fading bins or the
    /// debug view's culled bins.
    pub bins: u32,
    /// The scene's capacity in slots.
    pub capacity: u32,
    /// Batch keys: four LODs for every geometry slot.
    pub keys: u32,
    /// Whether the batcher regroups the lists.
    pub batched: bool,
}

impl DrawListLayout {
    /// Draws a bin has room for: a bin draws at most one draw per key, and at most one per
    /// instance; without batching, one per slot.
    pub fn stride(&self) -> u32 {
        if self.batched {
            self.keys.min(self.capacity).max(1)
        } else {
            self.capacity.max(1)
        }
    }

    /// Bytes of the draw arguments, [`euc_renderer::DRAW_ARGS`].
    pub fn args_bytes(&self) -> u64 {
        u64::from(self.bins) * u64::from(self.stride()) * ARGS_STRIDE
    }

    /// Bytes of the draw counts, a word a bin, [`euc_renderer::DRAW_COUNTS`].
    pub fn counts_bytes(&self) -> u64 {
        (u64::from(self.bins) * 4).max(16)
    }

    /// Bytes of the visible list, [`euc_renderer::DRAW_VISIBLE`]: with batching the list and
    /// the scratch, three words a slot; without, a word a slot of every bin.
    pub fn visible_bytes(&self) -> u64 {
        let words = if self.batched {
            3
        } else {
            u64::from(self.bins)
        };
        (words * u64::from(self.capacity) * 4).max(16)
    }

    /// Bytes of the batcher's table, 0 without batching.
    pub fn table_bytes(&self) -> u64 {
        if self.batched {
            table_size(self.bins, self.keys)
        } else {
            0
        }
    }

    /// Every buffer the cull and the batcher bind for these lists, with its graph name and its
    /// bytes: the draw arguments, the counts, the visible list and the batch table.
    pub fn bindings(&self) -> [(&'static str, u64); 4] {
        [
            (euc_renderer::DRAW_ARGS, self.args_bytes()),
            (euc_renderer::DRAW_COUNTS, self.counts_bytes()),
            (euc_renderer::DRAW_VISIBLE, self.visible_bytes()),
            (crate::culling::BATCH_TABLE, self.table_bytes()),
        ]
    }
}

/// The batch keys for a scene: four LODs for every geometry slot.
pub(crate) fn batch_keys(scene: &GpuScene) -> u32 {
    scene.meshes().geometry_count().max(1) * LODS
}

impl Batcher {
    pub(crate) fn register(
        ctx: &PrepareContext<'_>,
        compute: impl Fn(&str, &str, &str, Vec<BindGroupLayout>) -> Result<PipelineHandle, RenderError>,
    ) -> Result<Self, RenderError> {
        let entries = vec![
            BindingType::UniformBuffer,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
            BindingType::STORAGE_RW,
        ];
        let layout = crate::culling::layout(ctx.device, "geometry.batch", entries)?;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{BATCH_WGSL}");
        let layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
        let pipeline = |entry: &str| {
            compute(
                &format!("geometry.{entry}"),
                &source,
                entry,
                layouts.clone(),
            )
        };
        Ok(Self {
            count: pipeline("batch_count")?,
            scan: pipeline("batch_scan")?,
            scatter: pipeline("batch_scatter")?,
            draws: pipeline("batch_draws")?,
            layout,
        })
    }

    /// Regroups `run`'s lists into instanced draws, after the cull that wrote them. Each step
    /// is its own compute pass, so it sees everything the one before wrote.
    pub(crate) fn record(
        &self,
        ctx: &mut PassContext<'_>,
        view_group: &BindGroupDesc,
        scene_group: euc_rhi::BindGroup,
        run: BatchRun,
    ) {
        let mut bytes = Vec::with_capacity(BATCH_PARAMS_BYTES as usize);
        let entries = ENTRY_COUNT_WORD + u32::from(run.late);
        for word in [
            run.capacity,
            run.bins,
            run.keys,
            run.count_draws,
            run.stride,
            entries,
            0,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        ctx.encoder.update_buffer(run.params, 0, &bytes);
        ctx.encoder
            .clear_buffer(run.table, 0, Some(table_size(run.bins, run.keys)));
        let group = BindGroupDesc::sequential(
            "geometry.batch",
            self.layout,
            vec![
                BindingResource::buffer(run.params),
                BindingResource::buffer(run.args),
                BindingResource::buffer(run.counts),
                BindingResource::buffer(run.visible),
                BindingResource::buffer(run.table),
                BindingResource::buffer(run.stats),
            ],
        );
        let entries = run.entries.div_ceil(64).max(1);
        let steps = [
            (self.count, "geometry.batch_count", [entries, 1]),
            (self.scan, "geometry.batch_scan", [run.bins, 1]),
            (self.scatter, "geometry.batch_scatter", [entries, 1]),
            (
                self.draws,
                "geometry.batch_draws",
                [run.keys.div_ceil(64), run.bins],
            ),
        ];
        for (pipeline, label, [x, y]) in steps {
            ctx.encoder.begin_compute_pass(&ComputePassDesc::new(label));
            ctx.encoder.set_pipeline(pipeline);
            ctx.bind_desc(0, view_group);
            ctx.encoder.set_bind_group(1, scene_group);
            ctx.bind_desc(2, &group);
            ctx.encoder.dispatch(x, y, 1);
            ctx.encoder.end_compute_pass();
        }
    }
}

/// The draws the batcher makes of one bin's kept instances, as `(geometry, lod, instances)` in
/// the order it writes them (by geometry, then LOD). The CPU twin of the GPU batcher, for tests
/// and tools.
pub fn batch_draws(kept: &[(GeometryId, u32)]) -> Vec<(GeometryId, u32, u32)> {
    let mut runs: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (geometry, lod) in kept {
        *runs.entry((geometry.0, lod & 3)).or_default() += 1;
    }
    runs.into_iter()
        .map(|((g, lod), n)| (GeometryId(g), lod, n))
        .collect()
}

/// One set of per-view draw lists as the batcher leaves them ([`DrawListLayout`]): the draw
/// arguments, `[index_count, instance_count, first_index, base_vertex, first_instance]` with bin
/// `b`'s at `b * stride`, the draw count of each bin, and the visible list's used entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawLists {
    pub args: Vec<[u32; 5]>,
    pub counts: Vec<u32>,
    pub visible: Vec<u32>,
}

impl DrawLists {
    /// The same lists with each draw's run of the visible list sorted: the GPU places the
    /// entries of one key in any order.
    pub fn canonical(mut self) -> Self {
        for draw in &self.args {
            let (first, n) = (draw[4] as usize, draw[1] as usize);
            if n > 0 && first + n <= self.visible.len() {
                self.visible[first..first + n].sort_unstable();
            }
        }
        self
    }
}

/// The CPU twin of the batched lists (GEOM-30): `entries` are the kept instances as the cull
/// appends them, `(bin, geometry, word)`, the word being the visible list's `slot | lod << 28`
/// (a culled entry's LOD plus four, a fading entry's bits); `ranges` holds each `(geometry, LOD)`'s
/// `(index_count, first_index, base_vertex)`, zero where it has none. Bins come one after another in the visible list,
/// each bin's draws sorted by geometry and LOD, and each draw's run in `entries`' order.
/// Entries past `layout`'s bins are dropped, as the GPU drops them.
pub fn draw_lists(
    layout: &DrawListLayout,
    entries: &[(u32, GeometryId, u32)],
    ranges: &BTreeMap<(GeometryId, u32), (u32, u32, i32)>,
) -> DrawLists {
    let keys = layout.keys.max(LODS);
    let key_of =
        |geometry: GeometryId, word: u32| (geometry.0.min(keys / LODS - 1), (word >> 28) & 3);
    let mut runs: BTreeMap<(u32, (u32, u32)), Vec<u32>> = BTreeMap::new();
    for (bin, geometry, word) in entries {
        if *bin < layout.bins {
            runs.entry((*bin, key_of(*geometry, *word)))
                .or_default()
                .push(*word);
        }
    }
    let stride = layout.stride() as usize;
    let mut lists = DrawLists {
        args: vec![[0; 5]; layout.bins as usize * stride],
        counts: vec![0; layout.bins as usize],
        visible: Vec::new(),
    };
    for ((bin, (g, lod)), words) in runs {
        let draw = lists.counts[bin as usize] as usize;
        let (index_count, first_index, base_vertex) = ranges
            .get(&(GeometryId(g), lod))
            .copied()
            .unwrap_or_default();
        lists.args[bin as usize * stride + draw] = [
            index_count,
            words.len() as u32,
            first_index,
            base_vertex as u32,
            lists.visible.len() as u32,
        ];
        lists.counts[bin as usize] += 1;
        lists.visible.extend(words);
    }
    lists
}

/// An instance's own culling: a LOD bias, a draw distance range and the distance it is drawn
/// as its impostor from. The default changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InstanceCullData {
    /// Scales the projected-error threshold by `2^lod_bias` for this instance: 1 picks coarser
    /// LODs at half the distance, -1 finer ones at twice it.
    pub lod_bias: f32,
    /// Not drawn while the camera is nearer the bounds' centre than this, in metres.
    pub min_distance: f32,
    /// Not drawn from this distance from the bounds' centre on, in metres; 0 is no limit.
    pub max_distance: f32,
    /// From this distance from the bounds' centre on, the instance is drawn as its geometry's
    /// impostor ([`crate::Impostors::set_geometry_impostor`]) instead of its mesh, where the
    /// culling feature has the impostor table ([`crate::CullingFeature::with_impostors`]); 0
    /// never (GEOM-24). Main perspective views measure from their camera, shadow views from
    /// the frame's first main perspective view.
    pub imposter_distance: f32,
}

impl InstanceCullData {
    /// No bias and no distance limit.
    pub const NONE: Self = Self {
        lod_bias: 0.0,
        min_distance: 0.0,
        max_distance: 0.0,
        imposter_distance: 0.0,
    };

    /// Drawn at most `max_distance` metres away, with `lod_bias`.
    pub fn new(lod_bias: f32, max_distance: f32) -> Self {
        Self {
            lod_bias,
            min_distance: 0.0,
            max_distance,
            imposter_distance: 0.0,
        }
    }

    /// The same, drawn as its geometry's impostor from `distance` metres on (0 never).
    pub fn with_impostor(self, distance: f32) -> Self {
        Self {
            imposter_distance: distance,
            ..self
        }
    }

    /// Whether a main view `distance` metres from the bounds' centre draws the instance at
    /// all, as its mesh or its impostor. The CPU twin of the cull's distance test. Shadow views
    /// and orthographic views do not test distance.
    pub fn in_range(&self, distance: f32) -> bool {
        distance >= self.min_distance && (self.max_distance <= 0.0 || distance < self.max_distance)
    }

    /// Whether a main perspective view `distance` metres away draws the instance as its
    /// impostor (where its geometry has one): in range and at or past the impostor distance.
    pub fn draws_impostor(&self, distance: f32) -> bool {
        self.in_range(distance)
            && self.imposter_distance > 0.0
            && distance >= self.imposter_distance
    }

    /// The impostor's share of the instance's pixels, in sixteenths, in a main perspective view
    /// `distance` metres away with a cross-fade band of `band_m` (GEOM-25): 1..=15 from the
    /// impostor distance to `band_m` past it, rising with distance, where the mesh is drawn as
    /// well as the impostor; 0 everywhere else. The CPU twin of the cull's `band_fade`.
    pub fn fade(&self, distance: f32, band_m: f32) -> u32 {
        if band_m.is_nan() || band_m <= 0.0 || !self.draws_impostor(distance) {
            return 0;
        }
        let past = distance - self.imposter_distance;
        if past >= band_m {
            return 0;
        }
        (1 + (past / band_m * 15.0) as u32).min(15)
    }

    /// Whether a main perspective view `distance` metres away draws the instance as its mesh:
    /// in range and not as its impostor. Exactly one of the two, or neither, at every distance.
    pub fn draws_mesh(&self, distance: f32) -> bool {
        self.in_range(distance) && !self.draws_impostor(distance)
    }

    /// The error threshold the instance's LOD is picked against ([`crate::select_lod`]).
    pub fn threshold_px(&self, threshold_px: f32) -> f32 {
        threshold_px * self.lod_bias.exp2()
    }

    fn check(&self) -> Result<(), String> {
        let finite = [
            self.lod_bias,
            self.min_distance,
            self.max_distance,
            self.imposter_distance,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || self.min_distance < 0.0
            || self.max_distance < 0.0
            || self.imposter_distance < 0.0
        {
            return Err(format!("instance cull data is not valid: {self:?}"));
        }
        if self.lod_bias.abs() > 16.0 {
            return Err(format!(
                "a LOD bias of {} is outside -16 to 16",
                self.lod_bias
            ));
        }
        Ok(())
    }

    fn to_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (chunk, v) in out.as_chunks_mut::<4>().0.iter_mut().zip([
            self.lod_bias,
            self.min_distance,
            self.max_distance,
            self.imposter_distance,
        ]) {
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

#[derive(Default)]
pub(crate) struct CullTable {
    by_instance: BTreeMap<InstanceId, InstanceCullData>,
    revision: u64,
}

/// Per-instance cull data ([`InstanceCullData`]) for [`crate::CullingFeature::with_instance_culling`].
/// Cloning shares the table. Instances without an entry have none. The feature writes it into a
/// per-slot GPU buffer only when the table or the scene's slots change.
#[derive(Clone, Default)]
pub struct InstanceCulling(Arc<Mutex<CullTable>>);

impl InstanceCulling {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, CullTable> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives `instance` its cull data; [`InstanceCullData::NONE`] removes it.
    pub fn set(&self, instance: InstanceId, data: InstanceCullData) -> Result<(), String> {
        self.set_many(&[instance], data)
    }

    /// Gives every one of `instances` the same cull data.
    pub fn set_many(&self, instances: &[InstanceId], data: InstanceCullData) -> Result<(), String> {
        data.check()?;
        let mut table = self.lock();
        for id in instances {
            if data == InstanceCullData::NONE {
                table.by_instance.remove(id);
            } else {
                table.by_instance.insert(*id, data);
            }
        }
        table.revision += 1;
        Ok(())
    }

    /// Removes the cull data of `instances`.
    pub fn remove(&self, instances: &[InstanceId]) {
        let mut table = self.lock();
        for id in instances {
            table.by_instance.remove(id);
        }
        table.revision += 1;
    }

    /// `instance`'s cull data, if it has any.
    pub fn get(&self, instance: InstanceId) -> Option<InstanceCullData> {
        self.lock().by_instance.get(&instance).copied()
    }

    /// Instances with cull data.
    pub fn len(&self) -> usize {
        self.lock().by_instance.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn revision(&self) -> u64 {
        self.lock().revision
    }

    /// The slots of `scene` whose instance switches to an impostor (GEOM-24): each with its
    /// impostor distance and its geometry's impostor in `map`. Exactly the instances
    /// [`Self::slot_bytes`] leaves a non-zero impostor distance, for the shadow maps lighting
    /// culls on the CPU (LGT-19).
    pub(crate) fn switching_slots(
        &self,
        scene: &GpuScene,
        map: &BTreeMap<GeometryId, ImpostorId>,
    ) -> Vec<(u32, f32, ImpostorId)> {
        let table = self.lock();
        if map.is_empty()
            || !table
                .by_instance
                .values()
                .any(|d| d.imposter_distance > 0.0)
        {
            return Vec::new();
        }
        let mut geometry_of = vec![None; scene.capacity() as usize];
        for (slot, geometry, _) in scene.draw_items() {
            if let Some(g) = geometry_of.get_mut(slot as usize) {
                *g = Some(geometry);
            }
        }
        let mut out = Vec::new();
        for (id, data) in &table.by_instance {
            if data.imposter_distance <= 0.0 {
                continue;
            }
            let Some(slot) = scene.slot(*id) else {
                continue;
            };
            let impostor = geometry_of
                .get(slot as usize)
                .copied()
                .flatten()
                .and_then(|g| map.get(&g));
            if let Some(impostor) = impostor {
                out.push((slot, data.imposter_distance, *impostor));
            }
        }
        out
    }

    /// The bytes for `scene`: 16 per slot up to its capacity, zero where an instance has none;
    /// then one `u32` per geometry slot: 0, or one more than the index of the impostor its
    /// instances are handed to (GEOM-24) in the returned layout. An instance whose geometry has
    /// no impostor in `map` gets an impostor distance of 0. Entries of instances no longer in
    /// the scene are dropped.
    fn slot_bytes(
        &self,
        scene: &GpuScene,
        map: &BTreeMap<GeometryId, ImpostorId>,
    ) -> (Vec<u8>, Handover) {
        let capacity = scene.capacity().max(1) as usize;
        let geometries = scene.meshes().geometry_count() as usize;
        let mut bytes = vec![0u8; capacity * 16 + geometries.div_ceil(4).max(1) * 16];
        let mut table = self.lock();
        // Which geometry each slot draws, only when some instance can switch.
        let switching = !map.is_empty()
            && table
                .by_instance
                .values()
                .any(|d| d.imposter_distance > 0.0);
        let mut geometry_of = Vec::new();
        if switching {
            geometry_of = vec![None; scene.capacity() as usize];
            for (slot, geometry, _) in scene.draw_items() {
                if let Some(g) = geometry_of.get_mut(slot as usize) {
                    *g = Some(geometry);
                }
            }
        }
        let mut counts: BTreeMap<ImpostorId, u32> = BTreeMap::new();
        table.by_instance.retain(|id, data| {
            let Some(slot) = scene.slot(*id) else {
                return false;
            };
            let mut data = *data;
            let impostor = geometry_of
                .get(slot as usize)
                .copied()
                .flatten()
                .and_then(|g| map.get(&g));
            match impostor {
                Some(i) if data.imposter_distance > 0.0 => *counts.entry(*i).or_default() += 1,
                _ => data.imposter_distance = 0.0,
            }
            let at = slot as usize * 16;
            bytes[at..at + 16].copy_from_slice(&data.to_bytes());
            true
        });
        let header = counts.len() as u32 * 4;
        let mut first = header;
        let mut handover = Handover::default();
        let mut index = BTreeMap::new();
        for (k, (id, n)) in counts.into_iter().enumerate() {
            handover.kinds.push((id, first, n));
            index.insert(id, k as u32);
            first += n;
        }
        handover.words = first;
        for (geometry, impostor) in map {
            let g = geometry.0 as usize;
            if let (true, Some(k)) = (g < geometries, index.get(impostor)) {
                let at = capacity * 16 + g * 4;
                bytes[at..at + 4].copy_from_slice(&(k + 1).to_le_bytes());
            }
        }
        (bytes, handover)
    }
}

/// The GPU side of an [`InstanceCulling`] table: one 16-byte entry per scene slot, then the
/// impostor of each geometry (GEOM-24), in an `Rgba32Uint` texture as wide as the device's 2D
/// texture limit allows ([`CULL_TABLE_WGSL`]).
pub(crate) struct CullDataBuffer {
    pub(crate) table: InstanceCulling,
    pub(crate) texture: Option<Texture>,
    /// Entries in a row of the texture.
    width: u32,
    /// Rows of the texture.
    rows: u32,
    /// `(scene draw revision, scene capacity, table revision, geometry revision, impostor
    /// map revision)` when written.
    written: Option<(u64, u32, u64, u64, u64)>,
    /// Times the slots were written, for the `instance_cull.writes` counter.
    pub(crate) writes: u64,
    /// The hand-over layout written with the slots.
    pub(crate) handover: Handover,
}

impl CullDataBuffer {
    pub(crate) fn new(table: InstanceCulling) -> Self {
        Self {
            table,
            texture: None,
            width: 0,
            rows: 0,
            written: None,
            writes: 0,
            handover: Handover::default(),
        }
    }

    /// Writes the entries when the scene's slots or geometries, the table or `impostors`'
    /// geometry map changed, and gives `impostors` the hand-over layout. The texture is as wide
    /// as the device's 2D texture limit, or `width_cap` when lower
    /// ([`crate::CullingFeature::with_cull_table_width`]). Fails, writing nothing, when the
    /// entries need more rows than that limit too, or the texture cannot be made.
    pub(crate) fn sync(
        &mut self,
        device: &Device,
        scene: &GpuScene,
        impostors: Option<&Impostors>,
        width_cap: Option<u32>,
    ) -> Result<Option<Texture>, RenderError> {
        let key = (
            scene.draw_revision(),
            scene.capacity(),
            self.table.revision(),
            scene.meshes().geometry_revision(),
            impostors.map_or(0, Impostors::geometry_revision),
        );
        if self.written == Some(key) {
            return Ok(self.texture);
        }
        let map = impostors.map(|i| i.geometry_map().1).unwrap_or_default();
        let (mut bytes, handover) = self.table.slot_bytes(scene, &map);
        let entries = bytes.len().div_ceil(16) as u64;
        let (width, rows) =
            cull_table_shape(entries, width_cap, device.caps().max_texture_dimension_2d)?;
        bytes.resize(rows as usize * width as usize * 16, 0);
        let texture = match self.texture {
            Some(texture) if self.width == width && self.rows >= rows => texture,
            old => {
                if let Some(old) = old {
                    self.texture = None;
                    device.destroy_texture(old);
                }
                let texture = device.create_texture(&TextureDesc::d2(
                    "geometry.instance_cull",
                    width,
                    rows,
                    Format::Rgba32Uint,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                ))?;
                self.texture = Some(texture);
                self.width = width;
                self.rows = rows;
                texture
            }
        };
        device.write_texture(texture, &TextureRegion::full(width, rows), &bytes, None)?;
        if let Some(impostors) = impostors {
            impostors.set_handover(handover.clone());
        }
        self.handover = handover;
        self.written = Some(key);
        self.writes += 1;
        Ok(Some(texture))
    }
}

/// The cull table's texture for `entries` entries, `(width, rows)`: as wide as `limit` (the
/// device's `max_texture_dimension_2d`), or `width_cap` when lower, and as many rows as the
/// entries need. Refused when they need more rows than `limit`.
pub(crate) fn cull_table_shape(
    entries: u64,
    width_cap: Option<u32>,
    limit: u32,
) -> Result<(u32, u32), RenderError> {
    let limit = limit.max(1);
    let width = width_cap.map_or(limit, |w| w.clamp(1, limit));
    let rows = entries.div_ceil(u64::from(width)).max(1);
    if rows > u64::from(limit) {
        return Err(RenderError::Rhi(euc_rhi::RhiError::Device(format!(
            "the instance cull table needs {entries} entries, over the {} a {width} by {limit} \
             texture holds on this device (max_texture_dimension_2d {limit})",
            u64::from(width) * u64::from(limit)
        ))));
    }
    Ok((width, rows as u32))
}

/// Where one instance of a batch stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchTransform {
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl BatchTransform {
    /// Unrotated and unscaled at `position`.
    pub fn at(position: WorldPos) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

/// Why an [`InstanceBatch`] did not spawn.
#[derive(Debug)]
pub enum BatchError {
    /// The scene refused an instance: it is full, or the geometry or material is unknown.
    Scene(RenderError),
    /// The cull data is not valid.
    CullData(String),
}

impl std::fmt::Display for BatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Scene(e) => write!(f, "the batch did not spawn: {e}"),
            Self::CullData(e) => write!(f, "the batch did not spawn: {e}"),
        }
    }
}

impl std::error::Error for BatchError {}

/// One mesh at many transforms, such as a stand of trees or a field of rocks: the instances,
/// spawned together, with one material, one set of instance flags and one [`InstanceCullData`].
/// After the spawn nothing about a batch costs CPU time per instance each frame: the cull and
/// the batcher work on the GPU.
#[derive(Clone, Debug)]
pub struct InstanceBatch {
    pub geometry: GeometryId,
    pub instances: Vec<InstanceId>,
}

impl InstanceBatch {
    /// Spawns `geometry` at every one of `transforms`. Either all of them spawn or, if the scene
    /// fills or a handle is unknown, none stay and the error is returned. With `culling`, every
    /// instance gets the same cull data.
    pub fn spawn(
        scene: &mut GpuScene,
        geometry: GeometryId,
        material: MaterialId,
        flags: u32,
        transforms: &[BatchTransform],
        culling: Option<(&InstanceCulling, InstanceCullData)>,
    ) -> Result<Self, BatchError> {
        Self::spawn_with(
            geometry,
            material,
            flags,
            transforms,
            culling,
            scene,
            |s, d| s.spawn(d),
        )
    }

    /// As [`Self::spawn`], with every instance a static one of `cell`
    /// ([`GpuScene::spawn_static`]): kept in the compact static layout where it fits, in the
    /// full layout where it does not, and removed with the cell. Despawning the batch still
    /// removes its instances one by one, for a batch that leaves the cell on its own.
    pub fn spawn_static(
        scene: &mut GpuScene,
        cell: StaticCellId,
        geometry: GeometryId,
        material: MaterialId,
        flags: u32,
        transforms: &[BatchTransform],
        culling: Option<(&InstanceCulling, InstanceCullData)>,
    ) -> Result<Self, BatchError> {
        Self::spawn_with(
            geometry,
            material,
            flags,
            transforms,
            culling,
            scene,
            |s, d| s.spawn_static(cell, d),
        )
    }

    fn spawn_with(
        geometry: GeometryId,
        material: MaterialId,
        flags: u32,
        transforms: &[BatchTransform],
        culling: Option<(&InstanceCulling, InstanceCullData)>,
        scene: &mut GpuScene,
        mut spawn: impl FnMut(&mut GpuScene, InstanceDesc) -> Result<InstanceId, RenderError>,
    ) -> Result<Self, BatchError> {
        if let Some((_, data)) = culling {
            data.check().map_err(BatchError::CullData)?;
        }
        let mut instances = Vec::with_capacity(transforms.len());
        for t in transforms {
            let desc = InstanceDesc {
                position: t.position,
                rotation: t.rotation,
                scale: t.scale,
                geometry,
                material,
                flags,
            };
            match spawn(scene, desc) {
                Ok(id) => instances.push(id),
                Err(e) => {
                    for id in instances {
                        scene.despawn(id);
                    }
                    return Err(BatchError::Scene(e));
                }
            }
        }
        if let Some((table, data)) = culling {
            table
                .set_many(&instances, data)
                .map_err(BatchError::CullData)?;
        }
        Ok(Self {
            geometry,
            instances,
        })
    }

    /// Despawns the batch and drops its cull data from `culling`.
    pub fn despawn(self, scene: &mut GpuScene, culling: Option<&InstanceCulling>) {
        if let Some(table) = culling {
            table.remove(&self.instances);
        }
        for id in self.instances {
            scene.despawn(id);
        }
    }

    pub fn len(&self) -> usize {
        self.instances.len()
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cpu_batcher_makes_one_draw_per_geometry_and_lod_in_order() {
        let (a, b) = (GeometryId(3), GeometryId(1));
        let kept = [(a, 0), (b, 1), (a, 0), (a, 2), (b, 1), (a, 4)];
        // A culled entry's LOD word is its LOD plus four.
        assert_eq!(batch_draws(&kept), vec![(b, 1, 2), (a, 0, 3), (a, 2, 1)]);
    }

    /// The splitmix64 step: a seeded stream for the property test.
    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// GEOM-30's twin, against random kept sets: the bins come one after another in one
    /// visible list, each bin's draws fit its stride, come sorted by geometry and LOD and name
    /// runs of their own key, and every kept entry is in exactly one run.
    #[test]
    fn the_cpu_twin_partitions_one_visible_list_by_bin() {
        let mut state = 0x0006_e030;
        for case in 0..300 {
            let geometries = 1 + (next(&mut state) % 6) as u32;
            let bins = [8, 10, 16][(next(&mut state) % 3) as usize];
            let capacity = 1 + (next(&mut state) % 64) as u32;
            let layout = DrawListLayout {
                bins,
                capacity,
                keys: geometries * LODS,
                batched: true,
            };
            let kept = (next(&mut state) % u64::from(capacity + 1)) as u32;
            let entries: Vec<(u32, GeometryId, u32)> = (0..kept)
                .map(|slot| {
                    let bin = (next(&mut state) % u64::from(bins)) as u32;
                    let g = GeometryId((next(&mut state) % u64::from(geometries)) as u32);
                    let lod = (next(&mut state) % 4) as u32 + if bin >= 8 { 4 } else { 0 };
                    (bin, g, slot | lod << 28)
                })
                .collect();
            let range = |g: GeometryId, lod: u32| (3 * (g.0 + 1), 100 * g.0 + lod, -(lod as i32));
            let ranges: BTreeMap<_, _> = (0..geometries)
                .flat_map(|g| (0..LODS).map(move |lod| (GeometryId(g), lod)))
                .map(|(g, lod)| ((g, lod), range(g, lod)))
                .collect();
            let lists = draw_lists(&layout, &entries, &ranges);
            let stride = layout.stride() as usize;
            assert_eq!(lists.args.len(), bins as usize * stride, "case {case}");
            assert_eq!(lists.visible.len(), entries.len(), "case {case}");
            let mut next_first = 0;
            let mut seen = vec![false; kept as usize];
            for bin in 0..bins as usize {
                let draws = lists.counts[bin] as usize;
                assert!(draws <= stride, "case {case}: bin {bin}");
                let bin_entries: Vec<_> = entries.iter().filter(|e| e.0 == bin as u32).collect();
                let mut keys = Vec::new();
                for d in 0..stride {
                    let [count, n, first_index, base_vertex, first] = lists.args[bin * stride + d];
                    if d >= draws {
                        assert_eq!([count, n, first_index, base_vertex, first], [0; 5]);
                        continue;
                    }
                    assert_eq!(first, next_first, "case {case}: the global scan");
                    next_first += n;
                    let run = &lists.visible[first as usize..(first + n) as usize];
                    let g = bin_entries
                        .iter()
                        .find(|e| e.2 == run[0])
                        .map(|e| e.1)
                        .unwrap();
                    let lod = (run[0] >> 28) & 3;
                    assert_eq!(
                        (count, first_index, base_vertex as i32),
                        range(g, lod),
                        "case {case}"
                    );
                    for word in run {
                        let e = bin_entries.iter().find(|e| e.2 == *word).unwrap();
                        assert_eq!((e.1, (e.2 >> 28) & 3), (g, lod), "case {case}");
                        let slot = (word & 0x0fff_ffff) as usize;
                        assert!(!seen[slot], "case {case}: {slot} twice");
                        seen[slot] = true;
                    }
                    keys.push((g.0, lod));
                }
                assert!(
                    keys.windows(2).all(|w| w[0] < w[1]),
                    "case {case}: {keys:?}"
                );
                let held: u32 = (0..draws).map(|d| lists.args[bin * stride + d][1]).sum();
                assert_eq!(held as usize, bin_entries.len(), "case {case}: bin {bin}");
            }
            assert!(seen.iter().all(|s| *s), "case {case}");
            // The twin agrees with the per-bin draws of `batch_draws`.
            for bin in 0..bins {
                let kept: Vec<_> = entries
                    .iter()
                    .filter(|e| e.0 == bin)
                    .map(|e| (e.1, e.2 >> 28))
                    .collect();
                let want = batch_draws(&kept);
                let base = (bin as usize) * stride;
                let got: Vec<_> = (0..lists.counts[bin as usize] as usize)
                    .map(|d| lists.args[base + d][1])
                    .collect();
                assert_eq!(got, want.iter().map(|w| w.2).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn cull_data_tests_distance_and_scales_the_threshold() {
        let d = InstanceCullData {
            lod_bias: 1.0,
            min_distance: 5.0,
            max_distance: 50.0,
            imposter_distance: 0.0,
        };
        assert!(!d.in_range(4.9));
        assert!(d.in_range(5.0) && d.in_range(49.9));
        assert!(!d.in_range(50.0));
        assert!(InstanceCullData::NONE.in_range(1e9));
        assert_eq!(d.threshold_px(1.5), 3.0);
        assert!(InstanceCullData::new(-20.0, 0.0).check().is_err());
        assert!(InstanceCullData::new(0.0, f32::NAN).check().is_err());
        assert!(InstanceCullData::new(0.0, -1.0).check().is_err());
    }

    #[test]
    fn the_fade_rises_across_the_band_and_is_zero_outside_it() {
        let data = InstanceCullData::new(0.0, 500.0).with_impostor(100.0);
        assert_eq!(data.fade(99.9, 8.0), 0);
        assert_eq!(data.fade(100.0, 8.0), 1);
        assert_eq!(data.fade(107.99, 8.0), 15);
        assert_eq!(data.fade(108.0, 8.0), 0);
        assert_eq!(data.fade(104.0, 0.0), 0);
        assert_eq!(data.fade(600.0, 8.0), 0);
        let mut last = 0;
        for i in 0..80 {
            let f = data.fade(100.0 + i as f32 * 0.1, 8.0);
            assert!((1..=15).contains(&f) && f >= last);
            last = f;
        }
        assert_eq!(InstanceCullData::new(0.0, 500.0).fade(104.0, 8.0), 0);
    }

    #[test]
    fn an_instance_is_drawn_as_its_mesh_or_its_impostor_never_both() {
        let d = InstanceCullData::new(0.0, 500.0).with_impostor(100.0);
        for distance in [0.0, 99.9, 100.0, 100.1, 499.9] {
            assert!(
                d.draws_mesh(distance) != d.draws_impostor(distance),
                "{distance}"
            );
        }
        assert!(d.draws_mesh(99.9) && d.draws_impostor(100.0));
        assert!(
            !d.draws_mesh(500.0) && !d.draws_impostor(500.0),
            "out of range"
        );
        let mesh_only = InstanceCullData::new(0.0, 500.0);
        assert!(mesh_only.draws_mesh(400.0) && !mesh_only.draws_impostor(400.0));
        assert!(d.with_impostor(-1.0).check().is_err());
        assert!(d.with_impostor(f32::NAN).check().is_err());
    }

    #[test]
    fn the_cull_table_is_as_wide_as_the_device_allows_and_refuses_what_does_not_fit() {
        // As wide as the limit, so a 2,048-texel device holds 2,048 squared entries.
        assert_eq!(cull_table_shape(1, None, 2048).unwrap(), (2048, 1));
        assert_eq!(cull_table_shape(2049, None, 2048).unwrap(), (2048, 2));
        assert_eq!(
            cull_table_shape(2048 * 2048, None, 2048).unwrap(),
            (2048, 2048)
        );
        // 256 wide (the old fixed width) would have stopped at 2,097,152 on an 8,192 device.
        assert_eq!(
            cull_table_shape(2_097_153, None, 8192).unwrap(),
            (8192, 257)
        );
        // A cap narrows it, never past the limit, never to 0.
        assert_eq!(cull_table_shape(10, Some(4), 2048).unwrap(), (4, 3));
        assert_eq!(cull_table_shape(10, Some(0), 2048).unwrap(), (1, 10));
        assert_eq!(cull_table_shape(10, Some(9999), 2048).unwrap(), (2048, 1));
        // Past width times limit it is refused, saying why.
        let err = cull_table_shape(2048 * 2048 + 1, None, 2048).unwrap_err();
        assert!(err.to_string().contains("4194305 entries"), "{err}");
        assert!(cull_table_shape(9, Some(4), 2).is_err());
    }

    #[test]
    fn cull_data_packs_to_sixteen_bytes() {
        let bytes = InstanceCullData::new(0.5, 80.0)
            .with_impostor(40.0)
            .to_bytes();
        assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 0.5);
        assert_eq!(f32::from_le_bytes(bytes[8..12].try_into().unwrap()), 80.0);
        assert_eq!(f32::from_le_bytes(bytes[12..16].try_into().unwrap()), 40.0);
    }
}
