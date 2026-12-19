//! WPART-30: the partition answers memory pressure. At Hard it gives up the cells kept only by
//! the keep margin and halts prefetch; at Critical it also lets go of cells held for their
//! proxy. A pinned cell, or one a source is in range of, is never released for pressure, and
//! the same sources and levels give the same loads and evictions.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_memory::PressureLevel;
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellState, CellTransition, GridDesc, HlodConfig, HlodDesc,
    MotionModel, PartitionRole, PartitionSettings, PayloadRecord, PlannerSource, PressureInput,
    ScriptedIo, SourcePriority, StreamingStats, WorldManifest, WorldPartition, ENTITIES_KIND,
    HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
}

impl Component for Prop {}

const ENTITIES: u64 = payload_kind_hash(ENTITIES_KIND);
const LOAD_R: f64 = 200.0;

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn content_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 1)
}

fn desc_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 2)
}

fn mesh_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 3)
}

fn record(kind: u64, asset: AssetId, bytes: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes,
        raw_bytes: bytes,
    }
}

/// A square of leaf cells around the origin with two props each, and, with `proxies`, an HLOD
/// proxy on every level-1 cell over them.
fn town(half_cells: u32, proxies: bool) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(30);
    let centre = grid.cells_per_side(0) / 2;
    for y in centre - half_cells..centre + half_cells {
        for x in centre - half_cells..centre + half_cells {
            let cell = CellId::new(0, x, y, 0).unwrap();
            let mut payload = EntityPayloadBuilder::new();
            for i in 0..2u32 {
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
                record(ENTITIES, content_asset(cell), bytes.len() as u32),
            );
            builder.include_height(cell, -2.0, 30.0);
            io.insert(content_asset(cell), 0, bytes);
        }
    }
    if proxies {
        let (half, mid) = (half_cells >> 1, centre >> 1);
        for y in mid - half..mid + half {
            for x in mid - half..mid + half {
                let cell = CellId::new(1, x, y, 0).unwrap();
                let desc = HlodDesc {
                    cell,
                    mesh: mesh_asset(cell),
                    source_count: 4,
                    triangle_count: 12,
                    error_m: 0.5,
                    bounds_min: [-100.0, 0.0, -100.0],
                    bounds_max: [100.0, 30.0, 100.0],
                    materials: vec![AssetId::NONE],
                    impostors: Vec::new(),
                    atlas: AssetId::NONE,
                    atlas_px: 0,
                    emissive_scale: 0.0,
                };
                let bytes = desc.encode().unwrap();
                builder.add_payload(
                    cell,
                    record(HLOD_DESC_KIND, desc_asset(cell), bytes.len() as u32),
                );
                builder.add_payload(cell, record(HLOD_MESH_KIND, mesh_asset(cell), 2_000));
                io.insert(desc_asset(cell), 0, bytes);
                io.insert(mesh_asset(cell), 0, vec![7u8; 16]);
            }
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

fn settings(lookahead_s: f32) -> PartitionSettings {
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.planner.load_radius_m = [-1.0; 16];
    settings.planner.load_radius_m[0] = LOAD_R as f32;
    settings.planner.keep_margin = 0.5;
    settings.planner.lookahead_s = lookahead_s;
    settings.hlod.radius_m = [-1.0; 16];
    settings
}

fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(pos(x, z), SourcePriority::Player)
}

struct Rig {
    partition: WorldPartition,
    io: ScriptedIo,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(settings: PartitionSettings, half_cells: u32, proxies: bool) -> Self {
        let (manifest, io) = town(half_cells, proxies);
        let mut world = World::new(WorldDesc::default());
        world.register_reflect::<Prop>();
        let mut partition = WorldPartition::with_settings(manifest, &settings).unwrap();
        // These tests set the level themselves; the process's memory is not read.
        partition.set_pressure_input(PressureInput::Fixed(PressureLevel::Ok));
        Self {
            partition,
            io,
            world,
            tick: 0,
        }
    }

    fn set(&mut self, level: PressureLevel) {
        self.partition
            .set_pressure_input(PressureInput::Fixed(level));
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) -> StreamingStats {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            self.partition
                .update_with_sources(self.tick, sources, &mut self.world, &mut self.io);
        }
        self.partition.stats()
    }

    fn active(&self) -> BTreeSet<CellId> {
        self.partition.cells_in_state(CellState::Active).collect()
    }

    fn distance(&self, cell: CellId, at: WorldPos) -> f64 {
        let b = cell.loose_bounds(self.partition.manifest().grid());
        let dx = (b.min.0.x - at.0.x).max(at.0.x - b.max.0.x).max(0.0);
        let dz = (b.min.0.z - at.0.z).max(at.0.z - b.max.0.z).max(0.0);
        (dx * dx + dz * dz).sqrt()
    }

    /// Active cells within the load radius of `at`, and the rest.
    fn split(&self, at: WorldPos) -> (BTreeSet<CellId>, BTreeSet<CellId>) {
        self.active()
            .into_iter()
            .partition(|cell| self.distance(*cell, at) <= LOAD_R)
    }
}

#[test]
fn hard_gives_up_the_keep_margin_and_nothing_else() {
    let mut rig = Rig::new(settings(0.0), 12, false);
    let pinned = DAabb {
        min: pos(-900.0, -900.0),
        max: pos(-800.0, -800.0),
    };
    let pin = rig.partition.pin_region(pinned);
    rig.run(&[player(64.0, 64.0)], 30);
    // Step 70 m: the cells behind are past the load radius and inside the margin.
    let there = pos(134.0, 64.0);
    let sources = [player(134.0, 64.0)];
    let ok = rig.run(&sources, 30);
    let (in_range, beyond) = rig.split(there);
    let pinned_cells: BTreeSet<CellId> = beyond
        .iter()
        .copied()
        // Past the keep radius: only the pin keeps them.
        .filter(|cell| rig.distance(*cell, there) > LOAD_R * 1.5)
        .collect();
    let margin: BTreeSet<CellId> = beyond.difference(&pinned_cells).copied().collect();
    assert!(!margin.is_empty());
    assert!(!pinned_cells.is_empty());
    assert!(rig.partition.is_region_ready(pinned));
    assert_eq!(ok.cells_shed_on_pressure, 0);
    // Soft changes nothing.
    rig.set(PressureLevel::Soft);
    rig.run(&sources, 10);
    assert_eq!(rig.split(there), (in_range.clone(), beyond.clone()));

    rig.set(PressureLevel::Hard);
    let hard = rig.run(&sources, 20);
    assert_eq!(hard.pressure, PressureLevel::Hard);
    assert_eq!(hard.cells_shed_on_pressure, margin.len() as u64);
    for cell in &margin {
        assert_eq!(rig.partition.cell_state(*cell), CellState::Unloaded);
    }
    // Every cell in range of the source, and every pinned cell, stayed active throughout.
    let (still_in_range, still_beyond) = rig.split(there);
    assert_eq!(still_in_range, in_range);
    assert_eq!(still_beyond, pinned_cells);
    assert!(rig.partition.is_region_ready(pinned));
    assert_eq!(hard.pop_ins_now, 0);

    // Critical is Hard and more; it still never takes a pinned cell or one in range.
    rig.set(PressureLevel::Critical);
    rig.run(&sources, 20);
    assert_eq!(rig.split(there), (in_range.clone(), pinned_cells.clone()));
    // Back to Ok: the margin is not brought back, since nothing is in range of it.
    rig.set(PressureLevel::Ok);
    let after = rig.run(&sources, 20);
    assert_eq!(rig.split(there), (in_range, pinned_cells));
    assert_eq!(after.cells_shed_on_pressure, margin.len() as u64);
    assert!(rig.partition.unpin(pin));
}

#[test]
fn under_hard_a_source_pacing_on_a_boundary_keeps_what_it_is_in_range_of() {
    let mut rig = Rig::new(settings(0.0), 8, false);
    rig.set(PressureLevel::Hard);
    for step in 0..40u32 {
        let x = if step % 2 == 0 { 60.0 } else { 70.0 };
        let at = pos(x, 64.0);
        rig.run(&[player(x, 64.0)], 3);
        // Whatever settles, nothing within the load radius is ever let go for pressure.
        let wanted: BTreeSet<CellId> = rig.partition.planner().wanted().collect();
        for cell in rig.active() {
            assert!(
                rig.distance(cell, at) > LOAD_R || wanted.contains(&cell),
                "{cell}"
            );
        }
        for cell in rig.partition.cells_in_state(CellState::Deactivating) {
            assert!(rig.distance(cell, at) > LOAD_R, "{cell}");
        }
    }
}

fn moving(x: f64) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(40.0, 0.0, 0.0),
        motion: MotionModel::Ground {
            max_speed_mps: 60.0,
        },
        ..player(x, 10.0)
    }
}

#[test]
fn prefetch_halts_at_hard_and_resumes_at_ok() {
    let wanted_ahead = |rig: &Rig, x: f64| {
        rig.partition
            .planner()
            .wanted()
            .filter(|cell| rig.distance(*cell, pos(x, 10.0)) > LOAD_R * 1.5)
            .count()
    };
    // At Ok a moving source wants cells far ahead of it.
    let mut rig = Rig::new(settings(4.0), 16, false);
    rig.run(&[moving(-900.0)], 1);
    assert!(wanted_ahead(&rig, -900.0) > 0);

    // At Hard from the start, it wants nothing it is not in range of.
    let mut rig = Rig::new(settings(4.0), 16, false);
    rig.set(PressureLevel::Hard);
    let mut x = -900.0;
    let mut held = 0;
    for _ in 0..20 {
        let stats = rig.run(&[moving(x)], 1);
        assert_eq!(wanted_ahead(&rig, x), 0);
        held = stats.prefetch_held_on_pressure;
        x += 1.0;
    }
    assert!(held > 0);
    // Back to Ok, the look-ahead asks again.
    rig.set(PressureLevel::Ok);
    rig.run(&[moving(x)], 1);
    assert!(wanted_ahead(&rig, x) > 0);
    // What was asked for before Hard stays asked for: a source is on its way to it.
    let before: BTreeSet<CellId> = rig.partition.planner().wanted().collect();
    rig.set(PressureLevel::Hard);
    rig.run(&[moving(x)], 1);
    let during: BTreeSet<CellId> = rig.partition.planner().wanted().collect();
    assert!(
        before.is_subset(&during),
        "{:?}",
        before.difference(&during)
    );
}

/// A rig whose level-1 proxy above `here` never finishes loading until the test lets it, with
/// the source standing on its leaves for 20 ticks; the rig and the leaves.
fn held_for_a_stalled_proxy() -> (Rig, CellId, Vec<CellId>) {
    let mut settings = settings(0.0);
    settings.hlod = HlodConfig {
        radius_m: {
            let mut radius_m = [-1.0f32; 16];
            radius_m[1] = 900.0;
            radius_m
        },
        min_screen_ratio: 0.0,
        ..HlodConfig::default()
    };
    settings.planner.load_radius_m[0] = 100.0;
    settings.planner.keep_margin = 0.0;
    let mut rig = Rig::new(settings, 8, true);
    let grid = *rig.partition.manifest().grid();
    let leaf = CellId::from_world(pos(128.0, 128.0), 0, &grid);
    let l1 = leaf.parent().unwrap();
    // The proxy's reads never come back, so the leaves must be held when the source leaves.
    rig.io.set_stalled(desc_asset(l1), true);
    rig.run(&[player(128.0, 128.0)], 20);
    let leaves: Vec<CellId> = l1.children().collect();
    assert!(leaves
        .iter()
        .all(|c| rig.partition.cell_state(*c) == CellState::Active));
    (rig, l1, leaves)
}

#[test]
fn hard_keeps_a_cell_held_for_its_proxy() {
    let (mut rig, _, leaves) = held_for_a_stalled_proxy();
    rig.set(PressureLevel::Hard);
    let hard = rig.run(&[player(628.0, 128.0)], 40);
    for leaf in &leaves {
        assert_eq!(rig.partition.cell_state(*leaf), CellState::Active, "{leaf}");
    }
    assert!(hard.held >= 4);
    assert_eq!(hard.holds_dropped_on_pressure, 0);
}

/// WPART-33: at Critical a cell held while its proxy is still loading stays loaded (no
/// resident representative exists, invariant 2); once the proxy is resident the hold is only
/// for its fade, and Critical drops that.
#[test]
fn critical_keeps_a_cell_whose_proxy_is_loading_and_drops_a_fade_hold() {
    let (mut rig, l1, leaves) = held_for_a_stalled_proxy();
    let aside = [player(628.0, 128.0)];
    rig.set(PressureLevel::Critical);
    let loading = rig.run(&aside, 40);
    assert_eq!(loading.pressure, PressureLevel::Critical);
    for leaf in &leaves {
        assert_eq!(rig.partition.cell_state(*leaf), CellState::Active, "{leaf}");
    }
    assert!(loading.held >= 4);
    assert_eq!(loading.holds_dropped_on_pressure, 0);
    assert!(!rig.partition.hlod().is_resident(l1));

    // The proxy's reads come back: it becomes resident and starts to fade in, so the leaves'
    // hold is now a fade hold, which Critical lets go.
    rig.io.set_stalled(desc_asset(l1), false);
    let mut dropped = 0;
    for _ in 0..40 {
        let stats = rig.run(&aside, 1);
        dropped = stats.holds_dropped_on_pressure;
        // No leaf leaves Active before its proxy is resident.
        if leaves
            .iter()
            .any(|c| rig.partition.cell_state(*c) != CellState::Active)
        {
            assert!(rig.partition.hlod().is_resident(l1));
        }
    }
    for leaf in &leaves {
        assert_eq!(
            rig.partition.cell_state(*leaf),
            CellState::Unloaded,
            "{leaf}"
        );
    }
    assert!(dropped >= 4);
}

/// One drive with the level changing on a fixed schedule; its timeline and stats.
fn drive() -> (Vec<CellTransition>, StreamingStats) {
    let mut rig = Rig::new(settings(4.0), 16, false);
    rig.io.set_latency(4, 3);
    let levels = [
        PressureLevel::Ok,
        PressureLevel::Hard,
        PressureLevel::Soft,
        PressureLevel::Critical,
        PressureLevel::Ok,
    ];
    let mut x = -1_000.0;
    for (i, level) in levels.iter().cycle().take(25).enumerate() {
        rig.set(*level);
        for _ in 0..10 {
            x += 7.0;
            let mut source = moving(x);
            source.position.0.z = 10.0 + f64::from(i as u32) * 3.0;
            rig.run(&[source], 1);
        }
    }
    (rig.partition.timeline().collect(), rig.partition.stats())
}

#[test]
fn the_same_sources_and_levels_give_the_same_loads_and_evictions() {
    let (first, first_stats) = drive();
    let (second, second_stats) = drive();
    assert!(first_stats.cells_shed_on_pressure > 0);
    assert!(first_stats.prefetch_held_on_pressure > 0);
    assert_eq!(first, second);
    assert_eq!(first_stats, second_stats);
}
