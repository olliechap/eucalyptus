//! A streamed world's cell deltas in saves (GAME-45): the [`CellStore`] over world partition.
//!
//! World partition keeps what the player changed in each cell as a `euc_world::CellDelta`
//! (WPART-13). A save writes each one into [`SaveGame::cells`](crate::SaveGame) and a load hands
//! them back before the cells stream in. A game that streams its world turns on this crate's
//! `world` feature, makes the store over the partition its stream plugin holds, and sets it on
//! [`Saves::cells`](crate::Saves):
//!
//! ```ignore
//! let partition = Arc::new(Mutex::new(partition));
//! saves.cells = Some(Arc::new(PartitionCells::new(Arc::clone(&partition))?));
//! ```
//!
//! A load needs a partition with no live cells, because a delta is applied as its cell
//! activates: load into a fresh world and partition, then stream. A load into live cells is
//! refused with [`SaveError::Cells`] and changes nothing.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, TryLockError};

use euc_ecs::{EntityGuid, World};
use euc_world::{CellDeltas, CellId, SharedDelta, WorldError, WorldPartition};

use crate::save::{CellDelta, CellStore, ReadCells, SaveError, SavedCells};

/// Every cell's delta as of now, for a save: the stored ones and every live cell read in full.
/// The global list is `tombstones` (the world's) and the ones no cell has taken yet, less every
/// guid a cell's delta lists as removed; `owned` is the guids of the entities live cells own.
/// Refused while the partition's persistence is off: the cells would then hold nothing, and their
/// persistent entities would be saved nowhere. [`read_partition_cells`] with the rest done here.
pub fn save_partition_cells<B: AsRef<[u8]>>(
    partition: &WorldPartition<B>,
    world: &World,
    tombstones: &BTreeSet<EntityGuid>,
) -> Result<SavedCells, SaveError> {
    let ReadCells { owned, rest } = read_partition_cells(partition, world, tombstones)?;
    let (cells, tombstones) = rest()?;
    Ok(SavedCells {
        cells,
        tombstones,
        owned,
    })
}

/// [`save_partition_cells`] in two parts (GAME-83). Now: a pointer for each stored delta, the
/// values of the live entities ([`WorldPartition::read_deltas`]) and a copy of `tombstones`. The
/// rest compares the live cells, encodes each delta that no save has encoded before, and sorts out
/// the global tombstones. It holds nothing of the world or the partition.
pub fn read_partition_cells<B: AsRef<[u8]>>(
    partition: &WorldPartition<B>,
    world: &World,
    tombstones: &BTreeSet<EntityGuid>,
) -> Result<ReadCells, SaveError> {
    if !partition.activation().persistence_enabled() {
        return Err(SaveError::Cells(
            "the world partition keeps no deltas: turn persistence on before cells are live".into(),
        ));
    }
    let deltas = partition.read_deltas(world);
    let owned = partition
        .activation()
        .owned_entities()
        .filter_map(|(_, entity)| world.get::<EntityGuid>(entity).copied())
        .collect();
    let tombstones: Vec<EntityGuid> = tombstones.iter().copied().collect();
    let rest = move || {
        let deltas = deltas.finish();
        let mut claimed = BTreeSet::new();
        let mut cells = Vec::with_capacity(deltas.len());
        for (cell, delta) in deltas.iter_shared() {
            claimed.extend(delta.removed.iter().copied());
            let data = delta
                .encoded()
                .map_err(|e| SaveError::Cells(format!("cell {:#x}: {e}", cell.to_bits())))?;
            cells.push(CellDelta {
                cell: cell.to_bits(),
                data: data.to_vec(),
            });
        }
        // `CellDeltas::iter_shared` ascends by `CellId`, whose order is its bits'.
        debug_assert!(cells.windows(2).all(|w| w[0].cell < w[1].cell));
        let global: BTreeSet<EntityGuid> = tombstones
            .iter()
            .chain(deltas.unplaced.iter())
            .copied()
            .filter(|guid| !claimed.contains(guid) && !guid.is_runtime())
            .collect();
        Ok((cells, global.into_iter().collect()))
    };
    Ok(ReadCells {
        owned,
        rest: Box::new(rest),
    })
}

/// Hands a save's cells and global tombstones to the partition
/// ([`WorldPartition::load_deltas`]): each cell's delta for when it next activates, and the
/// tombstones as the ones no cell has taken yet, which the cell that authors each takes into its
/// own delta. Turns persistence on. A delta that does not decode, or a cell listed twice, is
/// [`SaveError::Corrupt`]; a delta from a newer build is [`SaveError::TooNew`]; live cells are
/// [`SaveError::Cells`]. Nothing changes on a refusal.
pub fn load_partition_cells<B: AsRef<[u8]>>(
    partition: &mut WorldPartition<B>,
    cells: &[CellDelta],
    tombstones: &[EntityGuid],
) -> Result<(), SaveError> {
    let mut deltas = CellDeltas::new();
    let mut seen = BTreeSet::new();
    for saved in cells {
        if !seen.insert(saved.cell) {
            return Err(SaveError::Corrupt(format!(
                "cell {:#x} is in the save twice",
                saved.cell
            )));
        }
        let delta = SharedDelta::decode(&saved.data).map_err(|e| match e {
            WorldError::DeltaTooNew { found, supported } => SaveError::TooNew {
                cell: saved.cell,
                found,
                supported,
            },
            e => SaveError::Corrupt(format!("cell {:#x}: {e}", saved.cell)),
        })?;
        deltas.set_shared(CellId::from_bits(saved.cell), delta);
    }
    deltas.unplaced = tombstones.iter().copied().collect();
    partition
        .load_deltas(deltas)
        .map_err(|e| SaveError::Cells(e.to_string()))
}

/// The [`CellStore`] over a [`WorldPartition`] held beside the world, as the stream plugin
/// holds it.
///
/// The saves system runs with the world held, and the stream plugin takes the partition before
/// the world, so the store never waits for the partition: when another holder has it, the save
/// or load fails with [`SaveError::Cells`] and can be asked for again.
pub struct PartitionCells<B = Vec<u8>> {
    partition: Arc<Mutex<WorldPartition<B>>>,
}

impl<B: AsRef<[u8]>> PartitionCells<B> {
    /// The store over `partition`. Turns the partition's persistence on, which is refused while
    /// cells are live: make the store before the first update.
    pub fn new(partition: Arc<Mutex<WorldPartition<B>>>) -> Result<Self, SaveError> {
        lock(&partition)?
            .enable_persistence()
            .map_err(|e| SaveError::Cells(e.to_string()))?;
        Ok(Self { partition })
    }

    /// The partition the store reads and loads.
    pub fn partition(&self) -> &Arc<Mutex<WorldPartition<B>>> {
        &self.partition
    }
}

fn lock<B>(
    partition: &Mutex<WorldPartition<B>>,
) -> Result<std::sync::MutexGuard<'_, WorldPartition<B>>, SaveError> {
    partition.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => {
            SaveError::Cells("the world partition is busy: ask again next tick".into())
        }
        TryLockError::Poisoned(_) => {
            SaveError::Cells("the world partition lock is poisoned".into())
        }
    })
}

impl<B: AsRef<[u8]> + Send + 'static> CellStore for PartitionCells<B> {
    fn save_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<SavedCells, SaveError> {
        let partition = lock(&self.partition)?;
        save_partition_cells(&partition, world, tombstones)
    }

    fn read_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<ReadCells, SaveError> {
        let partition = lock(&self.partition)?;
        read_partition_cells(&partition, world, tombstones)
    }

    fn load_cells(
        &self,
        _world: &mut World,
        cells: &[CellDelta],
        tombstones: &[EntityGuid],
    ) -> Result<(), SaveError> {
        let mut partition = lock(&self.partition)?;
        load_partition_cells(&mut partition, cells, tombstones)
    }
}
