//! The cooked world manifest (`.mwm`): the index of every cell that has content.
//!
//! One manifest describes one world: its [`GridDesc`], its data layers, and for each cell the
//! payloads to stream (by asset id, with their sizes), the assets it depends on, and its
//! height range. The cook writes it (`euc_world_cook::ManifestBuilder`); this module reads it.
//!
//! [`WorldManifest::open`] checks the whole file once, so every accessor afterwards is a plain
//! read with no error path, and no input can make the reader panic. The reader borrows or owns
//! the bytes as they are (`B: AsRef<[u8]>`): nothing is copied or decoded up front, so the same
//! code reads a `Vec<u8>` today and a memory map once `euc_io` has one.
//!
//! # Layout (version 1, little-endian)
//!
//! ```text
//! header  64 B   magic "MWMF", version u16, header_len u16, schema_hash u64,
//!                leaf_size_m f64, world_half_extent_m f64, slab_height_m f64,
//!                levels u8, 3 zero bytes, cell_count u32, layer_count u16, kind_count u16,
//!                payload_count u32, dep_count u32, 4 zero bytes
//! layers   8 B   id u32, priority i16, kind u8, flags u8          ascending by id, at most 64
//! kinds    8 B   payload kind hash u64                             ascending
//! cells   48 B   id u64, layers_mask u64, payload_first u32, payload_count u16, flags u16,
//!                dep_first u32, dep_count u16, 2 zero bytes, min_y f32, max_y f32,
//!                bytes u32, 4 zero bytes                           ascending by morton_key
//! payloads 32 B  asset u128, stored_bytes u32, raw_bytes u32, kind u16, layer u16, level u8,
//!                3 zero bytes                                      grouped by cell, in cell order
//! deps    16 B   asset u128                                        grouped by cell, in cell order
//! ```
//!
//! The file has exactly one valid encoding of a given content: tables are sorted, ranges are
//! contiguous and in cell order, padding is zero, and the length is exact. That is what lets a
//! cook be compared byte for byte (module invariant 6).

use euc_asset_db::AssetId;
use euc_math::{DAabb, DVec3, WorldPos};

use crate::{CellId, DataLayerId, DataLayerKind, GridDesc, WorldError};

/// The first four bytes of a manifest.
pub const MANIFEST_MAGIC: [u8; 4] = *b"MWMF";
/// The manifest version this build reads and the cook writes.
pub const MANIFEST_VERSION: u16 = 1;
/// Identifies the record layout of [`MANIFEST_VERSION`]. A build refuses any other value, so a
/// layout change that forgets to bump the version is still caught.
pub const MANIFEST_SCHEMA_HASH: u64 = 0x4D57_4D46_0001_30A1;
/// Most data layers a world can have: a cell's `layers_mask` has one bit per layer.
pub const MAX_LAYERS: usize = 64;

/// Byte sizes and field offsets of the manifest, shared with the cook's writer.
pub mod layout {
    pub const HEADER_LEN: usize = 64;
    pub const LAYER_LEN: usize = 8;
    pub const KIND_LEN: usize = 8;
    pub const CELL_LEN: usize = 48;
    pub const PAYLOAD_LEN: usize = 32;
    pub const DEP_LEN: usize = 16;

    // Header.
    pub const H_MAGIC: usize = 0;
    pub const H_VERSION: usize = 4;
    pub const H_HEADER_LEN: usize = 6;
    pub const H_SCHEMA_HASH: usize = 8;
    pub const H_LEAF_SIZE: usize = 16;
    pub const H_HALF_EXTENT: usize = 24;
    pub const H_SLAB_HEIGHT: usize = 32;
    pub const H_LEVELS: usize = 40;
    pub const H_CELL_COUNT: usize = 44;
    pub const H_LAYER_COUNT: usize = 48;
    pub const H_KIND_COUNT: usize = 50;
    pub const H_PAYLOAD_COUNT: usize = 52;
    pub const H_DEP_COUNT: usize = 56;

    // Layer record.
    pub const L_ID: usize = 0;
    pub const L_PRIORITY: usize = 4;
    pub const L_KIND: usize = 6;
    pub const L_FLAGS: usize = 7;
    /// Layer flag: the server decides the layer's state and clients follow.
    pub const LAYER_REPLICATED: u8 = 1;

    // Cell record.
    pub const C_ID: usize = 0;
    pub const C_LAYERS_MASK: usize = 8;
    pub const C_PAYLOAD_FIRST: usize = 16;
    pub const C_PAYLOAD_COUNT: usize = 20;
    pub const C_FLAGS: usize = 22;
    pub const C_DEP_FIRST: usize = 24;
    pub const C_DEP_COUNT: usize = 28;
    pub const C_MIN_Y: usize = 32;
    pub const C_MAX_Y: usize = 36;
    pub const C_BYTES: usize = 40;

    // Payload record.
    pub const P_ASSET: usize = 0;
    pub const P_STORED_BYTES: usize = 16;
    pub const P_RAW_BYTES: usize = 20;
    pub const P_KIND: usize = 24;
    pub const P_LAYER: usize = 26;
    pub const P_LEVEL: usize = 28;
    /// `layer` value of a payload in no data layer: base content.
    pub const LAYER_NONE: u16 = u16::MAX;
}

use layout::*;

/// Cell flag: the cook split this cell's column into vertical slabs.
pub const CELL_FLAG_VERTICAL: u16 = 1;

/// The stable 64-bit hash of a payload kind's name (FNV-1a), as the manifest stores it. A
/// payload kind's name never changes once worlds are cooked with it.
pub const fn payload_kind_hash(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        i += 1;
    }
    hash
}

/// The byte a [`DataLayerKind`] is stored as.
pub fn layer_kind_to_u8(kind: DataLayerKind) -> u8 {
    match kind {
        DataLayerKind::Base => 0,
        DataLayerKind::TimeOfDay => 1,
        DataLayerKind::Mission => 2,
        DataLayerKind::Seasonal => 3,
        DataLayerKind::DestructionState => 4,
        DataLayerKind::Custom => 5,
    }
}

fn layer_kind_from_u8(byte: u8) -> Option<DataLayerKind> {
    Some(match byte {
        0 => DataLayerKind::Base,
        1 => DataLayerKind::TimeOfDay,
        2 => DataLayerKind::Mission,
        3 => DataLayerKind::Seasonal,
        4 => DataLayerKind::DestructionState,
        5 => DataLayerKind::Custom,
        _ => return None,
    })
}

/// One data layer of a world, as the manifest lists it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ManifestLayer {
    pub id: DataLayerId,
    pub kind: DataLayerKind,
    /// Higher overrides lower on the same object.
    pub priority: i16,
    /// The server decides the layer's state and clients follow.
    pub replicated: bool,
}

/// One cell's entry in the manifest.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CellRecord {
    /// The cell's position in the manifest's order.
    pub index: u32,
    pub id: CellId,
    /// Bit `i` is set when the cell has a payload in the manifest's layer `i`.
    pub layers_mask: u64,
    /// [`CELL_FLAG_VERTICAL`] and bits the cook passes through for other modules.
    pub flags: u16,
    /// Lowest and highest point of the cell's content, in metres.
    pub min_y: f32,
    pub max_y: f32,
    /// Stored (on-disk) bytes of all the cell's payloads.
    pub bytes: u32,
    payload_first: u32,
    payload_count: u16,
    dep_first: u32,
    dep_count: u16,
}

impl CellRecord {
    /// Number of payloads.
    pub fn payload_count(&self) -> u16 {
        self.payload_count
    }

    /// Number of assets the cell's content depends on.
    pub fn dependency_count(&self) -> u16 {
        self.dep_count
    }

    /// Where the cell's content can be: the cell's loose bounds on the ground plane, between
    /// `min_y` and `max_y`.
    pub fn content_bounds(&self, grid: &GridDesc) -> DAabb {
        let loose = self.id.loose_bounds(grid);
        DAabb {
            min: WorldPos(DVec3::new(
                loose.min.0.x,
                f64::from(self.min_y),
                loose.min.0.z,
            )),
            max: WorldPos(DVec3::new(
                loose.max.0.x,
                f64::from(self.max_y),
                loose.max.0.z,
            )),
        }
    }
}

/// One payload of a cell: a blob another module (or the entity loader) reads when the cell
/// streams in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct PayloadRecord {
    /// [`payload_kind_hash`] of the payload kind's name.
    pub kind: u64,
    /// The data layer the payload belongs to, or `None` for base content.
    pub layer: Option<DataLayerId>,
    /// The cooked asset that holds the bytes; with `level`, what `euc_io` is asked for.
    pub asset: AssetId,
    pub level: u8,
    /// Bytes on disk.
    pub stored_bytes: u32,
    /// Bytes once decompressed.
    pub raw_bytes: u32,
}

/// A checked world manifest over its bytes.
#[derive(Clone, Debug)]
pub struct WorldManifest<B = Vec<u8>> {
    bytes: B,
    grid: GridDesc,
    cell_count: u32,
    layer_count: u16,
    kind_count: u16,
    payload_count: u32,
    dep_count: u32,
    layers_at: usize,
    kinds_at: usize,
    cells_at: usize,
    payloads_at: usize,
    deps_at: usize,
    /// For each level, the index of its first cell; one more entry than levels.
    level_starts: [u32; 17],
}

fn bad<T>(why: impl Into<String>) -> Result<T, WorldError> {
    Err(WorldError::BadManifest(why.into()))
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 8];
    v.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(v)
}

fn u128_at(b: &[u8], at: usize) -> u128 {
    let mut v = [0u8; 16];
    v.copy_from_slice(&b[at..at + 16]);
    u128::from_le_bytes(v)
}

fn zero(b: &[u8], at: usize, len: usize) -> bool {
    b[at..at + len].iter().all(|&v| v == 0)
}

impl<B: AsRef<[u8]>> WorldManifest<B> {
    /// Checks `bytes` and wraps them. Every fault is a [`WorldError::BadManifest`] that says
    /// what is wrong; no input panics.
    pub fn open(bytes: B) -> Result<Self, WorldError> {
        let b = bytes.as_ref();
        if b.len() < HEADER_LEN {
            return bad(format!("{} bytes is shorter than the header", b.len()));
        }
        if b[H_MAGIC..H_MAGIC + 4] != MANIFEST_MAGIC {
            return bad("the magic is not MWMF");
        }
        let version = u16_at(b, H_VERSION);
        if version != MANIFEST_VERSION {
            return bad(format!(
                "version {version}, and this build reads version {MANIFEST_VERSION}"
            ));
        }
        if usize::from(u16_at(b, H_HEADER_LEN)) != HEADER_LEN {
            return bad("the header length is wrong");
        }
        if u64_at(b, H_SCHEMA_HASH) != MANIFEST_SCHEMA_HASH {
            return bad("the schema hash is not this build's");
        }
        if !zero(b, H_LEVELS + 1, 3) || !zero(b, H_DEP_COUNT + 4, 4) {
            return bad("header padding is not zero");
        }
        let grid = GridDesc {
            leaf_size_m: f64::from_bits(u64_at(b, H_LEAF_SIZE)),
            levels: b[H_LEVELS],
            world_half_extent_m: f64::from_bits(u64_at(b, H_HALF_EXTENT)),
            slab_height_m: f64::from_bits(u64_at(b, H_SLAB_HEIGHT)),
        };
        if let Err(WorldError::BadGrid(why)) = grid.validate() {
            return bad(format!("grid: {why}"));
        }
        let cell_count = u32_at(b, H_CELL_COUNT);
        let layer_count = u16_at(b, H_LAYER_COUNT);
        let kind_count = u16_at(b, H_KIND_COUNT);
        let payload_count = u32_at(b, H_PAYLOAD_COUNT);
        let dep_count = u32_at(b, H_DEP_COUNT);
        if usize::from(layer_count) > MAX_LAYERS {
            return bad(format!("{layer_count} layers is above {MAX_LAYERS}"));
        }

        // Section offsets, in u64 so no count can overflow them.
        let layers_at = HEADER_LEN as u64;
        let kinds_at = layers_at + u64::from(layer_count) * LAYER_LEN as u64;
        let cells_at = kinds_at + u64::from(kind_count) * KIND_LEN as u64;
        let payloads_at = cells_at + u64::from(cell_count) * CELL_LEN as u64;
        let deps_at = payloads_at + u64::from(payload_count) * PAYLOAD_LEN as u64;
        let end = deps_at + u64::from(dep_count) * DEP_LEN as u64;
        if end != b.len() as u64 {
            return bad(format!(
                "the tables need {end} bytes and the file has {}",
                b.len()
            ));
        }
        // `end` fits the slice, so every offset fits usize.
        let (layers_at, kinds_at, cells_at, payloads_at, deps_at) = (
            layers_at as usize,
            kinds_at as usize,
            cells_at as usize,
            payloads_at as usize,
            deps_at as usize,
        );

        let mut last_layer: Option<u32> = None;
        for i in 0..usize::from(layer_count) {
            let at = layers_at + i * LAYER_LEN;
            let id = u32_at(b, at + L_ID);
            if last_layer.is_some_and(|last| id <= last) {
                return bad(format!("layer {i} is out of order"));
            }
            last_layer = Some(id);
            if layer_kind_from_u8(b[at + L_KIND]).is_none() {
                return bad(format!("layer {i} has unknown kind {}", b[at + L_KIND]));
            }
            if b[at + L_FLAGS] & !LAYER_REPLICATED != 0 {
                return bad(format!("layer {i} has unknown flags"));
            }
        }
        let mut last_kind: Option<u64> = None;
        for i in 0..usize::from(kind_count) {
            let hash = u64_at(b, kinds_at + i * KIND_LEN);
            if last_kind.is_some_and(|last| hash <= last) {
                return bad(format!("payload kind {i} is out of order"));
            }
            last_kind = Some(hash);
        }

        let layer_bits = if layer_count == 64 {
            u64::MAX
        } else {
            (1u64 << layer_count) - 1
        };
        let mut level_starts = [cell_count; 17];
        let mut next_level = 0usize;
        let mut last_key: Option<u64> = None;
        let mut next_payload = 0u64;
        let mut next_dep = 0u64;
        for i in 0..cell_count {
            let at = cells_at + i as usize * CELL_LEN;
            let id = CellId::from_bits(u64_at(b, at + C_ID));
            if !grid.contains_cell(id) {
                return bad(format!("cell {i} ({id}) is not in the grid"));
            }
            let key = id.morton_key();
            if last_key.is_some_and(|last| key <= last) {
                return bad(format!("cell {i} ({id}) is out of order"));
            }
            last_key = Some(key);
            while next_level <= usize::from(id.level()) {
                level_starts[next_level] = i;
                next_level += 1;
            }
            if !zero(b, at + C_DEP_COUNT + 2, 2) || !zero(b, at + C_BYTES + 4, 4) {
                return bad(format!("cell {i} padding is not zero"));
            }
            let mask = u64_at(b, at + C_LAYERS_MASK);
            if mask & !layer_bits != 0 {
                return bad(format!("cell {i} names a layer the manifest does not have"));
            }
            let min_y = f32::from_bits(u32_at(b, at + C_MIN_Y));
            let max_y = f32::from_bits(u32_at(b, at + C_MAX_Y));
            // Written so a NaN fails.
            if !(min_y <= max_y && min_y.is_finite() && max_y.is_finite()) {
                return bad(format!("cell {i} has a bad height range"));
            }
            let payload_first = u64::from(u32_at(b, at + C_PAYLOAD_FIRST));
            let cell_payloads = u64::from(u16_at(b, at + C_PAYLOAD_COUNT));
            if payload_first != next_payload
                || next_payload + cell_payloads > u64::from(payload_count)
            {
                return bad(format!("cell {i} payload range is wrong"));
            }
            let dep_first = u64::from(u32_at(b, at + C_DEP_FIRST));
            let cell_deps = u64::from(u16_at(b, at + C_DEP_COUNT));
            if dep_first != next_dep || next_dep + cell_deps > u64::from(dep_count) {
                return bad(format!("cell {i} dependency range is wrong"));
            }

            let mut bytes_sum = 0u64;
            let mut seen_layers = 0u64;
            let mut last_payload: Option<(u16, u16, u128, u8)> = None;
            for p in next_payload..next_payload + cell_payloads {
                let at = payloads_at + p as usize * PAYLOAD_LEN;
                let kind = u16_at(b, at + P_KIND);
                let layer = u16_at(b, at + P_LAYER);
                if kind >= kind_count {
                    return bad(format!("payload {p} has unknown kind index {kind}"));
                }
                if layer != LAYER_NONE {
                    if layer >= layer_count {
                        return bad(format!("payload {p} has unknown layer index {layer}"));
                    }
                    seen_layers |= 1 << layer;
                }
                if !zero(b, at + P_LEVEL + 1, 3) {
                    return bad(format!("payload {p} padding is not zero"));
                }
                let asset = u128_at(b, at + P_ASSET);
                if asset == 0 {
                    return bad(format!("payload {p} has no asset"));
                }
                // Base content first (the none marker wraps to 0), then by layer index.
                let order = (kind, layer.wrapping_add(1), asset, b[at + P_LEVEL]);
                if last_payload.is_some_and(|last| order <= last) {
                    return bad(format!("payload {p} is out of order"));
                }
                last_payload = Some(order);
                bytes_sum += u64::from(u32_at(b, at + P_STORED_BYTES));
            }
            if seen_layers != mask {
                return bad(format!("cell {i} layer mask does not match its payloads"));
            }
            if bytes_sum != u64::from(u32_at(b, at + C_BYTES)) {
                return bad(format!("cell {i} byte total does not match its payloads"));
            }
            let mut last_dep: Option<u128> = None;
            for d in next_dep..next_dep + cell_deps {
                let asset = u128_at(b, deps_at + d as usize * DEP_LEN);
                if asset == 0 || last_dep.is_some_and(|last| asset <= last) {
                    return bad(format!("dependency {d} is out of order"));
                }
                last_dep = Some(asset);
            }
            next_payload += cell_payloads;
            next_dep += cell_deps;
        }
        if next_payload != u64::from(payload_count) || next_dep != u64::from(dep_count) {
            return bad("payloads or dependencies that no cell owns");
        }

        Ok(Self {
            bytes,
            grid,
            cell_count,
            layer_count,
            kind_count,
            payload_count,
            dep_count,
            layers_at,
            kinds_at,
            cells_at,
            payloads_at,
            deps_at,
            level_starts,
        })
    }

    /// The bytes the manifest was opened over.
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.as_ref()
    }

    /// The world's grid.
    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    pub fn cell_count(&self) -> u32 {
        self.cell_count
    }

    pub fn layer_count(&self) -> u16 {
        self.layer_count
    }

    pub fn payload_count(&self) -> u32 {
        self.payload_count
    }

    pub fn dependency_count(&self) -> u32 {
        self.dep_count
    }

    /// The layer at `index` in the manifest's table (the bit position in a cell's
    /// `layers_mask`).
    pub fn layer(&self, index: u16) -> Option<ManifestLayer> {
        if index >= self.layer_count {
            return None;
        }
        let b = self.bytes.as_ref();
        let at = self.layers_at + usize::from(index) * LAYER_LEN;
        Some(ManifestLayer {
            id: DataLayerId(u32_at(b, at + L_ID)),
            kind: layer_kind_from_u8(b[at + L_KIND]).unwrap_or(DataLayerKind::Custom),
            priority: i16::from_le_bytes([b[at + L_PRIORITY], b[at + L_PRIORITY + 1]]),
            replicated: b[at + L_FLAGS] & LAYER_REPLICATED != 0,
        })
    }

    /// The world's data layers, ascending by id.
    pub fn layers(&self) -> impl ExactSizeIterator<Item = ManifestLayer> + '_ {
        (0..self.layer_count).map(|i| {
            // The index is below layer_count, so the layer exists.
            self.layer(i).unwrap_or(ManifestLayer {
                id: DataLayerId(0),
                kind: DataLayerKind::Custom,
                priority: 0,
                replicated: false,
            })
        })
    }

    /// The index of layer `id` in the manifest's table.
    pub fn layer_index(&self, id: DataLayerId) -> Option<u16> {
        let b = self.bytes.as_ref();
        let (mut lo, mut hi) = (0u16, self.layer_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let got = u32_at(b, self.layers_at + usize::from(mid) * LAYER_LEN + L_ID);
            match got.cmp(&id.0) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    /// The payload kinds any cell uses, as [`payload_kind_hash`] values, ascending.
    pub fn kinds(&self) -> impl ExactSizeIterator<Item = u64> + '_ {
        let b = self.bytes.as_ref();
        (0..usize::from(self.kind_count)).map(move |i| u64_at(b, self.kinds_at + i * KIND_LEN))
    }

    /// The cell at `index` in manifest order.
    pub fn cell(&self, index: u32) -> Option<CellRecord> {
        if index >= self.cell_count {
            return None;
        }
        let b = self.bytes.as_ref();
        let at = self.cells_at + index as usize * CELL_LEN;
        Some(CellRecord {
            index,
            id: CellId::from_bits(u64_at(b, at + C_ID)),
            layers_mask: u64_at(b, at + C_LAYERS_MASK),
            flags: u16_at(b, at + C_FLAGS),
            min_y: f32::from_bits(u32_at(b, at + C_MIN_Y)),
            max_y: f32::from_bits(u32_at(b, at + C_MAX_Y)),
            bytes: u32_at(b, at + C_BYTES),
            payload_first: u32_at(b, at + C_PAYLOAD_FIRST),
            payload_count: u16_at(b, at + C_PAYLOAD_COUNT),
            dep_first: u32_at(b, at + C_DEP_FIRST),
            dep_count: u16_at(b, at + C_DEP_COUNT),
        })
    }

    /// Every cell, in manifest order ([`CellId::morton_key`]).
    pub fn cells(&self) -> impl ExactSizeIterator<Item = CellRecord> + '_ {
        (0..self.cell_count).map(|i| self.cell_unchecked(i))
    }

    fn cell_unchecked(&self, index: u32) -> CellRecord {
        // Callers pass an index below cell_count.
        self.cell(index).unwrap_or(CellRecord {
            index,
            id: CellId::from_bits(0),
            layers_mask: 0,
            flags: 0,
            min_y: 0.0,
            max_y: 0.0,
            bytes: 0,
            payload_first: 0,
            payload_count: 0,
            dep_first: 0,
            dep_count: 0,
        })
    }

    fn key_at(&self, index: u32) -> u64 {
        let at = self.cells_at + index as usize * CELL_LEN + C_ID;
        CellId::from_bits(u64_at(self.bytes.as_ref(), at)).morton_key()
    }

    /// The index of the first cell whose key is not below `key`.
    fn lower_bound(&self, key: u64) -> u32 {
        let (mut lo, mut hi) = (0u32, self.cell_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.key_at(mid) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// The record of cell `id`, or `None` when the cell has no content. A binary search.
    pub fn find(&self, id: CellId) -> Option<CellRecord> {
        let key = id.morton_key();
        let at = self.lower_bound(key);
        (at < self.cell_count && self.key_at(at) == key).then(|| self.cell_unchecked(at))
    }

    /// The cells of `level`, as a range of manifest indices.
    pub fn level_range(&self, level: u8) -> std::ops::Range<u32> {
        let level = usize::from(level);
        if level >= 16 {
            return self.cell_count..self.cell_count;
        }
        self.level_starts[level]..self.level_starts[level + 1]
    }

    /// The cells under `ancestor` at `level` (every slab), as a range of manifest indices:
    /// Morton order keeps a cell's descendants together. Empty when `level` is above the
    /// ancestor's.
    pub fn descendants(&self, ancestor: CellId, level: u8) -> std::ops::Range<u32> {
        if level > ancestor.level() {
            return 0..0;
        }
        let shift = u32::from(ancestor.level() - level);
        let x = u64::from(ancestor.x()) << shift;
        let y = u64::from(ancestor.y()) << shift;
        let last = (1u64 << shift) - 1;
        let max = u64::from(CellId::MAX_COORD);
        if x > max || y > max {
            return 0..0;
        }
        let corner = |x: u64, y: u64, slab: u8| {
            CellId::new(level, x.min(max) as u32, y.min(max) as u32, slab).map(CellId::morton_key)
        };
        let (Some(first), Some(end)) = (
            corner(x, y, 0),
            corner(x + last, y + last, CellId::MAX_SLAB),
        ) else {
            return 0..0;
        };
        let start = self.lower_bound(first);
        let stop = match end.checked_add(1) {
            Some(next) => self.lower_bound(next),
            None => self.cell_count,
        };
        start..stop.max(start)
    }

    /// The payloads of `cell`, ordered by kind, then base content before layers, then asset.
    pub fn payloads(&self, cell: &CellRecord) -> impl ExactSizeIterator<Item = PayloadRecord> + '_ {
        let b = self.bytes.as_ref();
        // A record from another manifest could point outside this one.
        let first = u64::from(cell.payload_first);
        let fits = first + u64::from(cell.payload_count) <= u64::from(self.payload_count);
        let count = if fits && self.kind_count > 0 {
            usize::from(cell.payload_count)
        } else {
            0
        };
        (0..count).map(move |i| {
            let at = self.payloads_at + (first as usize + i) * PAYLOAD_LEN;
            let kind = usize::from(u16_at(b, at + P_KIND)).min(usize::from(self.kind_count) - 1);
            let layer = u16_at(b, at + P_LAYER);
            PayloadRecord {
                kind: u64_at(b, self.kinds_at + kind * KIND_LEN),
                layer: self.layer(layer).map(|l| l.id),
                asset: AssetId(u128_at(b, at + P_ASSET)),
                level: b[at + P_LEVEL],
                stored_bytes: u32_at(b, at + P_STORED_BYTES),
                raw_bytes: u32_at(b, at + P_RAW_BYTES),
            }
        })
    }

    /// The assets `cell`'s content depends on, ascending.
    pub fn dependencies(&self, cell: &CellRecord) -> impl ExactSizeIterator<Item = AssetId> + '_ {
        let b = self.bytes.as_ref();
        let first = u64::from(cell.dep_first);
        let count = if first + u64::from(cell.dep_count) <= u64::from(self.dep_count) {
            usize::from(cell.dep_count)
        } else {
            0
        };
        (0..count).map(move |i| AssetId(u128_at(b, self.deps_at + (first as usize + i) * DEP_LEN)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    /// A manifest with no layers, kinds or cells: the header alone.
    fn empty_manifest() -> Vec<u8> {
        let grid = GridDesc::default();
        let mut b = vec![0u8; HEADER_LEN];
        b[H_MAGIC..H_MAGIC + 4].copy_from_slice(&MANIFEST_MAGIC);
        b[H_VERSION..H_VERSION + 2].copy_from_slice(&MANIFEST_VERSION.to_le_bytes());
        b[H_HEADER_LEN..H_HEADER_LEN + 2].copy_from_slice(&(HEADER_LEN as u16).to_le_bytes());
        b[H_SCHEMA_HASH..H_SCHEMA_HASH + 8].copy_from_slice(&MANIFEST_SCHEMA_HASH.to_le_bytes());
        b[H_LEAF_SIZE..H_LEAF_SIZE + 8].copy_from_slice(&grid.leaf_size_m.to_le_bytes());
        b[H_HALF_EXTENT..H_HALF_EXTENT + 8]
            .copy_from_slice(&grid.world_half_extent_m.to_le_bytes());
        b[H_SLAB_HEIGHT..H_SLAB_HEIGHT + 8].copy_from_slice(&grid.slab_height_m.to_le_bytes());
        b[H_LEVELS] = grid.levels;
        b
    }

    fn why(bytes: &[u8]) -> String {
        match WorldManifest::open(bytes) {
            Err(WorldError::BadManifest(why)) => why,
            other => panic!("expected BadManifest, got {:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn an_empty_manifest_opens_and_has_nothing() {
        let bytes = empty_manifest();
        let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
        assert_eq!(*manifest.grid(), GridDesc::default());
        assert_eq!(manifest.cell_count(), 0);
        assert_eq!(manifest.layers().len(), 0);
        assert_eq!(manifest.kinds().len(), 0);
        assert_eq!(manifest.cells().len(), 0);
        assert!(manifest.cell(0).is_none());
        assert!(manifest.find(CellId::new(0, 1, 1, 0).unwrap()).is_none());
        assert_eq!(manifest.level_range(0), 0..0);
        assert_eq!(manifest.level_range(200), 0..0);
        assert_eq!(manifest.as_bytes(), bytes.as_slice());
        // Owned bytes work the same.
        assert!(WorldManifest::open(bytes).is_ok());
    }

    #[test]
    fn header_faults_are_refused_with_a_reason() {
        let good = empty_manifest();
        assert!(why(&[]).contains("shorter"));
        assert!(why(&good[..HEADER_LEN - 1]).contains("shorter"));
        let mut b = good.clone();
        b[0] = b'X';
        assert!(why(&b).contains("magic"));
        let mut b = good.clone();
        b[H_VERSION] = 2;
        assert!(why(&b).contains("version 2"));
        let mut b = good.clone();
        b[H_HEADER_LEN] = 65;
        assert!(why(&b).contains("header length"));
        let mut b = good.clone();
        b[H_SCHEMA_HASH] ^= 1;
        assert!(why(&b).contains("schema"));
        let mut b = good.clone();
        b[H_LEVELS + 2] = 1;
        assert!(why(&b).contains("padding"));
        let mut b = good.clone();
        b[H_LEVELS] = 0;
        assert!(why(&b).contains("grid"));
        let mut b = good.clone();
        b[H_LEAF_SIZE..H_LEAF_SIZE + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(why(&b).contains("grid"));
        // Counts the file is too short for, including ones that would overflow a u32 sum.
        for at in [H_CELL_COUNT, H_PAYLOAD_COUNT, H_DEP_COUNT] {
            let mut b = good.clone();
            b[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(why(&b).contains("tables need"), "count at {at}");
        }
        let mut b = good.clone();
        b[H_LAYER_COUNT..H_LAYER_COUNT + 2].copy_from_slice(&65u16.to_le_bytes());
        assert!(why(&b).contains("layers"));
        let mut b = good.clone();
        b.push(0);
        assert!(why(&b).contains("tables need"));
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut rng = Rng::stream(0x3A41_F357, StreamId(1));
        let good = empty_manifest();
        for case in 0..20_000 {
            let len = rng.range_u32(0..400) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            // Half the cases keep a valid start, so the checks behind the magic run.
            if case % 2 == 0 {
                let keep = (rng.range_u32(4..HEADER_LEN as u32 + 1) as usize).min(bytes.len());
                bytes[..keep].copy_from_slice(&good[..keep]);
            }
            if let Ok(manifest) = WorldManifest::open(bytes.as_slice()) {
                for cell in manifest.cells() {
                    let _ = manifest.payloads(&cell).count();
                    let _ = manifest.dependencies(&cell).count();
                    let _ = manifest.find(cell.id);
                }
            }
        }
    }

    #[test]
    fn payload_kind_hash_is_fnv1a_and_const() {
        const ENTITIES: u64 = payload_kind_hash("entities");
        assert_eq!(payload_kind_hash(""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(payload_kind_hash("a"), 0xAF63_DC4C_8601_EC8C);
        assert_eq!(ENTITIES, payload_kind_hash("entities"));
        assert_ne!(ENTITIES, payload_kind_hash("terrain"));
    }

    #[test]
    fn layer_kinds_round_trip_through_their_byte() {
        for kind in [
            DataLayerKind::Base,
            DataLayerKind::TimeOfDay,
            DataLayerKind::Mission,
            DataLayerKind::Seasonal,
            DataLayerKind::DestructionState,
            DataLayerKind::Custom,
        ] {
            assert_eq!(layer_kind_from_u8(layer_kind_to_u8(kind)), Some(kind));
        }
        assert_eq!(layer_kind_from_u8(6), None);
    }
}
