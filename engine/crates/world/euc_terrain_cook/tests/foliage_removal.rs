//! TERR-10's removal gates: a felled tree stays felled when its cell unloads and loads again,
//! through a save of world partition's cell deltas, and after a re-cook renumbers the cell's
//! list; removals are deterministic, idempotent, and leave nothing in a cell nobody touched.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::Quat;
use euc_terrain::{
    foliage_removals_guid, foliage_table, register_payload_kinds, remove_foliage, FoliageCellData,
    FoliageInstance, FoliageInstanceId, FoliageInstances, FoliageKey, FoliageRemoval,
    FoliageRemovals, FoliageRemoved, FoliageTier, FoliageType, ScatterRule, Terrain, FOLIAGE_KIND,
};
use euc_terrain_cook::{FoliageScatter, SourceSet, SourceTile};
use euc_world::{
    payload_kind_hash, Activation, CellDelta, CellDeltas, CellId, CellState, CellStreamer,
    GridDesc, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const FOLIAGE: u64 = payload_kind_hash(FOLIAGE_KIND);

fn cell(dx: u32, dy: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dy, 0).unwrap()
}

fn tree(type_index: u16, x: f32, z: f32) -> FoliageInstance {
    FoliageInstance::new(type_index, [x, 40.0, z], Quat::IDENTITY, 1.0)
}

/// Two trees, a bush and a rock, sorted by type as the cook writes them.
fn list(c: CellId) -> FoliageCellData {
    FoliageCellData {
        cell: c,
        instances: vec![
            tree(0, 10.0, -20.0),
            tree(0, -31.5, 12.25),
            tree(1, 3.0, 3.0),
            tree(2, 50.0, 60.0),
        ],
    }
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    /// A world whose cells have `lists`, with persistence on.
    fn new(lists: &[FoliageCellData]) -> Rig {
        let mut builder = ManifestBuilder::new(GridDesc::default());
        let mut io = ScriptedIo::new(3);
        for data in lists {
            let bytes = data.encode();
            let id =
                AssetId((u128::from(FOLIAGE) << 65) | (u128::from(data.cell.to_bits()) << 1) | 1);
            builder.add_payload(
                data.cell,
                PayloadRecord {
                    kind: FOLIAGE,
                    layer: None,
                    asset: id,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(id, 0, bytes);
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(PartitionRole::Server);
        register_payload_kinds(&mut activation, GridDesc::default()).unwrap();
        activation.enable_persistence().unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
        }
    }

    fn want(&mut self, c: CellId, wanted: bool) {
        self.streamer.set_wanted(c, wanted, None);
        self.run(12);
        let state = if wanted {
            CellState::Active
        } else {
            CellState::Unloaded
        };
        assert_eq!(self.streamer.state(c), state);
    }

    fn instances(&self) -> &FoliageInstances {
        self.world.resource::<FoliageInstances>().expect("foliage")
    }

    fn live(&self, c: CellId) -> Vec<u32> {
        self.instances().live(c).map(|(i, _)| i).collect()
    }

    fn event(&self, c: CellId, index: u32) -> FoliageRemoved {
        self.instances()
            .removal(FoliageInstanceId { cell: c, index })
            .expect("resident")
    }

    fn remove(&mut self, event: FoliageRemoved) -> FoliageRemoval {
        remove_foliage(&mut self.world, &mut self.activation, event).expect("recorded")
    }
}

#[test]
fn a_felled_tree_stays_felled_when_its_cell_reloads() {
    let a = cell(0, 0);
    let mut rig = Rig::new(&[list(a)]);
    rig.want(a, true);
    let event = rig.event(a, 1);
    let generation = rig.instances().generation(a);
    assert_eq!(rig.remove(event), FoliageRemoval::Removed(1));
    assert_eq!(rig.live(a), [0, 2, 3]);
    assert_ne!(rig.instances().generation(a), generation);
    // The event went out for whatever replicates or reacts to it.
    rig.world.run_schedule();
    assert_eq!(rig.world.read_events::<FoliageRemoved>(), [event]);

    // The cell goes: its delta keeps the removals entity whole, and the entity goes with it.
    rig.want(a, false);
    assert!(rig.world.guid_entity(foliage_removals_guid(a)).is_none());
    let stored = rig.activation.stored_deltas().get(a).expect("a delta");
    assert_eq!(stored.added.len(), 1);
    assert!(stored.added.contains_key(&foliage_removals_guid(a)));

    // It comes back with the tree still felled, at the same id.
    rig.want(a, true);
    assert_eq!(rig.live(a), [0, 2, 3]);
    assert!(rig
        .instances()
        .is_removed(FoliageInstanceId { cell: a, index: 1 }));
    let entity = rig.world.guid_entity(foliage_removals_guid(a)).unwrap();
    let removals = rig.world.get::<FoliageRemovals>(entity).unwrap();
    assert_eq!(removals.keys, [event.key]);
    // Removing it again changes nothing.
    assert_eq!(rig.remove(event), FoliageRemoval::AlreadyRemoved);
}

#[test]
fn removals_survive_a_save_through_cell_deltas() {
    let (a, b) = (cell(0, 0), cell(1, 0));
    let mut rig = Rig::new(&[list(a), list(b)]);
    rig.want(a, true);
    rig.want(b, true);
    let (fell_a, fell_b) = (rig.event(a, 0), rig.event(b, 3));
    rig.remove(fell_a);
    rig.remove(fell_b);
    // A save while both cells are live: each delta written as bytes and read back.
    let saved = rig.activation.capture_deltas(&rig.world);
    assert_eq!(saved.len(), 2);
    let mut loaded = CellDeltas::new();
    for (c, delta) in saved.iter() {
        let bytes = delta.encode().unwrap();
        loaded.set(c, CellDelta::decode(&bytes).unwrap());
    }
    assert_eq!(loaded, saved);

    // A new session of the same world loads the save, then the cells.
    let mut next = Rig::new(&[list(a), list(b)]);
    next.activation.load_deltas(loaded).unwrap();
    next.want(a, true);
    next.want(b, true);
    assert_eq!(next.live(a), [1, 2, 3]);
    assert_eq!(next.live(b), [0, 1, 2]);
}

#[test]
fn a_recook_that_renumbers_the_list_removes_the_same_tree() {
    let a = cell(0, 0);
    let mut rig = Rig::new(&[list(a)]);
    rig.want(a, true);
    let bush = rig.event(a, 2);
    rig.remove(bush);
    rig.want(a, false);
    let saved = rig.activation.capture_deltas(&rig.world);

    // A re-cook places a new tree first and moves the rock: every later index shifts.
    let mut recooked = list(a);
    recooked.instances.insert(0, tree(0, -60.0, -60.0));
    recooked.instances[4] = tree(2, 51.0, 60.0);
    let mut next = Rig::new(&[recooked]);
    next.activation.load_deltas(saved).unwrap();
    next.want(a, true);
    // The bush, now index 3, is still felled; nothing else is.
    assert_eq!(next.live(a), [0, 1, 2, 4]);
    assert_eq!(next.instances().cell(a)[3].type_index, 1);
    assert_eq!(next.instances().removed_len(), 1);
}

/// Cell `c` of flat ground, cooked from a table written as `written` lists its types: each a name,
/// an id and the density of its rule.
fn cooked(c: CellId, written: &[(&str, u16, f32)]) -> FoliageCellData {
    let sources = SourceSet::new(
        GridDesc::default(),
        vec![SourceTile::from_fn(c, 129, |_, _| 10.0)],
    )
    .unwrap();
    let mut ground = Terrain::new(GridDesc::default());
    for tile in sources.cook_all().unwrap() {
        ground.insert_tile(tile).unwrap();
    }
    let types = written
        .iter()
        .map(|&(name, id, _)| FoliageType::new(id, name, FoliageTier::Persistent, 2.0))
        .collect();
    // A rule belongs to its type by name: its seed and density go with it, whatever the number.
    let rules = written
        .iter()
        .map(|&(name, id, density)| ScatterRule::new(id, density, name.len() as u64))
        .collect();
    FoliageScatter::new(GridDesc::default(), foliage_table(types).unwrap(), rules, 7)
        .unwrap()
        .cook_cell(&ground, c)
        .unwrap()
}

#[test]
fn a_type_added_before_a_felled_trees_type_leaves_it_felled() {
    const PINE: u16 = 1;
    let a = cell(0, 0);
    let mut rig = Rig::new(&[cooked(a, &[("oak", 0, 0.01), ("pine", PINE, 0.02)])]);
    rig.want(a, true);
    let pines: Vec<u32> = (0u32..)
        .zip(rig.instances().cell(a))
        .filter(|(_, i)| i.type_index == PINE)
        .map(|(index, _)| index)
        .collect();
    let felled: Vec<FoliageKey> = pines.iter().map(|&i| rig.event(a, i).key).collect();
    for &i in &pines {
        let event = rig.event(a, i);
        assert_eq!(rig.remove(event), FoliageRemoval::Removed(1));
    }
    let saved = rig.activation.capture_deltas(&rig.world);

    // The next release has birches, written before the others. Its list, and which of its
    // instances the save removes.
    let next = |written: &[(&str, u16, f32)]| {
        let mut rig = Rig::new(&[cooked(a, written)]);
        rig.activation.load_deltas(saved.clone()).unwrap();
        rig.want(a, true);
        let list = rig.instances().cell(a).to_vec();
        let removed: Vec<bool> = (0..list.len() as u32)
            .map(|index| {
                rig.instances()
                    .is_removed(FoliageInstanceId { cell: a, index })
            })
            .collect();
        (list, removed)
    };
    let (list, removed) = next(&[("birch", 2, 0.01), ("oak", 0, 0.01), ("pine", PINE, 0.02)]);
    assert!(list.iter().any(|i| i.type_index == 2), "birches grow");
    let was_felled: Vec<bool> = list
        .iter()
        .map(|i| felled.contains(&FoliageKey::of(i)))
        .collect();
    assert!(was_felled.iter().filter(|&&f| f).count() >= 10);
    assert_eq!(removed, was_felled);

    // Control: ids given by the written order, as a list's places would. The pines are type 2 now,
    // and every one of them stands.
    let (list, removed) = next(&[("birch", 0, 0.01), ("oak", 1, 0.01), ("pine", 2, 0.02)]);
    assert!(list.iter().filter(|i| i.type_index == 2).count() >= 10);
    assert!(!list
        .iter()
        .zip(&removed)
        .any(|(i, &removed)| i.type_index == 2 && removed));
}

#[test]
fn removals_are_deterministic_and_idempotent() {
    let a = cell(0, 0);
    let run = |order: &[u32]| {
        let mut rig = Rig::new(&[list(a)]);
        rig.want(a, true);
        let events: Vec<FoliageRemoved> = order.iter().map(|&i| rig.event(a, i)).collect();
        for event in &events {
            rig.remove(*event);
        }
        // Twice over: the second time nothing changes.
        for event in &events {
            assert_eq!(rig.remove(*event), FoliageRemoval::AlreadyRemoved);
        }
        let delta = rig.activation.capture_deltas(&rig.world);
        let bytes = delta.get(a).unwrap().encode().unwrap();
        (rig.live(a), bytes)
    };
    let (live, bytes) = run(&[0, 3, 2]);
    assert_eq!(live, [1]);
    assert_eq!(run(&[2, 0, 3]), (live, bytes));
}

#[test]
fn an_untouched_cell_leaves_no_delta() {
    let a = cell(0, 0);
    let mut rig = Rig::new(&[list(a)]);
    rig.want(a, true);
    assert!(rig.activation.capture_deltas(&rig.world).is_empty());
    rig.want(a, false);
    assert!(rig.activation.stored_deltas().is_empty());
}

#[test]
fn removal_of_what_is_not_there_changes_nothing() {
    let (a, b) = (cell(0, 0), cell(1, 0));
    let mut rig = Rig::new(&[list(a), list(b)]);
    rig.want(a, true);
    let mut event = rig.event(a, 0);
    // A key no instance has, and a cell that is not resident.
    event.key = FoliageKey {
        type_index: 7,
        ..event.key
    };
    assert_eq!(rig.remove(event), FoliageRemoval::NotFound);
    let elsewhere = FoliageRemoved::new(b, rig.event(a, 0).key).unwrap();
    assert_eq!(rig.remove(elsewhere), FoliageRemoval::NotFound);
    assert_eq!(rig.instances().removed_len(), 0);
    assert!(rig.world.guid_entity(foliage_removals_guid(a)).is_none());

    // Foliage a partition did not activate: the cell cannot record the removal, so nothing
    // changes.
    let mut world = World::new(WorldDesc::default());
    let mut instances = FoliageInstances::default();
    instances.insert(list(b));
    world.insert_resource(instances);
    let mut activation = Activation::new(PartitionRole::Server);
    let event = FoliageRemoved::new(b, FoliageKey::of(&list(b).instances[0])).unwrap();
    assert!(remove_foliage(&mut world, &mut activation, event).is_err());
    assert_eq!(
        world.resource::<FoliageInstances>().unwrap().removed_len(),
        0
    );
    assert!(world.guid_entity(foliage_removals_guid(b)).is_none());
}
