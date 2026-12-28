//! Foliage removal (TERR-10): a felled tree or a cleared bush, as a deterministic event, and
//! kept through world partition's cell deltas so it stays removed when its cell loads again
//! and through a save.
//!
//! **Keys, not indices.** An instance's id is its index in the cell's cooked list (TERR-02),
//! and a re-cook after an edit within reach renumbers the list (TERR-08). A removal names its
//! instance by a [`FoliageKey`] instead: the type and the bits of the offset's x and z. The
//! cook's lattice places a tree at the same x and z whatever else changes (its height follows
//! the ground), so the key finds the same tree in a renumbered list. A key that matches nothing
//! is kept and does nothing; two instances with one key (hand placements on one spot) go
//! together.
//!
//! **The event.** [`FoliageRemoved`] is plain data: an 18-byte little-endian encoding
//! ([`FoliageRemoved::encode`]) and a reflected value (`euc_terrain::FoliageRemoved`), so a game
//! or the networking layer can carry it either way. Applying the same events in any order gives
//! the same lists and the same delta bytes. [`remove_foliage`] sends it as an ECS event after a
//! removal, for whatever replicates or reacts to it.
//!
//! **Persistence.** A cell's removals are a [`FoliageRemovals`] component on an entity whose
//! guid is derived from the cell ([`foliage_removals_guid`]). The first removal in a live cell
//! spawns that entity and gives it to the cell with [`Activation::adopt_entity`], so world
//! partition (WPART-13) saves it whole in the cell's [`euc_world::CellDelta`] when the cell
//! unloads or a save captures it, and spawns it again from the delta when the cell loads,
//! before the payload kinds activate. The `"foliage"` kind then applies its keys to the list it
//! makes resident ([`apply_foliage_removals`]). A cell nobody removed anything from has no
//! entity and leaves no delta. With persistence off the entity leaves with its cell, as a
//! destroyed prop does.

use euc_ecs::{Component, EntityGuid, Event, World};
use euc_reflect::Reflect;
use euc_world::{Activation, CellId};

use crate::foliage::{FoliageInstance, FoliageInstances};
use crate::TerrainError;

/// Which instance of a cell's list a removal names: its type and the bits of its offset's x
/// and z, which a re-cook keeps however it numbers the list. The type is its
/// [`FoliageType::id`](crate::FoliageType::id), which its author wrote and which is its place in the
/// world's table for good: were it to change, the key would match nothing and the tree would stand
/// again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(path = "euc_terrain::FoliageKey")]
pub struct FoliageKey {
    pub type_index: u16,
    /// `f32::to_bits` of the offset's x.
    pub x_bits: u32,
    /// `f32::to_bits` of the offset's z.
    pub z_bits: u32,
}

impl FoliageKey {
    /// The key of `instance`.
    pub fn of(instance: &FoliageInstance) -> FoliageKey {
        FoliageKey {
            type_index: instance.type_index,
            x_bits: instance.offset[0].to_bits(),
            z_bits: instance.offset[2].to_bits(),
        }
    }

    /// Whether this key names `instance`.
    pub fn matches(&self, instance: &FoliageInstance) -> bool {
        *self == FoliageKey::of(instance)
    }
}

/// One foliage instance removed: a felled tree, a cleared bush. Plain, deterministic data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(path = "euc_terrain::FoliageRemoved")]
pub struct FoliageRemoved {
    /// The leaf cell (level 0, slab 0) whose list holds the instance.
    pub cell_x: u32,
    pub cell_y: u32,
    pub key: FoliageKey,
}

impl Event for FoliageRemoved {}

impl FoliageRemoved {
    /// Bytes of [`Self::encode`].
    pub const ENCODED_LEN: usize = 18;

    /// The removal of `key` in `cell`; `None` unless `cell` is a leaf cell of slab 0, the only
    /// cells with foliage.
    pub fn new(cell: CellId, key: FoliageKey) -> Option<FoliageRemoved> {
        (cell.level() == 0 && cell.slab() == 0).then_some(FoliageRemoved {
            cell_x: cell.x(),
            cell_y: cell.y(),
            key,
        })
    }

    /// The leaf cell. Coordinates past the grid's range are clamped to it; [`Self::decode`]
    /// refuses them.
    pub fn cell(&self) -> CellId {
        let x = self.cell_x.min(CellId::MAX_COORD);
        let y = self.cell_y.min(CellId::MAX_COORD);
        CellId::new(0, x, y, 0).expect("a leaf cell in range")
    }

    /// Little-endian: cell x `u32`, cell y `u32`, type `u16`, x bits `u32`, z bits `u32`.
    pub fn encode(&self) -> [u8; Self::ENCODED_LEN] {
        let mut out = [0u8; Self::ENCODED_LEN];
        out[0..4].copy_from_slice(&self.cell_x.to_le_bytes());
        out[4..8].copy_from_slice(&self.cell_y.to_le_bytes());
        out[8..10].copy_from_slice(&self.key.type_index.to_le_bytes());
        out[10..14].copy_from_slice(&self.key.x_bits.to_le_bytes());
        out[14..18].copy_from_slice(&self.key.z_bits.to_le_bytes());
        out
    }

    /// Reads [`Self::encode`]'s bytes. A wrong length, a cell outside the grid's range or a
    /// position that is not finite is an error; it never panics.
    pub fn decode(bytes: &[u8]) -> Result<FoliageRemoved, TerrainError> {
        let bad = TerrainError::PayloadDecode;
        let bytes: &[u8; Self::ENCODED_LEN] = bytes
            .try_into()
            .map_err(|_| bad("a foliage removal is 18 bytes"))?;
        let word = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let event = FoliageRemoved {
            cell_x: word(0),
            cell_y: word(4),
            key: FoliageKey {
                type_index: u16::from_le_bytes([bytes[8], bytes[9]]),
                x_bits: word(10),
                z_bits: word(14),
            },
        };
        if event.cell_x > CellId::MAX_COORD || event.cell_y > CellId::MAX_COORD {
            return Err(bad("the cell is outside the grid"));
        }
        if !f32::from_bits(event.key.x_bits).is_finite()
            || !f32::from_bits(event.key.z_bits).is_finite()
        {
            return Err(bad("the position is not finite"));
        }
        Ok(event)
    }
}

/// The removals of one leaf cell, as a component of the entity the cell adopts so that world
/// partition's cell delta keeps them. Keys ascend with no repeats.
#[derive(Clone, Debug, Default, PartialEq, Reflect)]
#[reflect(path = "euc_terrain::FoliageRemovals")]
pub struct FoliageRemovals {
    pub cell_x: u32,
    pub cell_y: u32,
    pub keys: Vec<FoliageKey>,
}

impl Component for FoliageRemovals {}

/// The namespace [`foliage_removals_guid`] derives from. It never changes: saves hold guids
/// derived from it.
const REMOVALS_NAMESPACE: EntityGuid = EntityGuid(0x0066_6f6c_6961_6765); // "foliage"

/// The guid of `cell`'s removals entity: [`EntityGuid::derive`] of a fixed namespace and the
/// cell's bits, the same on every machine and in every save.
pub fn foliage_removals_guid(cell: CellId) -> EntityGuid {
    EntityGuid::derive(REMOVALS_NAMESPACE, EntityGuid(cell.to_bits()))
}

/// Registers [`FoliageRemovals`] for reflection, so a cell delta can spawn it by its path. The
/// `"foliage"` payload kind does it as a payload loads; a game that loads cell deltas before
/// any foliage arrives calls it at start-up. Calling it again does nothing.
pub fn register_foliage_removals(world: &mut World) {
    world.register_reflect::<FoliageRemovals>();
}

/// What [`remove_foliage`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoliageRemoval {
    /// This many instances were removed and recorded.
    Removed(u32),
    /// Every instance the key names was removed already; nothing changed.
    AlreadyRemoved,
    /// The cell is not resident, or no instance of its list has the key; nothing changed.
    NotFound,
}

/// Removes the instances `event` names from the world's [`FoliageInstances`] and records the
/// removal in its cell's removals entity, which the cell adopts through `activation` so its
/// delta keeps it. Then sends `event` as an ECS event.
///
/// Recording comes first: if the cell refuses the entity (it is not active in `activation`),
/// nothing changes and the error says why.
///
/// With the `physics` feature, a removed instance's collider is out of the world's `PhysicsWorld`
/// when this returns (TERR-44).
pub fn remove_foliage(
    world: &mut World,
    activation: &mut Activation,
    event: FoliageRemoved,
) -> Result<FoliageRemoval, TerrainError> {
    let cell = event.cell();
    let Some(instances) = world.resource::<FoliageInstances>() else {
        return Ok(FoliageRemoval::NotFound);
    };
    let found: Vec<u32> = instances.find(cell, event.key).collect();
    if found.is_empty() {
        return Ok(FoliageRemoval::NotFound);
    }
    if found
        .iter()
        .all(|&index| instances.is_removed(crate::FoliageInstanceId { cell, index }))
    {
        return Ok(FoliageRemoval::AlreadyRemoved);
    }
    register_foliage_removals(world);
    let guid = foliage_removals_guid(cell);
    match world.guid_entity(guid) {
        Some(entity) => {
            let mut removals = world
                .get::<FoliageRemovals>(entity)
                .cloned()
                .unwrap_or_else(|| FoliageRemovals {
                    cell_x: cell.x(),
                    cell_y: cell.y(),
                    keys: Vec::new(),
                });
            if let Err(at) = removals.keys.binary_search(&event.key) {
                removals.keys.insert(at, event.key);
            }
            world
                .insert(entity, removals)
                .map_err(|_| TerrainError::BadFoliage("the removals entity cannot be written"))?;
        }
        None => {
            let entity = world.spawn();
            let written = world.assign_guid(entity, guid).is_ok()
                && world
                    .insert(
                        entity,
                        FoliageRemovals {
                            cell_x: cell.x(),
                            cell_y: cell.y(),
                            keys: vec![event.key],
                        },
                    )
                    .is_ok()
                && activation.adopt_entity(world, cell, entity).is_ok();
            if !written {
                let _ = world.despawn(entity);
                return Err(TerrainError::BadFoliage(
                    "the cell is not active, so its removals cannot be recorded",
                ));
            }
        }
    }
    let newly = mark_removed(world, cell, &[event.key]);
    world.send_event(event);
    Ok(FoliageRemoval::Removed(newly))
}

/// Applies the removals recorded for `cell` (its removals entity's keys) to the resident list,
/// and returns how many instances that removed. The `"foliage"` kind calls it as the cell
/// activates; a tool that puts a new list in calls it again. The instances' colliders go too, unless
/// the list is not the one they were made from. Keys that match nothing are left
/// recorded.
pub fn apply_foliage_removals(world: &mut World, cell: CellId) -> u32 {
    let Some(entity) = world.guid_entity(foliage_removals_guid(cell)) else {
        return 0;
    };
    let Some(removals) = world.get::<FoliageRemovals>(entity) else {
        return 0;
    };
    if (removals.cell_x, removals.cell_y) != (cell.x(), cell.y()) {
        return 0;
    }
    let mut keys = removals.keys.clone();
    // They ascend already, unless the save they came from was changed by something else.
    keys.sort_unstable();
    mark_removed(world, cell, &keys)
}

/// Marks what the ascending `keys` name as removed, takes its colliders out of physics in the
/// same tick (TERR-44), and returns how many instances that was.
fn mark_removed(world: &mut World, cell: CellId, keys: &[FoliageKey]) -> u32 {
    let Some(instances) = world.resource_mut::<FoliageInstances>() else {
        return 0;
    };
    let newly = instances.mark_all_removed(cell, keys);
    #[cfg(feature = "physics")]
    crate::foliage_collider::take_out(world, cell, &newly);
    newly.len() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::Quat;
    use euc_reflect::FromReflect;

    fn cell() -> CellId {
        CellId::new(0, 70, 71, 0).unwrap()
    }

    fn event() -> FoliageRemoved {
        let tree = FoliageInstance::new(3, [12.5, 40.0, -7.25], Quat::IDENTITY, 1.0);
        FoliageRemoved::new(cell(), FoliageKey::of(&tree)).unwrap()
    }

    #[test]
    fn keys_are_the_type_and_ground_position_bits() {
        let tree = FoliageInstance::new(3, [12.5, 40.0, -7.25], Quat::IDENTITY, 1.0);
        let key = FoliageKey::of(&tree);
        assert_eq!(key.type_index, 3);
        assert_eq!(key.x_bits, 12.5f32.to_bits());
        assert_eq!(key.z_bits, (-7.25f32).to_bits());
        assert!(key.matches(&tree));
        // The height, rotation, scale and flags are not in the key: a re-cook on raised
        // ground keeps it.
        let raised = FoliageInstance {
            flags: 1,
            ..FoliageInstance::new(3, [12.5, 41.5, -7.25], Quat::IDENTITY, 1.3)
        };
        assert!(key.matches(&raised));
        assert!(!key.matches(&FoliageInstance::new(
            4,
            [12.5, 40.0, -7.25],
            Quat::IDENTITY,
            1.0
        )));
        assert!(!key.matches(&FoliageInstance::new(
            3,
            [12.5, 40.0, -7.0],
            Quat::IDENTITY,
            1.0
        )));
        // Only leaf cells of slab 0 have foliage.
        assert!(FoliageRemoved::new(CellId::new(1, 3, 3, 0).unwrap(), key).is_none());
        assert!(FoliageRemoved::new(CellId::new(0, 3, 3, 1).unwrap(), key).is_none());
    }

    #[test]
    fn the_event_round_trips_in_eighteen_bytes_and_refuses_damage() {
        let e = event();
        let bytes = e.encode();
        assert_eq!(bytes.len(), FoliageRemoved::ENCODED_LEN);
        assert_eq!(&bytes[..4], &70u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &71u32.to_le_bytes());
        assert_eq!(&bytes[8..10], &3u16.to_le_bytes());
        assert_eq!(FoliageRemoved::decode(&bytes), Ok(e));
        assert_eq!(e.cell(), cell());
        for cut in [0, 1, 17] {
            assert!(FoliageRemoved::decode(&bytes[..cut]).is_err());
        }
        let mut longer = bytes.to_vec();
        longer.push(0);
        assert!(FoliageRemoved::decode(&longer).is_err());
        let mut far = bytes;
        far[3] = 0xff;
        assert!(FoliageRemoved::decode(&far).is_err());
        let mut nan = bytes;
        nan[10..14].copy_from_slice(&f32::NAN.to_bits().to_le_bytes());
        assert!(FoliageRemoved::decode(&nan).is_err());
    }

    #[test]
    fn the_event_reflects_and_round_trips() {
        let e = event();
        assert_eq!(
            FoliageRemoved::type_info().path,
            "euc_terrain::FoliageRemoved"
        );
        assert_eq!(FoliageKey::type_info().path, "euc_terrain::FoliageKey");
        assert_eq!(
            FoliageRemovals::type_info().path,
            "euc_terrain::FoliageRemovals"
        );
        let value = e.to_value();
        assert_eq!(FoliageRemoved::from_value(&value).unwrap(), e);
        // The value's binary form is the same bytes on every machine.
        let bytes = euc_reflect::to_binary(&value);
        assert_eq!(euc_reflect::from_binary(&bytes).unwrap(), value);
        let removals = FoliageRemovals {
            cell_x: 70,
            cell_y: 71,
            keys: vec![e.key],
        };
        assert_eq!(
            FoliageRemovals::from_value(&removals.to_value()).unwrap(),
            removals
        );
    }

    #[test]
    fn a_cells_guid_is_derived_and_fixed() {
        let a = foliage_removals_guid(cell());
        assert_eq!(a, foliage_removals_guid(cell()));
        assert_ne!(a, foliage_removals_guid(CellId::new(0, 71, 70, 0).unwrap()));
        assert!(!a.is_runtime() && a.0 != 0);
        // Held as a constant: saves keep these guids, so the derivation never changes.
        assert_eq!(a.0, 0x687f9ed2c8b047db);
        assert_eq!(
            a,
            EntityGuid::derive(
                EntityGuid(0x0066_6f6c_6961_6765),
                EntityGuid(cell().to_bits())
            )
        );
    }
}
