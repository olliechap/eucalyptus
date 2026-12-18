//! PHYS-06b's `bench_cell_insert`: one prepared batch of 5,000 parts (cuboids, capsules and
//! hulls, and one 64 × 64 height field) put into a world already holding 200 batches, timed
//! from `insert_static_batch` to the next `query()`. Preparing is off the clock, and so is the
//! remove that puts the world back for the next sample. Run in release with
//! `--ignored --nocapture`.

use std::time::Instant;

use euc_physics::*;
use euc_physics_format::{encode, ConvexHull, CookedShape, HeightField};
use euc_verify_harness::bench::{exclusive, record, sample_count};

fn hull() -> Vec<u8> {
    let hull = CookedShape::Convex(ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    });
    encode(&hull, [0; 16]).unwrap()
}

fn field() -> Vec<u8> {
    let n = 64;
    let f = CookedShape::HeightField(HeightField {
        rows: n,
        cols: n,
        scale: [64.0, 1.0, 64.0],
        height_min: 0.0,
        height_step: 0.01,
        heights: (0..n * n).map(|i| (i % 97) as u16).collect(),
        holes: None,
        materials: None,
    });
    encode(&f, [0; 16]).unwrap()
}

fn cell(x: f64, z: f64, parts: u32) -> StaticBatchData {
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
                (i % 5) as f32,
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
        shapes: vec![hull(), field()],
        parts: out,
    }
}

// A bench measures wall time.
#[allow(clippy::disallowed_methods)]
#[test]
#[ignore = "a benchmark"]
fn bench_cell_insert() {
    let _lock = exclusive();
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for i in 0..200u32 {
        let (x, z) = (
            f64::from(i % 20) * 70.0 - 700.0,
            f64::from(i / 20) * 70.0 - 700.0,
        );
        let b = PreparedStaticBatch::prepare(&cell(x, z, 50), None).unwrap();
        w.insert_static_batch(&b).unwrap();
    }
    let batch = PreparedStaticBatch::prepare(&cell(0.0, 800.0, 4_999), None).unwrap();
    assert_eq!(batch.parts(), 5_000);
    std::hint::black_box(w.query());
    let once = |w: &mut PhysicsWorld| {
        let started = Instant::now();
        let id = w.insert_static_batch(&batch).unwrap();
        std::hint::black_box(w.query());
        let took = started.elapsed().as_secs_f64() * 1000.0;
        w.remove_static_batch(id).unwrap();
        std::hint::black_box(w.query());
        took
    };
    once(&mut w);
    let samples: Vec<f64> = (0..sample_count()).map(|_| once(&mut w)).collect();
    record("euc_physics::bench_cell_insert", "ms", &samples);
}
