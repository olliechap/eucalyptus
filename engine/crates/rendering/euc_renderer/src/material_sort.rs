//! The scene's kept draws sorted by material (REND-68), so that a feature with a pipeline for
//! each material records only that material's own draws.
//!
//! The lists a view's cull leaves ([`crate::DRAW_ARGS`]) hold one instanced draw for each bin,
//! mesh and LOD, whatever materials its instances have. Recording all of them once for each
//! material, with a vertex stage that drops the instances of the others, costs materials times
//! things. [`MaterialSort`] makes the lists again with one draw for each material, bin, mesh and
//! LOD that kept anything, in three compute passes:
//!
//! 1. `sort_bounds`: where each bin's entries lie in the visible list.
//! 2. `sort_place`: each entry goes to the draw of its material, mesh and LOD. Which draw that is
//!    comes from the slot alone, from a table the CPU makes when the scene's slots, materials or
//!    meshes change, and at no other time.
//! 3. `sort_pack`: the draws that got an entry move to the front of their material's run, in
//!    order, and are counted.
//!
//! The instances of one draw may land in any order, as in the batcher (`euc_geometry`).

use std::collections::HashMap;
use std::sync::Arc;

use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, PipelineDesc,
    PipelineHandle, ShaderStages,
};

use crate::deferred::{bin_of, create_pipeline, draw_stride, DRAW_ARGS_STRIDE, DRAW_BINS};
use crate::{
    BufferRead, BufferWrite, GpuScene, GraphBuffer, GraphBufferDesc, InsertionPoint, MaterialId,
    PassKind, PrepareContext, RenderError, RenderGraph, DRAW_ARGS, DRAW_COUNTS, DRAW_VISIBLE,
    FLAG_MIRRORED, MATERIAL_FLAG_TWO_SIDED,
};

/// The pass that sorts a view's lists.
pub const MATERIAL_SORT_PASS: &str = "materials.sort";
/// The sorted draw arguments.
pub const SORTED_ARGS: &str = "materials.sort.args";
/// The draws of each run ([`MaterialRun::run`]).
pub const SORTED_COUNTS: &str = "materials.sort.counts";
/// The visible list the sorted draws index.
pub const SORTED_VISIBLE: &str = "materials.sort.visible";
const SORT_WORK: &str = "materials.sort.work";

/// Words of the work buffer before the draws: each bin's first entry and end, the slots,
/// padding.
const HEADER_WORDS: usize = 32;
/// Words of a draw's arguments.
const ARG_WORDS: usize = (DRAW_ARGS_STRIDE / 4) as usize;
/// A slot whose material is not drawn from the sorted lists.
const NO_DRAW: u32 = u32::MAX;
/// Storage buffers a stage of the sort binds.
const STORAGE_BUFFERS: u32 = 6;
/// The most workgroups a dispatch may have along one axis (WebGPU's default).
const MAX_WORKGROUPS: usize = 65_535;

const SORT_WGSL: &str = r#"
// The draws a bin of the lists has room for.
@group(0) @binding(0) var<uniform> lists: vec4<u32>;
// The header (`begin[8]`, `end[8]`, slots), then five words a draw as the GPU reads them.
@group(0) @binding(1) var<storage, read_write> work: array<atomic<u32>>;

const HEADER: u32 = 32u;
const BINS: u32 = 8u;

struct DrawArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: u32,
    first_instance: u32,
};
"#;

/// The scene's `draw_slot`, without the bindings its text comes with.
const DRAW_SLOT_WGSL: &str = r#"
const SLOT_MASK: u32 = 0x0fffffffu;
const DRAW_FADE: u32 = 0x80000000u;

fn draw_slot(entry: u32) -> u32 {
    return select(entry & SLOT_MASK, entry & 0x00ffffffu, (entry & DRAW_FADE) != 0u);
}
"#;

const PLACE_WGSL: &str = r#"
@group(0) @binding(2) var<storage, read> args_in: array<DrawArgs>;
@group(0) @binding(3) var<storage, read> counts_in: array<u32>;
@group(0) @binding(4) var<storage, read> visible_in: array<u32>;
// A slot's first draw times four, plus its mesh's last LOD.
@group(0) @binding(5) var<storage, read> slot_draws: array<u32>;
@group(0) @binding(6) var<storage, read_write> visible_out: array<u32>;

@compute @workgroup_size(64)
fn sort_bounds(@builtin(global_invocation_id) gid: vec3<u32>) {
    let stride = lists.x;
    if (gid.y >= BINS || gid.x >= min(stride, counts_in[gid.y])) {
        return;
    }
    let draw = args_in[gid.y * stride + gid.x];
    if (draw.instance_count == 0u) {
        return;
    }
    atomicMin(&work[gid.y], draw.first_instance);
    atomicMax(&work[BINS + gid.y], draw.first_instance + draw.instance_count);
}

@compute @workgroup_size(64)
fn sort_place(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.y >= BINS) {
        return;
    }
    let at = atomicLoad(&work[gid.y]);
    let end = atomicLoad(&work[BINS + gid.y]);
    if (at >= end || gid.x >= end - at) {
        return;
    }
    let word = visible_in[at + gid.x];
    let slot = draw_slot(word);
    if (slot >= atomicLoad(&work[16])) {
        return;
    }
    let mine = slot_draws[slot];
    if (mine == 0xffffffffu) {
        return;
    }
    let draw = HEADER + ((mine >> 2u) + min((word >> 28u) & 3u, mine & 3u)) * 5u;
    let n = atomicAdd(&work[draw + 1u], 1u);
    visible_out[atomicLoad(&work[draw + 4u]) + n] = word;
}
"#;

const PACK_WGSL: &str = r#"
// The first draw and the draws of each run.
@group(0) @binding(2) var<storage, read> runs: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read_write> args_out: array<DrawArgs>;
@group(0) @binding(4) var<storage, read_write> counts_out: array<u32>;

var<workgroup> sums: array<u32, 64>;

@compute @workgroup_size(64)
fn sort_pack(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) t: u32) {
    let run = runs[wid.x];
    let chunk = (run.y + 63u) / 64u;
    let start = min(t * chunk, run.y);
    let end = min(start + chunk, run.y);
    var own = 0u;
    for (var i = start; i < end; i = i + 1u) {
        own = own + min(atomicLoad(&work[HEADER + (run.x + i) * 5u + 1u]), 1u);
    }
    sums[t] = own;
    workgroupBarrier();
    if (t == 0u) {
        var total = 0u;
        for (var j = 0u; j < 64u; j = j + 1u) {
            let s = sums[j];
            sums[j] = total;
            total = total + s;
        }
        counts_out[wid.x] = total;
    }
    workgroupBarrier();
    var to = run.x + sums[t];
    for (var i = start; i < end; i = i + 1u) {
        let at = HEADER + (run.x + i) * 5u;
        let n = atomicLoad(&work[at + 1u]);
        if (n > 0u) {
            args_out[to] = DrawArgs(
                atomicLoad(&work[at]),
                n,
                atomicLoad(&work[at + 2u]),
                atomicLoad(&work[at + 3u]),
                atomicLoad(&work[at + 4u]),
            );
            to = to + 1u;
        }
    }
}
"#;

/// The draws of one material in one bin, in the sorted lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialRun {
    pub bin: u32,
    /// Its place in [`SORTED_COUNTS`].
    pub run: u32,
    /// Its first draw in [`SORTED_ARGS`].
    pub first: u32,
    /// The most draws it can have.
    pub draws: u32,
}

/// Where each material's draws go: made on the CPU, from what the scene holds and not from what
/// a view sees.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortTable {
    /// A slot's first draw times four, plus its mesh's last LOD; [`NO_DRAW`] when its material
    /// is not sorted.
    slots: Vec<u32>,
    /// `[index_count, 0, first_index, base_vertex, first_instance]` of each draw.
    draws: Vec<[u32; ARG_WORDS]>,
    runs: Vec<MaterialRun>,
    /// Each material's runs, `(first, count)` in `runs`.
    materials: HashMap<u32, (u32, u32)>,
    /// Entries of the visible list: each instance has room at every LOD of its mesh.
    visible: u32,
}

impl SortTable {
    /// The table for `materials` (sorted), or `None` when its indices do not fit.
    fn new(scene: &GpuScene, materials: &[u32]) -> Option<Self> {
        let meshes = scene.meshes();
        let mut table = Self::default();
        let mut items = Vec::new();
        for (slot, geometry, flags) in scene.draw_items() {
            table.slots.push(NO_DRAW);
            let Some(material) = scene.slot_material(slot) else {
                continue;
            };
            if materials.binary_search(&material.0).is_err() {
                continue;
            }
            let Some(range) = meshes.lod_range(geometry, 0) else {
                continue;
            };
            let two_sided = scene.material_flags(material) & MATERIAL_FLAG_TWO_SIDED != 0;
            let bin = bin_of(range.skinned, flags & FLAG_MIRRORED != 0, two_sided);
            items.push((material.0, bin, geometry, slot));
        }
        items.sort_unstable();
        for same in items.chunk_by(|a, b| (a.0, a.1, a.2) == (b.0, b.1, b.2)) {
            let (material, bin, geometry, _) = same[0];
            let first = table.draws.len() as u32;
            let lods = meshes.geometry(geometry)?.lods.len() as u32;
            if first + lods >= 1 << 30 {
                return None;
            }
            for lod in 0..lods {
                let range = meshes.lod_range(geometry, lod as usize)?;
                table.draws.push([
                    range.index_count,
                    0,
                    range.first_index,
                    range.base_vertex as u32,
                    table.visible,
                ]);
                table.visible = table.visible.checked_add(same.len() as u32)?;
            }
            for (.., slot) in same {
                table.slots[*slot as usize] = first * 4 + lods - 1;
            }
            // The items are in the order of their materials and bins, so a run that goes on is
            // the last one.
            let next = table.runs.len() as u32;
            let (from, count) = table.materials.entry(material).or_insert((next, 0));
            match table.runs[*from as usize..].last_mut() {
                Some(run) if run.bin == bin => run.draws += lods,
                _ => {
                    *count += 1;
                    table.runs.push(MaterialRun {
                        bin,
                        run: next,
                        first,
                        draws: lods,
                    });
                }
            }
        }
        Some(table)
    }

    /// The runs of `material`, one a bin; empty when nothing in the scene has it.
    pub fn runs(&self, material: MaterialId) -> &[MaterialRun] {
        self.materials
            .get(&material.0)
            .map_or(&[], |&(from, count)| {
                &self.runs[from as usize..(from + count) as usize]
            })
    }

    /// The work buffer as each view starts it.
    fn work(&self) -> Vec<u8> {
        let mut header = [0u32; HEADER_WORDS];
        header[..DRAW_BINS as usize].fill(u32::MAX);
        header[2 * DRAW_BINS as usize] = self.slots.len() as u32;
        words(header.iter().chain(self.draws.iter().flatten()))
    }
}

fn words<'a>(words: impl IntoIterator<Item = &'a u32>) -> Vec<u8> {
    words.into_iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The buffers made from a [`SortTable`].
struct Tables {
    slots: Buffer,
    work: Buffer,
    runs: Buffer,
}

/// `(draw revision, material revision, geometry revision)` of the scene a table was made from.
type SceneKey = (u64, u64, u64);

/// Sorts views' draws by material for the feature that owns it.
pub struct MaterialSort {
    bounds: PipelineHandle,
    place: PipelineHandle,
    pack: PipelineHandle,
    place_layout: BindGroupLayout,
    pack_layout: BindGroupLayout,
    key: Option<(SceneKey, Vec<u32>)>,
    table: Arc<SortTable>,
    /// `None` when there is nothing to sort, or it does not fit the device.
    tables: Option<Tables>,
    /// Nothing in the scene has any of the materials.
    nothing: bool,
    /// The draws a bin has room for, as a uniform buffer for each value seen.
    strides: Vec<(u32, Buffer)>,
    writes: u64,
}

impl MaterialSort {
    /// Makes the pipelines. `None` on a device whose stages bind too few storage buffers, or that
    /// cannot start an indirect draw at an instance other than the first, as most sorted draws do.
    pub fn new(ctx: &PrepareContext<'_>) -> Result<Option<Self>, RenderError> {
        let device = ctx.device;
        let caps = device.caps();
        if !caps.gpu_driven() || caps.max_storage_buffers_per_stage < STORAGE_BUFFERS {
            return Ok(None);
        }
        let layout = |label: &str, rest: &[BindingType]| {
            let entries = [BindingType::UniformBuffer, BindingType::STORAGE_RW]
                .iter()
                .chain(rest)
                .enumerate()
                .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty))
                .collect();
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
        };
        let (read, write) = (BindingType::STORAGE_READ, BindingType::STORAGE_RW);
        let place_layout = layout("materials.sort.place", &[read, read, read, read, write])?;
        let pack_layout = layout("materials.sort.pack", &[read, write, write])?;
        let compute = |entry: &str, source: &str, layout| {
            let desc = ComputePipelineDesc {
                label: format!("materials.{entry}"),
                shader: ctx.shaders.stage(source, entry),
                layouts: vec![layout],
                push_constant_bytes: 0,
            };
            create_pipeline(device, ctx.shaders, PipelineDesc::Compute(desc))
        };
        let place = format!("{SORT_WGSL}{DRAW_SLOT_WGSL}{PLACE_WGSL}");
        let pack = format!("{SORT_WGSL}{PACK_WGSL}");
        Ok(Some(Self {
            bounds: compute("sort_bounds", &place, place_layout)?,
            place: compute("sort_place", &place, place_layout)?,
            pack: compute("sort_pack", &pack, pack_layout)?,
            place_layout,
            pack_layout,
            key: None,
            table: Arc::default(),
            tables: None,
            nothing: false,
            strides: Vec::new(),
            writes: 0,
        }))
    }

    /// Makes the table again when the scene's slots, materials or meshes, or the `materials`
    /// drawn from the sorted lists, changed. Call it each frame, in `prepare`.
    pub fn sync(
        &mut self,
        device: &Device,
        scene: &GpuScene,
        materials: impl IntoIterator<Item = MaterialId>,
    ) -> Result<(), RenderError> {
        let mut wanted: Vec<u32> = materials.into_iter().map(|m| m.0).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let revisions = (
            scene.draw_revision(),
            scene.material_revision(),
            scene.meshes().geometry_revision(),
        );
        if self
            .key
            .as_ref()
            .is_some_and(|(was, old)| *was == revisions && *old == wanted)
        {
            return Ok(());
        }
        self.free_tables(device);
        self.key = None;
        let table = if wanted.is_empty() {
            None
        } else {
            SortTable::new(scene, &wanted)
        };
        self.nothing = table.as_ref().is_some_and(|t| t.runs.is_empty());
        self.table = Arc::new(table.unwrap_or_default());
        self.writes += 1;
        let caps = device.caps();
        let most = caps
            .max_storage_buffer_binding_size
            .min(caps.max_buffer_size);
        let work = self.table.work();
        if !self.table.runs.is_empty()
            && self.table.runs.len() <= MAX_WORKGROUPS
            && work.len() as u64 <= most
            && u64::from(self.table.visible) * 4 <= most
        {
            let runs = words(self.table.runs.iter().flat_map(|r| [&r.first, &r.draws]));
            let make = |label: &str, bytes: &[u8], usage| {
                let usage = usage | BufferUsage::COPY_DST;
                let desc = BufferDesc::new(label, bytes.len() as u64, usage);
                let buffer = device.create_buffer(&desc)?;
                device.write_buffer(buffer, 0, bytes)?;
                Ok::<_, RenderError>(buffer)
            };
            let slots = words(&self.table.slots);
            self.tables = Some(Tables {
                slots: make("materials.sort.slots", &slots, BufferUsage::STORAGE)?,
                work: make("materials.sort.start", &work, BufferUsage::COPY_SRC)?,
                runs: make("materials.sort.runs", &runs, BufferUsage::STORAGE)?,
            });
        }
        self.key = Some((revisions, wanted));
        Ok(())
    }

    /// Whether nothing in the scene has any of the materials, so there is nothing to draw.
    pub fn nothing_to_draw(&self) -> bool {
        self.nothing
    }

    /// Times the table was made: only when what it is made from changes.
    pub fn writes(&self) -> u64 {
        self.writes
    }

    fn free_tables(&mut self, device: &Device) {
        if let Some(tables) = self.tables.take() {
            for buffer in [tables.slots, tables.work, tables.runs] {
                device.destroy_buffer(buffer);
            }
        }
    }

    /// Frees its buffers.
    pub fn destroy(&mut self, device: &Device) {
        self.free_tables(device);
        self.key = None;
        for (_, buffer) in self.strides.drain(..) {
            device.destroy_buffer(buffer);
        }
    }

    fn stride_buffer(&mut self, device: &Device, stride: u32) -> Option<Buffer> {
        if let Some((_, buffer)) = self.strides.iter().find(|(s, _)| *s == stride) {
            return Some(*buffer);
        }
        // The stride follows the scene's size, so few are in use at once.
        if self.strides.len() >= 8 {
            device.destroy_buffer(self.strides.remove(0).1);
        }
        let usage = BufferUsage::UNIFORM | BufferUsage::COPY_DST;
        let buffer = device
            .create_buffer(&BufferDesc::new("materials.sort.lists", 16, usage))
            .ok()?;
        self.strides.push((stride, buffer));
        device
            .write_buffer(buffer, 0, &words(&[stride, 0, 0, 0]))
            .ok()?;
        Some(buffer)
    }

    /// Adds the pass that sorts this view's lists, of a scene of `capacity` slots, at `point`, and
    /// gives the table to draw them with ([`crate::SceneDraw::record_runs`]). `None` when there is nothing to sort or no lists.
    pub fn build(
        &mut self,
        device: &Device,
        graph: &mut RenderGraph,
        capacity: u32,
        point: InsertionPoint,
    ) -> Option<Arc<SortTable>> {
        let (slots, start, runs) = self.tables.as_ref().map(|t| (t.slots, t.work, t.runs))?;
        // Lists made on the CPU are imported and say no size: each bin has the scene's capacity.
        let size = |name: &str| {
            let buffer = graph.buffer(name)?;
            Some(graph.buffer_desc(buffer).map(|d| d.size))
        };
        size(DRAW_VISIBLE)?;
        let bins = size(DRAW_COUNTS)?.map_or(DRAW_BINS, |bytes| (bytes / 4) as u32);
        let stride = size(DRAW_ARGS)?.map_or(capacity, |bytes| draw_stride(bytes, bins));
        let lists = self.stride_buffer(device, stride)?;
        let table = Arc::clone(&self.table);
        let args_bytes = table.draws.len() as u64 * DRAW_ARGS_STRIDE;
        let work_bytes = HEADER_WORDS as u64 * 4 + args_bytes;
        for (name, size) in [
            (SORT_WORK, work_bytes),
            (SORTED_ARGS, args_bytes),
            (SORTED_COUNTS, (table.runs.len() as u64 * 4).max(16)),
            (SORTED_VISIBLE, u64::from(table.visible) * 4),
        ] {
            graph.create_buffer(name, GraphBufferDesc { size });
        }
        let (bounds, place, pack) = (self.bounds, self.place, self.pack);
        let (place_layout, pack_layout) = (self.place_layout, self.pack_layout);
        let entries = table.slots.len() as u32;
        let run_count = table.runs.len() as u32;
        graph.add_pass(
            MATERIAL_SORT_PASS,
            point,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let inputs = [DRAW_ARGS, DRAW_COUNTS, DRAW_VISIBLE].map(|name| {
                    pass.buffer(name)
                        .map(|b| pass.read_buffer(b, BufferRead::Storage))
                });
                let outputs = [SORT_WORK, SORTED_ARGS, SORTED_COUNTS, SORTED_VISIBLE].map(|name| {
                    pass.buffer(name)
                        .map(|b| pass.write_buffer(b, BufferWrite::Storage))
                });
                Box::new(move |ctx| {
                    let get = |b: Option<GraphBuffer>| b.and_then(|b| ctx.buffer(b));
                    let [Some(args), Some(counts), Some(visible)] = inputs.map(get) else {
                        return;
                    };
                    let [Some(work), Some(sorted), Some(totals), Some(list)] = outputs.map(get)
                    else {
                        return;
                    };
                    ctx.encoder.copy_buffer(start, 0, work, 0, work_bytes);
                    // A device that draws every argument, counted or not, finds zeros past the
                    // last (`CommandEncoder::draw_indexed_indirect_count`).
                    ctx.encoder.clear_buffer(sorted, 0, Some(args_bytes));
                    let draws = stride.min(entries).div_ceil(64);
                    let place_group = [lists, work, args, counts, visible, slots, list];
                    for (pipeline, label, x) in [
                        (bounds, "materials.sort_bounds", draws),
                        (place, "materials.sort_place", entries.div_ceil(64)),
                    ] {
                        ctx.encoder.begin_compute_pass(&ComputePassDesc::new(label));
                        ctx.encoder.set_pipeline(pipeline);
                        let group = place_group.map(BindingResource::buffer);
                        ctx.bind_sequential(0, "materials.sort.place", place_layout, group);
                        ctx.encoder.dispatch(x, DRAW_BINS, 1);
                        ctx.encoder.end_compute_pass();
                    }
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("materials.sort_pack"));
                    ctx.encoder.set_pipeline(pack);
                    let group = [lists, work, runs, sorted, totals].map(BindingResource::buffer);
                    ctx.bind_sequential(0, "materials.sort.pack", pack_layout, group);
                    ctx.encoder.dispatch(run_count, 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        Some(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::SCENE_WGSL;

    #[test]
    fn a_draw_entrys_slot_is_read_as_the_scene_reads_it() {
        for line in DRAW_SLOT_WGSL.lines() {
            assert!(SCENE_WGSL.contains(line), "{line}");
        }
    }
}
