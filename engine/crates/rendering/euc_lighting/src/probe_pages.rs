//! Many probe volumes at once (LGT-37): a streamed world's cells each keep their own baked
//! volume, placed as a page of the one probe buffer every reader samples and found by position
//! through a table at the buffer's head.
//!
//! The layout (`euc_renderer::forward_light::FORWARD_PROBES` documents it word by word): the
//! first [`PageTable::len`] entries are a table over the ground plane, one entry a leaf cell of
//! the active area naming its page; a page is a three-entry header (the volume's probe
//! (0, 0, 0) relative to the table's corner and its spacing; its dims and flags; what each
//! shadow channel holds) and then the volume's entries as [`ProbeVolume::gpu_coefficients`]
//! gives them. A reader finds the page by position, reads its header and samples its grid; a
//! point within half a spacing of its page's grid on the ground plane blends in the neighbour
//! across the border ([`euc_renderer::forward_light::PROBE_PAGE_SEAMS`]), so cells meet without
//! a seam. [`PagedProbes`] builds the whole layout at once and reads it on the CPU; the run time
//! (`ProbePages`) keeps it up to date page by page and blends each page's time keys at its
//! offset.

use std::collections::BTreeMap;

use euc_math::{Vec3, WorldPos};
use euc_renderer::forward_light::{
    twin, ForwardProbeGrid, PROBE_NO_PAGE, PROBE_PAGE_HEADER, PROBE_PAGE_SEAMS,
};
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph};
use euc_rhi::{
    BindGroupLayout, BindingResource, Buffer, BufferDesc, BufferUsage, ComputePassDesc, Device,
    PipelineHandle, ShaderLibrary,
};

use crate::lights::LightKey;
use crate::probes::{ProbeVolume, ShL2, SH_COEFFS};
use crate::settings::LightingSettings;
use crate::time_keys::{held_key_blend, KeyBlend};
use crate::timing::GpuTimer;
use crate::LightingError;

/// Most table cells: 256 × 256 leaf cells, 1 MB of table.
pub const MAX_TABLE_CELLS: u32 = 1 << 16;
/// Table entries reserved at least, so a small world's table can grow without moving pages.
const MIN_TABLE_CAPACITY: u32 = 64;
/// The pass that blends pages' time keys.
pub(crate) const PAGE_BLEND_PASS: &str = "lighting.probe_page_blend";
const WORKGROUP: u32 = 256;

/// A streamed cell's probes, as placed with [`crate::LightingHandle::set_probe_cell`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeCellDesc {
    /// The cell's footprint on the ground plane (its `y` is ignored). Every cell's is the same
    /// size, square, on one lattice: a world partition grid's leaf cells.
    pub footprint_min: WorldPos,
    pub footprint_max: WorldPos,
    /// Unit directions toward the sun at each key's time (LGT-36); one key is a plain volume.
    pub keys: Vec<Vec3>,
    /// The lights of the volumes' point shadow channels, in order (LGT-23).
    pub points: Vec<LightKey>,
}

/// What `ProbePages` did, as of the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProbePageStats {
    /// Cells placed.
    pub cells: u32,
    /// Cells with a page in the buffer: at least one key loaded.
    pub pages: u32,
    /// Keys on the CPU, every cell.
    pub loaded_keys: u32,
    /// The most keys any cell holds on the GPU for a blend (0 while every page sits on a key).
    pub resident_keys: u32,
    /// Entries of the probe buffer in use and its capacity (16 bytes each).
    pub used_entries: u32,
    pub capacity_entries: u32,
    /// The table's cells.
    pub table_cells: u32,
    /// Since the start: keys written into pages or uploaded for blends, page blends run, and
    /// times every page was written again (the table outgrew its room or the buffer grew).
    pub key_uploads: u64,
    pub blends: u64,
    pub repacks: u64,
}

/// A cell as the handle holds it.
pub(crate) struct ProbeCell {
    pub(crate) desc: ProbeCellDesc,
    /// Each key's volume while it is loaded.
    pub(crate) volumes: Vec<Option<ProbeVolume>>,
    /// Changes each time the cell is placed again.
    pub(crate) generation: u64,
}

impl ProbeCell {
    /// The first loaded key's volume: every key has its grid, validity and channels.
    pub(crate) fn template(&self) -> Option<&ProbeVolume> {
        self.volumes.iter().flatten().next()
    }
}

/// Refuses a cell whose footprint is not a square on the ground plane.
pub(crate) fn check_footprint(min: WorldPos, max: WorldPos) -> Result<f64, String> {
    let (sx, sz) = (max.0.x - min.0.x, max.0.z - min.0.z);
    if !(sx.is_finite() && sx > 0.0 && (sx - sz).abs() <= sx * 1e-9) {
        return Err(format!("a footprint of {sx} × {sz} m is not a square"));
    }
    Ok(sx)
}

/// Refuses a key's volume that does not match the cell's other keys.
pub(crate) fn check_same_grid(a: &ProbeVolume, b: &ProbeVolume) -> Result<(), String> {
    let same = a.origin == b.origin
        && a.spacing_m == b.spacing_m
        && a.dims == b.dims
        && a.valid == b.valid
        && a.shadow_sun == b.shadow_sun
        && a.shadow_points == b.shadow_points
        && a.shadow.len() == b.shadow.len();
    if same {
        Ok(())
    } else {
        Err("the key's volume does not match the cell's grid, validity or shadow channels".into())
    }
}

/// The table over the ground plane: `dims` leaf cells of `cell_m` from `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageTable {
    pub origin: WorldPos,
    pub cell_m: f64,
    pub dims: [u32; 2],
}

impl PageTable {
    /// The table over footprints (min, max): every one square, the same size and on one
    /// lattice. `None` for none.
    pub fn covering(footprints: &[(WorldPos, WorldPos)]) -> Result<Option<Self>, String> {
        let Some(first) = footprints.first() else {
            return Ok(None);
        };
        let cell_m = check_footprint(first.0, first.1)?;
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for (min, max) in footprints {
            let size = check_footprint(*min, *max)?;
            if (size - cell_m).abs() > cell_m * 1e-9 {
                return Err(format!(
                    "footprints of {size} m and {cell_m} m: cells must be the same size"
                ));
            }
            lo = [lo[0].min(min.0.x), lo[1].min(min.0.z)];
            hi = [hi[0].max(max.0.x), hi[1].max(max.0.z)];
        }
        for (min, _) in footprints {
            for (v, o) in [(min.0.x, lo[0]), (min.0.z, lo[1])] {
                let k = (v - o) / cell_m;
                if (k - k.round()).abs() > 1e-6 {
                    return Err("footprints are not on one lattice".into());
                }
            }
        }
        let dims = [0, 1].map(|i| ((hi[i] - lo[i]) / cell_m).round() as u64);
        if dims[0] * dims[1] > u64::from(MAX_TABLE_CELLS) {
            return Err(format!(
                "the cells span {} × {} leaf cells; at most {MAX_TABLE_CELLS} table cells",
                dims[0], dims[1]
            ));
        }
        let mut origin = first.0;
        origin.0.x = lo[0];
        origin.0.z = lo[1];
        origin.0.y = 0.0;
        Ok(Some(Self {
            origin,
            cell_m,
            dims: [dims[0] as u32, dims[1] as u32],
        }))
    }

    pub fn len(&self) -> usize {
        self.dims[0] as usize * self.dims[1] as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The table entry of the cell whose footprint starts at `min`.
    pub fn slot(&self, min: WorldPos) -> usize {
        let x = ((min.0.x - self.origin.0.x) / self.cell_m).round() as usize;
        let z = ((min.0.z - self.origin.0.z) / self.cell_m).round() as usize;
        z * self.dims[0] as usize + x
    }

    /// What the readers' uniform holds, relative to the scene's origin.
    pub fn grid(&self, scene_origin: WorldPos) -> ForwardProbeGrid {
        ForwardProbeGrid {
            origin: self.origin.relative_to(scene_origin),
            spacing_m: self.cell_m as f32,
            dims: [self.dims[0], 1, self.dims[1]],
            paged: true,
        }
    }
}

/// A page's header: the volume's probe (0, 0, 0) relative to the table's corner and its spacing;
/// its dims and flags; the bits of what each shadow channel holds.
pub fn page_header(
    table: &PageTable,
    volume: &ProbeVolume,
    lights: [u32; 4],
    seams: bool,
) -> [[f32; 4]; 3] {
    let o = volume.origin.relative_to(table.origin);
    let flags = if seams { PROBE_PAGE_SEAMS } else { 0 };
    let d = volume.dims;
    [
        [o.x, o.y, o.z, volume.spacing_m],
        [d[0], d[1], d[2], flags].map(f32::from_bits),
        lights.map(f32::from_bits),
    ]
}

/// Entries a page of `volume` takes.
pub fn page_entries(volume: &ProbeVolume) -> u32 {
    PROBE_PAGE_HEADER + (volume.len() * SH_COEFFS) as u32
}

/// One cell of a [`PagedProbes`].
#[derive(Clone, Copy, Debug)]
pub struct PagedCell<'a> {
    pub footprint_min: WorldPos,
    pub footprint_max: WorldPos,
    pub volume: &'a ProbeVolume,
    /// What each shadow channel holds (0 none, `u32::MAX` the sun, slot + 1 a local light).
    pub lights: [u32; 4],
}

/// A paged probe buffer built at once, packed in the cells' order: what the run time keeps up
/// to date page by page, and the CPU twin of what every reader samples.
#[derive(Clone, Debug, PartialEq)]
pub struct PagedProbes {
    pub table: PageTable,
    pub entries: Vec<[f32; 4]>,
}

impl PagedProbes {
    pub fn build(cells: &[PagedCell<'_>], seams: bool) -> Result<Self, LightingError> {
        let footprints: Vec<_> = cells
            .iter()
            .map(|c| (c.footprint_min, c.footprint_max))
            .collect();
        let table = PageTable::covering(&footprints)
            .map_err(LightingError::BadProbeVolume)?
            .ok_or_else(|| LightingError::BadProbeVolume("no cells".into()))?;
        let mut entries = vec![[f32::from_bits(PROBE_NO_PAGE), 0.0, 0.0, 0.0]; table.len()];
        for cell in cells {
            let slot = table.slot(cell.footprint_min);
            if entries[slot][0].to_bits() != PROBE_NO_PAGE {
                return Err(LightingError::BadProbeVolume(
                    "two cells in one place".into(),
                ));
            }
            entries[slot][0] = f32::from_bits(entries.len() as u32);
            entries.extend(page_header(&table, cell.volume, cell.lights, seams));
            entries.extend(cell.volume.gpu_coefficients());
        }
        Ok(Self { table, entries })
    }

    pub fn grid(&self, scene_origin: WorldPos) -> ForwardProbeGrid {
        self.table.grid(scene_origin)
    }

    /// The blended probes at `p` as every reader computes them; `None` where no valid probe
    /// covers it.
    pub fn sample(&self, p: WorldPos) -> Option<ShL2> {
        let view = euc_renderer::forward_light::ForwardViewLight {
            probes: Some(self.grid(WorldPos::ORIGIN)),
            ..Default::default()
        };
        twin::probe_sh(&view, &self.entries, p.relative_to(WorldPos::ORIGIN))
            .map(|coeffs| ShL2 { coeffs })
    }

    /// The static visibility at `p` of the light whose channel code is `code`.
    pub fn visibility(&self, p: WorldPos, code: u32) -> f32 {
        twin::paged_visibility(
            &self.grid(WorldPos::ORIGIN),
            &self.entries,
            p.relative_to(WorldPos::ORIGIN),
            code,
        )
    }
}

/// A page's blend this frame.
struct PageBlend {
    params: Buffer,
    a: Buffer,
    b: Buffer,
    entries: u32,
}

/// One cell's page in the buffer.
struct Page {
    generation: u64,
    /// Where its header starts and the entries it takes.
    offset: u32,
    len: u32,
    /// The header as last written.
    header: Option<[[u32; 4]; 3]>,
    /// The pair the sun picked last, over the loaded keys.
    held: Option<KeyBlend>,
    /// What the page's probes hold.
    written: Option<KeyBlend>,
    /// The pair's keys on the GPU while it blends two.
    gpu_keys: Vec<(usize, Buffer)>,
    params: Option<Buffer>,
}

impl Page {
    fn free_gpu(&mut self, device: &Device) {
        for (_, b) in self.gpu_keys.drain(..) {
            device.destroy_buffer(b);
        }
        if let Some(p) = self.params.take() {
            device.destroy_buffer(p);
        }
    }
}

/// Grows the probe buffer to a size in bytes: the buffer, and whether it is new (empty).
pub(crate) type GrowBuffer<'a> =
    dyn FnMut(&Device, u64) -> Result<(Buffer, bool), RenderError> + 'a;

/// What the readers' uniform needs from the pages this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PagedFrame {
    pub(crate) table: PageTable,
    /// Some page's channels hold a light whose map leaves baked casters out.
    pub(crate) shadow: bool,
    /// Some page's first channel is the sun's.
    pub(crate) sun_channel: bool,
}

/// The pages' run time: the allocator over the probe buffer, each page's keys and blends.
#[derive(Default)]
pub(crate) struct ProbePages {
    table: Option<PageTable>,
    /// Entries reserved for the table at the buffer's head; pages start after it.
    table_capacity: u32,
    pages: BTreeMap<u64, Page>,
    /// Free ranges `(start, len)` between pages, by start.
    free: Vec<(u32, u32)>,
    /// One past the last entry in use.
    end: u32,
    /// The buffer's capacity in entries the last time pages were written into it.
    capacity: u32,
    pending: Vec<PageBlend>,
    pipeline: Option<(PipelineHandle, BindGroupLayout)>,
    pub(crate) stats: ProbePageStats,
}

impl ProbePages {
    /// Frees every page's GPU keys and parameters (REND-55).
    pub(crate) fn destroy(&mut self, device: &Device) {
        for page in self.pages.values_mut() {
            page.free_gpu(device);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Frees every page and its GPU keys.
    pub(crate) fn clear(&mut self, device: &Device) {
        for (_, mut page) in std::mem::take(&mut self.pages) {
            page.free_gpu(device);
        }
        self.table = None;
        self.table_capacity = 0;
        self.free.clear();
        self.end = 0;
        self.pending.clear();
        self.stats = ProbePageStats {
            key_uploads: self.stats.key_uploads,
            blends: self.stats.blends,
            repacks: self.stats.repacks,
            ..ProbePageStats::default()
        };
    }

    fn release(&mut self, device: &Device, cell: u64) {
        if let Some(mut page) = self.pages.remove(&cell) {
            page.free_gpu(device);
            self.free.push((page.offset, page.len));
            self.free.sort_unstable();
            // Merge neighbours.
            let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.free.len());
            for (s, l) in self.free.drain(..) {
                match merged.last_mut() {
                    Some((ps, pl)) if *ps + *pl == s => *pl += l,
                    _ => merged.push((s, l)),
                }
            }
            if let Some((s, l)) = merged.last().copied()
                && s + l == self.end
            {
                self.end = s;
                merged.pop();
            }
            self.free = merged;
        }
    }

    fn allocate(&mut self, len: u32) -> u32 {
        if let Some(i) = self.free.iter().position(|(_, l)| *l >= len) {
            let (s, l) = self.free[i];
            if l == len {
                self.free.remove(i);
            } else {
                self.free[i] = (s + len, l - len);
            }
            return s;
        }
        let s = self.end;
        self.end += len;
        s
    }

    /// Lays every page out again, packed in cell order after the table's room.
    fn repack(&mut self, table_len: u32) {
        self.table_capacity = table_len.max(MIN_TABLE_CAPACITY).next_power_of_two();
        self.free.clear();
        self.end = self.table_capacity;
        for page in self.pages.values_mut() {
            page.offset = self.end;
            self.end += page.len;
            page.header = None;
            page.written = None;
        }
        self.stats.repacks += 1;
    }

    /// In prepare, under the handle's lock: brings the pages to `cells` for a sun toward
    /// `to_sun`, writing what changed into the probe buffer (`buffer` grows, and every page is
    /// written again, when it must). `lights` gives each cell's channel codes this frame.
    /// Returns what the uniform needs, or `None` with no page.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update(
        &mut self,
        device: &Device,
        cells: &BTreeMap<u64, ProbeCell>,
        to_sun: Option<Vec3>,
        settings: &LightingSettings,
        lights: &dyn Fn(&ProbeCell, &ProbeVolume) -> [u32; 4],
        buffer: &mut GrowBuffer<'_>,
    ) -> Result<Option<PagedFrame>, RenderError> {
        self.pending.clear();
        // Pages whose cell went, was placed again or has no key loaded go first.
        let gone: Vec<u64> = self
            .pages
            .iter()
            .filter(|(id, page)| {
                cells
                    .get(id)
                    .is_none_or(|c| c.generation != page.generation || c.template().is_none())
            })
            .map(|(id, _)| *id)
            .collect();
        let removed = !gone.is_empty();
        for id in gone {
            self.release(device, id);
        }
        let live: Vec<(&u64, &ProbeCell)> = cells
            .iter()
            .filter(|(_, c)| c.template().is_some())
            .collect();
        let footprints: Vec<_> = live
            .iter()
            .map(|(_, c)| (c.desc.footprint_min, c.desc.footprint_max))
            .collect();
        // The handle checked each cell; a set that disagrees (cells of two grids) keeps the
        // first lattice's cells.
        let table = PageTable::covering(&footprints).unwrap_or_default();
        let Some(table) = table else {
            self.clear(device);
            self.stats = ProbePageStats {
                cells: cells.len() as u32,
                ..self.stats
            };
            return Ok(None);
        };
        let table_changed = self.table != Some(table);
        self.table = Some(table);
        let mut rewrite = self.table_capacity < table.len() as u32;
        let mut added = false;
        for (id, cell) in &live {
            if self.pages.contains_key(id) {
                continue;
            }
            added = true;
            let len = page_entries(cell.template().expect("live"));
            self.pages.insert(
                **id,
                Page {
                    generation: cell.generation,
                    offset: 0,
                    len,
                    header: None,
                    held: None,
                    written: None,
                    gpu_keys: Vec::new(),
                    params: None,
                },
            );
            if !rewrite {
                let at = self.allocate(len);
                self.pages.get_mut(id).expect("inserted").offset = at;
            }
        }
        if rewrite || self.table_capacity == 0 {
            self.repack(table.len() as u32);
            rewrite = true;
        }
        let (gpu, fresh) = buffer(device, u64::from(self.end) * 16)?;
        if fresh && !rewrite {
            // The buffer grew: its contents are gone, and the pages pack again.
            self.repack(table.len() as u32);
            rewrite = true;
            let (_, _) = buffer(device, u64::from(self.end) * 16)?;
        }
        if rewrite {
            for page in self.pages.values_mut() {
                page.header = None;
                page.written = None;
            }
        }

        let mut frame = PagedFrame {
            table,
            shadow: false,
            sun_channel: false,
        };
        let mut most_resident = 0;
        let mut loaded = 0;
        for (id, cell) in &live {
            let page = self.pages.get_mut(id).expect("placed above");
            let template = cell.template().expect("live");
            loaded += cell.volumes.iter().flatten().count() as u32;
            // The header: the channels' lights move with the light slots.
            let codes = lights(cell, template);
            frame.shadow |= codes != [0; 4];
            frame.sun_channel |= codes[0] == crate::lightmap_pass::SUN_CHANNEL;
            let header = page_header(&table, template, codes, settings.probe_page_seams);
            let bits = header.map(|e| e.map(f32::to_bits));
            if table_changed || page.header != Some(bits) {
                let bytes: Vec<u8> = header
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                device.write_buffer(gpu, u64::from(page.offset) * 16, &bytes)?;
                page.header = Some(bits);
            }
            // The pair over the loaded keys.
            let present: Vec<bool> = cell.volumes.iter().map(Option::is_some).collect();
            let first = present.iter().position(|p| *p).expect("live");
            let mut pair = held_key_blend(
                page.held,
                &cell.desc.keys,
                &present,
                to_sun.unwrap_or(Vec3::ZERO),
                settings.time_key_hysteresis_deg,
            )
            .unwrap_or(KeyBlend::single(first));
            if !settings.time_key_blend {
                pair = pair.nearest();
            }
            page.held = Some(pair);
            let probes_at = u64::from(page.offset + PROBE_PAGE_HEADER) * 16;
            let reads = pair.reads();
            if let [key] = reads[..] {
                for (_, b) in page.gpu_keys.drain(..) {
                    device.destroy_buffer(b);
                }
                if page.written.map(|w| w.reads()) != Some(vec![key]) {
                    let volume = cell.volumes[key].as_ref().expect("present");
                    device.write_buffer(gpu, probes_at, &entry_bytes(volume))?;
                    page.written = Some(pair);
                    self.stats.key_uploads += 1;
                }
                continue;
            }
            let wanted = pair.keys();
            let (keep, drop): (Vec<_>, Vec<_>) = page
                .gpu_keys
                .drain(..)
                .partition(|(k, _)| wanted.contains(k));
            for (_, b) in drop {
                device.destroy_buffer(b);
            }
            page.gpu_keys = keep;
            for k in wanted {
                if page.gpu_keys.iter().any(|(r, _)| *r == k) {
                    continue;
                }
                let bytes = entry_bytes(cell.volumes[k].as_ref().expect("present"));
                let b = device.create_buffer(&BufferDesc::new(
                    format!("lighting.probe_page_key{k}"),
                    (bytes.len() as u64).max(16),
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                device.write_buffer(b, 0, &bytes)?;
                page.gpu_keys.push((k, b));
                self.stats.key_uploads += 1;
            }
            most_resident = most_resident.max(page.gpu_keys.len() as u32);
            let needed = match page.written {
                None => true,
                Some(w) => {
                    w.keys() != pair.keys()
                        || (w.weight - pair.weight).abs() >= settings.probe_blend_step
                }
            };
            if !needed {
                continue;
            }
            let params = match page.params {
                Some(p) => p,
                None => {
                    let p = device.create_buffer(&BufferDesc::new(
                        "lighting.probe_page_blend_params",
                        16,
                        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                    ))?;
                    page.params = Some(p);
                    p
                }
            };
            let entries = (template.len() * SH_COEFFS) as u32;
            let mut record = Vec::with_capacity(16);
            record.extend(entries.to_le_bytes());
            record.extend(pair.weight.to_le_bytes());
            record.extend((page.offset + PROBE_PAGE_HEADER).to_le_bytes());
            record.extend([0u8; 4]);
            device.write_buffer(params, 0, &record)?;
            let key = |k: usize| page.gpu_keys.iter().find(|(r, _)| *r == k).map(|(_, b)| *b);
            if let (Some(a), Some(b)) = (key(pair.first), key(pair.second)) {
                self.pending.push(PageBlend {
                    params,
                    a,
                    b,
                    entries,
                });
                page.written = Some(pair);
            }
        }
        // The table, whenever it or a page moved.
        if table_changed || rewrite || added || removed {
            let mut entries = vec![PROBE_NO_PAGE; table.len()];
            for (id, cell) in &live {
                entries[table.slot(cell.desc.footprint_min)] = self.pages[id].offset;
            }
            let bytes: Vec<u8> = entries
                .iter()
                .flat_map(|e| [*e, 0, 0, 0])
                .flat_map(u32::to_le_bytes)
                .collect();
            device.write_buffer(gpu, 0, &bytes)?;
        }
        self.capacity = self.end;
        self.stats.cells = cells.len() as u32;
        self.stats.pages = self.pages.len() as u32;
        self.stats.loaded_keys = loaded;
        self.stats.resident_keys = most_resident;
        self.stats.used_entries =
            self.table_capacity + self.pages.values().map(|p| p.len).sum::<u32>();
        self.stats.capacity_entries = self.capacity;
        self.stats.table_cells = table.len() as u32;
        Ok(Some(frame))
    }

    /// Adds the pages' blends, one dispatch a page whose pair or weight moved, writing
    /// `a·(1−w) + b·w` at the page's offset ([`crate::time_keys::blend_probe_entries`] is the
    /// twin).
    pub(crate) fn add_pass(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        probes: Buffer,
        timer: GpuTimer,
    ) -> Result<(), RenderError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if self.pipeline.is_none() {
            let (pipeline, group, params) = crate::probe_keys::blend_pipeline(device, shaders)?;
            device.destroy_buffer(params);
            self.pipeline = Some((pipeline, group));
        }
        let (pipeline, group) = self.pipeline.expect("made above");
        let blends = std::mem::take(&mut self.pending);
        self.stats.blends += blends.len() as u64;
        graph.add_pass(
            PAGE_BLEND_PASS,
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().to_string(),
                        timestamps: timer.pass(PAGE_BLEND_PASS),
                    });
                    ctx.encoder.set_pipeline(pipeline);
                    for blend in &blends {
                        ctx.bind_sequential(
                            0,
                            PAGE_BLEND_PASS,
                            group,
                            [
                                BindingResource::buffer(blend.params),
                                BindingResource::buffer(blend.a),
                                BindingResource::buffer(blend.b),
                                BindingResource::buffer(probes),
                            ],
                        );
                        ctx.encoder
                            .dispatch(blend.entries.div_ceil(WORKGROUP), 1, 1);
                    }
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        Ok(())
    }
}

fn entry_bytes(volume: &ProbeVolume) -> Vec<u8> {
    volume
        .gpu_coefficients()
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// A volume over the footprint `[x0, x0 + 16] × [z0, z0 + 16]`, centres half a spacing
    /// inside as LGT-22 places them, whose probe values ramp along x by `ramp` a metre.
    fn volume(x0: f64, z0: f64, spacing: f32, base: f32, ramp: f32) -> ProbeVolume {
        let n = (16.0 / spacing) as u32;
        let half = f64::from(spacing) * 0.5;
        let mut v = ProbeVolume::new(at(x0 + half, half, z0 + half), spacing, [n, 2, n]);
        for z in 0..n {
            for y in 0..2 {
                for x in 0..n {
                    let i = v.index(x, y, z);
                    let px = v.position(x, y, z).0.x as f32;
                    v.probes[i].coeffs[0] = [base + ramp * px, 0.5, 0.25];
                    v.probes[i].coeffs[1] = [0.1, 0.0, 0.0];
                }
            }
        }
        v
    }

    fn cell<'a>(x0: f64, z0: f64, v: &'a ProbeVolume, lights: [u32; 4]) -> PagedCell<'a> {
        PagedCell {
            footprint_min: at(x0, -100.0, z0),
            footprint_max: at(x0 + 16.0, 100.0, z0 + 16.0),
            volume: v,
            lights,
        }
    }

    #[test]
    fn table_finds_each_cells_page() {
        let a = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let b = volume(16.0, 0.0, 2.0, 2.0, 0.0);
        let c = volume(16.0, 32.0, 8.0, 3.0, 0.0);
        let paged = PagedProbes::build(
            &[
                cell(0.0, 0.0, &a, [0; 4]),
                cell(16.0, 0.0, &b, [0; 4]),
                cell(16.0, 32.0, &c, [0; 4]),
            ],
            false,
        )
        .unwrap();
        assert_eq!(paged.table.dims, [2, 3]);
        assert_eq!(paged.table.len(), 6);
        // Cell (0, 1) is empty; a point there and outside the table read nothing.
        assert!(paged.sample(at(8.0, 4.0, 24.0)).is_none());
        assert!(paged.sample(at(-1.0, 4.0, 8.0)).is_none());
        for (x, z, want) in [(8.0, 8.0, 1.0), (24.0, 8.0, 2.0), (24.0, 40.0, 3.0)] {
            let got = paged.sample(at(x, 3.0, z)).unwrap();
            assert!((got.coeffs[0][0] - want).abs() < 1e-6, "{x},{z}: {got:?}");
        }
        // Cells must share one lattice and one size.
        let off = volume(3.0, 0.0, 4.0, 1.0, 0.0);
        assert!(PagedProbes::build(
            &[cell(0.0, 0.0, &a, [0; 4]), cell(3.0, 16.0, &off, [0; 4])],
            false
        )
        .is_err());
        let big = PagedCell {
            footprint_max: at(32.0, 0.0, 32.0),
            ..cell(0.0, 0.0, &a, [0; 4])
        };
        assert!(PagedProbes::build(&[big, cell(32.0, 0.0, &b, [0; 4])], false).is_err());
    }

    #[test]
    fn a_single_page_samples_as_its_volume() {
        let mut v = volume(0.0, 0.0, 4.0, 1.0, 0.05);
        v.valid[5] = false;
        for (i, p) in v.probes.iter_mut().enumerate() {
            p.coeffs[4] = [0.01 * i as f32, -0.02, 0.03];
        }
        let paged = PagedProbes::build(&[cell(0.0, 0.0, &v, [0; 4])], true).unwrap();
        let mut inside = 0;
        for i in 0..200 {
            let t = |k: u32| ((i * 37 + k * 11) % 97) as f64 / 96.0;
            // Inside the probe grid: the page reads exactly as the volume.
            let p = at(2.0 + 12.0 * t(1), 2.0 + 4.0 * t(2), 2.0 + 12.0 * t(3));
            let (Some(got), Some(want)) = (paged.sample(p), v.sample(p)) else {
                continue;
            };
            inside += 1;
            for k in 0..9 {
                for c in 0..3 {
                    assert!(
                        (got.coeffs[k][c] - want.coeffs[k][c]).abs() < 1e-5,
                        "{p:?} {k} {c}"
                    );
                }
            }
        }
        assert!(inside > 150);
        // In the border band the page holds its edge probes (the volume has none there).
        let edge = paged.sample(at(0.5, 2.0, 8.0)).unwrap();
        assert!(v.sample(at(0.5, 2.0, 8.0)).is_none());
        assert!((edge.coeffs[0][0] - (1.0 + 0.05 * 2.0)).abs() < 1e-5);
        // Beyond half a spacing above the grid: nothing.
        assert!(paged.sample(at(8.0, 9.0, 8.0)).is_none());
    }

    /// The step across the border between two cells baked at different spacings, with and
    /// without the band blend: with it the two sides agree at the border.
    #[test]
    fn the_border_is_continuous() {
        let a = volume(0.0, 0.0, 4.0, 1.0, 0.05);
        let b = volume(16.0, 0.0, 2.0, 1.3, 0.05);
        let cells = [cell(0.0, 0.0, &a, [0; 4]), cell(16.0, 0.0, &b, [0; 4])];
        let seams = PagedProbes::build(&cells, true).unwrap();
        let plain = PagedProbes::build(&cells, false).unwrap();
        let read = |p: &PagedProbes, x: f64| p.sample(at(x, 2.0, 8.0)).unwrap().coeffs[0][0];
        let eps = 1e-4;
        let step = |p: &PagedProbes| (read(p, 16.0 + eps) - read(p, 16.0 - eps)).abs();
        assert!(step(&seams) < 1e-4, "{}", step(&seams));
        assert!(step(&plain) > 0.2, "{}", step(&plain));
        // Inside both grids, the blend changes nothing.
        assert_eq!(read(&seams, 8.0), read(&plain, 8.0));
        assert_eq!(read(&seams, 20.0), read(&plain, 20.0));
        // Along the border band the value moves monotonically from one edge to the other.
        let mut last = read(&seams, 13.9);
        for i in 1..=20 {
            let v = read(&seams, 14.0 + 0.15 * f64::from(i));
            assert!(v >= last - 1e-6, "{i}: {v} < {last}");
            last = v;
        }
        // A corner where four cells meet is continuous too.
        let c = volume(0.0, 16.0, 8.0, 0.7, 0.0);
        let d = volume(16.0, 16.0, 4.0, 1.9, 0.0);
        let four = PagedProbes::build(
            &[
                cells[0],
                cells[1],
                cell(0.0, 16.0, &c, [0; 4]),
                cell(16.0, 16.0, &d, [0; 4]),
            ],
            true,
        )
        .unwrap();
        let r = |x: f64, z: f64| four.sample(at(x, 2.0, z)).unwrap().coeffs[0][0];
        let centre = [
            r(16.0 - eps, 16.0 - eps),
            r(16.0 + eps, 16.0 - eps),
            r(16.0 - eps, 16.0 + eps),
            r(16.0 + eps, 16.0 + eps),
        ];
        for v in centre {
            assert!((v - centre[0]).abs() < 1e-4, "{centre:?}");
        }
    }

    #[test]
    fn shadow_channels_follow_the_pages_lights() {
        let mut a = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let mut b = volume(16.0, 0.0, 4.0, 1.0, 0.0);
        for v in [&mut a, &mut b] {
            v.shadow_sun = true;
            v.shadow_points = 1;
        }
        // Cell a: channel 0 the sun at 0.25, channel 1 light slot 3 at 0.5.
        a.shadow = vec![[0.25, 0.5, 0.0, 0.0]; a.len()];
        // Cell b holds the same lights the other way round, and the sun at 0.75.
        b.shadow = vec![[0.0, 0.75, 0.0, 0.0]; b.len()];
        let sun = crate::lightmap_pass::SUN_CHANNEL;
        let paged = PagedProbes::build(
            &[
                cell(0.0, 0.0, &a, [sun, 4, 0, 0]),
                cell(16.0, 0.0, &b, [4, sun, 0, 0]),
            ],
            true,
        )
        .unwrap();
        let p = |x: f64| at(x, 2.0, 8.0);
        assert!((paged.visibility(p(8.0), sun) - 0.25).abs() < 1e-6);
        assert!((paged.visibility(p(8.0), 4) - 0.5).abs() < 1e-6);
        assert!((paged.visibility(p(24.0), sun) - 0.75).abs() < 1e-6);
        assert!((paged.visibility(p(24.0), 4) - 0.0).abs() < 1e-6);
        // At the border, each light's visibility is the mean of its two cells'.
        assert!((paged.visibility(p(16.0 - 1e-4), sun) - 0.5).abs() < 1e-3);
        // A light no channel holds is unshadowed.
        assert_eq!(paged.visibility(p(8.0), 9), 1.0);
    }

    #[test]
    fn pages_pack_and_free() {
        let mut pages = ProbePages::default();
        pages.repack(3);
        assert_eq!(pages.table_capacity, MIN_TABLE_CAPACITY);
        let a = pages.allocate(100);
        let b = pages.allocate(50);
        let c = pages.allocate(70);
        assert_eq!((a, b, c), (64, 164, 214));
        for (id, (offset, len)) in [(1, (a, 100)), (2, (b, 50)), (3, (c, 70))] {
            pages.pages.insert(
                id,
                Page {
                    generation: 0,
                    offset,
                    len,
                    header: None,
                    held: None,
                    written: None,
                    gpu_keys: Vec::new(),
                    params: None,
                },
            );
        }
        // Freeing the middle leaves a hole the next small page takes.
        let freed = pages.pages.remove(&2).unwrap();
        pages.free.push((freed.offset, freed.len));
        assert_eq!(pages.allocate(40), 164);
        assert_eq!(pages.free, vec![(204, 10)]);
        // A page too big for the hole goes at the end.
        assert_eq!(pages.allocate(30), 284);
        pages.repack(300);
        assert_eq!(pages.table_capacity, 512);
        assert_eq!(pages.pages[&1].offset, 512);
        assert_eq!(pages.pages[&3].offset, 612);
        assert_eq!(pages.end, 682);
    }
}
