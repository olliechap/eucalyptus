//! The shelter mask: how much of the sky each metre of ground sees, and how much water it can
//! pool, cooked per leaf cell and streamed as the `"shelter"` cell payload (WTHR-09).
//!
//! A mask is a top-down picture, never geometry: the terrain cook writes it (TERR-39) and it is
//! read here as bytes. Roofs, bridges and dense canopy are exposure 0, open sky 255. The puddle
//! capacity plane scales how much of a full puddle a spot can hold: 255 is the wetness model's
//! capacity, 0 sheds all water (a camber, a slope).
//!
//! Layout of a `SHLT` blob, little-endian:
//!
//! | Bytes | Field |
//! |---|---|
//! | 4 | `b"SHLT"` |
//! | 2 | `u16` version, 1 |
//! | 4 | `f32` `resolution_m`, the edge of one texel |
//! | 8 | `u64` the leaf cell, [`CellId::to_bits`] |
//! | 2 | `u16` `side`, texels per cell edge, at most 1,024 |
//! | `side²` | exposure, `u8`, z-major (`z × side + x`) |
//! | `side²` | puddle capacity, `u8`, z-major |

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use euc_ecs::{Resource, World};
use euc_math::WorldPos;
use euc_world::{CellId, CellPayloadKind, DataLayerId, GridDesc, WorldError};

use crate::EnvError;

/// The cell payload kind's name. Its hash is what manifests store; it never changes.
pub const SHELTER_KIND: &str = "shelter";
/// The first four bytes of a shelter blob.
pub const SHELTER_MAGIC: [u8; 4] = *b"SHLT";
/// The blob layout this build reads and writes.
pub const SHELTER_VERSION: u16 = 1;
/// The most texels along a mask's edge.
pub const SHELTER_MAX_SIDE: u16 = 1024;

/// The header's bytes before the two planes.
const HEADER_BYTES: usize = 4 + 2 + 4 + 8 + 2;
/// The edges of the coarse means made at insert, in metres: the clipmap's levels 1 and 2.
const MEAN_M: [f64; 2] = [4.0, 16.0];
/// Changes the map remembers for a reader catching up (the clipmap). A reader further behind
/// treats every place as changed.
const CHANGE_LOG: usize = 64;

/// One leaf cell's cooked shelter: an exposure plane and a puddle capacity plane, `side` texels
/// a side, each texel `resolution_m` on an edge.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterMask {
    /// The level-0 cell the mask covers.
    pub cell: CellId,
    /// The edge of one texel, in metres. `side × resolution_m` is the leaf's edge.
    pub resolution_m: f32,
    /// Texels along each edge.
    pub side: u16,
    /// `side²` bytes, z-major: 0 under a roof, 255 open sky.
    pub exposure: Vec<u8>,
    /// `side²` bytes, z-major: 255 holds the model's full puddle, 0 sheds water.
    pub puddle_capacity: Vec<u8>,
}

impl ShelterMask {
    /// A mask of open sky that pools water as the model says: every texel 255.
    pub fn open(cell: CellId, resolution_m: f32, side: u16) -> Self {
        let texels = usize::from(side) * usize::from(side);
        Self {
            cell,
            resolution_m,
            side,
            exposure: vec![255; texels],
            puddle_capacity: vec![255; texels],
        }
    }

    /// The `SHLT` blob.
    pub fn encode(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(HEADER_BYTES + self.exposure.len() + self.puddle_capacity.len());
        out.extend_from_slice(&SHELTER_MAGIC);
        out.extend_from_slice(&SHELTER_VERSION.to_le_bytes());
        out.extend_from_slice(&self.resolution_m.to_le_bytes());
        out.extend_from_slice(&self.cell.to_bits().to_le_bytes());
        out.extend_from_slice(&self.side.to_le_bytes());
        out.extend_from_slice(&self.exposure);
        out.extend_from_slice(&self.puddle_capacity);
        out
    }

    /// A mask from a `SHLT` blob. Every malformed input is an error, never a panic: a short
    /// or long blob, another magic or version, a resolution that is not a positive finite
    /// number, a side of 0 or past [`SHELTER_MAX_SIDE`], or a cell that is not a leaf.
    pub fn decode(bytes: &[u8]) -> Result<Self, EnvError> {
        let bad = |why: &str| Err(EnvError::BadShelter(why.into()));
        if bytes.len() < HEADER_BYTES {
            return bad("the blob is shorter than its header");
        }
        if bytes[0..4] != SHELTER_MAGIC {
            return bad("the blob does not start with SHLT");
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != SHELTER_VERSION {
            return Err(EnvError::BadVersion(version));
        }
        let resolution_m = f32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
        let mut cell = [0u8; 8];
        cell.copy_from_slice(&bytes[10..18]);
        let cell = CellId::from_bits(u64::from_le_bytes(cell));
        let side = u16::from_le_bytes([bytes[18], bytes[19]]);
        let mask = Self {
            cell,
            resolution_m,
            side,
            exposure: Vec::new(),
            puddle_capacity: Vec::new(),
        };
        mask.check_header()?;
        let texels = usize::from(side) * usize::from(side);
        if bytes.len() != HEADER_BYTES + 2 * texels {
            return bad("the planes are not side² bytes each");
        }
        let planes = &bytes[HEADER_BYTES..];
        Ok(Self {
            exposure: planes[..texels].to_vec(),
            puddle_capacity: planes[texels..].to_vec(),
            ..mask
        })
    }

    /// The header's own rules, without a grid.
    fn check_header(&self) -> Result<(), EnvError> {
        let bad = |why: &str| Err(EnvError::BadShelter(why.into()));
        if !(self.resolution_m.is_finite() && self.resolution_m > 0.0) {
            return bad("the resolution must be a positive finite number of metres");
        }
        if self.side == 0 || self.side > SHELTER_MAX_SIDE {
            return bad("the side must be 1 to 1,024 texels");
        }
        if self.cell.level() != 0 || self.cell.slab() != 0 {
            return bad("a mask covers one leaf cell of slab 0");
        }
        Ok(())
    }

    /// The `[exposure, capacity]` bytes at `x`, `z` of this mask cut `side` texels a side, which
    /// is at least its own: those of the texel under that one's middle.
    fn texel_of(&self, side: usize, x: usize, z: usize) -> [u8; 2] {
        let own = usize::from(self.side);
        let index = |v: usize| {
            if own == side {
                v
            } else {
                (2 * v + 1) * own / (2 * side)
            }
        };
        let at = index(z) * own + index(x);
        [self.exposure[at], self.puddle_capacity[at]]
    }

    /// A cell's mask while several layers are active on it (WTHR-17): each texel, both bytes of
    /// it, is that of the last of `layers` that differs from `base` there, or else the base's.
    /// Without a base it is open sky. The mask is as fine as the finest of them.
    fn combined(base: Option<&ShelterMask>, layers: &[&ShelterMask]) -> Option<Self> {
        let all = || base.iter().chain(layers);
        let side = all().map(|mask| mask.side).max()?;
        let finest = all().find(|mask| mask.side == side)?;
        let mut out = Self::open(finest.cell, finest.resolution_m, side);
        let side = usize::from(side);
        for z in 0..side {
            for x in 0..side {
                let under = base.map_or([255, 255], |base| base.texel_of(side, x, z));
                let texel = layers
                    .iter()
                    .rev()
                    .map(|layer| layer.texel_of(side, x, z))
                    .find(|texel| *texel != under)
                    .unwrap_or(under);
                [
                    out.exposure[z * side + x],
                    out.puddle_capacity[z * side + x],
                ] = texel;
            }
        }
        Some(out)
    }

    /// Every rule, against the world's grid: the header's, the planes' lengths, a cell in the
    /// grid, and `side × resolution_m` equal to the leaf's edge.
    pub(crate) fn check(&self, grid: &GridDesc) -> Result<(), EnvError> {
        self.check_header()?;
        let bad = |why: &str| Err(EnvError::BadShelter(why.into()));
        let texels = usize::from(self.side) * usize::from(self.side);
        if self.exposure.len() != texels || self.puddle_capacity.len() != texels {
            return bad("the planes are not side² bytes each");
        }
        if !grid.contains_cell(self.cell) {
            return bad("the cell is outside the world's grid");
        }
        let edge = f64::from(self.side) * f64::from(self.resolution_m);
        if (edge - grid.leaf_size_m).abs() > grid.leaf_size_m * 1e-6 {
            return bad("side × resolution_m is not the leaf cell's edge");
        }
        Ok(())
    }
}

/// A resident mask with its coarse means.
#[derive(Clone, Debug)]
struct Resident {
    /// Shared with [`ShelterKind`], which keeps every mask of a live cell so that one a data
    /// layer covers can come back, unless it is several layers' combined.
    mask: Arc<ShelterMask>,
    /// The cell's corner with the least x and z.
    min_x_m: f64,
    min_z_m: f64,
    /// Texels a metre.
    per_m: f64,
    /// The 4 m and 16 m means: texels of the mask per mean texel, means per side, and the
    /// `[exposure, capacity]` pairs, z-major.
    means: [Means; 2],
}

#[derive(Clone, Debug)]
struct Means {
    block: usize,
    side: usize,
    values: Vec<[u8; 2]>,
}

impl Means {
    fn of(mask: &ShelterMask, edge_m: f64) -> Self {
        let side = usize::from(mask.side);
        let block = ((edge_m / f64::from(mask.resolution_m)).round() as usize).clamp(1, side);
        let count = side.div_ceil(block);
        let mut values = Vec::with_capacity(count * count);
        for bz in 0..count {
            for bx in 0..count {
                let (mut exposure, mut capacity, mut n) = (0u32, 0u32, 0u32);
                for z in bz * block..((bz + 1) * block).min(side) {
                    for x in bx * block..((bx + 1) * block).min(side) {
                        exposure += u32::from(mask.exposure[z * side + x]);
                        capacity += u32::from(mask.puddle_capacity[z * side + x]);
                        n += 1;
                    }
                }
                // Rounded to the nearest; n is at least 1.
                values.push([
                    ((exposure + n / 2) / n) as u8,
                    ((capacity + n / 2) / n) as u8,
                ]);
            }
        }
        Self {
            block,
            side: count,
            values,
        }
    }

    fn heap_bytes(&self) -> usize {
        self.values.capacity() * std::mem::size_of::<[u8; 2]>()
    }
}

impl Resident {
    /// The `[exposure, capacity]` bytes at `pos`, at the mask's own texels (`level` 0) or its
    /// 4 m (1) or 16 m (2) means. The texel is the nearest inside the cell.
    fn texel(&self, pos: WorldPos, level: usize) -> [u8; 2] {
        let side = usize::from(self.mask.side);
        let index = |v: f64, min: f64| {
            // `as` saturates, maps NaN and anything below the cell to 0, and is the floor of
            // what is left.
            (((v - min) * self.per_m) as usize).min(side - 1)
        };
        let (x, z) = (index(pos.0.x, self.min_x_m), index(pos.0.z, self.min_z_m));
        match level {
            0 => [
                self.mask.exposure[z * side + x],
                self.mask.puddle_capacity[z * side + x],
            ],
            _ => {
                let means = &self.means[(level - 1).min(1)];
                means.values[(z / means.block) * means.side + x / means.block]
            }
        }
    }
}

/// The world's resident shelter masks, by leaf cell. A resource: [`ShelterKind`] fills it as
/// cells activate and empties it as they go. Without a mask at a place there is no shelter
/// there, and wetness reads the coarse values.
#[derive(Clone, Debug)]
pub struct ShelterMap {
    grid: GridDesc,
    masks: BTreeMap<CellId, Resident>,
    revision: u64,
    /// The newest changes, `(revision after it, cell)`, oldest first.
    changes: VecDeque<(u64, CellId)>,
}

impl Resource for ShelterMap {}

impl ShelterMap {
    /// An empty map for a world on `grid`.
    pub fn new(grid: GridDesc) -> Self {
        Self {
            grid,
            masks: BTreeMap::new(),
            revision: 0,
            changes: VecDeque::with_capacity(CHANGE_LOG),
        }
    }

    /// The world's grid.
    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Makes `mask` resident, in place of any mask its cell had. Refused when it breaks the
    /// layout's rules or does not fit the grid's leaf cells.
    pub fn insert(&mut self, mask: ShelterMask) -> Result<(), EnvError> {
        self.insert_shared(Arc::new(mask))
    }

    /// [`Self::insert`] of a mask the caller keeps too.
    fn insert_shared(&mut self, mask: Arc<ShelterMask>) -> Result<(), EnvError> {
        mask.check(&self.grid)?;
        let bounds = mask.cell.bounds(&self.grid);
        let means = [Means::of(&mask, MEAN_M[0]), Means::of(&mask, MEAN_M[1])];
        let cell = mask.cell;
        let per_m = 1.0 / f64::from(mask.resolution_m);
        self.masks.insert(
            cell,
            Resident {
                mask,
                min_x_m: bounds.min.0.x,
                min_z_m: bounds.min.0.z,
                per_m,
                means,
            },
        );
        self.changed(cell);
        Ok(())
    }

    /// Takes `cell`'s mask out. Nothing happens for a cell without one.
    pub fn remove(&mut self, cell: CellId) {
        if self.masks.remove(&cell).is_some() {
            self.changed(cell);
        }
    }

    /// Whether `cell`'s resident mask is `mask` or equal to it. An equal one is let go for
    /// `mask`, so only one is kept; no reader can tell, and the revision stays.
    fn holds(&mut self, cell: CellId, mask: &Arc<ShelterMask>) -> bool {
        let Some(resident) = self.masks.get_mut(&cell) else {
            return false;
        };
        let same = Arc::ptr_eq(&resident.mask, mask) || resident.mask == *mask;
        if same {
            resident.mask = mask.clone();
        }
        same
    }

    fn changed(&mut self, cell: CellId) {
        self.revision += 1;
        if self.changes.len() == CHANGE_LOG {
            self.changes.pop_front();
        }
        self.changes.push_back((self.revision, cell));
    }

    /// The sky exposure at `pos`, `0..=1`, from the nearest texel of the mask over it; `None`
    /// where no mask is resident. For wetness, audio and AI.
    pub fn exposure_at(&self, pos: WorldPos) -> Option<f32> {
        self.bytes_at(pos, 0).map(|[e, _]| f32::from(e) / 255.0)
    }

    /// The puddle capacity at `pos`, `0..=1` of the model's; `None` where no mask is resident.
    pub fn capacity_at(&self, pos: WorldPos) -> Option<f32> {
        self.bytes_at(pos, 0).map(|[_, c]| f32::from(c) / 255.0)
    }

    /// The `[exposure, capacity]` bytes at `pos` at `level` (0 the texels, 1 and 2 the 4 m and
    /// 16 m means).
    pub(crate) fn bytes_at(&self, pos: WorldPos, level: usize) -> Option<[u8; 2]> {
        if self.masks.is_empty() || !self.inside(pos) {
            return None;
        }
        let cell = CellId::from_world(pos, 0, &self.grid);
        self.masks.get(&cell).map(|r| r.texel(pos, level))
    }

    /// Whether `pos` is on the world's ground square.
    fn inside(&self, pos: WorldPos) -> bool {
        let half = self.grid.world_half_extent_m;
        let (x, z) = (pos.0.x, pos.0.z);
        x >= -half && x < half && z >= -half && z < half
    }

    /// A reader that remembers the last mask it found, for runs of nearby lookups.
    pub(crate) fn cursor(&self) -> ShelterCursor<'_> {
        ShelterCursor {
            map: self,
            last: None,
        }
    }

    /// Resident masks.
    pub fn len(&self) -> usize {
        self.masks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.masks.is_empty()
    }

    /// Heap bytes the resident masks and their means hold.
    pub fn heap_bytes(&self) -> usize {
        let node = std::mem::size_of::<(CellId, Resident)>();
        self.masks
            .values()
            .map(|r| {
                node + r.mask.exposure.capacity()
                    + r.mask.puddle_capacity.capacity()
                    + r.means.iter().map(Means::heap_bytes).sum::<usize>()
            })
            .sum::<usize>()
            + self.changes.capacity() * std::mem::size_of::<(u64, CellId)>()
    }

    /// Goes up by one each time a mask arrives or leaves.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The cells changed after `revision`, oldest first, or `None` when the map no longer
    /// remembers that far back.
    pub(crate) fn changes_since(&self, revision: u64) -> Option<impl Iterator<Item = CellId> + '_> {
        let oldest = self.changes.front().map_or(u64::MAX, |(r, _)| *r);
        if revision < self.revision && revision + 1 < oldest {
            return None;
        }
        Some(
            self.changes
                .iter()
                .filter(move |(r, _)| *r > revision)
                .map(|(_, c)| *c),
        )
    }
}

/// [`ShelterMap::bytes_at`] along one row of positions at a fixed z, for the clipmap: the row
/// of the current cell's plane (or means) is kept, so a lookup inside it is an index.
pub(crate) struct ShelterRow<'a> {
    map: &'a ShelterMap,
    level: usize,
    z_m: f64,
    /// The x range `[min, max)` of the last cell looked up, and its row, if it has a mask.
    span: Option<(f64, f64, Option<RowSpan<'a>>)>,
}

#[derive(Clone, Copy)]
struct RowSpan<'a> {
    min_x_m: f64,
    per_m: f64,
    last: usize,
    data: SpanData<'a>,
}

#[derive(Clone, Copy)]
enum SpanData<'a> {
    Planes(&'a [u8], &'a [u8]),
    Means(&'a [[u8; 2]], usize),
}

impl<'a> ShelterRow<'a> {
    pub(crate) fn new(map: &'a ShelterMap, level: usize, z_m: f64) -> Self {
        Self {
            map,
            level,
            z_m,
            span: None,
        }
    }

    #[inline]
    pub(crate) fn bytes_at(&mut self, x_m: f64) -> Option<[u8; 2]> {
        match self.span {
            Some((min, max, span)) if x_m >= min && x_m < max => span.map(|s| s.get(x_m)),
            _ => self.find(x_m),
        }
    }

    fn find(&mut self, x_m: f64) -> Option<[u8; 2]> {
        let pos = WorldPos(euc_math::DVec3::new(x_m, 0.0, self.z_m));
        if self.map.masks.is_empty() || !self.map.inside(pos) {
            self.span = None;
            return None;
        }
        let cell = CellId::from_world(pos, 0, &self.map.grid);
        let bounds = cell.bounds(&self.map.grid);
        let span = self.map.masks.get(&cell).map(|r| {
            let side = usize::from(r.mask.side);
            let z = (((self.z_m - r.min_z_m) * r.per_m) as usize).min(side - 1);
            let data = match self.level {
                0 => SpanData::Planes(
                    &r.mask.exposure[z * side..(z + 1) * side],
                    &r.mask.puddle_capacity[z * side..(z + 1) * side],
                ),
                level => {
                    let means = &r.means[(level - 1).min(1)];
                    let row = z / means.block;
                    SpanData::Means(
                        &means.values[row * means.side..(row + 1) * means.side],
                        means.block,
                    )
                }
            };
            RowSpan {
                min_x_m: r.min_x_m,
                per_m: r.per_m,
                last: side - 1,
                data,
            }
        });
        self.span = Some((bounds.min.0.x, bounds.max.0.x, span));
        span.map(|s| s.get(x_m))
    }
}

impl RowSpan<'_> {
    #[inline]
    fn get(&self, x_m: f64) -> [u8; 2] {
        let x = (((x_m - self.min_x_m) * self.per_m) as usize).min(self.last);
        match self.data {
            SpanData::Planes(exposure, capacity) => [exposure[x], capacity[x]],
            SpanData::Means(values, block) => values[x / block],
        }
    }
}

/// [`ShelterMap::bytes_at`] for runs of nearby lookups: the last cell's mask is kept.
pub(crate) struct ShelterCursor<'a> {
    map: &'a ShelterMap,
    /// The last cell looked up: its bounds `[min_x, min_z, max_x, max_z]` and its mask.
    last: Option<([f64; 4], Option<&'a Resident>)>,
}

impl ShelterCursor<'_> {
    pub(crate) fn bytes_at(&mut self, pos: WorldPos, level: usize) -> Option<[u8; 2]> {
        let (x, z) = (pos.0.x, pos.0.z);
        if let Some(([min_x, min_z, max_x, max_z], resident)) = self.last
            && x >= min_x
            && x < max_x
            && z >= min_z
            && z < max_z
        {
            return resident.map(|r| r.texel(pos, level));
        }
        if self.map.masks.is_empty() || !self.map.inside(pos) {
            return None;
        }
        let cell = CellId::from_world(pos, 0, &self.map.grid);
        let bounds = cell.bounds(&self.map.grid);
        let resident = self.map.masks.get(&cell);
        self.last = Some((
            [
                bounds.min.0.x,
                bounds.min.0.z,
                bounds.max.0.x,
                bounds.max.0.z,
            ],
            resident,
        ));
        resident.map(|r| r.texel(pos, level))
    }
}

/// The mask a cell has while `layers` are active on it, each with its priority: a lone layer's in
/// place of the cell's own, `base`, or several combined texel by texel in the override order (the
/// greater priority is higher, then the greater id), as [`ShelterKind`] tells. `None` without any
/// mask. The rule both the running world and the cook's check go by (TERR-43).
pub fn active_shelter(
    base: Option<&ShelterMask>,
    layers: &[(DataLayerId, i16, &ShelterMask)],
) -> Option<ShelterMask> {
    let mut layers = layers.to_vec();
    layers.sort_unstable_by_key(|(layer, priority, _)| (*priority, layer.0));
    match layers.as_slice() {
        [] => base.cloned(),
        [(_, _, one)] => Some((*one).clone()),
        _ => {
            let masks: Vec<&ShelterMask> = layers.iter().map(|(_, _, mask)| *mask).collect();
            ShelterMask::combined(base, &masks)
        }
    }
}

/// The `"shelter"` cell payload kind: a leaf cell's [`ShelterMask`], resident in the world's
/// [`ShelterMap`] while its cell is active.
///
/// A cell can also have a mask in several data layers (a destruction state: the roof is gone).
/// While one such layer is active on the cell its mask **replaces** the whole of the cell's mask,
/// and the mask it replaced comes back when the layer goes off (WTHR-16). While several are, they
/// combine texel by texel (WTHR-17): the highest layer whose texel differs from the base mask's
/// wins it, both its bytes, and where none differs the base shows; a cell without a base mask
/// counts as open sky. So two layers that each break one building of a cell both show. The order
/// is world partition's override order: the greater priority is higher, then the greater id, and
/// any layer is over the base. Which mask is resident depends only on which layers are active,
/// never on the order they were switched in.
///
/// A dedicated server loads masks, a layer's too, only for modes that need exact puddles
/// (`env.server_precise_wetness`); otherwise it keeps the coarse values alone.
#[derive(Debug)]
pub struct ShelterKind {
    grid: GridDesc,
    server_relevant: bool,
    /// Every decoded mask of the cells that are loaded or active.
    cells: BTreeMap<CellId, Vec<LayerMask>>,
    priorities: BTreeMap<DataLayerId, i16>,
}

/// A cell's base mask, or the mask one data layer has for it.
#[derive(Debug)]
struct LayerMask {
    layer: Option<DataLayerId>,
    mask: Arc<ShelterMask>,
    /// The cell is active, and so is the layer on it.
    active: bool,
}

impl ShelterKind {
    /// The kind for a world on `grid`. `server_relevant` is `env.server_precise_wetness`
    /// ([`crate::WetnessSettings::server_precise`]). A world whose data layers carry masks also
    /// gives it their priorities ([`Self::set_layer_priority`]).
    pub fn new(grid: GridDesc, server_relevant: bool) -> Self {
        Self {
            grid,
            server_relevant,
            cells: BTreeMap::new(),
            priorities: BTreeMap::new(),
        }
    }

    /// Sets a data layer's priority, as the world's manifest gives it: where two active layers
    /// change the same texel of a cell, the greater priority wins, then the greater id. A layer
    /// never set has priority 0. Call it before the kind is registered.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        self.priorities.insert(layer, priority);
    }

    /// Masks decoded and waiting for their cell, or their layer on it, to activate.
    pub fn staged(&self) -> usize {
        self.cells.values().flatten().filter(|m| !m.active).count()
    }

    /// Marks `cell`'s masks active or not: those of `layer`, or all of them for `None`.
    fn set_active(&mut self, cell: CellId, layer: Option<DataLayerId>, active: bool) {
        for mask in self.cells.get_mut(&cell).into_iter().flatten() {
            if layer.is_none() || mask.layer == layer {
                mask.active = active;
            }
        }
    }

    /// The mask `cell`'s active ones make: the base alone, a layer's in its place, or several
    /// layers' combined.
    fn effective(&self, cell: CellId) -> Option<Arc<ShelterMask>> {
        let mut base = None;
        let mut layers = Vec::new();
        for mask in self.cells.get(&cell)?.iter().filter(|mask| mask.active) {
            match mask.layer {
                None => base = Some(&mask.mask),
                Some(layer) => layers.push((layer, &mask.mask)),
            }
        }
        // One mask is shared, not copied.
        if layers.len() < 2 {
            return layers.pop().map(|(_, mask)| mask).or(base).cloned();
        }
        let layers: Vec<(DataLayerId, i16, &ShelterMask)> = layers
            .into_iter()
            .map(|(layer, mask)| {
                let priority = self.priorities.get(&layer).copied().unwrap_or(0);
                (layer, priority, &**mask)
            })
            .collect();
        active_shelter(base.map(|mask| &**mask), &layers).map(Arc::new)
    }

    /// Makes the mask of `cell`'s active ones its resident one, or leaves it with none. The
    /// map's revision moves only when that is a change.
    fn apply(&self, cell: CellId, world: &mut World) {
        let mask = self.effective(cell);
        if mask.is_some() && world.resource::<ShelterMap>().is_none() {
            world.insert_resource(ShelterMap::new(self.grid));
        }
        let Some(map) = world.resource_mut::<ShelterMap>() else {
            return;
        };
        match mask {
            Some(mask) if map.holds(cell, &mask) => {}
            Some(mask) => {
                // Checked against the same grid at load; a map made on another grid refuses
                // it, and the cell activates without shelter rather than failing late.
                let _ = map.insert_shared(mask);
            }
            None => map.remove(cell),
        }
    }
}

impl CellPayloadKind for ShelterKind {
    fn name(&self) -> &'static str {
        SHELTER_KIND
    }

    fn server_relevant(&self) -> bool {
        self.server_relevant
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let refuse = |reason: String| WorldError::PayloadDecode {
            cell,
            kind: SHELTER_KIND,
            reason,
        };
        let mask = ShelterMask::decode(bytes).map_err(|err| refuse(err.to_string()))?;
        if mask.cell != cell {
            return Err(refuse("the mask is for another cell".into()));
        }
        mask.check(&self.grid)
            .map_err(|err| refuse(err.to_string()))?;
        let masks = self.cells.entry(cell).or_default();
        masks.retain(|old| old.layer != layer);
        masks.push(LayerMask {
            layer,
            mask: Arc::new(mask),
            active: false,
        });
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        // Only masks of layers that are active came with the cell.
        self.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(layer), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(layer), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, _world: &mut World) {
        if let Some(masks) = self.cells.get_mut(&cell) {
            masks.retain(|mask| mask.layer != Some(layer));
            if masks.is_empty() {
                self.cells.remove(&cell);
            }
        }
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.cells.remove(&cell);
    }
}
