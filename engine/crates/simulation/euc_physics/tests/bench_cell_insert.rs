//! PHYS-06b's `bench_cell_insert`: a prepared batch of 5,000 parts (cuboids, capsules and
//! hulls, and one 64 × 64 height field) put into a world already holding 200 batches, timed
//! from `insert_static_batch` to the next `query()`. Every sample's batch is new to the world: its
//! hull, its field and its parts are unlike any it has had (PHYS-84). Preparing is off the clock, and
//! so is the remove that puts the world back for the next sample. Run in release with
//! `--ignored --nocapture`.

use std::time::Instant;

use euc_math::{DVec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{encode, ConvexHull, CookedShape, HeightField};
use euc_verify_harness::bench::{exclusive, record, sample_count};

/// Hulls of different seeds have different corners, in their last places.
fn hull(seed: u32) -> Vec<u8> {
    let tip = 1.0 + seed as f32 * 1e-4;
    let hull = CookedShape::Convex(ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, tip],
        ],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    });
    encode(&hull, [0; 16]).unwrap()
}

fn field(seed: u32) -> Vec<u8> {
    let n = 64;
    let f = CookedShape::HeightField(HeightField {
        rows: n,
        cols: n,
        scale: [64.0, 1.0, 64.0],
        height_min: 0.0,
        height_step: 0.01,
        heights: (0..n * n)
            .map(|i| ((i + seed) % 97 + seed / 97) as u16)
            .collect(),
        holes: None,
        materials: None,
    });
    encode(&f, [0; 16]).unwrap()
}

fn cell(x: f64, z: f64, parts: u32, seed: u32) -> StaticBatchData {
    let mut out: Vec<StaticBatchPart> = (0..parts)
        .map(|i| StaticBatchPart {
            shape: match i % 3 {
                0 => PartShape::Cuboid([0.4, 0.8, 0.4]),
                1 => PartShape::Capsule {
                    half_height: 0.6,
                    radius: 0.25,
                },
                _ => PartShape::Cooked(0),
            },
            translation: [
                (i % 71) as f32 * 0.9 - 32.0,
                (i % 5) as f32 + seed as f32 * 1e-3,
                (i / 71) as f32 * 0.9 - 32.0,
            ],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: (i % 4) as u16,
            layer: (i % 2) as u8,
            user_tag: i,
        })
        .collect();
    out.push(StaticBatchPart {
        shape: PartShape::Cooked(1),
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        material: 0,
        layer: 0,
        user_tag: 0,
    });
    StaticBatchData {
        origin: [x, 0.0, z],
        shapes: vec![hull(seed), field(seed)],
        parts: out,
    }
}

/// The inserts' times, in ms, in a world without a grid at `origin`, its batches prepared for
/// one at `prepared_at`.
// A bench measures wall time.
#[allow(clippy::disallowed_methods)]
fn insert_times(origin: WorldPos, prepared_at: WorldPos, destructible: bool) -> Vec<f64> {
    let prepare = |x: f64, z: f64, parts: u32, seed: u32| {
        let mut data = cell(origin.0.x + x, origin.0.z + z, parts, seed);
        data.origin[1] = origin.0.y;
        PreparedStaticBatch::prepare_at(&data, prepared_at).unwrap()
    };
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        origin,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for i in 0..200u32 {
        let (x, z) = (
            f64::from(i % 20) * 70.0 - 700.0,
            f64::from(i / 20) * 70.0 - 700.0,
        );
        w.insert_static_batch(&prepare(x, z, 50, i)).unwrap();
    }
    std::hint::black_box(w.query());
    let once = |w: &mut PhysicsWorld, seed: u32| {
        let mut batch = prepare(0.0, 800.0, 4_999, seed);
        if destructible {
            batch = batch.destructible();
        }
        assert_eq!(batch.parts(), 5_000);
        let started = Instant::now();
        let id = w.insert_static_batch(&batch).unwrap();
        std::hint::black_box(w.query());
        let took = started.elapsed().as_secs_f64() * 1000.0;
        w.remove_static_batch(id).unwrap();
        std::hint::black_box(w.query());
        took
    };
    once(&mut w, 200);
    (0..sample_count())
        .map(|i| once(&mut w, 201 + i as u32))
        .collect()
}

#[test]
#[ignore = "a benchmark"]
fn bench_cell_insert() {
    let _lock = exclusive();
    let samples = insert_times(WorldPos::ORIGIN, WorldPos::ORIGIN, false);
    record("euc_physics::bench_cell_insert", "ms", &samples);
}

/// PHYS-56: the same insert of a batch marked destructible, which goes in as its pieces. It is held to the same
/// row by hand, so it is printed and not logged for the perf gate.
#[test]
#[ignore = "a measurement"]
fn cell_insert_destructible() {
    let _lock = exclusive();
    let mut samples = insert_times(WorldPos::ORIGIN, WorldPos::ORIGIN, true);
    samples.sort_by(f64::total_cmp);
    println!(
        "bench_cell_insert, destructible: median {:.4} ms, worst {:.4} ms over {} samples",
        samples[samples.len() / 2],
        samples[samples.len() - 1],
        samples.len()
    );
}

/// PHYS-51: the same insert off the default origin, with batches prepared for it and with
/// batches it has to move, held to the same row by hand: it has no row
/// of its own, so it is printed and not logged for the perf gate.
#[test]
#[ignore = "a measurement"]
fn cell_insert_off_the_default_origin() {
    let _lock = exclusive();
    let origin = WorldPos(DVec3::new(1_500.5, -20.25, 2_000.125));
    for (prepared_for, prepared_at) in [("this origin", origin), ("(0, 0, 0)", WorldPos::ORIGIN)] {
        let mut samples = insert_times(origin, prepared_at, false);
        samples.sort_by(f64::total_cmp);
        println!(
            "bench_cell_insert off the origin, prepared for {prepared_for}: median {:.4} ms over \
             {} samples",
            samples[samples.len() / 2],
            samples.len()
        );
    }
}
