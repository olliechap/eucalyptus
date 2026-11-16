//! WPART-04's gates: the planner wants the cells within the radii, in order, within budgets,
//! and with unlimited IO a source that has stood still for a moment has no hole around it.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_world::{
    payload_kind_hash, ActivationBudget, CellActivator, CellId, CellState, CellStreamer, GridDesc,
    LoadedPayload, PayloadRecord, PlanStats, PlannerConfig, PlannerSource, ScriptedIo,
    SourcePriority, StepProgress, StreamConfig, StreamingPlanner, WorldError, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const ENTITIES: u64 = payload_kind_hash("entities");

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn asset(cell: CellId) -> AssetId {
    AssetId(cell.to_bits() as u128 + 1)
}

/// An activator with nothing to do: every cell activates and deactivates in one call.
struct Instant;

impl CellActivator for Instant {
    fn activate(
        &mut self,
        _cell: CellId,
        _payloads: &[LoadedPayload],
        _budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        Ok(StepProgress::Done)
    }

    fn deactivate(&mut self, _cell: CellId, _budget: &mut ActivationBudget) -> StepProgress {
        StepProgress::Done
    }
}

/// A world with content in every cell of levels 0 to `top` inside a square of `half_cells`
/// leaf cells either side of the origin, each cell `bytes` on disk.
fn world(grid: GridDesc, half_cells: u32, top: u8, bytes: u32) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(1);
    let centre = grid.cells_per_side(0) / 2;
    for level in 0..=top {
        let half = (half_cells >> level).max(1);
        let mid = centre >> level;
        for y in mid - half..mid + half {
            for x in mid - half..mid + half {
                let cell = CellId::new(level, x, y, 0).unwrap();
                builder.add_payload(
                    cell,
                    PayloadRecord {
                        kind: ENTITIES,
                        layer: None,
                        asset: asset(cell),
                        level: 0,
                        stored_bytes: bytes,
                        raw_bytes: bytes,
                    },
                );
                io.insert(asset(cell), 0, [0u8; 4]);
            }
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

struct Rig {
    planner: StreamingPlanner,
    streamer: CellStreamer,
    io: ScriptedIo,
    tick: u64,
    last: PlanStats,
}

impl Rig {
    fn new(config: PlannerConfig, half_cells: u32, top: u8, bytes: u32) -> Self {
        let (manifest, io) = world(GridDesc::default(), half_cells, top, bytes);
        Self {
            planner: StreamingPlanner::new(config),
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            tick: 0,
            last: PlanStats::default(),
        }
    }

    fn step(&mut self, sources: &[PlannerSource]) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.last = self.planner.plan(self.tick, sources, &mut self.streamer);
        self.streamer.update(self.tick, &mut self.io, &mut Instant);
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) {
        for _ in 0..ticks {
            self.step(sources);
        }
    }

    fn wanted(&self) -> BTreeSet<CellId> {
        self.planner.wanted().collect()
    }
}

fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource {
        radius_scale: 1.0,
        ..PlannerSource::new(pos(x, z), SourcePriority::Player)
    }
}

/// Radii for levels 0 and 1 only; nothing always loaded.
fn two_levels(l0: f32, l1: f32) -> PlannerConfig {
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = l0;
    load_radius_m[1] = l1;
    PlannerConfig {
        load_radius_m,
        keep_margin: 0.25,
        ..PlannerConfig::default()
    }
}

/// Every manifest cell of `level` whose loose bounds are within `radius` of `at`, by testing
/// every cell of a window of grid coordinates around `at` that is wider than the radius.
fn in_radius(rig: &Rig, level: u8, at: WorldPos, radius: f64) -> BTreeSet<CellId> {
    let manifest = rig.streamer.manifest();
    let grid = manifest.grid();
    let size = grid.cell_size_m(level);
    let side = i64::from(grid.cells_per_side(level));
    let reach = (radius / size).ceil() as i64 + 2;
    let centre = |v: f64| ((v + grid.world_half_extent_m) / size).floor() as i64;
    let (cx, cy) = (centre(at.0.x), centre(at.0.z));
    let mut found = BTreeSet::new();
    for y in (cy - reach).max(0)..=(cy + reach).min(side - 1) {
        for x in (cx - reach).max(0)..=(cx + reach).min(side - 1) {
            let cell = CellId::new(level, x as u32, y as u32, 0).unwrap();
            if manifest.find(cell).is_none() {
                continue;
            }
            let b = cell.loose_bounds(grid);
            let dx = (b.min.0.x - at.0.x).max(at.0.x - b.max.0.x).max(0.0);
            let dz = (b.min.0.z - at.0.z).max(at.0.z - b.max.0.z).max(0.0);
            if (dx * dx + dz * dz).sqrt() <= radius {
                found.insert(cell);
            }
        }
    }
    found
}

#[test]
fn the_planner_wants_exactly_the_cells_within_each_levels_radius() {
    let mut rig = Rig::new(two_levels(384.0, 768.0), 32, 1, 1_000);
    let at = pos(70.0, -200.0);
    rig.step(&[player(70.0, -200.0)]);
    let mut expected = in_radius(&rig, 0, at, 384.0);
    expected.extend(in_radius(&rig, 1, at, 768.0));
    assert_eq!(rig.wanted(), expected);
    assert_eq!(rig.last.desired as usize, expected.len());
    assert_eq!(rig.last.requested as usize, expected.len());
    assert_eq!((rig.last.deferred, rig.last.released), (0, 0));
    assert!(expected.len() > 60);
    rig.run(&[player(70.0, -200.0)], 5);
    for cell in &expected {
        assert_eq!(rig.streamer.state(*cell), CellState::Active, "{cell}");
    }
    // A second pass changes nothing.
    assert_eq!(rig.last.requested, 0);
    assert_eq!(rig.last.wanted as usize, expected.len());
}

#[test]
fn no_sources_and_bad_sources_want_nothing() {
    let mut rig = Rig::new(two_levels(384.0, 768.0), 16, 1, 1_000);
    rig.step(&[]);
    assert_eq!(rig.last, PlanStats::default());
    let mut bad = player(f64::NAN, 0.0);
    rig.step(&[bad]);
    assert_eq!(rig.last.wanted, 0);
    bad = player(0.0, 0.0);
    bad.radius_scale = f32::NAN;
    rig.step(&[bad]);
    // A NaN scale counts as 1.
    assert_eq!(rig.wanted(), {
        let mut e = in_radius(&rig, 0, pos(0.0, 0.0), 384.0);
        e.extend(in_radius(&rig, 1, pos(0.0, 0.0), 768.0));
        e
    });
    // A source outside the world wants only what its radius still reaches.
    let far = player(1.0e7, 0.0);
    rig.run(&[far], 3);
    assert_eq!(rig.last.wanted, 0);
}

#[test]
fn radius_scale_grows_and_shrinks_the_set() {
    let mut rig = Rig::new(two_levels(384.0, -1.0), 32, 0, 1_000);
    let mut source = player(0.0, 0.0);
    source.radius_scale = 2.0;
    rig.step(std::slice::from_ref(&source));
    assert_eq!(rig.wanted(), in_radius(&rig, 0, pos(0.0, 0.0), 768.0));
    source.radius_scale = 0.0;
    rig.step(std::slice::from_ref(&source));
    // Radius 0 still wants the cells the source stands in (loose bounds overlap).
    assert_eq!(rig.wanted(), in_radius(&rig, 0, pos(0.0, 0.0), 0.0));
    assert_eq!(rig.wanted().len(), 4);
}

#[test]
fn a_cell_is_kept_until_it_is_past_the_margin() {
    let mut rig = Rig::new(two_levels(384.0, -1.0), 64, 0, 1_000);
    rig.step(&[player(0.0, 0.0)]);
    let before = rig.wanted();
    // 100 m east: cells behind are past 384 m but within 480 m, so they stay.
    rig.step(&[player(100.0, 0.0)]);
    assert_eq!(rig.last.released, 0);
    assert!(rig.last.requested > 0);
    assert!(rig.wanted().is_superset(&before));
    // Back again: nothing is asked for and nothing released. No thrash.
    rig.step(&[player(0.0, 0.0)]);
    assert_eq!((rig.last.requested, rig.last.released), (0, 0));
    // Far enough, the cells behind go; what is left is within the keep radius.
    rig.step(&[player(400.0, 0.0)]);
    assert!(rig.last.released > 0);
    let keep = in_radius(&rig, 0, pos(400.0, 0.0), 480.0);
    let load = in_radius(&rig, 0, pos(400.0, 0.0), 384.0);
    assert!(rig.wanted().is_subset(&keep));
    assert!(rig.wanted().is_superset(&load));
}

#[test]
fn levels_with_an_infinite_radius_are_always_loaded() {
    let mut config = two_levels(384.0, -1.0);
    config.load_radius_m[2] = f32::INFINITY;
    let mut rig = Rig::new(config, 32, 2, 1_000);
    // No source at all: the always-loaded level is still wanted.
    rig.step(&[]);
    let all_l2: BTreeSet<CellId> = rig
        .streamer
        .manifest()
        .level_range(2)
        .map(|i| rig.streamer.manifest().cell(i).unwrap().id)
        .collect();
    assert_eq!(all_l2.len(), 256);
    assert_eq!(rig.wanted(), all_l2);
    rig.run(&[player(0.0, 0.0)], 5);
    assert!(rig.wanted().is_superset(&all_l2));
    rig.run(&[], 3);
    assert_eq!(rig.wanted(), all_l2);
}

#[test]
fn the_in_flight_budget_holds_back_all_but_the_cells_under_the_source() {
    let mut config = two_levels(384.0, -1.0);
    // Room for three 1,000-byte cells in flight.
    config.stream_inflight_bytes = 3_000;
    let mut rig = Rig::new(config, 32, 0, 1_000);
    rig.io.set_latency(1_000, 0);
    let source = player(10.0, 10.0);
    rig.step(std::slice::from_ref(&source));
    let total = in_radius(&rig, 0, pos(10.0, 10.0), 384.0).len() as u32;
    // The four cells whose loose bounds hold the source go regardless, and they alone fill
    // the budget.
    assert_eq!(rig.last.requested, 4);
    assert_eq!(rig.last.deferred, total - 4);
    assert_eq!(rig.streamer.in_flight_bytes(), 4_000);
    for cell in in_radius(&rig, 0, pos(10.0, 10.0), 0.0) {
        assert!(rig.wanted().contains(&cell));
    }
    // Nothing more while the reads are out.
    rig.run(std::slice::from_ref(&source), 10);
    assert_eq!(rig.last.requested, 0);
    assert_eq!(rig.wanted().len(), 4);
}

#[test]
fn new_cells_are_asked_for_nearest_first_as_reads_come_back() {
    let mut config = two_levels(384.0, -1.0);
    config.stream_inflight_bytes = 2_500;
    let mut rig = Rig::new(config, 32, 0, 1_000);
    rig.io.set_latency(1, 0);
    let source = player(10.0, 10.0);
    let total = in_radius(&rig, 0, pos(10.0, 10.0), 384.0).len();
    let grid = *rig.streamer.manifest().grid();
    let distance = |cell: &CellId| {
        let b = cell.loose_bounds(&grid);
        let dx = (b.min.0.x - 10.0).max(10.0 - b.max.0.x).max(0.0);
        let dz = (b.min.0.z - 10.0).max(10.0 - b.max.0.z).max(0.0);
        (dx * dx + dz * dz).sqrt()
    };
    // The distance of the cells asked for, tick by tick.
    let mut asked: Vec<Vec<f64>> = Vec::new();
    let mut order: Vec<CellId> = Vec::new();
    for _ in 0..200 {
        let before = rig.wanted();
        rig.step(std::slice::from_ref(&source));
        let new: Vec<CellId> = rig.wanted().difference(&before).copied().collect();
        if !new.is_empty() {
            asked.push(new.iter().map(distance).collect());
            order.extend(new);
        }
    }
    assert_eq!(order.len(), total);
    // Held back by the budget, the cells came over many ticks, and no cell asked for in a
    // later tick is nearer than one asked for in an earlier tick.
    assert!(asked.len() > 10, "{}", asked.len());
    for pair in asked.windows(2) {
        let earlier = pair[0].iter().copied().fold(0.0, f64::max);
        let later = pair[1].iter().copied().fold(f64::INFINITY, f64::min);
        assert!(later >= earlier - 1.0e-6, "{asked:?}");
    }
    for cell in &order {
        assert_eq!(rig.streamer.state(*cell), CellState::Active);
    }
}

#[test]
fn the_resident_budget_caps_the_wanted_cells() {
    let mut config = two_levels(384.0, -1.0);
    config.max_resident_cells = 10;
    let mut rig = Rig::new(config, 32, 0, 1_000);
    let source = player(10.0, 10.0);
    rig.run(std::slice::from_ref(&source), 10);
    assert_eq!(rig.wanted().len(), 10);
    assert!(rig.last.deferred > 0);
    // The ten are the nearest ten.
    let near = in_radius(&rig, 0, pos(10.0, 10.0), 64.0);
    assert!(rig.wanted().is_superset(&near));
    // Moving on releases cells behind and takes up cells ahead, still within the cap, and the
    // cells under the source are always there.
    for step in 1..40 {
        let x = 10.0 + f64::from(step) * 40.0;
        rig.step(&[player(x, 10.0)]);
        assert!(rig.wanted().len() <= 10, "{}", rig.wanted().len());
        for cell in in_radius(&rig, 0, pos(x, 10.0), 0.0) {
            assert!(rig.wanted().contains(&cell), "step {step}");
        }
    }
}

#[test]
fn a_player_is_served_before_a_camera_or_an_editor() {
    let mut config = two_levels(128.0, -1.0);
    config.stream_inflight_bytes = 1;
    let mut rig = Rig::new(config, 64, 0, 1_000);
    rig.io.set_latency(2, 0);
    let editor = PlannerSource {
        radius_scale: 1.0,
        ..PlannerSource::new(pos(-3_000.0, 10.0), SourcePriority::Editor)
    };
    let camera = PlannerSource {
        radius_scale: 1.0,
        ..PlannerSource::new(pos(3_000.0, 10.0), SourcePriority::Camera)
    };
    let sources = [editor, camera, player(10.0, 10.0)];
    let near = |rig: &Rig, x: f64| -> usize {
        let grid = rig.streamer.manifest().grid();
        rig.wanted()
            .iter()
            .filter(|c| (c.bounds(grid).center().0.x - x).abs() < 1_000.0)
            .count()
    };
    // First tick: the cells under each source go at once (they ignore the budget).
    rig.step(&sources);
    assert_eq!(
        (near(&rig, 10.0), near(&rig, 3_000.0), near(&rig, -3_000.0)),
        (4, 4, 4)
    );
    // With one cell let through at a time, the player's ring fills first, then the camera's,
    // then the editor's.
    let rings = [10.0, 3_000.0, -3_000.0].map(|x| in_radius(&rig, 0, pos(x, 10.0), 128.0).len());
    let mut filled_at = [0u64; 3];
    for _ in 0..400 {
        rig.step(&sources);
        for (i, x) in [10.0, 3_000.0, -3_000.0].into_iter().enumerate() {
            if filled_at[i] == 0 && near(&rig, x) == rings[i] {
                filled_at[i] = rig.tick;
            }
        }
    }
    assert!(filled_at.iter().all(|&t| t > 0), "{filled_at:?}");
    assert!(
        filled_at[0] < filled_at[1] && filled_at[1] < filled_at[2],
        "{filled_at:?}"
    );
}

#[test]
fn planning_cost_does_not_grow_with_the_world() {
    // The same source and radii over a small and a large world examine the same cells.
    let config = two_levels(384.0, 768.0);
    let mut small = Rig::new(config, 16, 1, 1_000);
    let mut large = Rig::new(config, 128, 1, 1_000);
    assert!(
        large.streamer.manifest().cell_count() > 50 * small.streamer.manifest().cell_count() / 2
    );
    small.step(&[player(5.0, 5.0)]);
    large.step(&[player(5.0, 5.0)]);
    assert_eq!(small.last.examined, large.last.examined);
    assert_eq!(small.last.desired, large.last.desired);
    // (2 × (480 + 64) / 128 + 1)² for L0 and (2 × (960 + 128) / 256 + 1)² for L1, at most.
    assert!(large.last.examined <= 100 + 100, "{}", large.last.examined);
}

/// The hole gate (module spec, Testing): on unlimited IO, once a source has been at a place
/// for the few ticks a cell takes to walk its states, every cell with content within the
/// radius is `Active`. A source that keeps moving needs look-ahead for the same promise;
/// that is WPART-05.
#[test]
fn ten_thousand_random_paths_leave_no_hole() {
    let (manifest, io) = world(GridDesc::default(), 48, 1, 1_000);
    // One world for every path. Unlimited IO: every read is back on the next poll, and a
    // whole cell activates in one tick.
    let mut rig = Rig {
        // Small radii keep 10,000 paths quick; the property does not depend on their size.
        planner: StreamingPlanner::new(two_levels(150.0, 300.0)),
        streamer: CellStreamer::new(
            manifest,
            StreamConfig {
                activate_slice_entities: u32::MAX,
                ..StreamConfig::default()
            },
        ),
        io,
        tick: 0,
        last: PlanStats::default(),
    };
    let mut rng = Rng::stream(0x401E, StreamId(4));
    let mut checks = 0u32;
    for path in 0..10_000u32 {
        // Each path starts somewhere new: a teleport from wherever the last one ended.
        let mut at = ((rng.f64() - 0.5) * 8_000.0, (rng.f64() - 0.5) * 8_000.0);
        for _ in 0..3 {
            // Walk, drive or teleport to the next stop, planning every tick on the way.
            let stride = [1.5, 40.0, 4_000.0][rng.range_u32(0..3) as usize];
            for _ in 0..rng.range_u32(1..12) {
                at.0 += (rng.f64() - 0.5) * 2.0 * stride;
                at.1 += (rng.f64() - 0.5) * 2.0 * stride;
                rig.step(&[player(at.0, at.1)]);
            }
            // Stand for the eight ticks a cell can need: three to finish leaving if it was on
            // its way out, then requested, loaded, activating, active.
            rig.run(&[player(at.0, at.1)], 8);
            let here = pos(at.0, at.1);
            for (level, radius) in [(0u8, 150.0), (1, 300.0)] {
                for cell in in_radius(&rig, level, here, radius) {
                    assert_eq!(
                        rig.streamer.state(cell),
                        CellState::Active,
                        "path {path}: {cell} is a hole at {at:?}"
                    );
                    checks += 1;
                }
            }
            // And nothing past the keep radius is still held.
            let keep: BTreeSet<CellId> = in_radius(&rig, 0, here, 187.5)
                .union(&in_radius(&rig, 1, here, 375.0))
                .copied()
                .collect();
            assert!(rig.wanted().is_subset(&keep), "path {path}");
        }
    }
    assert!(checks > 300_000, "{checks}");
}
