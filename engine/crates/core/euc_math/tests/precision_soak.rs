//! The precision soak (MATH-06): fly a 100 km world and check that positions keep a tenth of a
//! millimetre everywhere, not only near the world origin.
//!
//! What is checked, at every step of every flight:
//! - a `WorldPos` near the viewer, taken to the local `f32` frame and back, moves less than
//!   0.1 mm on each axis, as long as the local origin is within 2,048 m of it on each axis;
//! - the local `f32` coordinates of a cluster of points are the same bits wherever in the
//!   world the cluster stands, when origins are on whole metres;
//! - a `QuantizedWorldPos` round trip through the position's 128 m cell stays inside half a
//!   step, inside the cell, and re-encodes to the same bits.
//!
//! The local origin here follows the rule world partition's origin policy uses (WPART-07): it
//! snaps to a 1 km grid point and moves when the viewer is 2 km away. This test keeps its own
//! copy of that rule, because `euc_math` is below `euc_world`.

use euc_math::{CellFrame, DVec3, QuantBits, Rng, StreamId, Vec3, WorldPos};

/// The promise: a tenth of a millimetre on each axis.
const BOUND_M: f64 = 1.0e-4;
const WORLD_HALF_M: f64 = 50_000.0;
const REBASE_DISTANCE_M: f64 = 2_000.0;
const ORIGIN_SNAP_M: f64 = 1_000.0;
const CELL_M: f64 = 128.0;

fn snap(v: f64, grid: f64) -> f64 {
    (v / grid).round() * grid
}

/// The local origin for a viewer: unchanged while the viewer is within the rebase distance,
/// else the grid point nearest the viewer on the ground plane. Returns true when it moved.
fn follow(origin: &mut WorldPos, viewer: WorldPos) -> bool {
    let dx = viewer.0.x - origin.0.x;
    let dz = viewer.0.z - origin.0.z;
    if (dx * dx + dz * dz).sqrt() <= REBASE_DISTANCE_M {
        return false;
    }
    *origin = WorldPos(DVec3::new(
        snap(viewer.0.x, ORIGIN_SNAP_M),
        0.0,
        snap(viewer.0.z, ORIGIN_SNAP_M),
    ));
    true
}

fn axis_error(a: WorldPos, b: WorldPos) -> f64 {
    (a.0.x - b.0.x)
        .abs()
        .max((a.0.y - b.0.y).abs())
        .max((a.0.z - b.0.z).abs())
}

/// The frame of the 128 m cell that holds `pos`, with its reference height at 0.
fn cell_frame(pos: WorldPos) -> CellFrame {
    let corner = |v: f64| (v / CELL_M).floor() * CELL_M;
    CellFrame::new(
        WorldPos(DVec3::new(corner(pos.0.x), 0.0, corner(pos.0.z))),
        CELL_M,
    )
    .expect("a finite frame")
}

#[derive(Default)]
struct Worst {
    local_m: f64,
    local_euclid_m: f64,
    quant16_m: f64,
    quant24_m: f64,
    rebases: u32,
    points: u64,
}

/// Checks one point near the viewer against every promise.
fn check_point(pos: WorldPos, origin: WorldPos, worst: &mut Worst) {
    // Local f32 and back.
    let local = pos.relative_to(origin);
    assert!(
        local.x.abs() <= 2_048.0 && local.y.abs() <= 2_048.0 && local.z.abs() <= 2_048.0,
        "{pos:?} is outside the local frame at {origin:?}"
    );
    let back = origin.offset(local);
    let error = axis_error(back, pos);
    assert!(error <= BOUND_M, "{pos:?} from {origin:?}: {error} m");
    worst.local_m = worst.local_m.max(error);
    worst.local_euclid_m = worst.local_euclid_m.max(back.distance(pos));

    // Cell-relative step numbers and back.
    let frame = cell_frame(pos);
    assert!(frame.contains(pos), "{pos:?}");
    for (bits, slot) in [
        (QuantBits::U16, &mut worst.quant16_m),
        (QuantBits::U24, &mut worst.quant24_m),
    ] {
        let q = pos.encode(&frame, bits);
        let decoded = q.decode(&frame);
        let bound = frame.max_error_m(bits);
        assert!((decoded.0.x - pos.0.x).abs() <= bound.x + 2.0e-11);
        assert!((decoded.0.y - pos.0.y).abs() <= bound.y + 2.0e-11);
        assert!((decoded.0.z - pos.0.z).abs() <= bound.z + 2.0e-11);
        assert!(frame.contains(decoded), "{decoded:?} left its cell");
        assert_eq!(decoded.encode(&frame, bits), q);
        *slot = slot.max(axis_error(decoded, pos));
    }
    worst.points += 1;
}

/// Flies from `from` to `to` in `step_m` steps, checking `per_step` points within 64 m of the
/// viewer at each one.
fn fly(from: DVec3, to: DVec3, step_m: f64, per_step: u32, rng: &mut Rng, worst: &mut Worst) {
    let length = WorldPos(from).distance(WorldPos(to));
    let steps = (length / step_m).ceil() as u32;
    let mut origin = WorldPos(DVec3::new(
        snap(from.x, ORIGIN_SNAP_M),
        0.0,
        snap(from.z, ORIGIN_SNAP_M),
    ));
    for i in 0..=steps {
        let t = f64::from(i) / f64::from(steps);
        let viewer = WorldPos(DVec3::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
            from.z + (to.z - from.z) * t,
        ));
        if follow(&mut origin, viewer) {
            worst.rebases += 1;
            // A grid point is a whole number of kilometres: exact in f64 and in f32.
            assert_eq!(origin.0.x % ORIGIN_SNAP_M, 0.0);
            assert_eq!(origin.0.z % ORIGIN_SNAP_M, 0.0);
        }
        check_point(viewer, origin, worst);
        for _ in 0..per_step {
            let near = |rng: &mut Rng| (rng.f64() * 2.0 - 1.0) * 64.0;
            let x = (viewer.0.x + near(rng)).clamp(-WORLD_HALF_M, WORLD_HALF_M - 1.0e-6);
            let z = (viewer.0.z + near(rng)).clamp(-WORLD_HALF_M, WORLD_HALF_M - 1.0e-6);
            let y = (viewer.0.y + near(rng)).clamp(-2_040.0, 2_040.0);
            // A point is checked only inside the local frame; with the origin within 2 km of
            // the viewer on the ground, that is every point but a few at the frame's edge.
            let pos = WorldPos(DVec3::new(x, y, z));
            let local = pos.relative_to(origin);
            if local.x.abs() <= 2_048.0 && local.z.abs() <= 2_048.0 {
                check_point(pos, origin, worst);
            }
        }
    }
}

#[test]
fn a_flight_across_a_100_km_world_keeps_a_tenth_of_a_millimetre() {
    let mut rng = Rng::stream(100, StreamId::from_name("precision_soak"));
    let mut worst = Worst::default();
    let h = WORLD_HALF_M - 100.0;
    // Both diagonals, the four edges, and a climb through the middle. The step is not a
    // divisor of any grid, so the flights do not keep landing on round numbers.
    let flights = [
        (DVec3::new(-h, 2.0, -h), DVec3::new(h, 300.0, h)),
        (DVec3::new(-h, 1_500.0, h), DVec3::new(h, -200.0, -h)),
        (DVec3::new(-h, 2.0, -h), DVec3::new(h, 2.0, -h)),
        (DVec3::new(h, 2.0, -h), DVec3::new(h, 2.0, h)),
        (DVec3::new(h, 2.0, h), DVec3::new(-h, 2.0, h)),
        (DVec3::new(-h, 2.0, h), DVec3::new(-h, 2.0, -h)),
        (DVec3::new(-h, -1_900.0, 13.7), DVec3::new(h, 1_900.0, -7.1)),
    ];
    for (from, to) in flights {
        fly(from, to, 37.3, 12, &mut rng, &mut worst);
    }
    println!(
        "{} points, {} rebases: local worst {:.3e} m on an axis ({:.3e} m in 3D), \
         U16 {:.3e} m, U24 {:.3e} m",
        worst.points,
        worst.rebases,
        worst.local_m,
        worst.local_euclid_m,
        worst.quant16_m,
        worst.quant24_m
    );
    // The flights are long enough to rebase hundreds of times and to reach the frame's edge,
    // so the worst case is exercised, not only the easy middle of the frame.
    assert!(worst.points > 250_000, "{}", worst.points);
    assert!(worst.rebases > 300, "{}", worst.rebases);
    assert!(
        worst.local_m > 3.0e-5,
        "the soak never reached the far band"
    );
    assert!(worst.local_m <= BOUND_M);
    assert!(worst.quant16_m <= 0.00098);
    assert!(worst.quant24_m <= 4.0e-6);
}

#[test]
fn a_million_positions_anywhere_in_the_world_keep_the_bound() {
    // Not a path: any position in the world, with a local origin anywhere within 2,048 m of it
    // on each axis, on whole metres or not.
    let mut rng = Rng::stream(101, StreamId::from_name("precision_soak"));
    let mut worst = 0.0f64;
    for i in 0..1_000_000u32 {
        let span = |rng: &mut Rng, half: f64| (rng.f64() * 2.0 - 1.0) * half;
        let pos = WorldPos(DVec3::new(
            span(&mut rng, WORLD_HALF_M),
            span(&mut rng, 2_000.0),
            span(&mut rng, WORLD_HALF_M),
        ));
        let mut origin = DVec3::new(
            pos.0.x + span(&mut rng, 2_047.9),
            pos.0.y + span(&mut rng, 2_047.9),
            pos.0.z + span(&mut rng, 2_047.9),
        );
        if i % 2 == 0 {
            origin = DVec3::new(origin.x.round(), origin.y.round(), origin.z.round());
        }
        let origin = WorldPos(origin);
        let local = pos.relative_to(origin);
        if local.x.abs() > 2_048.0 || local.y.abs() > 2_048.0 || local.z.abs() > 2_048.0 {
            continue;
        }
        let error = axis_error(origin.offset(local), pos);
        assert!(error <= BOUND_M, "{pos:?} from {origin:?}: {error} m");
        worst = worst.max(error);
    }
    println!("worst axis error {worst:.3e} m");
    // Half an ulp of an f32 in [1024, 2048) is 0.061 mm: the bound has margin, and the test
    // reaches it.
    assert!(worst > 5.5e-5 && worst <= 6.2e-5, "{worst}");
}

#[test]
fn local_coordinates_do_not_depend_on_where_in_the_world_they_are() {
    // The same cluster of points, placed around origins on whole metres across the world, has
    // the same local f32 bits everywhere: there is no jitter that grows with distance from the
    // world origin.
    let mut rng = Rng::stream(102, StreamId::from_name("precision_soak"));
    let cluster: Vec<Vec3> = (0..256)
        .map(|_| {
            // Offsets on a 1/1024 m lattice, which f64 holds exactly at 100 km.
            let lattice = |rng: &mut Rng, half: i32| {
                (rng.range_u32(0..(2 * half as u32 * 1_024)) as i32 - half * 1_024) as f32 / 1_024.0
            };
            Vec3::new(
                lattice(&mut rng, 2_000),
                lattice(&mut rng, 500),
                lattice(&mut rng, 2_000),
            )
        })
        .collect();
    let origins = [
        DVec3::new(0.0, 0.0, 0.0),
        DVec3::new(48_000.0, 0.0, -48_000.0),
        DVec3::new(-99_000.0, 1_000.0, 99_000.0),
        DVec3::new(31_000.0, -1_000.0, 77_000.0),
    ];
    for origin in origins.map(WorldPos) {
        for &local in &cluster {
            let world = origin.offset(local);
            let back = world.relative_to(origin);
            assert_eq!(
                (back.x.to_bits(), back.y.to_bits(), back.z.to_bits()),
                (local.x.to_bits(), local.y.to_bits(), local.z.to_bits()),
                "{local:?} at {origin:?}"
            );
        }
    }
}

#[test]
fn world_positions_hold_far_more_than_the_bound_at_the_worlds_edge() {
    // f64 at 100 km: one ulp is 1.5e-11 m. Ten thousand 1 m steps along the edge of the world
    // drift by less than a micrometre in total.
    let start = WorldPos(DVec3::new(99_999.0, 10.0, -99_999.0));
    let step = Vec3::new(0.6, 0.0, 0.8);
    let mut pos = start;
    for _ in 0..10_000 {
        pos = pos.offset(step);
    }
    let expected = DVec3::new(
        start.0.x + 10_000.0 * f64::from(step.x),
        start.0.y,
        start.0.z + 10_000.0 * f64::from(step.z),
    );
    assert!(axis_error(pos, WorldPos(expected)) < 1.0e-6);
}
