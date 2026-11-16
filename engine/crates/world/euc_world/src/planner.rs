//! Streaming sources and the planner (WPART-04): which cells are wanted, in what order, within
//! which budgets.
//!
//! Once a tick the planner looks at every [`PlannerSource`] (a player, a camera, a server-side
//! player), finds the cells of each level within that level's load radius, and tells the
//! [`CellStreamer`] which cells are wanted. New wants are issued nearest first, highest
//! priority first, and stop when the bytes in flight or the resident cell count reach their
//! budgets; the cell a source stands in is never held back. A wanted cell is kept until it is
//! outside the load radius by a margin, so a source pacing on a boundary does not thrash; when
//! the resident budget is full, the farthest cells give way to nearer ones.
//!
//! The work is proportional to the cells within the radii, never to the size of the world:
//! each level's candidates come from [`GridDesc::cell_range`] around the source, and each is
//! one binary search in the manifest (module rule 6). Levels whose radius is infinite are
//! always loaded; they are listed once, when the planner first runs.
//!
//! There is no prediction yet: sources are taken where they are (WPART-05 adds look-ahead and
//! due ticks), and no HLOD: a cell is wanted in full or not at all (WPART-09).

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Component, World};
use euc_math::{DAabb, DVec3, Vec3, WorldPos};

use crate::{CellId, CellStreamer, DataLayerId, GridDesc, SourcePriority};

/// How a source moves, for look-ahead (WPART-05). The planner does not read it yet.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MotionModel {
    Static,
    Ground {
        max_speed_mps: f32,
    },
    Air {
        max_speed_mps: f32,
        max_turn_rate_rad_s: f32,
    },
}

/// Marks an entity the world streams around: a player's pawn or vehicle, a camera, a
/// cinematic, a server-side player.
///
/// The component carries its own position and velocity, written each tick by whoever moves
/// the entity. World partition sits below nothing that owns transforms (physics has no crate
/// edge to it, and a camera is no physics body), so it reads the position from here.
#[derive(Clone, PartialEq, Debug)]
pub struct StreamingSource {
    pub position: WorldPos,
    pub velocity_m_s: Vec3,
    pub priority: SourcePriority,
    pub motion: MotionModel,
    /// Multiplies every level's load radius for this source.
    pub radius_scale: f32,
    /// Data layers this source needs loaded besides the world's active ones (a mission's).
    pub layers: Vec<DataLayerId>,
}

impl Component for StreamingSource {}

impl StreamingSource {
    /// A static source at `position` with the default radii.
    pub fn new(position: WorldPos, priority: SourcePriority) -> Self {
        Self {
            position,
            velocity_m_s: Vec3::new(0.0, 0.0, 0.0),
            priority,
            motion: MotionModel::Static,
            radius_scale: 1.0,
            layers: Vec::new(),
        }
    }

    /// What the planner reads of this source.
    pub fn planner_source(&self) -> PlannerSource {
        PlannerSource {
            position: self.position,
            priority: self.priority,
            radius_scale: self.radius_scale,
        }
    }
}

/// One source as the planner sees it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlannerSource {
    pub position: WorldPos,
    pub priority: SourcePriority,
    pub radius_scale: f32,
}

/// Collects every [`StreamingSource`] in `world` into `out` (cleared first). The planner's
/// result does not depend on the order.
pub fn gather_sources(world: &mut World, out: &mut Vec<PlannerSource>) {
    out.clear();
    let mut query = world.query::<&StreamingSource>();
    out.extend(query.iter(world).map(StreamingSource::planner_source));
}

/// The planner's radii and budgets.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlannerConfig {
    /// Load radius of each level, in metres, from a source to a cell's loose bounds on the
    /// ground plane. `f32::INFINITY` keeps the whole level loaded.
    pub load_radius_m: [f32; 16],
    /// A wanted cell is kept until it is beyond its load radius times `1 + keep_margin`.
    pub keep_margin: f32,
    /// Most cells wanted at once (`world.max_resident_cells`). The cells under a source are
    /// wanted even past it.
    pub max_resident_cells: u32,
    /// New cells are not asked for while this many stored bytes are in flight
    /// (`world.stream_inflight_mb`).
    pub stream_inflight_bytes: u64,
}

impl Default for PlannerConfig {
    /// The module spec's table: 384 m, 768 m, 1.5 km and 3 km for L0 to L3, and L4 and above
    /// always loaded; a quarter of the radius as keep margin; 6,000 cells; 512 MiB in flight.
    fn default() -> Self {
        let mut load_radius_m = [f32::INFINITY; 16];
        load_radius_m[..4].copy_from_slice(&[384.0, 768.0, 1_536.0, 3_072.0]);
        Self {
            load_radius_m,
            keep_margin: 0.25,
            max_resident_cells: 6_000,
            stream_inflight_bytes: 512 * 1024 * 1024,
        }
    }
}

/// What one [`StreamingPlanner::plan`] call did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PlanStats {
    /// Grid cells looked up in the manifest this tick.
    pub examined: u32,
    /// Cells inside a load radius (or always loaded) that have content.
    pub desired: u32,
    /// Cells newly wanted this tick.
    pub requested: u32,
    /// Cells within a load radius held back by a budget; they are tried again next tick.
    pub deferred: u32,
    /// Cells no longer wanted this tick.
    pub released: u32,
    /// Cells wanted after this tick.
    pub wanted: u32,
}

/// How good a reason there is to load a cell: lower sorts first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Score {
    /// 0 when a source is inside the cell's loose bounds, else 1.
    not_under_source: u8,
    priority: u8,
    /// Distance from the nearest source, in millimetres.
    distance_mm: u64,
}

fn priority_rank(priority: SourcePriority) -> u8 {
    match priority {
        SourcePriority::Player | SourcePriority::Server => 0,
        SourcePriority::Cinematic => 1,
        SourcePriority::Camera => 2,
        SourcePriority::Editor => 3,
    }
}

/// Distance on the ground plane from `pos` to `bounds`; 0 inside.
fn ground_distance(pos: WorldPos, bounds: DAabb) -> f64 {
    let dx = (bounds.min.0.x - pos.0.x)
        .max(pos.0.x - bounds.max.0.x)
        .max(0.0);
    let dz = (bounds.min.0.z - pos.0.z)
        .max(pos.0.z - bounds.max.0.z)
        .max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// Decides each tick which cells a [`CellStreamer`] should hold.
#[derive(Clone, Debug)]
pub struct StreamingPlanner {
    config: PlannerConfig,
    /// The cells this planner has asked for and not released.
    wanted: BTreeSet<CellId>,
    /// Cells of always-loaded levels, listed on the first plan.
    always: Option<Vec<CellId>>,
    /// Scratch, reused between ticks: every cell within a keep radius this tick, with its best
    /// score and whether it is also within a load radius.
    near: BTreeMap<CellId, (Score, bool)>,
    queue: Vec<(Score, CellId)>,
    target: BTreeSet<CellId>,
}

impl StreamingPlanner {
    pub fn new(config: PlannerConfig) -> Self {
        Self {
            config,
            wanted: BTreeSet::new(),
            always: None,
            near: BTreeMap::new(),
            queue: Vec::new(),
            target: BTreeSet::new(),
        }
    }

    pub fn config(&self) -> &PlannerConfig {
        &self.config
    }

    /// The cells the planner currently asks for, ascending.
    pub fn wanted(&self) -> impl ExactSizeIterator<Item = CellId> + '_ {
        self.wanted.iter().copied()
    }

    /// One planning pass at `tick` for `sources`, applied to `streamer` with `set_wanted`.
    /// Call it before the streamer's `update` for the tick.
    pub fn plan<B: AsRef<[u8]>>(
        &mut self,
        tick: u64,
        sources: &[PlannerSource],
        streamer: &mut CellStreamer<B>,
    ) -> PlanStats {
        let mut stats = PlanStats::default();
        let grid = *streamer.manifest().grid();
        self.near.clear();

        // Always-loaded levels: every cell of the level, found once. They stand in for
        // everything below them, so they rank ahead of all but the cells under a source.
        if self.always.is_none() {
            let manifest = streamer.manifest();
            let mut always = Vec::new();
            for level in 0..grid.levels {
                if self.config.load_radius_m[usize::from(level)] == f32::INFINITY {
                    always.extend(
                        manifest
                            .level_range(level)
                            .filter_map(|i| manifest.cell(i))
                            .map(|record| record.id),
                    );
                }
            }
            self.always = Some(always);
        }
        let standing = Score {
            not_under_source: 1,
            priority: 0,
            distance_mm: 0,
        };
        for &cell in self.always.iter().flatten() {
            self.near.insert(cell, (standing, true));
        }

        for source in sources {
            if !(source.position.0.x.is_finite() && source.position.0.z.is_finite()) {
                continue;
            }
            let scale = if source.radius_scale.is_finite() {
                f64::from(source.radius_scale.max(0.0))
            } else {
                1.0
            };
            for level in 0..grid.levels {
                let radius = self.config.load_radius_m[usize::from(level)];
                if !radius.is_finite() || radius < 0.0 {
                    continue;
                }
                let load_r = f64::from(radius) * scale;
                let keep_r = load_r * (1.0 + f64::from(self.config.keep_margin.max(0.0)));
                self.visit(&grid, streamer, *source, level, load_r, keep_r, &mut stats);
            }
        }
        stats.desired = self.near.values().filter(|(_, load)| *load).count() as u32;

        // This tick's target: the cells under a source, then the best of the rest up to the
        // resident budget. A cell is in the running if it is within a load radius, or is
        // already wanted and within the keep radius.
        self.queue.clear();
        let wanted = &self.wanted;
        self.queue.extend(
            self.near
                .iter()
                .filter(|(cell, (_, load))| *load || wanted.contains(cell))
                .map(|(cell, (score, _))| (*score, *cell)),
        );
        self.queue.sort_unstable();
        self.target.clear();
        let cap = self.config.max_resident_cells as usize;
        for &(score, cell) in &self.queue {
            if score.not_under_source == 0 || self.target.len() < cap {
                self.target.insert(cell);
            } else if !self.wanted.contains(&cell) {
                stats.deferred += 1;
            }
        }

        // Release what is not in the target: out of range, or squeezed out by the budget.
        let target = &self.target;
        let mut released = 0;
        self.wanted.retain(|cell| {
            let stay = target.contains(cell);
            if !stay {
                streamer.set_wanted(*cell, false, None);
                released += 1;
            }
            stay
        });
        stats.released = released;

        // Ask for the target's new cells, best first, while the bytes in flight allow.
        let mut in_flight = streamer.in_flight_bytes();
        for &(score, cell) in &self.queue {
            if !self.target.contains(&cell) || self.wanted.contains(&cell) {
                continue;
            }
            let under_source = score.not_under_source == 0;
            if !under_source && in_flight >= self.config.stream_inflight_bytes {
                stats.deferred += 1;
                continue;
            }
            let bytes = streamer
                .manifest()
                .find(cell)
                .map_or(0, |record| u64::from(record.bytes));
            // The cell under a source is needed now; nothing else has a due tick yet.
            if streamer.set_wanted(cell, true, under_source.then_some(tick)) {
                self.wanted.insert(cell);
                in_flight = in_flight.saturating_add(bytes);
                stats.requested += 1;
            }
        }
        stats.wanted = self.wanted.len() as u32;
        stats
    }

    /// Adds the cells of `level` around `source` to this tick's load and keep sets.
    #[allow(clippy::too_many_arguments)]
    fn visit<B: AsRef<[u8]>>(
        &mut self,
        grid: &GridDesc,
        streamer: &CellStreamer<B>,
        source: PlannerSource,
        level: u8,
        load_r: f64,
        keep_r: f64,
        stats: &mut PlanStats,
    ) {
        // A cell's content can reach half a cell past its edge (its loose bounds), so the
        // search box grows by that much.
        let reach = keep_r + grid.cell_size_m(level) * 0.5;
        let pos = source.position;
        let query = DAabb::from_center_half_extents(
            WorldPos(DVec3::new(pos.0.x, 0.0, pos.0.z)),
            DVec3::new(reach, 0.0, reach),
        );
        let manifest = streamer.manifest();
        for cell in grid.cell_range(level, query) {
            stats.examined += 1;
            if manifest.find(cell).is_none() {
                continue;
            }
            let distance = ground_distance(pos, cell.loose_bounds(grid));
            if distance > keep_r {
                continue;
            }
            let score = Score {
                not_under_source: u8::from(distance > 0.0),
                priority: priority_rank(source.priority),
                distance_mm: (distance * 1_000.0) as u64,
            };
            let load = distance <= load_r;
            self.near
                .entry(cell)
                .and_modify(|(best, any_load)| {
                    *best = (*best).min(score);
                    *any_load |= load;
                })
                .or_insert((score, load));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gather_collects_every_source_in_the_world() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let mut out = vec![PlannerSource {
            position: WorldPos::ORIGIN,
            priority: SourcePriority::Editor,
            radius_scale: 9.0,
        }];
        gather_sources(&mut world, &mut out);
        assert!(out.is_empty());
        let a = world.spawn();
        let b = world.spawn();
        let _no_source = world.spawn();
        let mut player = StreamingSource::new(
            WorldPos(DVec3::new(10.0, 2.0, -30.0)),
            SourcePriority::Player,
        );
        player.radius_scale = 1.5;
        player.motion = MotionModel::Ground {
            max_speed_mps: 80.0,
        };
        world.insert(a, player.clone()).unwrap();
        world
            .insert(
                b,
                StreamingSource::new(WorldPos(DVec3::new(-5.0, 0.0, 5.0)), SourcePriority::Camera),
            )
            .unwrap();
        gather_sources(&mut world, &mut out);
        out.sort_by(|l, r| l.position.0.x.total_cmp(&r.position.0.x));
        assert_eq!(
            out,
            [
                PlannerSource {
                    position: WorldPos(DVec3::new(-5.0, 0.0, 5.0)),
                    priority: SourcePriority::Camera,
                    radius_scale: 1.0,
                },
                player.planner_source(),
            ]
        );
        assert_eq!(out[1].radius_scale, 1.5);
    }

    #[test]
    fn ground_distance_is_zero_inside_and_euclidean_outside() {
        let b = DAabb {
            min: WorldPos(DVec3::new(0.0, -5.0, 0.0)),
            max: WorldPos(DVec3::new(10.0, 5.0, 10.0)),
        };
        let at = |x, z| WorldPos(DVec3::new(x, 900.0, z));
        assert_eq!(ground_distance(at(5.0, 5.0), b), 0.0);
        assert_eq!(ground_distance(at(10.0, 0.0), b), 0.0);
        assert_eq!(ground_distance(at(13.0, 5.0), b), 3.0);
        assert_eq!(ground_distance(at(-3.0, 14.0), b), 5.0);
    }

    #[test]
    fn default_config_matches_the_spec_table() {
        let config = PlannerConfig::default();
        assert_eq!(config.load_radius_m[..4], [384.0, 768.0, 1_536.0, 3_072.0]);
        assert!(config.load_radius_m[4..]
            .iter()
            .all(|r| *r == f32::INFINITY));
        assert_eq!(config.max_resident_cells, 6_000);
        assert_eq!(config.stream_inflight_bytes, 512 << 20);
    }
}
