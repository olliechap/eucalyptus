//! WPART-14's gates: the partition reads its settings, measures itself, keeps a timeline,
//! moves the origin, and runs from the kernel's tick.

use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_diagnostics::{BudgetStatus, DebugDraw, MetricRegistry, Metrics};
use euc_ecs::{Component, EntityGuid, World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_reflect::settings::{Catalogue, ModuleSettings, Resolved, SettingValue, Values};
use euc_reflect::Reflect;
use euc_world::{
    draw_debug_cells, payload_kind_hash, CellId, CellIo, CellState, GridDesc, LocalOrigin,
    MotionModel, OriginShift, PartitionRole, PartitionSettings, PayloadRecord, PlannerSource,
    ScriptedIo, SourcePriority, StreamingSource, StreamingStats, WorldError, WorldManifest,
    WorldPartition, WorldPartitionPlugin, ENTITIES_KIND, TIMELINE_CAPACITY, WORLD_METRICS,
    WORLD_PARTITION_PLUGIN, WORLD_STREAM_CALLBACK,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 1) | 1)
}

/// A square of leaf cells around the origin, `per_cell` props each.
fn town(half_cells: u32, per_cell: u32) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(14);
    let centre = grid.cells_per_side(0) / 2;
    for y in centre - half_cells..centre + half_cells {
        for x in centre - half_cells..centre + half_cells {
            let cell = CellId::new(0, x, y, 0).unwrap();
            let mut payload = EntityPayloadBuilder::new();
            for i in 0..per_cell {
                let guid = (u64::from(y) << 40) | (u64::from(x) << 20) | u64::from(i + 1);
                payload.add_value(
                    guid,
                    Prop::type_info().path,
                    &Prop { serial: i as i32 }.to_value(),
                );
            }
            let bytes = payload.finish().unwrap();
            builder.add_payload(
                cell,
                PayloadRecord {
                    kind: ENTITIES,
                    layer: None,
                    asset: asset(cell),
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            builder.include_height(cell, -2.0, 30.0);
            io.insert(asset(cell), 0, bytes);
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

fn new_world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    world
}

fn leaf_settings(radius: f32, lookahead_s: f32) -> PartitionSettings {
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.planner.load_radius_m = [-1.0; 16];
    settings.planner.load_radius_m[0] = radius;
    settings.planner.lookahead_s = lookahead_s;
    settings
}

fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(pos(x, z), SourcePriority::Player)
}

/// The game's resolved settings from the module's own file, with `saved` on top.
fn resolved(saved: &[(&str, SettingValue)]) -> Resolved {
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron");
    let module = ModuleSettings::from_ron(text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

#[test]
fn the_settings_files_defaults_are_the_codes_defaults() {
    let from_file =
        PartitionSettings::from_settings(&resolved(&[]), PartitionRole::Client, 60).unwrap();
    assert_eq!(
        from_file,
        PartitionSettings::defaults(PartitionRole::Client)
    );
    // And with no values at all.
    let none =
        PartitionSettings::from_settings(&Resolved::default(), PartitionRole::Client, 60).unwrap();
    assert_eq!(none, from_file);
}

#[test]
fn a_games_saved_values_reach_every_config() {
    use SettingValue::{Float, Int};
    let values = resolved(&[
        ("world.load_radius_l0_m", Int(500)),
        ("world.load_radius_l3_m", Int(9_000)),
        ("world.lookahead_s", Float(6.0)),
        ("world.stream_inflight_mb", Int(64)),
        ("world.max_resident_cells", Int(900)),
        ("world.activate_slice_entities", Int(250)),
        ("world.hlod_hysteresis", Float(0.25)),
        ("world.rebase_distance_m", Int(4_000)),
    ]);
    let settings = PartitionSettings::from_settings(&values, PartitionRole::Client, 120).unwrap();
    assert_eq!(
        settings.planner.load_radius_m[..4],
        [500.0, 768.0, 1_500.0, 9_000.0]
    );
    assert_eq!(
        (
            settings.planner.lookahead_s,
            settings.planner.air_lookahead_s
        ),
        (6.0, 12.0)
    );
    assert_eq!(settings.planner.tick_hz, 120);
    assert_eq!(settings.planner.stream_inflight_bytes, 64 << 20);
    assert_eq!(settings.planner.max_resident_cells, 900);
    assert_eq!(settings.stream.activate_slice_entities, 250);
    assert_eq!(settings.hlod.hysteresis, 0.25);
    assert_eq!(settings.origin.rebase_distance_m, 4_000.0);
    // A server looks ahead a second at most, keeps no proxies and never rebases.
    let server = PartitionSettings::from_settings(&values, PartitionRole::Server, 60).unwrap();
    assert_eq!(
        (server.planner.lookahead_s, server.planner.air_lookahead_s),
        (1.0, 1.0)
    );
    assert!(server.hlod.radius_m.iter().all(|r| *r < 0.0));
    assert_eq!(server.origin.role, PartitionRole::Server);
    // The partition takes them.
    let (manifest, _) = town(4, 1);
    let partition = WorldPartition::with_settings(manifest, &settings).unwrap();
    assert_eq!(*partition.planner().config(), settings.planner);
    assert_eq!(*partition.streamer().config(), settings.stream);
    assert_eq!(*partition.hlod().config(), settings.hlod);
    assert_eq!(*partition.origin().config(), settings.origin);
}

#[test]
fn a_value_that_is_not_a_usable_number_names_its_key() {
    let mut values = Values::new();
    values.set("world.lookahead_s", SettingValue::Text("soon".to_string()));
    // Straight from values: the catalogue would refuse this, a hand-written file would not.
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron")
            .replace("kind: Float(min: 0.5, max: 8.0)", "kind: Text");
    let module = ModuleSettings::from_ron(&text).unwrap();
    let resolved = Catalogue::new(vec![module]).resolve(&values, None);
    let err = PartitionSettings::from_settings(&resolved, PartitionRole::Client, 60).unwrap_err();
    assert_eq!(
        err,
        WorldError::BadSetting {
            key: "world.lookahead_s",
            value: "\"soon\"".to_string()
        }
    );
    assert_eq!(
        err.to_string(),
        "setting world.lookahead_s has the unusable value \"soon\""
    );
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(settings: PartitionSettings, half_cells: u32, per_cell: u32) -> Self {
        let (manifest, io) = town(half_cells, per_cell);
        Self {
            partition: WorldPartition::with_settings(manifest, &settings).unwrap(),
            io,
            world: new_world(),
            tick: 0,
        }
    }

    fn step(&mut self, sources: &[PlannerSource]) -> StreamingStats {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.partition
            .update_with_sources(self.tick, sources, &mut self.world, &mut self.io);
        self.partition.stats()
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) -> StreamingStats {
        let mut last = StreamingStats::default();
        for _ in 0..ticks {
            last = self.step(sources);
        }
        last
    }
}

#[test]
fn the_stats_count_cells_bytes_and_entities() {
    let mut rig = Rig::new(leaf_settings(200.0, 0.0), 8, 5);
    rig.io.set_latency(3, 0);
    let source = [player(10.0, 10.0)];
    let first = rig.step(&source);
    let cells = first.wanted;
    assert!(cells >= 16);
    assert_eq!(first.tick, 1);
    assert_eq!(first.cells_in(CellState::Requested), cells);
    assert_eq!(first.cells.iter().sum::<u32>(), cells);
    assert!(first.in_flight_bytes > 0);
    assert_eq!((first.resident, first.live_entities), (0, 0));
    assert_eq!(first.requests, u64::from(cells));
    // Everything in range is missing on the first tick: one pop-in each, no proxies, so each
    // is a hole too.
    assert_eq!(first.pop_ins_now, cells);
    assert_eq!(first.holes_now, cells);
    assert_eq!(first.pop_in_events, u64::from(cells));
    assert_eq!(rig.partition.pop_ins().len(), cells as usize);
    // Settled: all active, nothing in flight, nothing missing.
    let settled = rig.run(&source, 10);
    assert_eq!(settled.cells_in(CellState::Active), cells);
    assert_eq!(settled.cells.iter().sum::<u32>(), cells);
    assert_eq!(settled.resident, cells);
    assert_eq!(settled.in_flight_bytes, 0);
    assert_eq!(settled.live_entities, cells * 5);
    assert_eq!(settled.entities_spawned, u64::from(cells) * 5);
    assert_eq!(settled.cells_activated, u64::from(cells));
    assert_eq!((settled.pop_ins_now, settled.holes_now), (0, 0));
    // The events did not grow: the same cells were missing throughout. The cell-ticks did.
    assert_eq!(settled.pop_in_events, u64::from(cells));
    assert!(settled.pop_in_cell_ticks > u64::from(cells) * 4);
    assert_eq!(settled.hole_cell_ticks, settled.pop_in_cell_ticks);
    // With no look-ahead every cell in range is due the tick it is asked for, and the disk's
    // latency makes each late.
    assert_eq!(settled.deadlines_met, 0);
    assert!(settled.deadlines_missed >= 4);
    assert_eq!(settled.deadline_hit_ratio(), 0.0);
    // No source: everything goes.
    let empty = rig.run(&[], 6);
    assert_eq!(empty.cells.iter().sum::<u32>(), 0);
    assert_eq!(empty.live_entities, 0);
    assert_eq!(empty.entities_despawned, u64::from(cells) * 5);
    assert_eq!(empty.cells_deactivated, u64::from(cells));
}

#[test]
fn look_ahead_meets_its_deadlines_and_stops_the_pop_in() {
    let drive = |lookahead_s: f32| {
        let mut rig = Rig::new(leaf_settings(200.0, lookahead_s), 40, 1);
        rig.io.set_latency(15, 10);
        rig.run(&[player(-3_000.0, 10.0)], 60);
        // The first ticks of motion are not counted: a source that starts moving widens what
        // it may reach at once, and those cells are due at once.
        let mut before = rig.partition.stats();
        for i in 0..1_500u32 {
            if i == 120 {
                before = rig.partition.stats();
            }
            let source = PlannerSource {
                velocity_m_s: Vec3::new(60.0, 0.0, 0.0),
                motion: MotionModel::Ground {
                    max_speed_mps: 80.0,
                },
                ..player(-3_000.0 + f64::from(i), 10.0)
            };
            rig.step(std::slice::from_ref(&source));
        }
        let after = rig.partition.stats();
        (
            after.pop_in_events - before.pop_in_events,
            after.deadlines_met - before.deadlines_met,
            after.deadlines_missed - before.deadlines_missed,
        )
    };
    let (pop_ins, met, missed) = drive(4.0);
    assert_eq!(pop_ins, 0);
    assert!(met > 40, "{met}");
    assert_eq!(missed, 0);
    // Without it, every cell arrives late.
    let (pop_ins, met, _) = drive(0.0);
    assert!(pop_ins > 40, "{pop_ins}");
    assert_eq!(met, 0);
}

/// A source at `x` on the line z = 10, walking east at 5 m/s.
fn walker(x: f64, speed: f32) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(speed, 0.0, 0.0),
        motion: MotionModel::Ground {
            max_speed_mps: 80.0,
        },
        ..player(x, 10.0)
    }
}

/// The deadlines met and missed so far.
fn deadlines(rig: &Rig) -> (u64, u64) {
    let stats = rig.partition.stats();
    assert_eq!(
        (
            stats.interior_deadlines_met,
            stats.interior_deadlines_missed
        ),
        (0, 0)
    );
    (stats.deadlines_met, stats.deadlines_missed)
}

#[test]
fn a_slow_sources_cells_are_due_when_it_brings_them_into_range() {
    // WPART-48: 4 s of look-ahead of a walker is one sample, 20 m on, and a cell first in range
    // there is due for the IO at the sample before it, which is now.
    let walk = |latency: u32| {
        let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
        rig.run(&[walker(0.0, 0.0)], 30);
        let (mut met, mut missed) = (0, 0);
        // Two cells on: 256 m. The first 40 m are not counted: setting off brings cells into
        // reach that are closer than the look-ahead.
        for i in 0..3_072u32 {
            if i == 480 {
                (met, missed) = deadlines(&rig);
                rig.io.set_latency(latency, 0);
            }
            rig.step(&[walker(f64::from(i) * 5.0 / 60.0, 5.0)]);
            if latency == 6 && i > 30 {
                assert_eq!(rig.partition.stats().pop_ins_now, 0);
            }
        }
        rig.run(&[walker(256.0, 0.0)], latency + 5);
        let after = deadlines(&rig);
        (after.0 - met, after.1 - missed)
    };
    let (met, missed) = walk(6);
    assert!(met >= 8, "{met}");
    assert_eq!(missed, 0);
    // The disk has all but a few of the 4 s, and no more.
    assert_eq!(walk(230), (met, 0));
    assert_eq!(walk(250), (0, met));
}

#[test]
fn a_row_of_cells_exactly_at_the_radius_is_seen_ahead_of_from_either_side() {
    // The loose bounds of a row of cells end at z = 320, and of another start at z = 192: 200 m
    // from each of these lines, where one row was only found once it was in range.
    for z in [520.0, -8.0] {
        let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
        rig.io.set_latency(10, 0);
        rig.run(&[player(-1_500.0, z)], 60);
        let mut before = rig.partition.stats();
        for i in 0..2_000u32 {
            if i == 120 {
                before = rig.partition.stats();
            }
            rig.step(&[PlannerSource {
                position: pos(-1_500.0 + f64::from(i), z),
                ..walker(0.0, 60.0)
            }]);
        }
        let after = rig.partition.stats();
        assert_eq!(after.deadlines_missed, before.deadlines_missed, "z = {z}");
        assert_eq!(after.pop_in_events, before.pop_in_events, "z = {z}");
        assert!(after.deadlines_met > before.deadlines_met + 40);
    }
}

#[test]
fn each_cell_want_is_judged_once_and_a_live_cell_has_no_deadline() {
    let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
    rig.io.set_latency(3, 0);
    rig.run(&[walker(0.0, 0.0)], 30);
    let first = deadlines(&rig);
    // In range when it was wanted, so due at once: a disk with a latency misses every one.
    assert_eq!(first.0, 0);
    assert_eq!(first.1, u64::from(rig.partition.stats().wanted));
    // Staying, and stopping and starting, says nothing more of them.
    rig.run(&[walker(0.0, 0.0)], 60);
    assert_eq!(deadlines(&rig), first);
    // Wanted again, and let go before they are there and after they were due: judged once, when
    // they are let go (WPART-49). The next want is another.
    rig.run(&[], 30);
    assert_eq!(rig.partition.stats().wanted, 0);
    assert_eq!(deadlines(&rig), first);
    rig.run(&[walker(0.0, 0.0)], 2);
    assert_eq!(deadlines(&rig), first);
    rig.run(&[], 30);
    assert_eq!(deadlines(&rig), (0, first.1 * 2));
    rig.run(&[walker(0.0, 0.0)], 30);
    assert_eq!(deadlines(&rig), (0, first.1 * 3));
}

#[test]
fn a_cell_want_let_go_is_a_miss_only_once_its_deadline_has_passed() {
    // 200 m and 18 m short of the cells whose loose bounds start at x = 192, 3.6 s away at a
    // walk, on a disk that takes longer than the whole test.
    let run = |ticks: u32| {
        let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
        rig.run(&[walker(-26.0, 0.0)], 30);
        rig.io.set_latency(10_000, 0);
        let before = deadlines(&rig);
        let held = rig.partition.stats().wanted;
        for i in 0..ticks {
            rig.step(&[walker(-26.0 + f64::from(i) * 5.0 / 60.0, 5.0)]);
        }
        let asked = rig.partition.stats().wanted - held;
        assert!(asked >= 3, "{asked}");
        assert_eq!(deadlines(&rig), before);
        // Gone: every want is let go at once, the live cells' with them.
        rig.run(&[], 30);
        let after = deadlines(&rig);
        assert_eq!(after.0, before.0);
        after.1 - before.1
    };
    // After a third of a second none is due yet: a slower disk than this would do.
    assert_eq!(run(20), 0);
    // The source went on and came into range of them: each let go was needed and never came.
    assert!(run(230) >= 3);
}

#[test]
fn the_tick_a_want_is_due_is_not_past_its_deadline() {
    // In range when it is asked for, so due that same tick: let go on the next, it is late.
    let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
    rig.io.set_latency(10_000, 0);
    let wanted = rig.step(&[player(0.0, 10.0)]).wanted;
    assert_eq!(deadlines(&rig), (0, 0));
    assert_eq!(rig.step(&[]).deadlines_missed, u64::from(wanted));
    // One a pin holds was never due.
    let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
    rig.io.set_latency(10_000, 0);
    let pin = rig.partition.pin_region(DAabb {
        min: pos(0.0, 0.0),
        max: pos(100.0, 100.0),
    });
    assert!(rig.run(&[], 5).wanted > 0);
    rig.partition.unpin(pin);
    assert_eq!(rig.run(&[], 5).wanted, 0);
    assert_eq!(deadlines(&rig), (0, 0));
}

#[test]
fn a_source_that_speeds_up_brings_the_cell_deadline_forward() {
    let run = |speed: f32| {
        let mut rig = Rig::new(leaf_settings(200.0, 4.0), 16, 1);
        // 200 m and 18 m short of the cells whose loose bounds start at x = 192.
        rig.run(&[walker(-26.0, 0.0)], 30);
        rig.io.set_latency(100, 0);
        let before = deadlines(&rig);
        // Walking, they are 3.6 s away; then, for a moment, on its way at `speed`.
        rig.run(&[walker(-26.0, 5.0)], 5);
        rig.run(&[walker(-26.0, speed)], 5);
        rig.run(&[walker(-26.0, 5.0)], 150);
        let after = deadlines(&rig);
        (after.0 - before.0, after.1 - before.1)
    };
    // One at a corner is closer than the disk's 100 ticks at any speed.
    let (met, missed) = run(5.0);
    assert!(met >= 2 && missed <= 1, "{met} met, {missed} missed");
    let faster = run(20.0);
    assert_eq!(faster.0, 0);
    assert!(faster.1 >= met + missed, "{} missed", faster.1);
}

#[test]
fn the_timeline_keeps_the_newest_transitions() {
    let mut rig = Rig::new(leaf_settings(200.0, 0.0), 8, 1);
    let source = [player(10.0, 10.0)];
    rig.run(&source, 5);
    let log: Vec<_> = rig.partition.timeline().collect();
    let cells = rig.partition.stats().wanted as usize;
    // Requested, loaded, activating, active for each cell, in tick order.
    assert_eq!(log.len(), cells * 4);
    assert!(log.windows(2).all(|w| w[0].tick <= w[1].tick));
    assert_eq!(log[0].to, CellState::Requested);
    assert_eq!(log.last().unwrap().to, CellState::Active);
    // The state machine's own log is empty: the partition took it.
    assert_eq!(rig.partition.streamer_mut().drain_transitions().count(), 0);
    // It is bounded: walking back and forth for a long time keeps the newest.
    for i in 0..1_200u32 {
        let x = if (i / 10) % 2 == 0 { 10.0 } else { 700.0 };
        rig.step(&[player(x, 10.0)]);
    }
    let log: Vec<_> = rig.partition.timeline().collect();
    assert_eq!(log.len(), TIMELINE_CAPACITY);
    assert!(log.windows(2).all(|w| w[0].tick <= w[1].tick));
    assert!(log.last().unwrap().tick > rig.tick - 10);
}

#[test]
fn the_stats_publish_as_world_metrics() {
    let registry = MetricRegistry::new();
    registry.register_all(&WORLD_METRICS).unwrap();
    assert_eq!(registry.list("euc.world.").len(), WORLD_METRICS.len());
    let metrics = Metrics::new();
    let mut rig = Rig::new(leaf_settings(200.0, 0.0), 8, 1);
    rig.io.set_latency(3, 0);
    let source = [player(10.0, 10.0)];
    let mut published = StreamingStats::default();
    for _ in 0..12 {
        let stats = rig.step(&source);
        stats.publish(&published, &metrics);
        published = stats;
    }
    let cells = i64::from(published.wanted);
    assert_eq!(metrics.gauge("euc.world.cells_active"), cells);
    assert_eq!(metrics.gauge("euc.world.cells_resident"), cells);
    assert_eq!(metrics.gauge("euc.world.inflight_bytes"), 0);
    assert_eq!(metrics.gauge("euc.world.cells_held"), 0);
    assert_eq!(metrics.gauge("euc.world.deadline_hit_ratio"), 0);
    // Counters advance by what happened, however often they are published.
    assert_eq!(metrics.get("euc.world.pop_in"), published.pop_in_events);
    assert_eq!(
        metrics.get("euc.world.pop_in_cell_ticks"),
        published.pop_in_cell_ticks
    );
    assert_eq!(metrics.get("euc.world.hole"), published.hole_cell_ticks);
    assert_eq!(
        metrics.get("euc.world.deadline_miss"),
        published.deadlines_missed
    );
    assert_eq!(metrics.get("euc.world.cells_failed"), 0);
    published.publish(&published, &metrics);
    assert_eq!(metrics.get("euc.world.pop_in"), published.pop_in_events);
}

#[test]
fn the_budget_monitors_follow_the_two_budgets() {
    let mut settings = leaf_settings(200.0, 0.0);
    settings.planner.max_resident_cells = 6;
    settings.planner.stream_inflight_bytes = 1;
    let mut rig = Rig::new(settings, 8, 1);
    rig.io.set_latency(50, 0);
    let stats = rig.step(&[player(10.0, 10.0)]);
    let [cells, bytes] = stats.budget_monitors(rig.partition.planner().config());
    assert_eq!(cells.name, "world.max_resident_cells");
    assert_eq!((cells.limit, cells.value), (6.0, 4.0));
    assert_eq!(cells.status(), BudgetStatus::Within);
    // Cells are the world's; payload bytes in flight are the IO layer's (MEM-06).
    assert_eq!(
        (cells.tag, bytes.tag),
        (euc_memory::MemTag::World, euc_memory::MemTag::Streaming)
    );
    // The four cells under the source go out at once, past a one-byte budget.
    assert_eq!(bytes.name, "world.stream_inflight_bytes");
    assert_eq!(bytes.status(), BudgetStatus::Over);
    assert!(bytes.assert_clean().is_err());
}

#[test]
fn the_partition_moves_the_origin_and_says_so() {
    let mut settings = leaf_settings(200.0, 0.0);
    settings.origin.rebase_distance_m = 2_000.0;
    let mut rig = Rig::new(settings, 8, 1);
    rig.step(&[player(10.0, 10.0)]);
    assert_eq!(rig.partition.local_origin(), WorldPos::ORIGIN);
    assert_eq!(
        rig.world.resource::<LocalOrigin>(),
        Some(&LocalOrigin(WorldPos::ORIGIN))
    );
    assert_eq!(rig.partition.last_origin_shift(), None);
    // Past the rebase distance: the origin snaps to the kilometre grid under the source.
    let stats = rig.step(&[player(2_300.0, -400.0)]);
    let shift = rig.partition.last_origin_shift().unwrap();
    assert_eq!(shift.old_origin, WorldPos::ORIGIN);
    assert_eq!(shift.new_origin, pos(2_000.0, 0.0));
    assert_eq!(shift.tick, 2);
    assert_eq!(rig.partition.local_origin(), pos(2_000.0, 0.0));
    assert_eq!(
        rig.world.resource::<LocalOrigin>(),
        Some(&LocalOrigin(pos(2_000.0, 0.0)))
    );
    assert_eq!(stats.origin_shifts, 1);
    // The event is there for the tick's other readers.
    rig.world.run_schedule();
    assert_eq!(rig.world.read_events::<OriginShift>(), [shift]);
    // The next tick makes no shift.
    rig.step(&[player(2_300.0, -400.0)]);
    assert_eq!(rig.partition.last_origin_shift(), None);
    // A server never moves.
    let mut server = leaf_settings(200.0, 0.0);
    server.role = PartitionRole::Server;
    server.origin.role = PartitionRole::Server;
    let mut rig = Rig::new(server, 8, 1);
    let stats = rig.run(&[player(50_000.0, 50_000.0)], 3);
    assert_eq!(rig.partition.local_origin(), WorldPos::ORIGIN);
    assert_eq!(stats.origin_shifts, 0);
}

#[test]
fn the_debug_views_list_cells_and_look_ahead() {
    let mut rig = Rig::new(leaf_settings(200.0, 4.0), 8, 1);
    rig.io.set_latency(3, 0);
    let source = [player(10.0, 10.0)];
    rig.step(&source);
    let mut cells = Vec::new();
    rig.partition.debug_cells(&mut cells);
    assert_eq!(cells.len(), rig.partition.stats().wanted as usize);
    assert!(cells.windows(2).all(|w| w[0].cell < w[1].cell));
    for cell in &cells {
        assert_eq!(cell.state, CellState::Requested);
        assert!(cell.wanted && cell.has_content && !cell.held);
        assert_eq!(cell.proxy_opacity, 0.0);
        // The outline is the cell's, at the content's height.
        assert_eq!(cell.bounds.size().x, 128.0);
        assert_eq!((cell.bounds.min.0.y, cell.bounds.max.0.y), (-2.0, 30.0));
    }
    // Four lines a cell, in metres from the origin.
    let mut draw = DebugDraw::new();
    draw_debug_cells(&cells, rig.partition.local_origin(), &mut draw);
    assert_eq!(draw.lines().len(), cells.len() * 4);
    let first = cells[0].bounds;
    assert_eq!(
        draw.lines()[0].a,
        Vec3::new(first.min.0.x as f32, -2.0, first.min.0.z as f32)
    );
    // A cell far beyond what f32 can hold from the origin is left out.
    draw.clear();
    draw_debug_cells(&cells, pos(1.0e9, 0.0), &mut draw);
    assert!(draw.lines().is_empty());
    // Look-ahead: a parked source is one sample; a moving one is a line of them.
    let mut ahead = Vec::new();
    rig.partition.debug_lookahead(&source, &mut ahead);
    assert_eq!(ahead.len(), 1);
    assert_eq!((ahead[0].source, ahead[0].level), (0, 0));
    assert_eq!(ahead[0].radius_m, 200.0);
    let moving = PlannerSource {
        velocity_m_s: Vec3::new(64.0, 0.0, 0.0),
        motion: MotionModel::Ground {
            max_speed_mps: 80.0,
        },
        ..player(10.0, 10.0)
    };
    rig.partition
        .debug_lookahead(std::slice::from_ref(&moving), &mut ahead);
    // 256 m in 4 s, half a 128 m cell apart: the position now and four more.
    assert_eq!(ahead.len(), 5);
    assert_eq!(ahead[4].sample.position, pos(266.0, 10.0));
    assert_eq!(ahead[4].sample.time_s, 4.0);
}

#[test]
fn the_plugin_streams_once_a_tick() {
    let (manifest, io) = town(8, 3);
    let settings = leaf_settings(200.0, 0.0);
    let partition = Arc::new(Mutex::new(
        WorldPartition::with_settings(manifest, &settings).unwrap(),
    ));
    let world = Arc::new(Mutex::new(new_world()));
    let player = {
        let mut world = world.lock().unwrap();
        let player = world.spawn();
        world
            .insert(
                player,
                StreamingSource::new(pos(10.0, 10.0), SourcePriority::Player),
            )
            .unwrap();
        player
    };
    let io: Arc<Mutex<dyn CellIo + Send>> = Arc::new(Mutex::new(io));
    let metrics = Arc::new(Metrics::new());
    let mut app = App::new(AppDesc {
        mode: AppMode::Test,
        workers: Some(1),
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(
        &WorldPartitionPlugin::new(Arc::clone(&world), Arc::clone(&partition), io)
            .with_metrics(Arc::clone(&metrics)),
    )
    .unwrap();
    assert!(app.plugins().contains(&WORLD_PARTITION_PLUGIN));
    let callbacks: Vec<_> = app
        .frame_loop()
        .callbacks()
        .filter(|(_, name)| *name == WORLD_STREAM_CALLBACK)
        .collect();
    assert_eq!(callbacks, [(FramePhase::Tick, WORLD_STREAM_CALLBACK)]);
    // The scripted IO has no clock of its own here: every read is back on the next poll.
    app.step_ticks(6);
    let stats = partition.lock().unwrap().stats();
    assert_eq!(stats.tick, 6);
    assert!(stats.cells_in(CellState::Active) >= 16);
    assert_eq!(stats.live_entities, stats.cells_in(CellState::Active) * 3);
    assert_eq!(
        world.lock().unwrap().alive_count() as u32,
        stats.live_entities + 1
    );
    assert_eq!(
        metrics.gauge("euc.world.cells_active"),
        i64::from(stats.cells_in(CellState::Active))
    );
    // The cells' entities carry their guids.
    let centre = GridDesc::default().cells_per_side(0) / 2;
    let guid = (u64::from(centre) << 40) | (u64::from(centre) << 20) | 1;
    assert!(world
        .lock()
        .unwrap()
        .guid_entity(EntityGuid(guid))
        .is_some());
    // The source leaves the world: the next ticks unload everything.
    world.lock().unwrap().despawn(player).unwrap();
    app.step_ticks(6);
    assert_eq!(world.lock().unwrap().alive_count(), 0);
    assert_eq!(partition.lock().unwrap().stats().live_entities, 0);
    // Frames of any length run the same ticks: wall time does not stream.
    app.step_frames(3, 0.0);
    assert_eq!(partition.lock().unwrap().stats().tick, 12);
}

#[test]
fn a_pinned_region_loads_with_no_source_until_it_is_unpinned() {
    let mut rig = Rig::new(leaf_settings(200.0, 0.0), 8, 2);
    rig.io.set_latency(3, 0);
    let bounds = DAabb {
        min: pos(300.0, 300.0),
        max: pos(450.0, 450.0),
    };
    assert!(!rig.partition.is_region_ready(bounds));
    let pin = rig.partition.pin_region(bounds);
    assert_eq!(
        rig.partition.planner().pins().collect::<Vec<_>>(),
        [(pin, bounds)]
    );
    rig.step(&[]);
    assert!(!rig.partition.is_region_ready(bounds));
    let stats = rig.run(&[], 8);
    assert!(rig.partition.is_region_ready(bounds));
    // The box touches two cells a side; content can reach in from one more on each side.
    assert_eq!(stats.cells_in(CellState::Active), 16);
    assert_eq!(stats.live_entities, 32);
    // No source is near: a pinned cell on its way is not a pop-in, and has no deadline.
    assert_eq!(stats.pop_in_events, 0);
    assert_eq!((stats.deadlines_met, stats.deadlines_missed), (0, 0));
    // A source elsewhere adds its own cells and takes none away.
    let both = rig.run(&[player(-500.0, -500.0)], 8);
    assert!(both.cells_in(CellState::Active) > 16);
    assert!(rig.partition.is_region_ready(bounds));
    let alone = rig.run(&[], 8);
    assert_eq!(alone.cells_in(CellState::Active), 16);
    // Unpinned, it all goes.
    assert!(rig.partition.unpin(pin));
    assert!(!rig.partition.unpin(pin));
    let gone = rig.run(&[], 8);
    assert_eq!(gone.cells.iter().sum::<u32>(), 0);
    assert_eq!(gone.live_entities, 0);
    // Pins are numbered as they are made, and count against the resident budget.
    let mut settings = leaf_settings(200.0, 0.0);
    settings.planner.max_resident_cells = 5;
    let mut rig = Rig::new(settings, 8, 1);
    let first = rig.partition.pin_region(bounds);
    let second = rig.partition.pin_region(bounds);
    assert!(first < second);
    let capped = rig.run(&[], 8);
    assert_eq!(capped.cells_in(CellState::Active), 5);
    assert!(!rig.partition.is_region_ready(bounds));
}
