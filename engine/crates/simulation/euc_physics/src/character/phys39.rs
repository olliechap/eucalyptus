//! PHYS-39's tests of the mover: the one-line envelope test agrees with the envelope's minimum,
//! the call's candidate cache gives the BVH's candidates, and placement on the start sample's
//! bounds stops at the skin (its upper bound's check removed, mutant 47, is caught).

use euc_math::{Quat, Vec3};
use rapier3d::math::Vector;
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};

use super::grader::*;
use super::mover::{self, env_min, on_line, one_clears, Line, STOP_EPS, TAU};
use super::rows::Lcg;
use super::{CharacterShape, MoveSettings};
use crate::ShapeRef;

/// On random envelopes of 1 to 12 lines with kinks (certified and values-only slopes alike),
/// whenever one line clears `[a, b]` at the threshold, the envelope's minimum there is at least
/// the threshold: the shortcut gives `env_min`'s answer, so it moves no output.
#[test]
fn one_line_clears_only_where_the_envelope_minimum_does() {
    let mut rng = Lcg(39);
    let (mut cleared, mut near) = (0u32, 0u32);
    for _ in 0..50_000 {
        let n = 1 + (rng.next() * 12.0) as usize;
        let a = 2.0 * rng.next();
        let b = a + 3.0 * rng.next();
        let ls: Vec<Line> = (0..n)
            .map(|_| {
                let cert = rng.next() < 0.7;
                Line {
                    t: a + (b - a) * (1.5 * rng.next() - 0.25),
                    c: 0.04 * rng.next(),
                    m: if cert { 0.02 * rng.sym() } else { 0.0 },
                    es: if cert { 1e-14 } else { 0.01 * rng.next() },
                    u: [0.0, 1.0, 0.0],
                    cert,
                }
            })
            .collect();
        let thr = 0.04 * rng.next();
        if one_clears(&ls, a, b, thr) {
            cleared += 1;
            let (m, _) = env_min(&ls, a, b);
            assert!(
                m >= thr,
                "one line clears but the envelope's minimum {m} < {thr}"
            );
            near += u32::from(m - thr < 1e-3);
        }
    }
    println!("cleared by one line: {cleared}, {near} within 1 mm of the threshold");
    assert!(cleared > 5_000 && near > 100, "{cleared} {near}");
}

/// A cooked compound of two cubes of 0.4 m, side by side along x.
fn cooked_compound() -> ShapeRef {
    use euc_physics_format::{encode, ConvexHull, CookedShape};
    let cube = |o: f32| {
        let (a, b) = (o, o + 0.4);
        ConvexHull {
            vertices: vec![
                [a, 0.0, 0.0],
                [b, 0.0, 0.0],
                [b, 0.4, 0.0],
                [a, 0.4, 0.0],
                [a, 0.0, 0.4],
                [b, 0.0, 0.4],
                [b, 0.4, 0.4],
                [a, 0.4, 0.4],
            ],
            triangles: vec![
                [0, 2, 1],
                [0, 3, 2],
                [4, 5, 6],
                [4, 6, 7],
                [0, 1, 5],
                [0, 5, 4],
                [2, 3, 7],
                [2, 7, 6],
                [1, 2, 6],
                [1, 6, 5],
                [0, 4, 7],
                [0, 7, 3],
            ],
        }
    };
    let bytes = encode(&CookedShape::Compound(vec![cube(0.0), cube(0.6)]), [0; 16]).unwrap();
    ShapeRef::Cooked(crate::CookedShapeRef::decode(&bytes).unwrap())
}

/// A scene of every kind of part: a floor, a wall, a trimesh, a height field, a cooked compound and
/// standing capsules, at `off` along x and z.
fn scene(off: f64) -> Vec<(euc_math::WorldPos, Quat, ShapeRef)> {
    let mut bodies = vec![
        (
            wp(off, -0.5, off),
            Quat::IDENTITY,
            ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0)),
        ),
        (
            wp(off + 2.0, 1.0, off),
            Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.4),
            ShapeRef::cuboid(Vec3::new(0.3, 1.0, 2.0)),
        ),
        (
            wp(off - 2.0, 0.0, off - 1.0),
            Quat::IDENTITY,
            ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(1.5, 0.3, 0.0),
                    Vec3::new(0.0, 0.2, 1.5),
                    Vec3::new(1.5, 0.1, 1.5),
                ],
                indices: vec![[0, 1, 2], [1, 3, 2]],
            },
        ),
        (
            wp(off, 0.05, off + 2.0),
            Quat::IDENTITY,
            ShapeRef::HeightField {
                rows: 5,
                cols: 5,
                heights: (0..25).map(|i| 0.01 * (i % 7) as f32).collect(),
                scale: Vec3::new(2.0, 1.0, 2.0),
            },
        ),
        (
            wp(off - 1.0, 0.5, off + 1.0),
            Quat::IDENTITY,
            cooked_compound(),
        ),
    ];
    for k in 0..12 {
        let a = 0.7 * f64::from(k);
        bodies.push((
            wp(off + 1.2 * a.cos(), 0.9, off + 1.2 * a.sin()),
            Quat::IDENTITY,
            ShapeRef::capsule(0.5, 0.35),
        ));
    }
    bodies
}

/// The call's candidate cache gives, for every box of a run of advances around a start, the
/// candidates the BVH gives, in the same order: boxes that stay inside the cached box, and boxes
/// that leave it and gather it again.
#[test]
fn the_call_cache_gives_the_bvh_candidates() {
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let mut rng = Lcg(3939);
    let (mut boxes, mut found, mut regathered) = (0u32, 0usize, 0u32);
    for off in [0.0, 1000.0] {
        let w = world_of(&scene(off));
        let q = w.query();
        for _ in 0..200 {
            let ctx = ctx_of(&q, &shape, &settings);
            let c = q.local(wp(off + 2.5 * rng.sym(), 0.9, off + 2.5 * rng.sym()));
            let mut last = None;
            for _ in 0..12 {
                let at = c + Vector::new(
                    (0.3 * rng.sym()) as f32,
                    (0.3 * rng.sym()) as f32,
                    (0.3 * rng.sym()) as f32,
                );
                let half = Vector::new(
                    (0.4 + 0.8 * rng.next()) as f32,
                    (0.9 + 0.3 * rng.next()) as f32,
                    (0.4 + 0.8 * rng.next()) as f32,
                );
                let aabb = Aabb::new(at - half, at + half);
                let aabb = if rng.next() < 0.1 {
                    aabb.loosened(1.0)
                } else {
                    aabb
                };
                let (mut cached, mut fresh) = (Vec::new(), Vec::new());
                ctx.candidates(&aabb, &mut cached);
                ctx.bvh_candidates(&aabb, &mut fresh);
                fresh.sort_by(|a, b| a.0.collider.cmp(&b.0.collider).then(a.1.cmp(&b.1)));
                let ids = |v: &[(&crate::query::QueryEntry, u32)]| -> Vec<_> {
                    v.iter().map(|(e, p)| (e.collider, *p)).collect()
                };
                assert_eq!(ids(&cached), ids(&fresh), "off {off}, box {aabb:?}");
                boxes += 1;
                found += fresh.len();
                let now = ctx.near_box();
                regathered += u32::from(last.is_some() && now != last);
                last = now;
            }
        }
    }
    println!("{boxes} boxes, {found} candidates, {regathered} gathered again");
    assert!(
        found > 5 * boxes as usize && regathered > 50,
        "{found} {regathered}"
    );
}

/// Placement on the start sample's bounds: over R26's property paths, every advance whose stop
/// it placed stops where the reference gap on the exact line is at the skin (within `STOP_EPS`,
/// at or over the level), and over the move before it the gap stays at or over the skin. With
/// its upper bound's check removed (mutant 47) a stop lands short of the skin.
#[test]
fn placement_on_the_bounds_stops_at_the_skin() {
    let short_with = |m: u8| -> (u32, u32, f64) {
        mover::MUTANT.with(|c| c.set(m));
        let shape = CharacterShape::default();
        let settings = MoveSettings::default();
        let (hh, r, skin) = (
            f64::from(shape.half_height),
            f64::from(shape.radius),
            f64::from(shape.skin),
        );
        let level = skin - f64::from(TAU);
        let (mut seed, mut done, mut placed, mut short) = (0u64, 0u32, 0u32, 0u32);
        let mut worst = 0.0f64;
        while done < 8_000 {
            seed += 1;
            let Some((w, c, dir, mv, _)) = super::rows::r26_prop_case(seed, &shape) else {
                continue;
            };
            done += 1;
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            mover::begin_call();
            let _ = mover::take_counters();
            let a = ctx.advance(c, dir, mv, None);
            let k = mover::take_counters();
            if k.bound_places == 0 {
                continue;
            }
            let Some(st) = a.stop else { continue };
            placed += 1;
            let parts = all_parts(&q, pd(c), 4.0);
            let gap = |t: f32| min_gap(&parts, on_line(c, dir, t), hh, r);
            let g = gap(st.t);
            if m == 0 {
                assert!(
                    g >= level - 1e-7 && g <= skin + f64::from(STOP_EPS) + 1e-7,
                    "seed {seed}: the bounds placed at a gap of {g}"
                );
                for i in 0..8 {
                    let x = st.t * i as f32 / 8.0;
                    assert!(gap(x) >= skin - 1e-7, "seed {seed}: under the skin at {x}");
                }
            }
            let over = g - (skin + f64::from(STOP_EPS));
            if over > 1e-7 {
                short += 1;
                worst = worst.max(over);
            }
        }
        mover::MUTANT.with(|c| c.set(0));
        (placed, short, worst)
    };
    let (placed, short, _) = short_with(0);
    println!("placed on the bounds: {placed}, short of the skin: {short}");
    assert!(placed > 300 && short == 0, "{placed} {short}");
    let (placed, short, worst) = short_with(47);
    println!("mutant 47: placed {placed}, short of the skin {short}, worst {worst:.2e} m");
    assert!(short > 0, "mutant 47 not caught");
}

/// The probe's start pass skips a capsule or ball neighbour only when its precise query's
/// normal would not be walkable: over capsules (upright and turned) and balls at 0, 1,000 and
/// 1,088 m, at centres around them, every part `surely_steep` names has a non-walkable normal.
#[test]
fn a_surely_steep_neighbour_is_never_walkable() {
    use crate::local_frame::precise;
    use rapier3d::math::Rotation;
    let shape = CharacterShape::default();
    let settings = MoveSettings::default();
    let mut rng = Lcg(4848);
    let axes = [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.6, 0.0, 0.8),
        Vec3::new(0.48, 0.6, 0.64),
    ];
    let (mut steep, mut walkable, mut queried) = (0u32, 0u32, 0u32);
    for off in [0.0, 1000.0, 1088.0] {
        for k in 0..300 {
            let ball = k % 3 == 0;
            let rot = if k % 2 == 0 {
                Quat::IDENTITY
            } else {
                Quat::from_axis_angle(axes[k % 4], (3.0 * rng.sym()) as f32)
            };
            let at = wp(off + rng.sym(), 0.5 * rng.sym(), off + rng.sym());
            let sh = if ball {
                ShapeRef::sphere(0.33)
            } else {
                ShapeRef::capsule(0.5, 0.33)
            };
            let w = world_of(&[(at, rot, sh)]);
            let q = w.query();
            let ctx = ctx_of(&q, &shape, &settings);
            let c0 = q.local(wp(off, 0.0, off));
            let mut cands = Vec::new();
            let big = Vector::new(10.0, 10.0, 10.0);
            ctx.bvh_candidates(&Aabb::new(c0 - big, c0 + big), &mut cands);
            assert_eq!(cands.len(), 1);
            let (e, _) = cands[0];
            for _ in 0..40 {
                let center = c0
                    + Vector::new(
                        (2.0 * rng.sym()) as f32,
                        (2.0 * rng.sym()) as f32,
                        (2.0 * rng.sym()) as f32,
                    );
                let c64 = [0, 1, 2].map(|i| f64::from(center[i]));
                let Some(c) = precise::contact_at(
                    c64,
                    Rotation::IDENTITY,
                    &ctx.capsule,
                    &e.pose,
                    &*e.shape,
                    None,
                ) else {
                    continue;
                };
                queried += 1;
                let n = Vector::new(c.normal[0] as f32, c.normal[1] as f32, c.normal[2] as f32);
                let walks = ctx.walkable(n);
                walkable += u32::from(walks);
                if ctx.surely_steep(e, center) {
                    steep += 1;
                    assert!(!walks, "off {off}, centre {center:?}, normal {n:?}");
                }
            }
        }
    }
    println!("{queried} queries: {steep} surely steep, {walkable} walkable");
    assert!(steep > 5_000 && walkable > 2_000, "{steep} {walkable}");
}
