//! Origin rebasing (WPART-07): where the local `f32` frame is.
//!
//! Positions are stored as [`WorldPos`] (`f64`). Everything that computes in `f32` on a client
//! (rendering, audio, VFX) does so relative to a **local origin**, and an `f32` is only good to
//! a tenth of a millimetre within about 2 km of its origin. [`OriginPolicy`] owns that origin:
//! it keeps it within [`OriginConfig::rebase_distance_m`] of the primary streaming source, and
//! when the source gets farther it moves the origin to the grid point nearest the source and
//! reports an [`OriginShift`]. The shift is decided once a tick, at the tick boundary, so every
//! consumer sees the same origin for the whole of a tick.
//!
//! Servers never rebase: a server has no single viewer, works in `f64` and physics regions, and
//! its origin stays at the world origin. Physics does not rebase on any role; it keeps its own
//! region origins and never reads [`OriginShift`].
//!
//! Nothing here reads a clock or draws a random number: the origin is a function of the
//! sequence of source positions, the same on every machine.

use euc_ecs::{Resource, World};
use euc_math::{DVec3, Vec3, WorldPos};

use crate::{
    gather_sources, OriginShift, PartitionRole, PlannerSource, SourcePriority, WorldError,
};

/// How the local origin follows the primary source.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OriginConfig {
    /// The origin moves when the primary source is farther than this from it, in metres
    /// (`world.rebase_distance_m`).
    pub rebase_distance_m: f64,
    /// Origins are whole multiples of this on every axis, in metres. A whole number of
    /// metres, so an origin and the difference of two origins are exact in `f32` and `f64`.
    pub snap_m: f64,
    /// Servers never rebase.
    pub role: PartitionRole,
}

impl Default for OriginConfig {
    /// The defaults of `world.rebase_distance_m` (2 km) and the spec's 1 km grid, for a
    /// client.
    fn default() -> Self {
        Self {
            rebase_distance_m: 2_000.0,
            snap_m: 1_000.0,
            role: PartitionRole::Client,
        }
    }
}

impl OriginConfig {
    /// The config for a resolved `world.rebase_distance_m`: the 1 km grid when the distance
    /// allows it, else a grid of half the distance (rounded down to a whole metre), so a
    /// small rebase distance still validates.
    pub fn for_rebase_distance(rebase_distance_m: f64, role: PartitionRole) -> OriginConfig {
        let snap_m = if rebase_distance_m >= 1_000.0 {
            1_000.0
        } else {
            (rebase_distance_m * 0.5).floor().max(1.0)
        };
        OriginConfig {
            rebase_distance_m,
            snap_m,
            role,
        }
    }

    /// Refuses a config that cannot hold the origin steady: the snap must be a whole number of
    /// metres from 1 to 65,536, and the rebase distance finite and at least the snap. After a
    /// shift the source is within `snap × √3 / 2` of the new origin (0.87 of the snap), so a
    /// rebase distance of at least one snap leaves room to move before the next shift; a
    /// smaller one would let a source standing between two grid points shift the origin back
    /// and forth.
    pub fn validate(&self) -> Result<(), WorldError> {
        let bad = |why: String| Err(WorldError::BadGrid(why));
        if !(self.snap_m >= 1.0 && self.snap_m <= 65_536.0 && self.snap_m.fract() == 0.0) {
            return bad(format!(
                "origin snap {} m is not a whole number of metres from 1 to 65,536",
                self.snap_m
            ));
        }
        if !(self.rebase_distance_m.is_finite() && self.rebase_distance_m >= self.snap_m) {
            return bad(format!(
                "origin rebase distance {} m is less than the {} m snap",
                self.rebase_distance_m, self.snap_m
            ));
        }
        Ok(())
    }
}

/// The partition's local origin, as a resource for anything that converts positions:
/// [`update_origin`] keeps it equal to its policy's origin.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct LocalOrigin(pub WorldPos);

impl Resource for LocalOrigin {}

impl LocalOrigin {
    /// `pos` in the local frame.
    pub fn to_local(&self, pos: WorldPos) -> Vec3 {
        pos.relative_to(self.0)
    }

    /// A local position back in the world.
    pub fn to_world(&self, local: Vec3) -> WorldPos {
        self.0.offset(local)
    }
}

/// What the policy has done, for debug views and tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OriginStats {
    /// Shifts since the policy was made.
    pub shifts: u64,
    /// The tick of the last shift.
    pub last_shift_tick: Option<u64>,
}

/// Keeps the local origin near the primary source. Call [`OriginPolicy::update`] once a tick,
/// at the tick boundary.
#[derive(Clone, Debug)]
pub struct OriginPolicy {
    config: OriginConfig,
    origin: WorldPos,
    stats: OriginStats,
}

fn priority_rank(priority: SourcePriority) -> u8 {
    // The planner's order: players first, then cinematics, cameras and the editor.
    match priority {
        SourcePriority::Player | SourcePriority::Server => 0,
        SourcePriority::Cinematic => 1,
        SourcePriority::Camera => 2,
        SourcePriority::Editor => 3,
    }
}

fn is_finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

impl OriginPolicy {
    /// A policy with its origin at the world origin.
    pub fn new(config: OriginConfig) -> Result<OriginPolicy, WorldError> {
        config.validate()?;
        Ok(OriginPolicy {
            config,
            origin: WorldPos::ORIGIN,
            stats: OriginStats::default(),
        })
    }

    pub fn config(&self) -> &OriginConfig {
        &self.config
    }

    /// The origin of the local frame for the current tick.
    pub fn local_origin(&self) -> WorldPos {
        self.origin
    }

    pub fn stats(&self) -> OriginStats {
        self.stats
    }

    /// The grid point nearest `pos`: each coordinate rounded to a multiple of the snap, halves
    /// away from zero.
    pub fn snap(&self, pos: WorldPos) -> WorldPos {
        let s = self.config.snap_m;
        let axis = |v: f64| {
            let q = v / s;
            // `round` without the library call: exact for |q| < 2^52, and beyond that every
            // f64 is whole already.
            let whole = if q.abs() < 4_503_599_627_370_496.0 {
                let t = q as i64 as f64;
                let frac = q - t;
                if frac >= 0.5 {
                    t + 1.0
                } else if frac <= -0.5 {
                    t - 1.0
                } else {
                    t
                }
            } else {
                q
            };
            // Adding 0.0 turns a -0.0 into 0.0, so an origin has one bit pattern.
            whole * s + 0.0
        };
        WorldPos(DVec3::new(axis(pos.0.x), axis(pos.0.y), axis(pos.0.z)))
    }

    /// The source the origin follows: the highest priority (players, then cinematics, cameras,
    /// the editor); among equals, the one nearest the current origin, so two players far
    /// apart do not pull the origin back and forth. Sources with a non-finite position are
    /// passed over. The choice does not depend on the order of `sources`.
    pub fn primary_source<'a>(&self, sources: &'a [PlannerSource]) -> Option<&'a PlannerSource> {
        sources
            .iter()
            .filter(|s| is_finite(s.position))
            .min_by(|a, b| {
                priority_rank(a.priority)
                    .cmp(&priority_rank(b.priority))
                    .then_with(|| {
                        a.position
                            .distance(self.origin)
                            .total_cmp(&b.position.distance(self.origin))
                    })
                    // Ties only: any fixed order of the coordinates will do.
                    .then_with(|| a.position.0.x.total_cmp(&b.position.0.x))
                    .then_with(|| a.position.0.z.total_cmp(&b.position.0.z))
                    .then_with(|| a.position.0.y.total_cmp(&b.position.0.y))
            })
    }

    /// Decides the origin for the tick after `tick`. Call it once a tick, at the tick boundary
    /// (`PostTick`), with every streaming source. When the primary source is farther than the
    /// rebase distance from the origin, the origin moves to the grid point nearest the source
    /// and the shift is returned; every consumer applies it before the next frame is
    /// extracted. Returns `None` when nothing moves: no usable source, a source in range, or a
    /// server.
    pub fn update(&mut self, tick: u64, sources: &[PlannerSource]) -> Option<OriginShift> {
        if self.config.role == PartitionRole::Server {
            return None;
        }
        let primary = self.primary_source(sources)?.position;
        // Compared as "in range", so a distance that overflowed to infinity still shifts.
        let in_range = primary.distance(self.origin) <= self.config.rebase_distance_m;
        if in_range {
            return None;
        }
        let new_origin = self.snap(primary);
        if new_origin == self.origin || !is_finite(new_origin) {
            return None;
        }
        let shift = OriginShift {
            old_origin: self.origin,
            new_origin,
            tick,
        };
        self.origin = new_origin;
        self.stats.shifts += 1;
        self.stats.last_shift_tick = Some(tick);
        Some(shift)
    }
}

impl OriginShift {
    /// How far the origin moved, in metres: `new_origin - old_origin`. Origins are whole
    /// metres, so this is exact.
    pub fn delta_m(&self) -> DVec3 {
        DVec3::new(
            self.new_origin.0.x - self.old_origin.0.x,
            self.new_origin.0.y - self.old_origin.0.y,
            self.new_origin.0.z - self.old_origin.0.z,
        )
    }

    /// A position in the old local frame, in the new one. The sum is done in `f64` and rounded
    /// once, so a consumer that rebases its `f32` state with this is as precise as one that
    /// converts its `WorldPos` afresh. Directions, velocities and sizes do not change in a
    /// shift: only positions are rebased.
    pub fn rebase_local(&self, local: Vec3) -> Vec3 {
        let d = self.delta_m();
        Vec3::new(
            (f64::from(local.x) - d.x) as f32,
            (f64::from(local.y) - d.y) as f32,
            (f64::from(local.z) - d.z) as f32,
        )
    }
}

/// The ECS form of the policy's tick: gathers every [`crate::StreamingSource`] in `world`,
/// updates `policy`, keeps the [`LocalOrigin`] resource equal to the policy's origin, and on a
/// shift sends the [`OriginShift`] event and returns it. Call it once a tick at the tick
/// boundary, after the systems that move the sources.
pub fn update_origin(
    world: &mut World,
    policy: &mut OriginPolicy,
    tick: u64,
    scratch: &mut Vec<PlannerSource>,
) -> Option<OriginShift> {
    gather_sources(world, scratch);
    let shift = policy.update(tick, scratch);
    let origin = LocalOrigin(policy.local_origin());
    if world.resource::<LocalOrigin>() != Some(&origin) {
        world.insert_resource(origin);
    }
    if let Some(shift) = shift {
        world.send_event(shift);
    }
    shift
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StreamingSource;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn source(pos: WorldPos, priority: SourcePriority) -> PlannerSource {
        PlannerSource::new(pos, priority)
    }

    fn player(x: f64, y: f64, z: f64) -> PlannerSource {
        source(at(x, y, z), SourcePriority::Player)
    }

    fn client() -> OriginPolicy {
        OriginPolicy::new(OriginConfig::default()).unwrap()
    }

    #[test]
    fn default_config_matches_the_settings() {
        let c = OriginConfig::default();
        assert_eq!(c.rebase_distance_m, 2_000.0);
        assert_eq!(c.snap_m, 1_000.0);
        assert_eq!(c.role, PartitionRole::Client);
        assert!(c.validate().is_ok());
        // The setting's range is 500 m to 10 km: every value gives a config that validates.
        for d in [500.0, 750.0, 999.0, 1_000.0, 2_000.0, 10_000.0] {
            let c = OriginConfig::for_rebase_distance(d, PartitionRole::Client);
            assert!(c.validate().is_ok(), "{c:?}");
            assert_eq!(
                c.snap_m,
                if d >= 1_000.0 {
                    1_000.0
                } else {
                    (d * 0.5).floor()
                }
            );
        }
    }

    #[test]
    fn a_config_that_could_not_hold_the_origin_steady_is_refused() {
        let with = |rebase: f64, snap: f64| OriginConfig {
            rebase_distance_m: rebase,
            snap_m: snap,
            role: PartitionRole::Client,
        };
        for bad in [
            with(2_000.0, 0.0),
            with(2_000.0, -1_000.0),
            with(2_000.0, 0.5),
            with(2_000.0, 1_000.5),
            with(2_000.0, f64::NAN),
            with(2_000.0, 131_072.0),
            with(999.0, 1_000.0),
            with(f64::NAN, 1_000.0),
            with(f64::INFINITY, 1_000.0),
        ] {
            assert!(OriginPolicy::new(bad).is_err(), "{bad:?}");
        }
        assert!(OriginPolicy::new(with(1_000.0, 1_000.0)).is_ok());
        assert!(OriginPolicy::new(with(64.0, 1.0)).is_ok());
    }

    #[test]
    fn the_origin_stays_while_the_source_is_within_the_rebase_distance() {
        let mut policy = client();
        for (tick, pos) in [
            at(0.0, 0.0, 0.0),
            at(1_999.0, 0.0, 0.0),
            at(0.0, 0.0, -2_000.0),
            at(1_154.0, 1_154.0, 1_154.0),
            at(-1_400.0, 100.0, 1_400.0),
        ]
        .into_iter()
        .enumerate()
        {
            let s = [source(pos, SourcePriority::Player)];
            assert_eq!(policy.update(tick as u64, &s), None, "{pos:?}");
        }
        assert_eq!(policy.local_origin(), WorldPos::ORIGIN);
        assert_eq!(policy.stats(), OriginStats::default());
    }

    #[test]
    fn a_shift_snaps_to_the_grid_point_nearest_the_source() {
        let mut policy = client();
        let shift = policy.update(7, &[player(2_300.0, 12.0, -650.0)]).unwrap();
        assert_eq!(
            shift,
            OriginShift {
                old_origin: WorldPos::ORIGIN,
                new_origin: at(2_000.0, 0.0, -1_000.0),
                tick: 7,
            }
        );
        assert_eq!(policy.local_origin(), at(2_000.0, 0.0, -1_000.0));
        assert_eq!(
            policy.stats(),
            OriginStats {
                shifts: 1,
                last_shift_tick: Some(7)
            }
        );
        // Height snaps too: an aircraft 3.6 km up gets an origin 4 km up.
        let shift = policy
            .update(8, &[player(2_100.0, 3_600.0, -900.0)])
            .unwrap();
        assert_eq!(shift.old_origin, at(2_000.0, 0.0, -1_000.0));
        assert_eq!(shift.new_origin, at(2_000.0, 4_000.0, -1_000.0));
        // Halves round away from zero, and a zero is +0.0 whichever side it is reached from.
        assert_eq!(
            policy.snap(at(500.0, -500.0, 1_500.0)),
            at(1_000.0, -1_000.0, 2_000.0)
        );
        assert_eq!(
            policy.snap(at(499.9, -499.9, -1_500.0)),
            at(0.0, 0.0, -2_000.0)
        );
        let zero = policy.snap(at(-0.0, -499.0, -1.0e-9));
        assert_eq!(
            [zero.0.x.to_bits(), zero.0.y.to_bits(), zero.0.z.to_bits()],
            [0, 0, 0]
        );
    }

    #[test]
    fn a_shift_happens_once_and_the_origin_then_holds() {
        let mut policy = client();
        let s = [player(-48_700.0, 3.0, 31_250.0)];
        // A teleport, or a first tick far from the world origin: one shift, not a walk.
        let shift = policy.update(1, &s).unwrap();
        assert_eq!(shift.new_origin, at(-49_000.0, 0.0, 31_000.0));
        assert_eq!(policy.update(1, &s), None);
        assert_eq!(policy.update(2, &s), None);
        assert_eq!(policy.stats().shifts, 1);
    }

    #[test]
    fn servers_never_rebase() {
        let mut policy = OriginPolicy::new(OriginConfig {
            role: PartitionRole::Server,
            ..OriginConfig::default()
        })
        .unwrap();
        for tick in 0..100 {
            let s = [
                source(
                    at(tick as f64 * 500.0, 0.0, 90_000.0),
                    SourcePriority::Server,
                ),
                player(-70_000.0, 0.0, 0.0),
            ];
            assert_eq!(policy.update(tick, &s), None);
        }
        assert_eq!(policy.local_origin(), WorldPos::ORIGIN);
        // An editor is a viewer: it rebases as a client does.
        let mut editor = OriginPolicy::new(OriginConfig {
            role: PartitionRole::Editor,
            ..OriginConfig::default()
        })
        .unwrap();
        let s = [source(at(9_400.0, 0.0, 0.0), SourcePriority::Editor)];
        assert_eq!(
            editor.update(0, &s).unwrap().new_origin,
            at(9_000.0, 0.0, 0.0)
        );
    }

    #[test]
    fn the_primary_source_is_the_highest_priority_then_the_nearest() {
        let policy = client();
        let camera = source(at(10.0, 0.0, 0.0), SourcePriority::Camera);
        let editor = source(at(1.0, 0.0, 0.0), SourcePriority::Editor);
        let cinematic = source(at(900.0, 0.0, 0.0), SourcePriority::Cinematic);
        let far_player = player(30_000.0, 0.0, 0.0);
        let near_player = player(-800.0, 0.0, 0.0);
        let broken = player(f64::NAN, 0.0, 0.0);
        let lost = player(0.0, f64::INFINITY, 0.0);
        assert_eq!(policy.primary_source(&[]), None);
        assert_eq!(policy.primary_source(&[broken.clone(), lost.clone()]), None);
        assert_eq!(
            policy.primary_source(&[editor.clone(), camera.clone()]),
            Some(&camera)
        );
        assert_eq!(
            policy.primary_source(&[editor.clone(), camera.clone(), cinematic.clone()]),
            Some(&cinematic)
        );
        let all = [
            editor,
            broken.clone(),
            far_player,
            camera,
            near_player.clone(),
            cinematic,
            lost.clone(),
        ];
        assert_eq!(policy.primary_source(&all), Some(&near_player));
        // Any order gives the same answer.
        let mut reversed = all.clone();
        reversed.reverse();
        assert_eq!(policy.primary_source(&reversed), Some(&near_player));
        // Two players the same distance away: the tie is broken by position, not by order.
        let east = player(700.0, 0.0, 0.0);
        let west = player(-700.0, 0.0, 0.0);
        assert_eq!(
            policy.primary_source(&[east.clone(), west.clone()]),
            policy.primary_source(&[west, east])
        );
        // A broken source does not move the origin; nor does having none.
        let mut policy = client();
        assert_eq!(policy.update(0, &[broken, lost]), None);
        assert_eq!(policy.update(1, &[]), None);
    }

    #[test]
    fn two_players_far_apart_do_not_pull_the_origin_back_and_forth() {
        // Split screen: one player stays near the origin and one drives away. The origin
        // follows the nearer of the two, so it holds still.
        let mut policy = client();
        for tick in 0..2_000u64 {
            let s = [
                player(300.0, 0.0, 0.0),
                player(tick as f64 * 40.0, 0.0, 0.0),
            ];
            assert_eq!(policy.update(tick, &s), None, "tick {tick}");
        }
        // When only the far one is left, the origin goes to it.
        let shift = policy.update(2_000, &[player(80_000.0, 0.0, 0.0)]).unwrap();
        assert_eq!(shift.new_origin, at(80_000.0, 0.0, 0.0));
    }

    #[test]
    fn rebasing_a_local_position_matches_converting_it_afresh() {
        let shift = OriginShift {
            old_origin: at(48_000.0, 0.0, -31_000.0),
            new_origin: at(50_000.0, 1_000.0, -32_000.0),
            tick: 3,
        };
        assert_eq!(shift.delta_m(), DVec3::new(2_000.0, 1_000.0, -1_000.0));
        let mut rng = euc_math::Rng::stream(7, euc_math::StreamId::from_name("origin.rebase"));
        let mut worst = 0.0f64;
        for _ in 0..50_000 {
            let mut near = |half: f64| (rng.f64() * 2.0 - 1.0) * half;
            // Things near the source, which is near the new origin.
            let pos = at(
                50_000.0 + near(900.0),
                1_000.0 + near(400.0),
                -32_000.0 + near(900.0),
            );
            let old_local = pos.relative_to(shift.old_origin);
            let rebased = shift.rebase_local(old_local);
            let fresh = pos.relative_to(shift.new_origin);
            // The rebased value is the old local value's world position, rounded once: within
            // the old value's rounding of the fresh conversion.
            let world = shift.new_origin.offset(rebased);
            let error = (world.0.x - pos.0.x)
                .abs()
                .max((world.0.y - pos.0.y).abs())
                .max((world.0.z - pos.0.z).abs());
            worst = worst.max(error);
            assert!((rebased - fresh).length() < 4.0e-4, "{pos:?}");
        }
        // No visible jump: under 0.2 mm, the rounding the old frame already had at 3 km.
        assert!(worst < 2.0e-4, "{worst}");
        // Positions on whole metres rebase exactly.
        assert_eq!(
            shift.rebase_local(Vec3::new(2_500.0, 1_000.5, -1_000.25)),
            Vec3::new(500.0, 0.5, -0.25)
        );
    }

    #[test]
    fn update_origin_sends_the_event_and_keeps_the_resource() {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let mut policy = client();
        let mut scratch = Vec::new();
        assert_eq!(
            update_origin(&mut world, &mut policy, 0, &mut scratch),
            None
        );
        assert_eq!(
            world.resource::<LocalOrigin>(),
            Some(&LocalOrigin(WorldPos::ORIGIN))
        );
        assert!(world.read_events::<OriginShift>().is_empty());

        let entity = world.spawn();
        world
            .insert(
                entity,
                StreamingSource::new(at(5_300.0, 20.0, 5_300.0), SourcePriority::Player),
            )
            .unwrap();
        let camera = world.spawn();
        world
            .insert(
                camera,
                StreamingSource::new(at(0.0, 0.0, 0.0), SourcePriority::Camera),
            )
            .unwrap();
        let shift = update_origin(&mut world, &mut policy, 1, &mut scratch).unwrap();
        assert_eq!(shift.new_origin, at(5_000.0, 0.0, 5_000.0));
        assert_eq!(shift.tick, 1);
        // Events sent in a tick are read in the next one: the shift is published at the tick
        // boundary and consumers see it before they extract the next frame.
        assert!(world.read_events::<OriginShift>().is_empty());
        world.run_schedule();
        assert_eq!(world.read_events::<OriginShift>(), vec![shift]);
        let origin = *world.resource::<LocalOrigin>().unwrap();
        assert_eq!(origin, LocalOrigin(at(5_000.0, 0.0, 5_000.0)));
        assert_eq!(
            origin.to_local(at(5_300.0, 20.0, 5_300.0)),
            Vec3::new(300.0, 20.0, 300.0)
        );
        assert_eq!(
            origin.to_world(Vec3::new(300.0, 20.0, 300.0)),
            at(5_300.0, 20.0, 5_300.0)
        );

        // The source moves within range: no event, the resource holds.
        world.get_mut::<StreamingSource>(entity).unwrap().position = at(6_000.0, 20.0, 5_300.0);
        assert_eq!(
            update_origin(&mut world, &mut policy, 2, &mut scratch),
            None
        );
        assert_eq!(world.resource::<LocalOrigin>(), Some(&origin));
    }
}
