//! Persistent foliage as data: the instances of one cell, their payload, and the resource
//! that holds the instances of active cells (TERR-02). What scatters them is the cook
//! (TERR-08); what draws them is geometry's instancing (TERR-18).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use euc_ecs::Resource;
use euc_math::{QuantizedQuat, Quat, QuatBits, Vec3};
use euc_world::{CellId, StagedSlice};

use crate::foliage_removal::{FoliageKey, FoliageRemoved};
use crate::{FoliageInstanceId, TerrainError};

/// One tree, bush or rock: 20 bytes in the payload.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FoliageInstance {
    /// Index of the instance's `FoliageType` in the world's table.
    pub type_index: u16,
    /// Position as an offset from the cell's centre on the ground plane, at height 0, in
    /// metres ([`crate::RoadCellData::origin`] is the same point).
    pub offset: [f32; 3],
    /// Rotation, as a 32-bit smallest-three quaternion ([`FoliageInstance::rotation`]).
    pub rotation_bits: u32,
    /// Uniform scale, log-encoded ([`FoliageInstance::scale`]).
    pub scale_code: u8,
    /// Free for the type's use.
    pub flags: u8,
}

impl FoliageInstance {
    /// An instance of `type_index` at `offset` with `rotation` and `scale`, quantised.
    pub fn new(type_index: u16, offset: [f32; 3], rotation: Quat, scale: f32) -> FoliageInstance {
        FoliageInstance {
            type_index,
            offset,
            rotation_bits: QuantizedQuat::encode(rotation, QuatBits::W32).bits as u32,
            scale_code: encode_scale(scale),
            flags: 0,
        }
    }

    pub fn rotation(&self) -> Quat {
        QuantizedQuat {
            bits: u64::from(self.rotation_bits),
            width: QuatBits::W32,
        }
        .decode()
    }

    /// The scale: `2^((code - 128) / 32)`, from 1/16 to just under 16 in steps of 2.2%.
    pub fn scale(&self) -> f32 {
        SCALE_TABLE[usize::from(self.scale_code)]
    }

    /// The offset as a vector.
    pub fn position(&self) -> Vec3 {
        Vec3::new(self.offset[0], self.offset[1], self.offset[2])
    }
}

/// The scale code nearest `scale`, which is clamped to the codes' range. NaN encodes as 1.
pub fn encode_scale(scale: f32) -> u8 {
    if scale.is_nan() {
        return 128;
    }
    // The codes are in ascending order of scale: the first code at or above, or the one below
    // it if that is nearer in ratio.
    let above = SCALE_TABLE.partition_point(|s| *s < scale).min(255);
    if above == 0 {
        return 0;
    }
    let (low, high) = (SCALE_TABLE[above - 1], SCALE_TABLE[above]);
    if scale * scale < low * high {
        (above - 1) as u8
    } else {
        above as u8
    }
}

/// `2^((code - 128) / 32)` for every code, built from exact square roots so every machine
/// gets the same table.
static SCALE_TABLE: [f32; 256] = scale_table();

const fn scale_table() -> [f32; 256] {
    // 2^(k / 32) for k in 0..32, to f32 precision.
    const ROOTS: [f32; 32] = [
        1.0,
        1.021_897_1,
        1.044_273_8,
        1.067_140_4,
        1.090_507_7,
        1.114_386_8,
        1.138_788_6,
        1.163_724_9,
        1.189_207_1,
        1.215_247_4,
        1.241_857_8,
        1.269_051,
        1.296_839_6,
        1.325_236_7,
        1.354_255_6,
        1.383_91,
        std::f32::consts::SQRT_2,
        1.445_180_7,
        1.476_826_1,
        1.509_164_3,
        1.542_210_8,
        1.575_980_8,
        1.610_490_3,
        1.645_755_4,
        1.681_792_9,
        1.718_619_3,
        1.756_252_2,
        1.794_709_1,
        1.834_008_1,
        1.874_167_6,
        1.915_206_6,
        1.957_144_1,
    ];
    let mut table = [0.0; 256];
    let mut code = 0;
    while code < 256 {
        // Whole powers of two from 1/16 (code 0) to 8 (code 224), times the root.
        let octave = code / 32;
        let power = [0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0][octave];
        table[code] = power * ROOTS[code % 32];
        code += 1;
    }
    table
}

/// The persistent foliage of one leaf cell. An instance's index in `instances` is its
/// stable id in the cell ([`FoliageInstanceId`]).
#[derive(Clone, PartialEq, Debug)]
pub struct FoliageCellData {
    pub cell: CellId,
    /// Sorted by type, so each type's instances are one run.
    pub instances: Vec<FoliageInstance>,
}

/// The first four bytes of a cooked foliage payload.
pub const FOLIAGE_MAGIC: [u8; 4] = *b"MTFL";
/// The foliage payload version this build writes and reads.
pub const FOLIAGE_VERSION: u16 = 1;

const HEADER_LEN: usize = 20;
const INSTANCE_LEN: usize = 20;

impl FoliageCellData {
    /// The payload, little-endian: magic `"MTFL"`, version `u16`, reserved `u16` (zero),
    /// cell `u64`, instance count `u32`, then each instance as `type u16`, `offset
    /// [f32; 3]`, `rotation u32`, `scale u8`, `flags u8`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.instances.len() * INSTANCE_LEN);
        out.extend_from_slice(&FOLIAGE_MAGIC);
        out.extend_from_slice(&FOLIAGE_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.cell.to_bits().to_le_bytes());
        out.extend_from_slice(&(self.instances.len() as u32).to_le_bytes());
        for instance in &self.instances {
            out.extend_from_slice(&instance.type_index.to_le_bytes());
            for v in instance.offset {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&instance.rotation_bits.to_le_bytes());
            out.extend_from_slice(&[instance.scale_code, instance.flags]);
        }
        out
    }

    /// Reads a payload. Any bytes that are not exactly one valid payload are an error; it
    /// never panics. Instances must be finite and in ascending type order.
    pub fn decode(bytes: &[u8]) -> Result<FoliageCellData, TerrainError> {
        let bad = TerrainError::PayloadDecode;
        let header: &[u8; HEADER_LEN] = bytes
            .get(..HEADER_LEN)
            .and_then(|h| h.try_into().ok())
            .ok_or(bad("shorter than the header"))?;
        if header[..4] != FOLIAGE_MAGIC {
            return Err(bad("not foliage instances"));
        }
        if u16::from_le_bytes([header[4], header[5]]) != FOLIAGE_VERSION {
            return Err(bad("unknown version"));
        }
        if header[6] != 0 || header[7] != 0 {
            return Err(bad("reserved bytes are not zero"));
        }
        let mut word = [0u8; 8];
        word.copy_from_slice(&header[8..16]);
        let cell = CellId::from_bits(u64::from_le_bytes(word));
        if cell.level() != 0 || cell.slab() != 0 {
            return Err(bad("cell is not a level-0, slab-0 cell"));
        }
        let count = u32::from_le_bytes([header[16], header[17], header[18], header[19]]) as usize;
        let (records, rest) = bytes[HEADER_LEN..].as_chunks::<INSTANCE_LEN>();
        if !rest.is_empty() || records.len() != count {
            return Err(bad("wrong length for the instance count"));
        }
        let mut instances = Vec::with_capacity(count);
        let mut last_type = 0;
        for record in records {
            let type_index = u16::from_le_bytes([record[0], record[1]]);
            if type_index < last_type {
                return Err(bad("instances are not sorted by type"));
            }
            last_type = type_index;
            let float = |at: usize| {
                f32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
            };
            let offset = [float(2), float(6), float(10)];
            if offset.iter().any(|v| !v.is_finite()) {
                return Err(bad("an offset is not finite"));
            }
            instances.push(FoliageInstance {
                type_index,
                offset,
                rotation_bits: u32::from_le_bytes([record[14], record[15], record[16], record[17]]),
                scale_code: record[18],
                flags: record[19],
            });
        }
        Ok(FoliageCellData { cell, instances })
    }
}

/// World-level resource: the persistent foliage of the active cells.
#[derive(Clone, Debug, Default)]
pub struct FoliageInstances {
    /// Each resident cell's instances: in the cell's arena for a list a cell streamed in
    /// (TERR-29), on the heap otherwise.
    cells: BTreeMap<CellId, StagedSlice<FoliageInstance>>,
    /// Each resident cell's generation ([`FoliageInstances::generation`]).
    generations: BTreeMap<CellId, u64>,
    /// The generation each resident cell's list was put in at: a removal leaves it alone.
    lists: BTreeMap<CellId, u64>,
    /// The removed instances of resident cells, by index (TERR-10). A cell with none has no
    /// entry.
    removed: BTreeMap<CellId, BTreeSet<u32>>,
    total: usize,
    removed_total: usize,
}

/// What a staged list has on the heap: nothing for one in its cell's arena.
pub(crate) fn list_heap_bytes(list: &StagedSlice<FoliageInstance>) -> u64 {
    if list.in_arena() {
        0
    } else {
        std::mem::size_of_val::<[FoliageInstance]>(list) as u64
    }
}

/// The next generation: one counter for the process, so no two lists ever share one.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

impl Resource for FoliageInstances {}

impl FoliageInstances {
    /// Makes a cell's instances resident and returns the list they replaced, if any. The new
    /// list starts with nothing removed: its removals are applied again by key
    /// ([`crate::apply_foliage_removals`]), since its indices may not be the old list's.
    pub fn insert(&mut self, data: FoliageCellData) -> Option<FoliageCellData> {
        let cell = data.cell;
        self.insert_staged(cell, data.instances.into())
            .map(|instances| FoliageCellData {
                cell,
                instances: instances.into_vec(),
            })
    }

    /// [`Self::insert`] for a list already staged ([`euc_world::CellStaging::stage`]), kept
    /// where it is: the `"foliage"` payload kind hands over a list in its cell's arena
    /// (TERR-29). Returns the list it replaced.
    pub fn insert_staged(
        &mut self,
        cell: CellId,
        instances: StagedSlice<FoliageInstance>,
    ) -> Option<StagedSlice<FoliageInstance>> {
        self.clear_removed(cell);
        self.total += instances.len();
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        self.generations.insert(cell, generation);
        self.lists.insert(cell, generation);
        let replaced = self.cells.insert(cell, instances);
        if let Some(old) = &replaced {
            self.total -= old.len();
        }
        replaced
    }

    /// Takes a cell's instances out.
    pub fn remove(&mut self, cell: CellId) -> Option<FoliageCellData> {
        let removed = self.cells.remove(&cell)?;
        self.generations.remove(&cell);
        self.lists.remove(&cell);
        self.clear_removed(cell);
        self.total -= removed.len();
        Some(FoliageCellData {
            cell,
            instances: removed.into_vec(),
        })
    }

    /// Whether a resident cell's instances are in its arena (TERR-29). False for a cell that
    /// is not resident.
    pub fn in_cell_arena(&self, cell: CellId) -> bool {
        self.cells.get(&cell).is_some_and(StagedSlice::in_arena)
    }

    fn clear_removed(&mut self, cell: CellId) {
        if let Some(set) = self.removed.remove(&cell) {
            self.removed_total -= set.len();
        }
    }

    /// A resident cell's instances, in id order, removed ones included (ids are indices).
    /// Empty for a cell that is not resident. [`Self::live`] leaves the removed ones out.
    pub fn cell(&self, cell: CellId) -> &[FoliageInstance] {
        self.cells.get(&cell).map_or(&[], |instances| instances)
    }

    pub fn instance(&self, id: FoliageInstanceId) -> Option<&FoliageInstance> {
        self.cell(id.cell).get(id.index as usize)
    }

    /// Whether the instance `id` was removed (TERR-10). False for an id that is not resident.
    pub fn is_removed(&self, id: FoliageInstanceId) -> bool {
        self.removed
            .get(&id.cell)
            .is_some_and(|set| set.contains(&id.index))
    }

    /// A resident cell's instances that are not removed, with their indices, in id order.
    pub fn live(&self, cell: CellId) -> impl Iterator<Item = (u32, &FoliageInstance)> + '_ {
        let removed = self.removed.get(&cell);
        self.cell(cell)
            .iter()
            .enumerate()
            .map(|(index, instance)| (index as u32, instance))
            .filter(move |(index, _)| !removed.is_some_and(|set| set.contains(index)))
    }

    /// The indices of `cell`'s instances that `key` names, removed or not, ascending.
    pub fn find(&self, cell: CellId, key: FoliageKey) -> impl Iterator<Item = u32> + '_ {
        self.cell(cell)
            .iter()
            .enumerate()
            .filter(move |(_, instance)| key.matches(instance))
            .map(|(index, _)| index as u32)
    }

    /// Removes the instances of `cell` that `key` names, keeping their ids, and returns how
    /// many were not removed before. A removal is a new generation, so a mirror draws the
    /// cell again without them. This changes only the resident list: [`crate::remove_foliage`]
    /// also records the removal so it outlives the cell.
    pub fn mark_removed(&mut self, cell: CellId, key: FoliageKey) -> u32 {
        self.mark_all_removed(cell, &[key]).len() as u32
    }

    /// [`Self::mark_removed`] for many keys, ascending, in one pass over the list. Returns the
    /// indices that were not removed before, ascending.
    pub(crate) fn mark_all_removed(&mut self, cell: CellId, keys: &[FoliageKey]) -> Vec<u32> {
        let removed = self.removed.get(&cell);
        let newly: Vec<u32> = (0..)
            .zip(self.cell(cell))
            .filter(|(index, instance)| {
                keys.binary_search(&FoliageKey::of(instance)).is_ok()
                    && !removed.is_some_and(|set| set.contains(index))
            })
            .map(|(index, _)| index)
            .collect();
        if !newly.is_empty() {
            self.removed.entry(cell).or_default().extend(&newly);
            self.removed_total += newly.len();
            self.generations
                .insert(cell, NEXT_GENERATION.fetch_add(1, Ordering::Relaxed));
        }
        newly
    }

    /// The generation the cell's list was put in at. Two lists never have the same.
    #[cfg(feature = "physics")]
    pub(crate) fn list(&self, cell: CellId) -> Option<u64> {
        self.lists.get(&cell).copied()
    }

    /// What a resident cell's list has on the heap: nothing for one in its cell's arena.
    pub(crate) fn heap_bytes(&self, cell: CellId) -> u64 {
        self.cells.get(&cell).map_or(0, list_heap_bytes)
    }

    /// The event that removes the resident instance `id`: its cell and key. `None` for an id
    /// that is not resident.
    pub fn removal(&self, id: FoliageInstanceId) -> Option<FoliageRemoved> {
        let instance = self.instance(id)?;
        FoliageRemoved::new(id.cell, FoliageKey::of(instance))
    }

    /// Removed instances over all resident cells.
    pub fn removed_len(&self) -> usize {
        self.removed_total
    }

    /// A number that changes whenever `cell`'s list is put in or an instance of it is removed,
    /// and that no other list anywhere in the process has had: a mirror of the instances, such
    /// as the foliage render feature (TERR-18), compares it to see a list that changed. `None`
    /// for a cell that is not resident.
    pub fn generation(&self, cell: CellId) -> Option<u64> {
        self.generations.get(&cell).copied()
    }

    /// The cells with resident instances, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// Instances over all resident cells, removed ones included ([`Self::removed_len`]).
    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> CellId {
        CellId::new(0, 70, 71, 0).unwrap()
    }

    fn data() -> FoliageCellData {
        FoliageCellData {
            cell: cell(),
            instances: vec![
                FoliageInstance::new(0, [1.0, 20.5, -3.0], Quat::IDENTITY, 1.0),
                FoliageInstance::new(
                    0,
                    [60.0, 22.0, 60.0],
                    Quat::from_axis_angle(Vec3::Y, 1.2),
                    0.7,
                ),
                FoliageInstance {
                    flags: 3,
                    ..FoliageInstance::new(5, [-64.0, 0.0, 12.25], Quat::IDENTITY, 2.5)
                },
            ],
        }
    }

    #[test]
    fn scales_are_log_encoded_to_within_two_percent() {
        assert_eq!(encode_scale(1.0), 128);
        assert_eq!(SCALE_TABLE[128], 1.0);
        assert_eq!(SCALE_TABLE[0], 0.0625);
        assert_eq!(SCALE_TABLE[160], 2.0);
        assert!((SCALE_TABLE[144] - 2f32.sqrt()).abs() < 1e-6);
        assert!(SCALE_TABLE.windows(2).all(|pair| pair[0] < pair[1]));
        for scale in [0.0625f32, 0.1, 0.33, 0.7, 1.0, 1.01, 2.5, 7.9, 15.0] {
            let back = SCALE_TABLE[usize::from(encode_scale(scale))];
            assert!(
                (back / scale - 1.0).abs() < 0.012,
                "{scale} came back as {back}"
            );
        }
        // Out of range and zero clamp to an end; NaN is a scale of 1.
        assert_eq!(encode_scale(0.0), 0);
        assert_eq!(encode_scale(-3.0), 0);
        assert_eq!(encode_scale(1e9), 255);
        assert_eq!(encode_scale(f32::NAN), 128);
    }

    #[test]
    fn an_instance_keeps_its_rotation_and_scale_through_quantising() {
        let rotation = Quat::from_axis_angle(Vec3::new(0.2, 0.9, 0.1), 2.0);
        let instance = FoliageInstance::new(3, [1.0, 2.0, 3.0], rotation, 1.37);
        let back = instance.rotation();
        let dot =
            back.x * rotation.x + back.y * rotation.y + back.z * rotation.z + back.w * rotation.w;
        assert!(dot.abs() > 0.999_99, "{back:?}");
        assert!((instance.scale() / 1.37 - 1.0).abs() < 0.012);
        assert_eq!(instance.position(), Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn foliage_round_trips_through_its_payload() {
        let data = data();
        let bytes = data.encode();
        assert_eq!(bytes.len(), 20 + 3 * 20);
        assert_eq!(&bytes[..4], b"MTFL");
        assert_eq!(FoliageCellData::decode(&bytes), Ok(data));
        let empty = FoliageCellData {
            cell: cell(),
            instances: vec![],
        };
        assert_eq!(FoliageCellData::decode(&empty.encode()), Ok(empty));
    }

    #[test]
    fn decode_refuses_damaged_foliage() {
        let good = data().encode();
        let damaged = |at: usize, value: u8| {
            let mut b = good.clone();
            b[at] = value;
            FoliageCellData::decode(&b)
        };
        for (at, value) in [
            (0, b'X'),  // magic
            (4, 2),     // version
            (7, 1),     // reserved
            (15, 0x10), // cell level
            (16, 4),    // one instance too many
            (16, 2),    // one too few
            (25, 0xFF), // an offset becomes NaN
            (20, 9),    // the first type is above the next: unsorted
        ] {
            assert!(
                matches!(damaged(at, value), Err(TerrainError::PayloadDecode(_))),
                "byte {at}"
            );
        }
        for cut in [0, 5, 19, 21, good.len() - 1] {
            assert!(FoliageCellData::decode(&good[..cut]).is_err(), "cut {cut}");
        }
        let mut longer = good.clone();
        longer.push(0);
        assert!(FoliageCellData::decode(&longer).is_err());
    }

    #[test]
    fn the_resource_holds_cells_and_finds_instances_by_id() {
        let mut instances = FoliageInstances::default();
        assert!(instances.is_empty());
        assert_eq!(instances.insert(data()), None);
        assert_eq!(instances.len(), 3);
        let id = FoliageInstanceId {
            cell: cell(),
            index: 2,
        };
        assert_eq!(instances.instance(id).unwrap().type_index, 5);
        assert_eq!(
            instances.instance(FoliageInstanceId { index: 3, ..id }),
            None
        );
        let other = CellId::new(0, 1, 1, 0).unwrap();
        assert!(instances.cell(other).is_empty());
        // Replacing a cell's list keeps the count right.
        let mut fewer = data();
        fewer.instances.truncate(1);
        assert_eq!(instances.insert(fewer).unwrap().instances.len(), 3);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances.cells().collect::<Vec<_>>(), vec![cell()]);
        assert_eq!(instances.remove(cell()).unwrap().instances.len(), 1);
        assert_eq!(instances.remove(cell()), None);
        assert!(instances.is_empty());
    }

    #[test]
    fn removed_instances_keep_their_ids_and_leave_the_live_list() {
        let mut instances = FoliageInstances::default();
        instances.insert(data());
        let first = instances.generation(cell()).unwrap();
        let id = FoliageInstanceId {
            cell: cell(),
            index: 1,
        };
        let event = instances.removal(id).unwrap();
        assert_eq!(event.cell(), cell());
        assert_eq!(instances.find(cell(), event.key).collect::<Vec<_>>(), [1]);
        assert_eq!(instances.mark_removed(cell(), event.key), 1);
        assert!(instances.is_removed(id));
        assert_eq!(instances.removed_len(), 1);
        // Ids stay: the third instance is still index 2, and the live list skips index 1.
        assert_eq!(
            instances
                .instance(FoliageInstanceId { index: 2, ..id })
                .unwrap()
                .type_index,
            5
        );
        let live: Vec<u32> = instances.live(cell()).map(|(i, _)| i).collect();
        assert_eq!(live, [0, 2]);
        // A removal is a new generation; removing it again changes nothing.
        let second = instances.generation(cell()).unwrap();
        assert_ne!(first, second);
        assert_eq!(instances.mark_removed(cell(), event.key), 0);
        assert_eq!(instances.generation(cell()), Some(second));
        // A key no instance has removes nothing.
        let other = FoliageKey {
            type_index: 9,
            ..event.key
        };
        assert_eq!(instances.mark_removed(cell(), other), 0);
        // A new list starts whole; so does a cell that left and came back.
        instances.insert(data());
        assert!(!instances.is_removed(id));
        assert_eq!(instances.removed_len(), 0);
        instances.mark_removed(cell(), event.key);
        instances.remove(cell());
        assert_eq!(instances.removed_len(), 0);
        assert!(!instances.is_removed(id));
    }

    #[test]
    fn a_cell_gets_a_new_generation_each_time_its_list_is_put_in() {
        let mut instances = FoliageInstances::default();
        assert_eq!(instances.generation(cell()), None);
        instances.insert(data());
        let first = instances.generation(cell()).unwrap();
        // The same list again is a new generation; a clone keeps the one it had.
        let copy = instances.clone();
        instances.insert(data());
        let second = instances.generation(cell()).unwrap();
        assert_ne!(first, second);
        assert_eq!(copy.generation(cell()), Some(first));
        // Another resource never hands out a generation this one has had.
        let mut other = FoliageInstances::default();
        other.insert(data());
        assert!(![first, second].contains(&other.generation(cell()).unwrap()));
        instances.remove(cell());
        assert_eq!(instances.generation(cell()), None);
    }
}
