//! WPART-05's gates: the planner looks ahead of a moving source, so a car at 300 km/h never
//! arrives at a cell that is not there yet.

use std::collections::BTreeSet;

use euc_asset_db::AssetId;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_world::{
    payload_kind_hash, ActivationBudget, CellActivator, CellId, CellState, CellStreamer, GridDesc,
    IoEvent, LoadedPayload, MotionModel, PayloadRecord, PlannerConfig, PlannerSource, ScriptedIo,
    SourcePriority, StepProgress, StreamConfig, StreamingPlanner, WorldError, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const ENTITIES: u64 = payload_kind_hash("entities");
/// 300 km/h and 500 km/h, in m/s.
const DRIVE_300: f32 = 83.4;
const FLY_500: f32 = 139.0;
const TICK_HZ: f64 = 60.0;

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 1) | 1)
}

/// An activator that takes `entities` budget per cell, so dense cells cost ticks.
struct Sliced {
    per_cell: u32,
    progress: std::collections::BTreeMap<CellId, u32>,
}

impl CellActivator for Sliced {
    fn activate(
        &mut self,
        cell: CellId,
        _payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        let done = self.progress.entry(cell).or_insert(0);
        let step = (self.per_cell - *done).min(budget.entities_left);
        *done += step;
        budget.entities_left -= step;
        Ok(if *done == self.per_cell {
            StepProgress::Done
        } else {
            StepProgress::Working
        })
    }

    fn deactivate(&mut self, cell: CellId, _budget: &mut ActivationBudget) -> StepProgress {
        self.progress.remove(&cell);
        StepProgress::Done
    }
}

/// `grid_test`: content in every cell of levels 0 and 1 in a square of `half_cells` leaf
/// cells either side of the origin.
fn grid_test(half_cells: u32) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(300);
    let centre = grid.cells_per_side(0) / 2;
    for level in 0..=1u8 {
        let half = half_cells >> level;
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
                        stored_bytes: 20_000,
                        raw_bytes: 60_000,
                    },
                );
                io.insert(asset(cell), 0, [0u8; 4]);
            }
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

fn radii(lookahead_s: f32) -> PlannerConfig {
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = 384.0;
    load_radius_m[1] = 768.0;
    PlannerConfig {
        load_radius_m,
        lookahead_s,
        air_lookahead_s: lookahead_s * 2.0,
        ..PlannerConfig::default()
    }
}

struct Rig {
    planner: StreamingPlanner,
    streamer: CellStreamer,
    io: ScriptedIo,
    activator: Sliced,
    tick: u64,
    examined_max: u32,
}

impl Rig {
    fn new(config: PlannerConfig, half_cells: u32) -> Self {
        let (manifest, mut io) = grid_test(half_cells);
        // A slow disk: 200 to 500 ms a read, out of order.
        io.set_latency(12, 18);
        Self {
            planner: StreamingPlanner::new(config),
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            // 600 entities a cell at 2,000 a tick.
            activator: Sliced {
                per_cell: 600,
                progress: Default::default(),
            },
            tick: 0,
            examined_max: 0,
        }
    }

    fn step(&mut self, source: &PlannerSource) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        let stats = self
            .planner
            .plan(self.tick, std::slice::from_ref(source), &mut self.streamer);
        self.examined_max = self.examined_max.max(stats.examined);
        self.streamer
            .update(self.tick, &mut self.io, &mut self.activator);
    }

    /// Cells with content within their level's load radius of `at` that are not active: what
    /// a player there would see pop in.
    fn missing(&self, at: WorldPos) -> Vec<CellId> {
        let manifest = self.streamer.manifest();
        let grid = manifest.grid();
        let mut missing = Vec::new();
        for (level, radius) in [(0u8, 384.0f64), (1, 768.0)] {
            let size = grid.cell_size_m(level);
            let reach = (radius / size).ceil() as i64 + 2;
            let centre = |v: f64| ((v + grid.world_half_extent_m) / size).floor() as i64;
            let (cx, cy) = (centre(at.0.x), centre(at.0.z));
            for y in cy - reach..=cy + reach {
                for x in cx - reach..=cx + reach {
                    let Some(cell) = CellId::new(level, x.max(0) as u32, y.max(0) as u32, 0) else {
                        continue;
                    };
                    if manifest.find(cell).is_none() {
                        continue;
                    }
                    let b = cell.loose_bounds(grid);
                    let dx = (b.min.0.x - at.0.x).max(at.0.x - b.max.0.x).max(0.0);
                    let dz = (b.min.0.z - at.0.z).max(at.0.z - b.max.0.z).max(0.0);
                    if (dx * dx + dz * dz).sqrt() <= radius
                        && self.streamer.state(cell) != CellState::Active
                    {
                        missing.push(cell);
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        missing
    }
}

/// Where a source is at one moment: position, velocity and acceleration on the ground.
#[derive(Clone, Copy)]
struct Motion {
    at: (f64, f64),
    velocity: (f64, f64),
    acceleration: (f64, f64),
}

fn parked(at: (f64, f64)) -> Motion {
    Motion {
        at,
        velocity: (0.0, 0.0),
        acceleration: (0.0, 0.0),
    }
}

fn ground(m: Motion) -> PlannerSource {
    PlannerSource {
        velocity_m_s: Vec3::new(m.velocity.0 as f32, 0.0, m.velocity.1 as f32),
        acceleration_m_s2: Vec3::new(m.acceleration.0 as f32, 0.0, m.acceleration.1 as f32),
        motion: MotionModel::Ground {
            max_speed_mps: 100.0,
        },
        ..PlannerSource::new(pos(m.at.0, m.at.1), SourcePriority::Player)
    }
}

/// Distance, speed and acceleration along a path `t` seconds after a launch at 10 m/s² (a
/// very quick car) up to 300 km/h.
fn launch(t: f64) -> (f64, f64, f64) {
    let (v, a) = (f64::from(DRIVE_300), 10.0);
    let t_top = v / a;
    if t < t_top {
        (0.5 * a * t * t, a * t, a)
    } else {
        (0.5 * a * t_top * t_top + v * (t - t_top), v, 0.0)
    }
}

/// Drives a path from a standing start. Returns the pop-ins: for each tick, the cells in
/// range that were not active.
fn drive(rig: &mut Rig, ticks: u32, path: impl Fn(f64) -> Motion) -> usize {
    // The world around the start line is loaded before the car moves.
    let start = path(0.0).at;
    for _ in 0..120 {
        rig.step(&ground(parked(start)));
    }
    assert!(rig.missing(pos(start.0, start.1)).is_empty());
    let mut pop_ins = 0;
    for i in 0..=ticks {
        let m = path(f64::from(i) / TICK_HZ);
        rig.step(&ground(m));
        // The first second is not counted: nothing can see a launch from rest coming, so a
        // cell a metre past the radius is asked for when the car moves and arrives after the
        // disk's latency, by which time the car is on it. From then on look-ahead leads.
        if i >= 60 {
            pop_ins += rig.missing(pos(m.at.0, m.at.1)).len();
        }
    }
    pop_ins
}

fn straight(t: f64) -> Motion {
    let (s, v, a) = launch(t);
    Motion {
        at: (-2_500.0 + s, 37.0),
        velocity: (v, 0.0),
        acceleration: (a, 0.0),
    }
}

/// A 1 km radius bend, about 0.7 g at 300 km/h.
fn bend(t: f64) -> Motion {
    let (s, v, a) = launch(t);
    let r = 1_000.0;
    let angle = s / r;
    let (sin, cos) = angle.sin_cos();
    // Along the tangent, plus the pull toward the centre.
    let pull = v * v / r;
    Motion {
        at: (r * sin, r - r * cos),
        velocity: (v * cos, v * sin),
        acceleration: (a * cos - pull * sin, a * sin + pull * cos),
    }
}

#[test]
fn drive_300_in_a_straight_line_has_no_pop_in() {
    let mut rig = Rig::new(radii(4.0), 40);
    // 60 seconds at 300 km/h: 5 km through the grid.
    let pop_ins = drive(&mut rig, 3_600, straight);
    assert_eq!(pop_ins, 0);
    // The planner still looks at a bounded number of cells however fast the source is.
    assert!(rig.examined_max < 1_500, "{}", rig.examined_max);
}

#[test]
fn drive_300_round_a_bend_has_no_pop_in() {
    let mut rig = Rig::new(radii(4.0), 40);
    // Three quarters of a circle.
    let pop_ins = drive(&mut rig, 3_400, bend);
    assert_eq!(pop_ins, 0);
}

#[test]
fn without_look_ahead_the_same_drive_pops() {
    let mut rig = Rig::new(radii(0.0), 40);
    let pop_ins = drive(&mut rig, 1_200, straight);
    // Every cell arrives late by the IO latency: thousands of cell-ticks of missing content.
    assert!(pop_ins > 1_000, "{pop_ins}");
}

#[test]
fn cells_ahead_are_asked_for_with_the_tick_the_source_gets_there() {
    let mut rig = Rig::new(radii(4.0), 40);
    let still = ground(parked((0.0, 37.0)));
    for _ in 0..60 {
        rig.step(&still);
    }
    let before = rig.io.log().len();
    let moving = ground(Motion {
        velocity: (f64::from(DRIVE_300), 0.0),
        ..parked((0.0, 37.0))
    });
    rig.step(&moving);
    let tick = rig.tick;
    let grid = *rig.streamer.manifest().grid();
    let mut asked = 0;
    for event in &rig.io.log()[before..] {
        let IoEvent::Requested { cell, due_tick, .. } = event else {
            continue;
        };
        asked += 1;
        // Every new cell is ahead of the car, not beside or behind it.
        assert!(cell.bounds(&grid).center().0.x > 300.0, "{cell}");
        // Due no later than the four seconds looked ahead.
        let due = due_tick.unwrap();
        assert!(
            due >= tick && due <= tick + 240,
            "{cell} due {due} at {tick}"
        );
        // It is due when the car, at its speed now, comes within the cell's load radius,
        // or up to one look-ahead sample sooner (0.7 s for a leaf, 1.4 s a level up).
        let b = cell.loose_bounds(&grid);
        let radius = if cell.level() == 0 { 384.0 } else { 768.0 };
        let arrives = (1..=240u64)
            .find(|ticks| {
                let x = f64::from(DRIVE_300) * *ticks as f64 / TICK_HZ;
                let dx = (b.min.0.x - x).max(x - b.max.0.x).max(0.0);
                let dz = (b.min.0.z - 37.0).max(37.0 - b.max.0.z).max(0.0);
                (dx * dx + dz * dz).sqrt() <= radius
            })
            .unwrap();
        let lead = (tick + arrives) as i64 - due as i64;
        // Never due later than it is needed.
        assert!(
            (0..=82).contains(&lead),
            "{cell} due {due}, needed {}",
            tick + arrives
        );
    }
    assert!(asked > 10, "{asked}");
}

#[test]
fn a_source_that_stops_lets_go_of_what_was_only_ahead() {
    let mut rig = Rig::new(radii(4.0), 40);
    let still = ground(parked((0.0, 37.0)));
    for _ in 0..60 {
        rig.step(&still);
    }
    let standing: BTreeSet<CellId> = rig.planner.wanted().collect();
    let moving = ground(Motion {
        velocity: (f64::from(DRIVE_300), 0.0),
        ..parked((0.0, 37.0))
    });
    rig.step(&moving);
    let ahead: BTreeSet<CellId> = rig.planner.wanted().collect();
    assert!(ahead.is_superset(&standing) && ahead.len() > standing.len() + 20);
    rig.step(&still);
    let stopped: BTreeSet<CellId> = rig.planner.wanted().collect();
    // What stays is what was there, plus the cells just ahead that the keep margin holds
    // (within a quarter of the radius past it). The rest of the look-ahead is let go.
    assert!(stopped.is_superset(&standing));
    assert!(
        stopped.len() < ahead.len() - 10,
        "{} of {}",
        stopped.len(),
        ahead.len()
    );
    let grid = *rig.streamer.manifest().grid();
    for cell in stopped.difference(&standing) {
        let radius = if cell.level() == 0 { 384.0 } else { 768.0 };
        let b = cell.loose_bounds(&grid);
        let dx = (b.min.0.x - 0.0).max(0.0 - b.max.0.x).max(0.0);
        let dz = (b.min.0.z - 37.0).max(37.0 - b.max.0.z).max(0.0);
        assert!((dx * dx + dz * dz).sqrt() <= radius * 1.25, "{cell}");
    }
}

#[test]
fn a_ground_source_is_not_looked_ahead_faster_than_its_top_speed() {
    let mut fast = Rig::new(radii(4.0), 40);
    let mut capped = Rig::new(radii(4.0), 40);
    let at = |velocity_x: f32| PlannerSource {
        velocity_m_s: Vec3::new(velocity_x, 0.0, 0.0),
        motion: MotionModel::Ground {
            max_speed_mps: DRIVE_300,
        },
        ..PlannerSource::new(pos(0.0, 37.0), SourcePriority::Player)
    };
    fast.step(&at(5_000.0));
    capped.step(&at(DRIVE_300));
    assert_eq!(
        fast.planner.wanted().collect::<Vec<_>>(),
        capped.planner.wanted().collect::<Vec<_>>()
    );
    // Bad numbers look ahead nowhere rather than everywhere.
    let mut wild = Rig::new(radii(4.0), 40);
    let mut still = Rig::new(radii(4.0), 40);
    wild.step(&PlannerSource {
        acceleration_m_s2: Vec3::new(f32::NAN, 0.0, f32::INFINITY),
        ..at(f32::NAN)
    });
    still.step(&at(0.0));
    assert_eq!(
        wild.planner.wanted().collect::<Vec<_>>(),
        still.planner.wanted().collect::<Vec<_>>()
    );
}

#[test]
fn fly_500_through_a_turn_has_no_pop_in() {
    let mut rig = Rig::new(radii(4.0), 48);
    let v = f64::from(FLY_500);
    // A turn of 0.05 rad/s (a 2.8 km radius), inside the 0.08 rad/s the source declares. The
    // aircraft does not report its acceleration: the turn-rate spread has to cover the turn.
    let rate = 0.05;
    let r = v / rate;
    let air = |t: f64| {
        let (sin, cos) = (rate * t).sin_cos();
        PlannerSource {
            velocity_m_s: Vec3::new((v * cos) as f32, 0.0, (v * sin) as f32),
            motion: MotionModel::Air {
                max_speed_mps: 200.0,
                max_turn_rate_rad_s: 0.08,
            },
            ..PlannerSource::new(
                pos(-2_000.0 + r * sin, -2_000.0 + r - r * cos),
                SourcePriority::Player,
            )
        }
    };
    let mut pop_ins = 0;
    for i in 0..1_800u32 {
        let source = air(f64::from(i) / TICK_HZ);
        rig.step(&source);
        // An aircraft is never parked: it flies in, and is measured once the world around
        // where it entered has had time to load.
        if i >= 300 {
            pop_ins += rig.missing(source.position).len();
        }
    }
    assert_eq!(pop_ins, 0);
}

#[test]
fn a_scripted_source_has_its_next_place_ready_before_it_cuts_there() {
    let mut rig = Rig::new(radii(4.0), 48);
    let here = (-2_000.0, -2_000.0);
    let there = (2_500.0, 2_200.0);
    // A cinematic camera that will cut across the map in three seconds.
    for i in 0..180u32 {
        let camera = PlannerSource {
            motion: MotionModel::Scripted,
            future: vec![(3.0 - i as f32 / 60.0, pos(there.0, there.1))],
            ..PlannerSource::new(pos(here.0, here.1), SourcePriority::Cinematic)
        };
        rig.step(&camera);
    }
    // The cut: everything around the new place is already active.
    let cut = PlannerSource::new(pos(there.0, there.1), SourcePriority::Cinematic);
    rig.step(&cut);
    assert!(rig.missing(pos(there.0, there.1)).is_empty());
    // And where the camera was is on its way out.
    for _ in 0..10 {
        rig.step(&cut);
    }
    assert!(!rig.missing(pos(here.0, here.1)).is_empty());
}
