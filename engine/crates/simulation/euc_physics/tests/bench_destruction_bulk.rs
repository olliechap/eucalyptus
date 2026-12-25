//! PHYS-13a's costs: what an activation, an explosion, a cell of damaged props and a debris cap
//! ask of physics, each timed to the end of the next `query()`. Two have rows (physics.md), physics'
//! share of destruction's: a 40-chunk activation in a prepared batch, a cell's first cut or a later
//! one, and 200 chunks let go. Each is logged at the worse of one region and a region edge, with the
//! slowest of its cases. The rest is printed and not logged for the perf gate. Run in release with
//! `--ignored --nocapture`.
// A bench measures wall time.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_kernel::JobSystem;
use euc_math::{DVec3, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::{exclusive, record, sample_count};

const DT: f64 = 1.0 / 60.0;

fn median(samples: &[f64]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// Keeps the slower set, by its median.
fn keep_slower(worst: &mut Vec<f64>, samples: &[f64]) {
    if worst.is_empty() || median(samples) > median(worst) {
        *worst = samples.to_vec();
    }
}

fn report(what: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    println!(
        "bench_destruction_bulk {what}: median {:.4} ms, worst {:.4} ms over {} samples",
        samples[samples.len() / 2],
        samples[samples.len() - 1],
        samples.len()
    );
}

fn ms(f: impl FnOnce()) -> f64 {
    let started = Instant::now();
    f();
    started.elapsed().as_secs_f64() * 1000.0
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A world on its own, and one with a region edge at x = 0.
fn worlds() -> [(&'static str, PhysicsWorld); 2] {
    let desc = PhysicsWorldDesc {
        deterministic: true,
        rewind_ticks: 16,
        ..PhysicsWorldDesc::default()
    };
    let on_grid = PhysicsWorldDesc {
        regions: Some(RegionGrid::new(WorldPos::ORIGIN, 2048.0).unwrap()),
        ..desc.clone()
    };
    [("one region", desc), ("on the grid's edge", on_grid)]
        .map(|(n, d)| (n, PhysicsWorld::new(d).unwrap()))
}

/// 5,000 walls, 71 to a row, in `materials` materials, and its handle in the world.
fn cell(w: &mut PhysicsWorld, materials: u32) -> PreparedStaticBatch {
    cell_with(w, materials, |b| b)
}

/// [`cell`], its batch changed by `mark` before it goes in.
fn cell_with(
    w: &mut PhysicsWorld,
    materials: u32,
    mark: impl Fn(PreparedStaticBatch) -> PreparedStaticBatch,
) -> PreparedStaticBatch {
    let parts = (0..5_000u32).map(|i| StaticBatchPart {
        shape: PartShape::Cuboid([0.4, 0.8, 0.1]),
        translation: [
            (i % 71) as f32 * 0.9 - 32.0,
            1.0,
            (i / 71) as f32 * 0.9 - 32.0,
        ],
        rotation: [0.0, 0.0, 0.0, 1.0],
        material: (i % materials) as u16,
        layer: 0,
        user_tag: i,
    });
    let data = StaticBatchData {
        origin: [0.0; 3],
        shapes: Vec::new(),
        parts: parts.collect(),
    };
    let batch = match w.region_grid() {
        Some(g) => PreparedStaticBatch::prepare(&data, Some(g)).unwrap(),
        None => PreparedStaticBatch::prepare_at(&data, w.origin()).unwrap(),
    };
    let batch = mark(batch);
    w.insert_static_batch(&batch).unwrap();
    batch
}

/// The wall in 8 by 5 chunks.
fn chunks() -> Vec<ColliderDesc> {
    (0..40)
        .map(|i| ColliderDesc {
            local: Transform {
                translation: Vec3::new(
                    (i % 8) as f32 * 0.1 - 0.35,
                    (i / 8) as f32 * 0.32 - 0.64,
                    0.0,
                ),
                ..Transform::IDENTITY
            },
            hit_relevant: true,
            ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.05, 0.16, 0.1)))
        })
        .collect()
}

#[test]
#[ignore = "a benchmark"]
fn bench_destruction_bulk() {
    let _lock = exclusive();
    let jobs = JobSystem::new(0);
    let n = sample_count();
    let children = chunks();
    let (mut activate, mut let_go) = (Vec::new(), Vec::new());
    for (place, mut w) in worlds() {
        for how in ["", ", prepared", ", destructible"] {
            let mut first = Vec::new();
            for i in 0..n.min(20) {
                let batch = if how == ", destructible" {
                    cell_with(&mut w, 1, PreparedStaticBatch::destructible)
                } else {
                    cell(&mut w, 1)
                };
                if how == ", prepared" {
                    batch.prepare_part_removal();
                }
                w.step(&jobs, DT);
                drop(w.query());
                first.push(ms(|| {
                    w.replace_static_with_compound(batch.part_collider(i as u32), &children)
                        .unwrap();
                    std::hint::black_box(w.query());
                }));
                w = worlds().into_iter().find(|p| p.0 == place).unwrap().1;
            }
            if how == ", destructible" {
                keep_slower(&mut activate, &first);
            }
            report(
                &format!("a 40-chunk activation, a cell's first{how}, {place}"),
                first,
            );
        }
        let batch = cell(&mut w, 1);
        batch.prepare_part_removal();
        w.replace_static_with_compound(batch.part_collider(4_999), &[])
            .unwrap();
        w.step(&jobs, DT);
        drop(w.query());
        let (mut alone, mut later) = (Vec::new(), Vec::new());
        for i in 0..n as u32 {
            alone.push(ms(|| {
                w.replace_static_with_compound(batch.part_collider(i * 7 % 2_500), &children)
                    .unwrap();
            }));
            later.push(alone[i as usize] + ms(|| drop(std::hint::black_box(w.query()))));
            w.step(&jobs, DT);
            drop(w.query());
        }
        report(
            &format!("a 40-chunk activation, later, no query, {place}"),
            alone,
        );
        keep_slower(&mut activate, &later);
        report(&format!("a 40-chunk activation, later, {place}"), later);

        // 200 chunks of five walls, one body each.
        let mut boom = Vec::new();
        for i in 0..n.min(40) as u32 {
            let swaps: Vec<(ColliderHandle, &[ColliderDesc])> = (0..5)
                .map(|k| (batch.part_collider(2_500 + i * 5 + k), &children[..]))
                .collect();
            let made = w.replace_statics_with_compounds(&swaps).unwrap();
            w.step(&jobs, DT);
            drop(w.query());
            let all: Vec<(&ColliderHandle, BodyDesc)> = made
                .iter()
                .flatten()
                .map(|c| {
                    let p = w.query().collider_info(*c).unwrap().position;
                    (c, BodyDesc::dynamic(p))
                })
                .collect();
            let groups: Vec<(&[ColliderHandle], BodyDesc)> = all
                .iter()
                .map(|(c, d)| (std::slice::from_ref(*c), d.clone()))
                .collect();
            let mut pieces = Vec::new();
            boom.push(ms(|| {
                pieces = w.detach_groups(&groups).unwrap();
                std::hint::black_box(w.query());
            }));
            let bodies: Vec<BodyHandle> = pieces.iter().map(|p| p.body).collect();
            w.destroy_bodies(&bodies).unwrap();
        }
        keep_slower(&mut let_go, &boom);
        report(&format!("200 chunks let go as 200 bodies, {place}"), boom);
    }
    record("euc_physics::bench_activate_chunks_40", "ms", &activate);
    record("euc_physics::bench_let_go_chunks_200", "ms", &let_go);

    // 500 damaged props as a cell streams in: a wall each, swapped for 8 chunks.
    for (place, _) in worlds() {
        let mut damaged = Vec::new();
        for _ in 0..n.min(20) {
            let mut w = worlds().into_iter().find(|p| p.0 == place).unwrap().1;
            let batch = cell(&mut w, 1);
            batch.prepare_part_removal();
            drop(w.query());
            let swaps: Vec<(ColliderHandle, &[ColliderDesc])> = (0..500)
                .map(|i| (batch.part_collider(i * 10), &children[..8]))
                .collect();
            damaged.push(ms(|| {
                w.replace_statics_with_compounds(&swaps).unwrap();
                std::hint::black_box(w.query());
            }));
        }
        report(
            &format!("500 props swapped for 8 chunks each, {place}"),
            damaged,
        );
    }

    for (place, mut w) in worlds() {
        let one = [ColliderDesc::new(ShapeRef::cuboid(Vec3::new(
            0.1, 0.1, 0.1,
        )))];
        let list: Vec<(BodyDesc, &[ColliderDesc])> = (0..1_000)
            .map(|i| {
                let p = at(f64::from(i % 40) * 0.5 - 9.75, 5.0, f64::from(i / 40) * 0.5);
                (BodyDesc::dynamic(p), &one[..])
            })
            .collect();
        let (mut make, mut kill, mut make1, mut kill1) = (vec![], vec![], vec![], vec![]);
        for _ in 0..n.min(40) {
            let mut bodies = Vec::new();
            make.push(ms(|| {
                bodies = w
                    .create_bodies(&list)
                    .unwrap()
                    .iter()
                    .map(|p| p.body)
                    .collect();
            }));
            w.step(&jobs, DT);
            kill.push(ms(|| w.destroy_bodies(&bodies).unwrap()));
            w.step(&jobs, DT);
            bodies.clear();
            make1.push(ms(|| {
                for (b, c) in &list {
                    let b = w.create_body(b).unwrap();
                    w.attach_collider(b, &c[0]).unwrap();
                    bodies.push(b);
                }
            }));
            w.step(&jobs, DT);
            kill1.push(ms(|| {
                for b in &bodies {
                    w.destroy_body(*b).unwrap();
                }
            }));
            w.step(&jobs, DT);
        }
        report(&format!("1,000 bodies made together, {place}"), make);
        report(&format!("1,000 bodies made one by one, {place}"), make1);
        report(&format!("1,000 bodies removed together, {place}"), kill);
        report(&format!("1,000 bodies removed one by one, {place}"), kill1);

        // The debris cap: 1,000 asleep on the ground, then frozen.
        let ground = w.create_body(&BodyDesc::fixed(at(0.0, 4.4, 0.0))).unwrap();
        let slab = ColliderDesc::new(ShapeRef::cuboid(Vec3::new(30.0, 0.5, 30.0)));
        w.attach_collider(ground, &slab).unwrap();
        let bodies: Vec<BodyHandle> = (w.create_bodies(&list).unwrap().iter())
            .map(|p| p.body)
            .collect();
        let steps = |w: &mut PhysicsWorld| -> Vec<f64> {
            (0..n).map(|_| ms(|| w.step(&jobs, DT))).collect()
        };
        w.step(&jobs, DT);
        report(&format!("a step with 1,000 awake, {place}"), {
            (0..20).map(|_| ms(|| w.step(&jobs, DT))).collect()
        });
        // Half are frozen while awake.
        let (awake, rest) = bodies.split_at(500);
        w.freeze_to_count(awake, 0).unwrap();
        for _ in 0..90 {
            w.step(&jobs, DT);
        }
        report(
            &format!("a step with 500 frozen awake, 500 asleep, {place}"),
            steps(&mut w),
        );
        w.unfreeze_bodies(awake, 500).unwrap();
        for _ in 0..90 {
            w.step(&jobs, DT);
        }
        assert!(rest.iter().all(|b| w.is_sleeping(*b) == Some(true)));
        report(&format!("a step with 1,000 asleep, {place}"), steps(&mut w));
        report(
            &format!("1,000 frozen, {place}"),
            vec![ms(|| {
                w.freeze_to_count(&bodies, 0).unwrap();
            })],
        );
        w.step(&jobs, DT);
        report(&format!("a step with 1,000 frozen, {place}"), steps(&mut w));
    }
}
