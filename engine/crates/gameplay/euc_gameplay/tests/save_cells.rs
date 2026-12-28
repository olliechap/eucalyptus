//! GAME-45: a streamed world's cell deltas in save files. Needs the `world` feature.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::save_world::{load_partition_cells, save_partition_cells, PartitionCells};
use euc_gameplay::*;
use euc_math::{DVec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, PartitionRole, PayloadRecord, PlannerConfig,
    ScriptedIo, SourcePriority, StreamConfig, StreamingSource, WorldManifest, WorldPartition,
    ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
    height_m: f32,
}

impl Component for Prop {}

const PROPS: u32 = 6;
const SLOT: &str = "slot";
/// An authored entity outside every cell: a level's.
const LEVEL_GUID: u64 = 0x77;

fn here() -> WorldPos {
    WorldPos(DVec3::new(10.0, 0.0, 10.0))
}

fn there() -> WorldPos {
    WorldPos(DVec3::new(2_000.0, 0.0, 10.0))
}

fn cell_at(pos: WorldPos) -> CellId {
    CellId::from_world(pos, 0, &GridDesc::default())
}

/// Cell A, around `here`, and cell B, around `there`.
fn cells() -> [CellId; 2] {
    [cell_at(here()), cell_at(there())]
}

fn guid(c: CellId, index: u32) -> u64 {
    (u64::from(c.y()) << 44) | (u64::from(c.x()) << 28) | u64::from(index + 1)
}

fn authored(index: u32) -> Prop {
    Prop {
        serial: index as i32,
        height_m: index as f32 * 0.5,
    }
}

fn props(c: CellId) -> Vec<u8> {
    let path = Prop::type_info().path;
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..PROPS {
        builder.add_value(guid(c, i), path, &authored(i).to_value());
    }
    builder.finish().unwrap()
}

fn manifest() -> (WorldManifest, ScriptedIo) {
    let kind = payload_kind_hash(ENTITIES_KIND);
    let mut builder = ManifestBuilder::new(GridDesc::default());
    let mut io = ScriptedIo::new(3);
    for c in cells() {
        let bytes = props(c);
        let asset = AssetId((u128::from(c.to_bits()) << 1) | 1);
        builder.add_payload(
            c,
            PayloadRecord {
                kind,
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        io.insert(asset, 0, bytes);
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "test".into(),
        timestamp_unix_secs: 0,
        playtime_secs: 0.0,
        kind: SaveKind::Manual,
    }
}

/// A streamed game: a world, the partition beside it and its IO, the saves with the cell store
/// registered, and a player who is a streaming source.
struct Game {
    world: World,
    partition: Arc<Mutex<WorldPartition>>,
    io: ScriptedIo,
    player: Entity,
    tick: u64,
}

impl Game {
    /// A fresh game with nothing streamed, the player at `at`.
    fn new(at: WorldPos) -> Self {
        let mut game = Self::bare();
        game.player = game.world.spawn();
        game.world
            .insert(game.player, WorldTransform::at(at))
            .unwrap();
        game.world
            .insert(
                game.player,
                StreamingSource::new(at, SourcePriority::Player),
            )
            .unwrap();
        persist(&mut game.world, game.player).unwrap();
        game
    }

    /// A fresh world and partition with no player, as a load starts.
    fn bare() -> Self {
        let (manifest, mut io) = manifest();
        io.set_latency(1, 2);
        let mut load_radius_m = [-1.0f32; 16];
        load_radius_m[0] = 150.0;
        let planner = PlannerConfig {
            load_radius_m,
            ..PlannerConfig::default()
        };
        let stream = StreamConfig {
            activate_slice_entities: 4,
            ..StreamConfig::default()
        };
        let partition = Arc::new(Mutex::new(WorldPartition::new(
            manifest,
            PartitionRole::Client,
            planner,
            stream,
        )));
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Prop>();
        let mut saves = Saves::new(MemorySaveStorage::new());
        saves.cells = Some(Arc::new(
            PartitionCells::new(Arc::clone(&partition)).unwrap(),
        ));
        world.insert_resource(saves);
        // A level's authored entity, outside every cell.
        let level = world.spawn();
        world.assign_guid(level, EntityGuid(LEVEL_GUID)).unwrap();
        world.insert(level, Persistent).unwrap();
        world
            .insert(level, WorldTransform::at(wp(0.0, 0.0, 0.0)))
            .unwrap();
        Self {
            world,
            partition,
            io,
            // Set by whoever makes the player.
            player: level,
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        let mut partition = self.partition.lock().unwrap();
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            partition.update(self.tick, &mut self.world, &mut self.io);
        }
    }

    fn state(&self, c: CellId) -> CellState {
        self.partition.lock().unwrap().cell_state(c)
    }

    fn walk_to(&mut self, at: WorldPos) {
        self.world
            .get_mut::<StreamingSource>(self.player)
            .unwrap()
            .position = at;
        *self.world.get_mut::<WorldTransform>(self.player).unwrap() = WorldTransform::at(at);
        self.run(60);
    }

    fn entity(&self, guid: u64) -> Option<Entity> {
        self.world.guid_entity(EntityGuid(guid))
    }

    fn prop(&self, guid: u64) -> Prop {
        *self.world.get::<Prop>(self.entity(guid).unwrap()).unwrap()
    }

    fn set_serial(&mut self, guid: u64, serial: i32) {
        let e = self.entity(guid).unwrap();
        self.world.get_mut::<Prop>(e).unwrap().serial = serial;
    }

    /// Destroys an entity for good, as gameplay does: made persistent, then `destroy`.
    fn destroy(&mut self, guid: u64) {
        let e = self.entity(guid).unwrap();
        self.world.insert(e, Persistent).unwrap();
        assert!(destroy(&mut self.world, e).unwrap(), "a tombstone");
    }

    fn save(&self) -> Result<(), SaveError> {
        Saves::save_now(&self.world, SLOT, SaveKind::Manual)
    }

    fn bytes(&self) -> Vec<u8> {
        self.world
            .resource::<Saves>()
            .unwrap()
            .storage
            .read(SLOT)
            .unwrap()
    }

    fn put(&self, bytes: &[u8]) {
        self.world
            .resource::<Saves>()
            .unwrap()
            .storage
            .write(SLOT, bytes)
            .unwrap();
    }

    fn saved(&self) -> SaveGame {
        SaveCodec::default().decode(&self.bytes()).unwrap()
    }

    /// A fresh world and partition that load `bytes`, with the player back as a streaming
    /// source where the save put them.
    fn load(bytes: &[u8]) -> Self {
        let mut game = Self::bare();
        game.put(bytes);
        Saves::load_now(&mut game.world, SLOT).unwrap();
        let saved = game.saved();
        let player = saved
            .global
            .pawns
            .iter()
            .find(|p| p.guid.is_runtime())
            .unwrap();
        game.player = game.world.guid_entity(player.guid).unwrap();
        let at = game
            .world
            .get::<WorldTransform>(game.player)
            .unwrap()
            .position;
        game.world
            .insert(
                game.player,
                StreamingSource::new(at, SourcePriority::Player),
            )
            .unwrap();
        game
    }
}

/// Plays the same session: edits in A, walks to B (A unloads), edits in B.
fn play() -> Game {
    let [a, b] = cells();
    let mut game = Game::new(here());
    game.run(60);
    assert_eq!(game.state(a), CellState::Active);
    assert_eq!(game.state(b), CellState::Unloaded);
    game.set_serial(guid(a, 1), 100);
    game.destroy(guid(a, 2));
    let level = game.entity(LEVEL_GUID).unwrap();
    assert!(destroy(&mut game.world, level).unwrap());
    game.walk_to(there());
    assert_eq!(game.state(a), CellState::Unloaded);
    assert_eq!(game.state(b), CellState::Active);
    game.set_serial(guid(b, 3), 300);
    game.destroy(guid(b, 4));
    game
}

#[test]
fn a_streamed_save_keeps_changes_in_live_and_unloaded_cells() {
    let [a, b] = cells();
    let game = play();
    game.save().unwrap();
    let saved = game.saved();
    let cells: Vec<u64> = saved.cells.iter().map(|c| c.cell).collect();
    let mut expected = vec![a.to_bits(), b.to_bits()];
    expected.sort_unstable();
    assert_eq!(cells, expected, "one delta per changed cell, ascending");

    // Loaded into a fresh world beside a fresh partition, where the player was: B streams in
    // with its changes, then A as the player walks back.
    let mut back = Game::load(&game.bytes());
    back.run(60);
    assert_eq!(back.state(b), CellState::Active);
    assert_eq!(back.prop(guid(b, 3)).serial, 300);
    assert!(back.entity(guid(b, 4)).is_none());
    assert_eq!(back.prop(guid(b, 5)), authored(5));
    assert!(back.entity(LEVEL_GUID).is_none(), "the level's tombstone");
    back.walk_to(here());
    assert_eq!(back.state(a), CellState::Active);
    assert_eq!(back.prop(guid(a, 1)).serial, 100);
    assert!(back.entity(guid(a, 2)).is_none());
    assert_eq!(back.prop(guid(a, 0)), authored(0));
}

#[test]
fn a_tombstone_a_cell_holds_leaves_the_global_list() {
    let [a, b] = cells();
    let game = play();
    let tombstones = game.world.resource::<Tombstones>().unwrap();
    assert_eq!(tombstones.len(), 3, "the world's list has all three");
    game.save().unwrap();
    let saved = game.saved();
    assert_eq!(
        saved.global.tombstones,
        vec![EntityGuid(LEVEL_GUID)],
        "only the one no cell holds stays global"
    );
    let removed = |c: CellId| {
        let at = saved.cells.iter().find(|d| d.cell == c.to_bits()).unwrap();
        euc_world::CellDelta::decode(&at.data).unwrap().removed
    };
    assert_eq!(removed(a), BTreeSet::from([EntityGuid(guid(a, 2))]));
    assert_eq!(removed(b), BTreeSet::from([EntityGuid(guid(b, 4))]));
}

#[test]
fn a_persistent_entity_a_cell_owns_is_saved_in_its_cell_not_as_a_pawn() {
    let [_, b] = cells();
    let mut game = play();
    // Two of B's props become persistent in play; one of them is then driven out of the cell.
    for i in [0, 1] {
        let e = game.entity(guid(b, i)).unwrap();
        game.world.insert(e, Persistent).unwrap();
        game.world.insert(e, WorldTransform::at(there())).unwrap();
    }
    let car = game.entity(guid(b, 1)).unwrap();
    let left = game
        .partition
        .lock()
        .unwrap()
        .release_entity(&game.world, car);
    assert_eq!(left, Some(b));
    game.save().unwrap();
    let pawns: Vec<EntityGuid> = game.saved().global.pawns.iter().map(|p| p.guid).collect();
    assert!(
        !pawns.contains(&EntityGuid(guid(b, 0))),
        "the cell holds it"
    );
    assert!(
        pawns.contains(&EntityGuid(guid(b, 1))),
        "released: no cell holds it"
    );
    assert!(pawns.contains(&game.world.get::<EntityGuid>(game.player).copied().unwrap()));

    // Loaded, the cell's prop comes back whole from its cell, not bare from the pawns.
    let mut back = Game::load(&game.bytes());
    back.run(60);
    assert_eq!(back.prop(guid(b, 0)), authored(0));
    let car = back.entity(guid(b, 1)).unwrap();
    assert!(
        back.world.get::<Prop>(car).is_none(),
        "a pawn comes back bare"
    );
}

/// A schema 3 file: the save of the same play before GAME-45, its tombstones all global.
fn schema_3_file() -> Vec<u8> {
    let [a, b] = cells();
    let game = SaveGame {
        header: header(),
        global: GlobalSave {
            pawns: Vec::new(),
            minter: None,
            tombstones: vec![EntityGuid(guid(a, 1)), EntityGuid(guid(b, 4))],
        },
        subsystems: Vec::new(),
        cells: Vec::new(),
    };
    let mut payload = serde_json::to_value(&game).unwrap();
    payload["global"]["tombstones"] = serde_json::json!([guid(a, 1), guid(b, 4)]);
    SaveCodec::new(3, Vec::new())
        .encode_payload(3, &serde_json::to_vec(&payload).unwrap())
        .unwrap()
}

#[test]
fn a_schema_3_save_with_tombstones_stays_gone_cell_by_cell() {
    let [a, b] = cells();
    let file = schema_3_file();
    let decoded = SaveCodec::default().decode(&file).unwrap();
    assert!(decoded.cells.is_empty());
    assert_eq!(decoded.global.tombstones.len(), 2);

    let mut game = Game::bare();
    game.put(&file);
    Saves::load_now(&mut game.world, SLOT).unwrap();
    game.player = game.world.spawn();
    game.world
        .insert(
            game.player,
            StreamingSource::new(here(), SourcePriority::Player),
        )
        .unwrap();
    game.world
        .insert(game.player, WorldTransform::at(here()))
        .unwrap();
    game.run(60);
    assert_eq!(game.state(a), CellState::Active);
    assert!(game.entity(guid(a, 1)).is_none(), "A takes its own");
    assert_eq!(game.prop(guid(a, 2)), authored(2));

    // Saved between the two: A's tombstone is in A's delta, B's is still global.
    game.save().unwrap();
    let saved = game.saved();
    assert_eq!(saved.global.tombstones, vec![EntityGuid(guid(b, 4))]);
    assert_eq!(saved.cells.len(), 1);
    assert_eq!(saved.cells[0].cell, a.to_bits());

    game.walk_to(there());
    assert_eq!(game.state(b), CellState::Active);
    assert!(game.entity(guid(b, 4)).is_none(), "B takes its own");
    game.save().unwrap();
    let saved = game.saved();
    assert!(saved.global.tombstones.is_empty());
    assert_eq!(saved.cells.len(), 2);
}

#[test]
fn a_save_with_cells_is_refused_by_a_schema_3_build() {
    let game = play();
    game.save().unwrap();
    let old = SaveCodec::new(3, vec![MIGRATE_SAVE_IDS_TO_GUIDS, MIGRATE_ADD_TOMBSTONES]);
    assert_eq!(
        old.decode(&game.bytes()),
        Err(SaveError::NewerSchema {
            found: SAVE_SCHEMA,
            supported: 3
        })
    );
    // And a schema 3 payload with no tombstones list is damaged, not silently empty.
    let mut payload = serde_json::to_value(
        capture_save(&World::new(WorldDesc::default()), &[], header()).unwrap(),
    )
    .unwrap();
    payload["global"]
        .as_object_mut()
        .unwrap()
        .remove("tombstones");
    let bytes = SaveCodec::new(3, Vec::new())
        .encode_payload(3, &serde_json::to_vec(&payload).unwrap())
        .unwrap();
    assert!(matches!(
        SaveCodec::default().decode(&bytes),
        Err(SaveError::Migration { from: 3, .. })
    ));
}

#[test]
fn loading_into_live_cells_is_refused_and_leaves_the_world_alone() {
    let mut game = play();
    game.save().unwrap();
    let bytes = game.bytes();
    game.set_serial(guid(cells()[1], 0), 7);
    let alive = game.world.alive_count();
    let deltas = game.partition.lock().unwrap().capture_deltas(&game.world);
    let tombstones = game.world.resource::<Tombstones>().unwrap().clone();
    game.put(&bytes);
    let refused = Saves::load_now(&mut game.world, SLOT);
    assert!(matches!(refused, Err(SaveError::Cells(_))), "{refused:?}");
    assert_eq!(game.world.alive_count(), alive);
    assert_eq!(game.prop(guid(cells()[1], 0)).serial, 7);
    assert_eq!(game.world.resource::<Tombstones>().unwrap(), &tombstones);
    assert_eq!(
        game.partition.lock().unwrap().capture_deltas(&game.world),
        deltas
    );
}

#[test]
fn a_damaged_cell_delta_is_refused() {
    let [a, _] = cells();
    let good = euc_world::CellDelta {
        removed: BTreeSet::from([EntityGuid(guid(a, 0))]),
        ..Default::default()
    }
    .encode()
    .unwrap();
    let mut partition = Game::bare().partition;
    let partition = Arc::get_mut(&mut partition).unwrap().get_mut().unwrap();
    let cell = |data: Vec<u8>| CellDelta {
        cell: a.to_bits(),
        data,
    };
    let mut flipped = good.clone();
    *flipped.last_mut().unwrap() ^= 0x5a;
    for cells in [
        vec![cell(vec![1, 2, 3])],
        vec![cell(flipped)],
        vec![cell(good.clone()), cell(good.clone())],
    ] {
        let refused = load_partition_cells(partition, &cells, &[]);
        assert!(matches!(refused, Err(SaveError::Corrupt(_))), "{refused:?}");
        assert!(partition.activation().stored_deltas().is_empty());
    }
    load_partition_cells(partition, &[cell(good)], &[EntityGuid(9)]).unwrap();
    assert_eq!(partition.activation().stored_deltas().len(), 1);
    assert_eq!(
        partition.activation().stored_deltas().unplaced,
        BTreeSet::from([EntityGuid(9)])
    );
}

#[test]
fn a_cell_delta_from_a_newer_build_is_too_new_not_corrupt() {
    let [a, _] = cells();
    let mut newer = euc_world::CellDelta {
        removed: BTreeSet::from([EntityGuid(guid(a, 0))]),
        ..Default::default()
    }
    .encode()
    .unwrap();
    let path = euc_world::CELL_DELTA_TYPE_PATH.as_bytes();
    let at = newer
        .windows(path.len())
        .position(|window| window == path)
        .unwrap()
        + path.len();
    newer[at..at + 2].copy_from_slice(&(euc_world::CELL_DELTA_VERSION + 1).to_le_bytes());
    let mut partition = Game::bare().partition;
    let partition = Arc::get_mut(&mut partition).unwrap().get_mut().unwrap();
    let saved = [CellDelta {
        cell: a.to_bits(),
        data: newer,
    }];
    let refused = load_partition_cells(partition, &saved, &[]);
    assert_eq!(
        refused,
        Err(SaveError::TooNew {
            cell: a.to_bits(),
            found: euc_world::CELL_DELTA_VERSION + 1,
            supported: euc_world::CELL_DELTA_VERSION,
        })
    );
    let message = refused.unwrap_err().to_string();
    assert!(message.contains("newer version"), "{message}");
    assert!(partition.activation().stored_deltas().is_empty());
}

#[test]
fn a_busy_partition_fails_the_save_without_waiting() {
    let game = play();
    let held = game.partition.lock().unwrap();
    let busy = game.save();
    assert!(matches!(busy, Err(SaveError::Cells(_))), "{busy:?}");
    drop(held);
    game.save().unwrap();
}

#[test]
fn the_same_play_gives_the_same_save_bytes() {
    let first = play();
    first.save().unwrap();
    let second = play();
    second.save().unwrap();
    assert_eq!(first.bytes(), second.bytes());
    // And a load saved again at once gives the same cells and tombstones.
    let back = Game::load(&first.bytes());
    back.save().unwrap();
    let (was, now) = (first.saved(), back.saved());
    assert_eq!(was.cells, now.cells);
    assert_eq!(was.global.tombstones, now.global.tombstones);
}

#[test]
fn without_a_store_cells_are_written_empty() {
    let game = play();
    let partition = game.partition.lock().unwrap();
    let tombstones: BTreeSet<EntityGuid> = game
        .world
        .resource::<Tombstones>()
        .unwrap()
        .iter()
        .collect();
    let with = save_partition_cells(&partition, &game.world, &tombstones).unwrap();
    assert_eq!(with.cells.len(), 2);
    let without = capture_save(&game.world, &[], header()).unwrap();
    assert!(without.cells.is_empty());
    assert_eq!(without.global.tombstones.len(), 3, "every tombstone global");

    // A save with cells loads without a store too: the cells are not applied.
    let mut game = Game::bare();
    let saved = SaveGame {
        cells: with.cells,
        ..without
    };
    restore_save(&mut game.world, &saved, &[]).unwrap();
    assert!(game
        .partition
        .lock()
        .unwrap()
        .activation()
        .stored_deltas()
        .is_empty());
}

/// Hex, possibly over several lines, as bytes.
fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// REFL-14 golden: the save `play()` takes, as `main` wrote it before REFL-14 (its cells'
/// deltas in header format 1), not regenerated. It decodes to the same save, its cells to the
/// same deltas, and it loads into the same world.
#[test]
fn a_save_written_before_refl14_loads_the_same() {
    let [a, b] = cells();
    let golden = unhex(include_str!("goldens/save_cells_pre_refl14.hex"));
    let old = SaveCodec::default().decode(&golden).unwrap();
    let game = play();
    game.save().unwrap();
    let now = game.saved();
    assert_eq!(old.header, now.header);
    assert_eq!(old.global, now.global);
    assert_eq!(old.subsystems, now.subsystems);
    assert_eq!(old.cells.len(), 2);
    assert_eq!(old.cells.len(), now.cells.len());
    for (was, is) in old.cells.iter().zip(&now.cells) {
        assert_eq!(was.cell, is.cell);
        assert_eq!(was.data[4], 1, "header format 1");
        let was = euc_world::CellDelta::decode(&was.data).unwrap();
        assert!(!was.is_empty());
        assert_eq!(was, euc_world::CellDelta::decode(&is.data).unwrap());
    }

    let mut back = Game::load(&golden);
    back.run(60);
    assert_eq!(back.state(b), CellState::Active);
    assert_eq!(back.prop(guid(b, 3)).serial, 300);
    assert!(back.entity(guid(b, 4)).is_none());
    assert_eq!(back.prop(guid(b, 5)), authored(5));
    assert!(back.entity(LEVEL_GUID).is_none(), "the level's tombstone");
    back.walk_to(here());
    assert_eq!(back.state(a), CellState::Active);
    assert_eq!(back.prop(guid(a, 1)).serial, 100);
    assert!(back.entity(guid(a, 2)).is_none());
    assert_eq!(back.prop(guid(a, 0)), authored(0));
}

/// The type version a cell's delta bytes were written at: the two bytes after the delta's type
/// path in its header (header formats 1 and 2 alike).
fn delta_version(bytes: &[u8]) -> u16 {
    let path = euc_world::CELL_DELTA_TYPE_PATH.as_bytes();
    let at = bytes
        .windows(path.len())
        .position(|window| window == path)
        .unwrap()
        + path.len();
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

/// WPART-36 (reviews/p4-batch957-965-architect.md, C2): the REFL-14 golden's deltas are at
/// `CellDelta` version 1, from before WPART-36. The save loads through `load_partition_cells`
/// (the migration adds an empty `removed_components`), and the next save writes version 2 with
/// the same deltas.
#[test]
fn a_version_1_save_loads_and_the_next_save_writes_version_2() {
    let golden = unhex(include_str!("goldens/save_cells_pre_refl14.hex"));
    let old = SaveCodec::default().decode(&golden).unwrap();
    assert!(!old.cells.is_empty());
    for cell in &old.cells {
        assert_eq!(delta_version(&cell.data), 1, "written before WPART-36");
    }
    let back = Game::load(&golden);
    back.save().unwrap();
    let now = back.saved();
    assert_eq!(now.cells.len(), old.cells.len());
    for (was, is) in old.cells.iter().zip(&now.cells) {
        assert_eq!(was.cell, is.cell);
        assert_eq!(delta_version(&is.data), euc_world::CELL_DELTA_VERSION);
        let was = euc_world::CellDelta::decode(&was.data).unwrap();
        assert!(was.removed_components.is_empty());
        assert_eq!(was, euc_world::CellDelta::decode(&is.data).unwrap());
    }
}

/// GAME-16's stress gate (correctness only; the timing half is the background-saves WP): the
/// player wanders between the two cells in seeded steps of a few ticks, so cells load, activate
/// and unload while play edits and destroys their props and saves are taken every few ticks,
/// often with a cell part-way through streaming. Every save loads into a fresh world and
/// partition and, once each cell has streamed back in, holds each prop as it was when the save
/// was taken.
#[test]
fn saves_taken_while_cells_stream_load_back_as_they_were() {
    use std::collections::BTreeMap;

    use euc_math::{Rng, StreamId};

    /// Each prop's serial, or `None` once destroyed.
    type Truth = BTreeMap<u64, Option<i32>>;

    let [a, b] = cells();
    let mut rng = Rng::stream(0x5A7E_5715, StreamId(45));
    let mut truth: Truth = BTreeMap::new();
    for c in [a, b] {
        for i in 0..PROPS {
            truth.insert(guid(c, i), Some(authored(i).serial));
        }
    }
    let mut game = Game::new(here());
    let mut saves: Vec<(Vec<u8>, Truth, [CellState; 2])> = Vec::new();
    let mut streaming_saves = 0;
    for step in 0..120 {
        // Wander: mostly stay, sometimes cross to the other cell.
        if rng.chance(0.15) {
            let to = if rng.chance(0.5) { here() } else { there() };
            game.world
                .get_mut::<StreamingSource>(game.player)
                .unwrap()
                .position = to;
            *game.world.get_mut::<WorldTransform>(game.player).unwrap() = WorldTransform::at(to);
        }
        game.run(rng.range_u32(1..6));
        // Edit or destroy props of whichever cells are live.
        for c in [a, b] {
            if game.state(c) != CellState::Active || !rng.chance(0.5) {
                continue;
            }
            let g = guid(c, rng.range_u32(0..PROPS));
            if truth[&g].is_none() {
                continue;
            }
            if rng.chance(0.15) {
                game.destroy(g);
                truth.insert(g, None);
            } else {
                let serial = 1_000 * step + rng.range_u32(0..1_000) as i32;
                game.set_serial(g, serial);
                truth.insert(g, Some(serial));
            }
        }
        if step % 3 == 0 {
            let states = [game.state(a), game.state(b)];
            if states
                .iter()
                .any(|s| !matches!(s, CellState::Active | CellState::Unloaded))
            {
                streaming_saves += 1;
            }
            game.save().unwrap();
            saves.push((game.bytes(), truth.clone(), states));
        }
    }
    assert!(saves.len() >= 40);
    assert!(
        streaming_saves > 0,
        "some saves are taken with a cell part-way through streaming"
    );
    for (n, (bytes, truth, _)) in saves.iter().enumerate() {
        let mut back = Game::load(bytes);
        for (c, at) in [(a, here()), (b, there())] {
            back.walk_to(at);
            assert_eq!(back.state(c), CellState::Active, "save {n}");
            for i in 0..PROPS {
                let g = guid(c, i);
                let got = back.entity(g).map(|_| back.prop(g).serial);
                assert_eq!(got, truth[&g], "save {n}: prop {i} of cell {c:?}");
            }
        }
    }
}

// ---------- A capture in two parts (GAME-83) ----------

/// Whether each stored delta of the partition has its bytes.
fn encoded(game: &Game) -> Vec<bool> {
    let partition = game.partition.lock().unwrap();
    let stored = partition.activation().stored_deltas();
    stored.iter_shared().map(|(_, d)| d.is_encoded()).collect()
}

#[test]
fn the_tick_encodes_nothing() {
    let game = play();
    let captured = Saves::capture(&game.world, SaveKind::Manual).unwrap();
    assert_eq!(encoded(&game), [false]);
    let saved = captured.finish().unwrap();
    assert_eq!(saved.cells.len(), 2, "the stored cell and the live one");
    assert_eq!(encoded(&game), [true]);
}

#[test]
fn a_captured_save_is_the_world_of_its_tick() {
    let [a, b] = cells();
    let mut game = play();
    let then = Saves::capture(&game.world, SaveKind::Manual).unwrap();
    let captured = Saves::capture(&game.world, SaveKind::Manual).unwrap();
    let then = then.finish().unwrap();
    game.set_serial(guid(b, 3), 301);
    game.walk_to(here());
    game.set_serial(guid(a, 1), 101);
    let later = Saves::capture(&game.world, SaveKind::Manual).unwrap();
    assert_ne!(later.finish().unwrap().cells, then.cells);
    assert_eq!(captured.finish().unwrap(), then);
}

#[test]
fn a_loaded_save_brings_its_bytes() {
    let game = play();
    game.save().unwrap();
    let back = Game::load(&game.bytes());
    assert_eq!(encoded(&back), [true, true]);

    // Bytes of an older layout are not this build's: the first save encodes the cells.
    let old = unhex(include_str!("goldens/save_cells_pre_refl14.hex"));
    let back = Game::load(&old);
    let before = encoded(&back);
    assert!(!before.is_empty() && !before.contains(&true));
    back.save().unwrap();
    assert!(!encoded(&back).contains(&false));
}

/// A game's own store from before saves were taken in two parts.
struct OldStore(PartitionCells);

impl CellStore for OldStore {
    fn save_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<SavedCells, SaveError> {
        self.0.save_cells(world, tombstones)
    }

    fn load_cells(
        &self,
        world: &mut World,
        cells: &[CellDelta],
        tombstones: &[EntityGuid],
    ) -> Result<(), SaveError> {
        self.0.load_cells(world, cells, tombstones)
    }
}

#[test]
fn a_store_without_read_cells_still_works() {
    let game = play();
    game.save().unwrap();
    let mut old = play();
    let store = PartitionCells::new(Arc::clone(&old.partition)).unwrap();
    let saves = old.world.resource_mut::<Saves>().unwrap();
    saves.cells = Some(Arc::new(OldStore(store)));
    old.save().unwrap();
    assert_eq!(old.bytes(), game.bytes());
}
