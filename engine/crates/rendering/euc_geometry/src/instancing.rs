//! Instancing at volume (GEOM-15): instanced draws, per-instance cull data and instance batches.
//!
//! The instance cull keeps an instance by writing one entry into its draw bin. Before anything
//! draws, the batcher regroups each bin's entries into one instanced draw per mesh and LOD, so a
//! forest of a few tree meshes draws in a few dozen indirect draws however many trees it has.
//! It runs on the GPU in four compute passes with no CPU work per instance:
//!
//! 1. `batch_count`: each entry counts itself against its `(bin, geometry, LOD)` key and keeps
//!    its place in that key's run (in its own draw argument entry, as scratch).
//! 2. `batch_scan`: per bin, one workgroup turns the counts into each key's first entry and draw
//!    index, keys in order, so the draws of a bin come out sorted by geometry and LOD.
//! 3. `batch_scatter`: each entry writes its `slot | lod << 28` word to its key's run in the
//!    bin's visible list, and clears its scratch.
//! 4. `batch_draws`: each key with entries writes one draw, `instance_count` entries from its
//!    run, and the bin's count becomes its number of draws.
//!
//! The renderer's contract is unchanged: entry `first_instance + i` of the visible list names
//! the instance a draw's `i`th instance is. The batcher runs on both culling passes' lists, the
//! debug view's occlusion-culled bins and shadow views; a frozen view replays the batched lists.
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
@group(2) @binding(3) var<storage, read_write> visible: array<u32>;
// Four words a bin (entries, draws), then four a key of each bin (count, first entry, draw).
@group(2) @binding(4) var<storage, read_write> table: array<atomic<u32>>;
@group(2) @binding(5) var<storage, read_write> stats: array<atomic<u32>>;

const HEADER: u32 = 64u;

fn entry_of(bin: u32, key: u32) -> u32 {
    return HEADER + (bin * bp.keys + key) * 4u;
}

// The bin and index of the `i`th kept entry over all bins, or `bp.bins` past the last.
fn locate(i: u32) -> vec2<u32> {
    var rest = i;
    for (var b = 0u; b < bp.bins; b = b + 1u) {
        let n = counts[b];
        if (rest < n) {
            return vec2<u32>(b, rest);
        }
        rest = rest - n;
    }
    return vec2<u32>(bp.bins, 0u);
}

fn key_of(word: u32) -> u32 {
    let g = instance_geometry(draw_slot(word));
    return min(g, bp.keys / 4u - 1u) * 4u + ((word >> 28u) & 3u);
}

@compute @workgroup_size(64)
fn batch_count(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = locate(gid.x);
    if (at.x >= bp.bins) {
        return;
    }
    let i = at.x * bp.capacity + at.y;
    let word = visible[i];
    let key = key_of(word);
    let local = atomicAdd(&table[entry_of(at.x, key)], 1u);
    // Scratch until `batch_scatter`: the word, its place in the key's run, the key.
    args[i] = DrawArgs(word, local, key, 0, 0u);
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

@compute @workgroup_size(64)
fn batch_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = locate(gid.x);
    if (at.x >= bp.bins) {
        return;
    }
    let i = at.x * bp.capacity + at.y;
    let scratch = args[i];
    let first = atomicLoad(&table[entry_of(at.x, scratch.first_index) + 1u]);
    visible[at.x * bp.capacity + first + scratch.instance_count] = scratch.index_count;
    args[i] = DrawArgs(0u, 0u, 0u, 0, 0u);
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
    let first = b * bp.capacity + atomicLoad(&table[e + 1u]);
    let at = b * bp.capacity + atomicLoad(&table[e + 2u]);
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
    /// Threads per entry pass: at least the entries over all bins (each instance is in at most
    /// one bin of a set of lists).
    pub entries: u32,
    /// The leading bins whose draws are counted into the view's draw count: the
    /// [`euc_renderer::DRAW_BINS`] bins drawn, plus a shadow view's fading bins
    /// ([`euc_renderer::SHADOW_FADE_BINS`]), but never the debug view's culled bins.
    pub count_draws: u32,
}

/// Bytes of the batch table for `bins` bins of `keys` keys.
pub(crate) fn table_size(bins: u32, keys: u32) -> u64 {
    (TABLE_HEADER_WORDS + bins as u64 * keys as u64 * 4) * 4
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
        let mut bytes = Vec::with_capacity(16);
        for word in [run.capacity, run.bins, run.keys, run.count_draws] {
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
