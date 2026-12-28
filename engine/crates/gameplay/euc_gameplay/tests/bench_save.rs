//! `bench_save_snapshot`: what a save costs the tick, which is its capture ([`Saves::capture`]):
//! a pawn with 32 stacks of items, 25 live cells of 40 entities with a changed field each, and
//! 1,000 cells that were changed and have unloaded, with 40 changed entities each. The spec's
//! budget is 2 ms (hard limit 4 ms); the perf gate judges the samples
//! this records in the nightly `gate.perf_save`. By hand, run it optimised:
//! `cargo test --release -p euc_gameplay --features world --test bench_save -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, EntityGuid, World, WorldDesc};
use euc_gameplay::save_world::PartitionCells;
use euc_gameplay::*;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::{LocKey, Patch, Reflect};
use euc_world::{
    payload_kind_hash, CellDeltas, CellId, GridDesc, PartitionRole, PayloadRecord, PlannerConfig,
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

/// Types that a game has registered, each with one field.
macro_rules! registered {
    ($register:ident: $($name:ident)*) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq, Reflect)]
            struct $name {
                amount: f32,
            }
            impl Component for $name {}
        )*
        fn $register(world: &mut World) {
            $(world.register_reflect::<$name>();)*
        }
    };
}
registered!(register_others:
    A0 A1 A2 A3 A4 A5 A6 A7 A8 A9 A10 A11 A12 A13 A14 A15 A16 A17
    B0 B1 B2 B3 B4 B5 B6 B7 B8 B9 B10 B11 B12 B13 B14 B15 B16 B17);
registered!(register_more: Health Heat Owner);

const PROPS: u32 = 40;
/// Live cells a side.
const LIVE: u32 = 5;
const STACKS: usize = 32;

fn guid(c: CellId, index: u32) -> u64 {
    (u64::from(c.y()) << 44) | (u64::from(c.x()) << 28) | u64::from(index + 1)
}

fn near(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 500 + dx, 500 + dz, 0).unwrap()
}

fn prop(index: u32) -> Prop {
    Prop {
        serial: index as i32,
        height_m: index as f32 * 0.5,
    }
}

/// The deltas of `cells` cells far from the live ones, with a changed field on each entity.
fn history(cells: u32) -> CellDeltas {
    let path = Prop::type_info().path;
    let mut deltas = CellDeltas::new();
    for n in 0..cells {
        let c = CellId::new(0, 100 + n % 100, 100 + n / 100, 0).unwrap();
        let changed = (0..PROPS).map(|i| {
            let now = Prop {
                serial: i as i32 + 1_000,
                ..prop(i)
            };
            let patch = Patch::diff(&prop(i).to_value(), &now.to_value());
            let patches = BTreeMap::from([(path.to_string(), patch)]);
            (EntityGuid(guid(c, i)), patches)
        });
        let delta = euc_world::CellDelta {
            changed: changed.collect(),
            ..euc_world::CellDelta::default()
        };
        deltas.set(c, delta);
    }
    deltas
}

/// A player with a full pack in a world of `columns` by [`LIVE`] cells of props.
struct Scene {
    world: World,
    partition: Arc<Mutex<WorldPartition>>,
    io: ScriptedIo,
    player: Entity,
    tick: u64,
}

impl Scene {
    fn update(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let mut partition = self.partition.lock().unwrap();
        partition.update(self.tick, &mut self.world, &mut self.io);
    }

    /// Changes a field of every prop of `c` that is live and as authored.
    fn change(&mut self, c: CellId) {
        for i in 0..PROPS {
            let Some(e) = self.world.guid_entity(EntityGuid(guid(c, i))) else {
                continue;
            };
            let prop = self.world.get_mut::<Prop>(e).unwrap();
            if prop.serial < 1_000 {
                prop.serial += 1_000;
            }
        }
    }
}

/// What the props are made of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Props {
    /// [`Prop`] alone, the one type the world has registered: the scene of the row.
    Plain,
    /// Four components, the last registered of 40 types, as in a game.
    AsInAGame,
}

/// The scene of the row: 25 live cells that changed, and `stored` that changed and are not live.
fn scene(stored: u32, props: Props) -> World {
    let mut scene = build(stored, LIVE, props);
    for _ in 1..400 {
        scene.update();
    }
    for c in (0..LIVE * LIVE).map(|i| near(i % LIVE, i / LIVE)) {
        scene.change(c);
    }
    scene.world
}

fn build(stored: u32, columns: u32, props: Props) -> Scene {
    let path = Prop::type_info().path;
    let mut builder = ManifestBuilder::new(GridDesc::default());
    let mut io = ScriptedIo::new(3);
    for c in (0..columns * LIVE).map(|i| near(i % columns, i / columns)) {
        let mut entities = EntityPayloadBuilder::new();
        for i in 0..PROPS {
            entities.add_value(guid(c, i), path, &prop(i).to_value());
            if props == Props::AsInAGame {
                let amount = i as f32;
                let guid = guid(c, i);
                entities.add_value(
                    guid,
                    Health::type_info().path,
                    &Health { amount }.to_value(),
                );
                entities.add_value(guid, Heat::type_info().path, &Heat { amount }.to_value());
                entities.add_value(guid, Owner::type_info().path, &Owner { amount }.to_value());
            }
        }
        let bytes = entities.finish().unwrap();
        let asset = AssetId((u128::from(c.to_bits()) << 1) | 1);
        let record = PayloadRecord {
            kind: payload_kind_hash(ENTITIES_KIND),
            layer: None,
            asset,
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        };
        builder.add_payload(c, record);
        io.insert(asset, 0, bytes);
    }
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = 1_000.0;
    let planner = PlannerConfig {
        load_radius_m,
        ..PlannerConfig::default()
    };
    let partition = WorldPartition::new(
        manifest,
        PartitionRole::Client,
        planner,
        StreamConfig::default(),
    );
    let partition = Arc::new(Mutex::new(partition));
    let mut world = World::new(WorldDesc::default());
    if props == Props::AsInAGame {
        register_others(&mut world);
        register_more(&mut world);
    }
    world.register_reflect::<Prop>();
    let cells = PartitionCells::new(Arc::clone(&partition)).unwrap();

    let middle = near(LIVE / 2, LIVE / 2)
        .bounds(&GridDesc::default())
        .center();
    let at = WorldPos(DVec3::new(middle.0.x, 0.0, middle.0.z));
    let player = world.spawn();
    world.insert(player, WorldTransform::at(at)).unwrap();
    let source = StreamingSource::new(at, SourcePriority::Player);
    world.insert(player, source).unwrap();
    persist(&mut world, player).unwrap();
    let defs = (0..STACKS).map(|i| ItemDef {
        id: format!("item_{i}"),
        name: LocKey::from_id("item"),
        category: None,
        max_stack: 20,
        weight_kg: 0.1,
        equip: None,
        use_ability: None,
    });
    world.insert_resource(ItemCatalog::new(defs.collect()).unwrap());
    let layout = InventoryLayout {
        name: "pack".into(),
        slots: vec![SlotKind::General; STACKS],
        max_weight_kg: None,
    };
    world
        .insert(player, Inventory::new(Arc::new(layout)))
        .unwrap();
    for i in 0..STACKS {
        assert_eq!(give(&mut world, player, &format!("item_{i}"), 7), Ok(7));
    }

    let deltas = history(stored);
    partition.lock().unwrap().load_deltas(deltas).unwrap();
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.cells = Some(Arc::new(cells));
    world.insert_resource(saves);
    Scene {
        world,
        partition,
        io,
        player,
        tick: 0,
    }
}

fn capture(world: &World) -> CapturedSave {
    Saves::capture(world, SaveKind::Manual).unwrap()
}

#[test]
fn the_scene_is_saved_whole() {
    let game = capture(&scene(10, Props::Plain)).finish().unwrap();
    assert_eq!(game.cells.len() as u32, LIVE * LIVE + 10);
    let changed = game.cells.iter().map(|c| {
        let delta = euc_world::CellDelta::decode(&c.data).unwrap();
        delta.changed.len() as u32
    });
    assert!(changed.into_iter().all(|n| n == PROPS));
    let items = game.global.pawns[0].items.as_ref().unwrap();
    assert_eq!(items.slots.len(), STACKS);
}

// A bench measures wall time.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)]
fn bench_save_snapshot() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = scene(1_000, Props::Plain);
    euc_verify_harness::bench::measure("euc_gameplay::bench_save_snapshot", || capture(&world));
    // Printed for the record. The rest of a save runs off the tick.
    let median = |f: &mut dyn FnMut()| {
        let mut times: Vec<_> = (0..15).map(|_| time(&mut *f)).collect();
        times.sort();
        times[7]
    };
    for stored in [0, 1_000, 10_000] {
        let world = scene(stored, Props::Plain);
        let capture = median(&mut || drop(capture(&world)));
        println!("the capture with {stored} stored cells: {capture:?}");
    }
    let world = scene(0, Props::AsInAGame);
    assert_eq!(world.reflected_names().count(), 40);
    let took = median(&mut || drop(capture(&world)));
    println!("the capture with 40 registered types, 4 on each prop, no stored cells: {took:?}");
    let world = scene(1_000, Props::Plain);
    let mut game = None;
    for save in ["the first", "the second"] {
        let captured = capture(&world);
        let started = Instant::now();
        game = Some(captured.finish().unwrap());
        println!("off the tick, {save} finish: {:?}", started.elapsed());
    }
    let (game, codec) = (game.unwrap(), SaveCodec::default());
    let kept: usize = game.cells.iter().take(1_000).map(|c| c.data.len()).sum();
    println!("1,000 stored cells keep {kept} bytes encoded");
    let size = codec.encode(&game).unwrap().len();
    let encode = median(&mut || drop(codec.encode(&game).unwrap()));
    println!("off the tick, encoding: {encode:?}, a file of {size} bytes");
    let (longest, _) = drive(false);
    println!("at 300 km/h without saves: the longest tick {longest:?}");
    let (longest, median) = drive(true);
    println!("at 300 km/h with saves: the longest tick {longest:?}, a save's {median:?}");
}

// A bench measures wall time.
#[allow(clippy::disallowed_methods)]
fn time(f: &mut dyn FnMut()) -> Duration {
    let started = Instant::now();
    f();
    started.elapsed()
}

/// 40 s at 300 km/h through cells that change as they load, up to 4,000 live props: the longest
/// tick, and the median of those that a save falls in, one each second. A tick is the
/// partition's update and the save's capture, which another thread finishes.
fn drive(saves: bool) -> (Duration, Duration) {
    const COLUMNS: u32 = 40;
    let mut scene = build(1_000, COLUMNS, Props::Plain);
    for _ in 1..400 {
        scene.update();
    }
    let mut longest = Duration::ZERO;
    let mut with_save = vec![];
    for tick in 0..2_400 {
        let at = scene.world.get_mut::<WorldTransform>(scene.player).unwrap();
        at.position.0.x += 300.0 / 3.6 / 60.0;
        let at = at.position;
        let source = scene.world.get_mut::<StreamingSource>(scene.player);
        let source = source.unwrap();
        source.position = at;
        source.velocity_m_s = Vec3::new(300.0 / 3.6, 0.0, 0.0);
        let mut captured = None;
        let took = time(&mut || {
            scene.update();
            if saves && tick % 60 == 30 {
                captured = Some(capture(&scene.world));
            }
        });
        longest = longest.max(took);
        if let Some(captured) = captured {
            with_save.push(took);
            std::thread::spawn(move || captured.finish().unwrap().cells.len())
                .join()
                .unwrap();
        }
        for c in (0..COLUMNS * LIVE).map(|i| near(i % COLUMNS, i / COLUMNS)) {
            scene.change(c);
        }
    }
    let partition = scene.partition.lock().unwrap();
    let left = partition.activation().stored_deltas().len() - 1_000;
    assert!(left > 50, "{left} cells were changed and left behind");
    with_save.sort();
    let median = with_save.get(with_save.len() / 2).copied();
    (longest, median.unwrap_or_default())
}
