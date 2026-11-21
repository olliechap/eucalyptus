//! PHYS-25 PR B's cost (R84): `move_and_slide` with the mover against today's controller
//! (`faults::set_mover_off`), one pawn, 600 ticks, on the open field and along a wall, with the
//! scene at 0 and 1,000 m. Prints, per scene and controller, the mean, p99 and worst time per
//! pawn-tick, and per tick the mover's part-queries or today's shape casts (one part each here). Run with `--ignored --nocapture` in release;
//! `EUC_PHYS25_COST_RUNS` whole runs each (default 5), interleaved, the median of their means.

use std::time::Instant;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    name: &'static str,
    off: f64,
    bodies: Vec<(WorldPos, Vec3)>,
    feet: WorldPos,
    wish: fn(usize) -> Vec3,
}

const V: f32 = 4.0 / 60.0;

fn circle(i: usize) -> Vec3 {
    let a = 0.01 * i as f32;
    Vec3::new(-a.sin() * V, 0.0, a.cos() * V)
}

fn along_wall(i: usize) -> Vec3 {
    let s = if (i / 300).is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    Vec3::new(1.0, 0.0, s) * (V * std::f32::consts::FRAC_1_SQRT_2)
}

fn scenes() -> Vec<Scene> {
    let skin = f64::from(CharacterShape::default().skin);
    let mut out = Vec::new();
    for off in [0.0, 1000.0] {
        let floor = (wp(off, -0.5, off), Vec3::new(20.0, 0.5, 20.0));
        out.push(Scene {
            name: "open field",
            off,
            bodies: vec![floor],
            feet: wp(off + f64::from(V / 0.01), skin, off),
            wish: circle,
        });
        out.push(Scene {
            name: "wall",
            off,
            bodies: vec![floor, (wp(off + 1.5, 2.0, off), Vec3::new(0.5, 2.0, 10.0))],
            feet: wp(off + 0.5, skin, off - 7.0),
            wish: along_wall,
        });
    }
    out
}

fn world_of(sc: &Scene) -> PhysicsWorld {
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for &(at, half) in &sc.bodies {
        let b = w
            .create_body(&BodyDesc {
                rotation: Quat::IDENTITY,
                ..BodyDesc::fixed(at)
            })
            .unwrap();
        w.attach_collider(b, &ColliderDesc::new(ShapeRef::cuboid(half)))
            .unwrap();
    }
    w
}

/// Per-tick times (s), and the mover's queries over the run.
fn run(sc: &Scene, mover: bool) -> (Vec<f64>, u64, u64) {
    let w = world_of(sc);
    let q = w.query();
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let filter = QueryFilter::default();
    let was = faults::set_mover_off(!mover);
    let _ = take_mover_counters();
    let mut feet = sc.feet;
    let mut times = Vec::with_capacity(600);
    for i in 0..600 {
        // A measurement of wall time, outside the simulation.
        #[allow(clippy::disallowed_methods)]
        let t0 = Instant::now();
        let r = move_and_slide(&q, &shape, feet, (sc.wish)(i), &settings, &filter);
        times.push(t0.elapsed().as_secs_f64());
        feet = r.position;
    }
    let c = take_mover_counters();
    faults::set_mover_off(was);
    (times, c.queries + c.casts, c.advances)
}

/// Per run: the means, p99s and worsts, then the last run's queries and advances.
type Row = (Vec<f64>, Vec<f64>, Vec<f64>, u64, u64);

fn stats(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let p99 = v[((v.len() as f64 * 0.99).ceil() as usize).clamp(1, v.len()) - 1];
    (mean, p99, v[v.len() - 1])
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
#[ignore = "a measurement"]
fn phys25_cost_open_field_and_wall() {
    let runs: usize = std::env::var("EUC_PHYS25_COST_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    println!(
        "| scene | offset | controller | mean µs (median of {runs}) | p99 µs | worst µs | part-queries or casts per tick | advances per tick |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for sc in scenes() {
        let mut rows: [Row; 2] = Default::default();
        for _ in 0..runs {
            for (k, mover) in [false, true].into_iter().enumerate() {
                let (t, q, a) = run(&sc, mover);
                let (mean, p99, worst) = stats(t);
                rows[k].0.push(mean);
                rows[k].1.push(p99);
                rows[k].2.push(worst);
                rows[k].3 = q;
                rows[k].4 = a;
            }
        }
        for (k, name) in ["today", "mover"].into_iter().enumerate() {
            let r = &rows[k];
            println!(
                "| {} | {} | {name} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |",
                sc.name,
                sc.off,
                median(r.0.clone()) * 1e6,
                median(r.1.clone()) * 1e6,
                median(r.2.clone()) * 1e6,
                r.3 as f64 / 600.0,
                r.4 as f64 / 600.0,
            );
        }
    }
}
