//! Origin rebasing over long paths (WPART-07): the local origin stays within reach of the
//! primary source whatever the source does, shifts are rare, exact and repeatable, and a shift
//! moves nothing a viewer could see.

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_world::{
    OriginConfig, OriginPolicy, OriginShift, PartitionRole, PlannerSource, SourcePriority,
};

fn player(pos: DVec3) -> [PlannerSource; 1] {
    [PlannerSource {
        position: WorldPos(pos),
        priority: SourcePriority::Player,
        radius_scale: 1.0,
    }]
}

/// A seeded path: a vehicle that turns, climbs, changes speed up to `max_step_m` a tick and,
/// now and then, teleports. Returns the position at each tick.
fn path(seed: u64, ticks: usize, max_step_m: f64, teleports: bool) -> Vec<DVec3> {
    let mut rng = Rng::stream(seed, StreamId::from_name("origin.path"));
    let mut pos = DVec3::new(
        (rng.f64() * 2.0 - 1.0) * 40_000.0,
        rng.f64() * 200.0,
        (rng.f64() * 2.0 - 1.0) * 40_000.0,
    );
    // A heading as a unit vector turned by small rotations: add, multiply and sqrt only.
    let (mut hx, mut hz) = (1.0f64, 0.0f64);
    let mut climb = 0.0f64;
    let mut speed = max_step_m * 0.5;
    let mut out = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let turn = (rng.f64() * 2.0 - 1.0) * 0.05;
        let (nx, nz) = (hx - hz * turn, hz + hx * turn);
        let len = (nx * nx + nz * nz).sqrt();
        (hx, hz) = (nx / len, nz / len);
        speed = (speed + (rng.f64() * 2.0 - 1.0) * max_step_m * 0.05).clamp(0.0, max_step_m);
        climb = (climb + (rng.f64() * 2.0 - 1.0) * 0.02).clamp(-0.3, 0.3);
        pos = DVec3::new(
            pos.x + hx * speed,
            (pos.y + climb * speed).clamp(-500.0, 12_000.0),
            pos.z + hz * speed,
        );
        if teleports && rng.range_u32(0..2_000) == 0 {
            pos = DVec3::new(
                (rng.f64() * 2.0 - 1.0) * 50_000.0,
                rng.f64() * 3_000.0,
                (rng.f64() * 2.0 - 1.0) * 50_000.0,
            );
        }
        out.push(pos);
    }
    out
}

fn on_grid(p: WorldPos, snap: f64) -> bool {
    p.0.x % snap == 0.0 && p.0.y % snap == 0.0 && p.0.z % snap == 0.0
}

/// Runs `positions` through a fresh policy, checking the invariants at every tick, and returns
/// the shifts.
fn run(config: OriginConfig, positions: &[DVec3]) -> Vec<OriginShift> {
    let mut policy = OriginPolicy::new(config).unwrap();
    let mut shifts = Vec::new();
    for (tick, pos) in positions.iter().enumerate() {
        let before = policy.local_origin();
        let shift = policy.update(tick as u64, &player(*pos));
        let origin = policy.local_origin();
        // Invariant 4: after the tick's update the origin is within reach of the source.
        let distance = WorldPos(*pos).distance(origin);
        assert!(
            distance <= config.rebase_distance_m,
            "tick {tick}: source {distance} m from the origin"
        );
        assert!(on_grid(origin, config.snap_m), "{origin:?}");
        match shift {
            Some(shift) => {
                assert_eq!(shift.old_origin, before);
                assert_eq!(shift.new_origin, origin);
                assert_ne!(shift.old_origin, shift.new_origin);
                assert_eq!(shift.tick, tick as u64);
                // The source was out of reach of the old origin, and is close to the new one.
                assert!(WorldPos(*pos).distance(before) > config.rebase_distance_m);
                assert!(distance <= config.snap_m * 0.8661);
                shifts.push(shift);
            }
            None => assert_eq!(origin, before),
        }
    }
    assert_eq!(policy.stats().shifts, shifts.len() as u64);
    assert_eq!(
        policy.stats().last_shift_tick,
        shifts.last().map(|s| s.tick)
    );
    shifts
}

#[test]
fn the_origin_stays_within_reach_over_ten_thousand_tick_paths() {
    let configs = [
        OriginConfig::default(),
        OriginConfig::for_rebase_distance(500.0, PartitionRole::Client),
        OriginConfig::for_rebase_distance(10_000.0, PartitionRole::Editor),
        OriginConfig {
            rebase_distance_m: 1_000.0,
            snap_m: 1_000.0,
            role: PartitionRole::Client,
        },
    ];
    let mut total = 0;
    for seed in 0..24u64 {
        // On foot (0.1 m a tick), a car (1.5 m), an aircraft (6 m), and a debug camera (40 m).
        let max_step = [0.1, 1.5, 6.0, 40.0][seed as usize % 4];
        let positions = path(seed, 10_000, max_step, seed % 3 == 0);
        for config in configs {
            total += run(config, &positions).len();
        }
    }
    // The paths do cross many shifts.
    assert!(total > 1_000, "{total}");
}

#[test]
fn the_same_path_gives_the_same_shifts() {
    let positions = path(99, 20_000, 6.0, true);
    let a = run(OriginConfig::default(), &positions);
    let b = run(OriginConfig::default(), &positions);
    assert!(a.len() > 20, "{}", a.len());
    assert_eq!(a, b);
    // Bit for bit, not only equal: an origin has one bit pattern, never a -0.0.
    for shift in &a {
        for v in [
            shift.new_origin.0.x,
            shift.new_origin.0.y,
            shift.new_origin.0.z,
        ] {
            assert!(v != 0.0 || v.to_bits() == 0);
        }
    }
}

#[test]
fn shifts_are_far_apart_without_teleports() {
    // Between two shifts the source travels at least the rebase distance less the 0.87 snap
    // it may start from the new origin: 1,134 m at the defaults.
    let config = OriginConfig::default();
    let positions = path(5, 40_000, 6.0, false);
    let shifts = run(config, &positions);
    assert!(shifts.len() > 10, "{}", shifts.len());
    let least = config.rebase_distance_m - config.snap_m * 0.8661;
    for pair in shifts.windows(2) {
        let (a, b) = (pair[0].tick as usize, pair[1].tick as usize);
        let travelled: f64 = (a..b)
            .map(|t| WorldPos(positions[t]).distance(WorldPos(positions[t + 1])))
            .sum();
        assert!(travelled >= least, "ticks {a} to {b}: {travelled} m");
    }
}

#[test]
fn a_source_pacing_across_the_boundary_shifts_once() {
    // Back and forth over the 2 km line, and then over the line between two grid points: the
    // origin moves once and then holds.
    for config in [
        OriginConfig::default(),
        OriginConfig {
            rebase_distance_m: 1_000.0,
            snap_m: 1_000.0,
            role: PartitionRole::Client,
        },
        OriginConfig::for_rebase_distance(500.0, PartitionRole::Client),
    ] {
        let edge = config.rebase_distance_m;
        let positions: Vec<DVec3> = (0..2_000)
            .map(|t| DVec3::new(edge + if t % 2 == 0 { 3.0 } else { -3.0 }, 0.0, 0.0))
            .collect();
        assert_eq!(run(config, &positions).len(), 1, "{config:?}");
        let half = config.snap_m * 0.5;
        let positions: Vec<DVec3> = (0..2_000)
            .map(|t| DVec3::new(half + if t % 2 == 0 { 3.0 } else { -3.0 }, 0.0, half))
            .collect();
        assert_eq!(run(config, &positions).len(), 0, "{config:?}");
    }
}

#[test]
fn a_shift_moves_nothing_a_viewer_could_see() {
    // The stand-in for the gate's "no visible jump, no impulse" until a renderer and a physics
    // scene are driven by the policy: for things near the viewer, the vector from the viewer
    // to each thing, taken in the local frame, is the same before and after the shift to
    // within the f32 rounding of the old frame; and velocities are not touched at all.
    let mut rng = Rng::stream(3, StreamId::from_name("origin.jump"));
    let mut policy = OriginPolicy::new(OriginConfig::default()).unwrap();
    let mut worst = 0.0f32;
    let mut shifts = 0;
    let positions = path(11, 30_000, 6.0, false);
    for (tick, pos) in positions.iter().enumerate() {
        let viewer = WorldPos(*pos);
        let Some(shift) = policy.update(tick as u64, &player(*pos)) else {
            continue;
        };
        if viewer.distance(shift.old_origin) > 2_100.0 {
            // The first shift, from the world origin to wherever the path starts: the old
            // frame never showed these things, so there is nothing to compare.
            continue;
        }
        shifts += 1;
        for _ in 0..64 {
            let mut near = |r: f64| (rng.f64() * 2.0 - 1.0) * r;
            let thing = WorldPos(DVec3::new(
                pos.x + near(100.0),
                pos.y + near(30.0),
                pos.z + near(100.0),
            ));
            let seen = |origin: WorldPos| thing.relative_to(origin) - viewer.relative_to(origin);
            let jump = (seen(shift.new_origin) - seen(shift.old_origin)).length();
            worst = worst.max(jump);
            // A consumer that keeps f32 positions and rebases them lands where a fresh
            // conversion does.
            let rebased = shift.rebase_local(thing.relative_to(shift.old_origin));
            let fresh = thing.relative_to(shift.new_origin);
            assert!((rebased - fresh).length() < 4.0e-4);
        }
        // A velocity is a difference of positions: the shift has nothing to rebase.
        let velocity = Vec3::new(31.5, -0.25, 80.0);
        let step = |origin: WorldPos| {
            let a = viewer.relative_to(origin);
            (viewer.offset(velocity).relative_to(origin) - a) - velocity
        };
        assert!(step(shift.new_origin).length() < 5.0e-4);
        assert!(step(shift.old_origin).length() < 5.0e-4);
    }
    assert!(shifts > 10, "{shifts}");
    println!(
        "worst jump across {shifts} shifts: {:.3} mm",
        worst * 1_000.0
    );
    // Half a millimetre at most, all of it the rounding of the frame being left (an f32 near
    // 2 km has 0.12 to 0.24 mm steps); the frame arrived at is finer.
    assert!(worst < 5.0e-4, "{worst}");
}
