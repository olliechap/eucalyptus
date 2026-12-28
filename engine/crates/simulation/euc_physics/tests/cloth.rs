//! PHYS-12a: XPBD cloth. The gallery golden is `golden/cloth_gallery.txt`; write it again with
//! `EUC_BLESS_CLOTH_GALLERY=1`, and a person approves the change.

#[path = "support/cloth_scenes.rs"]
mod cloth_scenes;

use std::fmt::Write as _;

use cloth_scenes::{cape, forty, gallery, sheet_on_box, step_one, top_row, v, wp, DT};
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::*;

const STILL: Vec3 = Vec3::ZERO;

fn sheet(size: f32, n: u32) -> ClothDesc {
    ClothDesc::new(ClothMesh::sheet(size, size, n, n), top_row(n))
}

fn run(sim: &mut ClothSim, ticks: u32, wind: Vec3, colliders: &[ClothCollider]) {
    for _ in 0..ticks {
        sim.step(DT, wind, colliders).unwrap();
    }
}

fn bits(sim: &ClothSim) -> Vec<u32> {
    let (o, p) = sim.positions();
    [o.0.x, o.0.y, o.0.z]
        .iter()
        .flat_map(|d| [d.to_bits() as u32, (d.to_bits() >> 32) as u32])
        .chain(p.iter().flat_map(|p| [p.x, p.y, p.z].map(f32::to_bits)))
        .collect()
}

/// The worst edge length over its rest length.
fn stretch(mesh: &ClothMesh, sim: &ClothSim) -> f32 {
    let p = sim.positions().1;
    let mut worst = 0.0f32;
    for t in &mesh.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (a as usize, b as usize);
            let rest = (mesh.positions[a] - mesh.positions[b]).length();
            worst = worst.max((p[a] - p[b]).length() / rest);
        }
    }
    worst
}

fn world(sim: &ClothSim, i: usize) -> WorldPos {
    let (o, p) = sim.positions();
    o.offset(p[i])
}

#[test]
fn a_new_cloth_is_its_mesh_in_authored_order() {
    let mut d = sheet(1.0, 5);
    d.position = wp(1e6, 20.0, -3.0);
    // A quarter turn about y.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    d.rotation = Quat {
        x: 0.0,
        y: half,
        z: 0.0,
        w: half,
    };
    let sim = ClothSim::new(&d).unwrap();
    let (origin, p) = sim.positions();
    assert_eq!(origin, d.position);
    assert_eq!(p.len(), 25);
    for (got, rest) in p.iter().zip(&d.mesh.positions) {
        assert!((*got - v(rest.z, rest.y, -rest.x)).length() < 1e-6);
    }
}

#[test]
fn a_hanging_sheet_settles_without_stretching() {
    let d = sheet(1.0, 16);
    let mut sim = ClothSim::new(&d).unwrap();
    run(&mut sim, 300, STILL, &[]);
    let worst = stretch(&d.mesh, &sim);
    assert!(worst < 1.02, "worst edge {worst}");
    for (p, rest) in sim.positions().1.iter().zip(&d.mesh.positions) {
        assert!((*p - *rest).length() < 0.03, "{p:?} from {rest:?}");
    }
    for c in 0..16 {
        assert_eq!(sim.positions().1[c], d.mesh.positions[c], "held");
    }
    let before = sim.positions().1.to_vec();
    sim.step(DT, STILL, &[]).unwrap();
    let moved = sim
        .positions()
        .1
        .iter()
        .zip(&before)
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0, f32::max);
    assert!(moved < 1e-3, "{moved} m in a tick after 5 s");
}

#[test]
fn compliance_makes_cloth_stretchier_and_stiffer_to_fold() {
    let hang = |stretch_compliance| {
        let d = ClothDesc {
            stretch_compliance,
            max_stretch: 2.0,
            ..sheet(1.0, 9)
        };
        let mut sim = ClothSim::new(&d).unwrap();
        run(&mut sim, 200, STILL, &[]);
        stretch(&d.mesh, &sim)
    };
    let (rigid, elastic) = (hang(0.0), hang(3e-2));
    assert!(elastic > rigid + 0.005, "{rigid} then {elastic}");

    // A sheet held flat by one edge droops less the stiffer it folds.
    let droop = |bend_compliance| {
        let mut d = ClothDesc {
            bend_compliance,
            ..sheet(0.3, 9)
        };
        for p in &mut d.mesh.positions {
            *p = v(p.x, 0.0, -p.y);
        }
        // Two rows, so the edge cannot hinge.
        d.attachments = (0..18).map(ClothAttachment::at_rest).collect();
        let mut sim = ClothSim::new(&d).unwrap();
        run(&mut sim, 400, STILL, &[]);
        sim.positions().1[80].y
    };
    let (stiff, limp) = (droop(1e-4), droop(10.0));
    assert!(limp < -0.2, "limp cloth hangs, {limp}");
    assert!(stiff > limp + 0.02, "{stiff} against {limp}");
}

#[test]
fn a_creased_rest_shape_keeps_its_crease() {
    // A quarter cylinder of 0.3 m held by its first two rows, stiff to fold, without gravity: a
    // gust bends it and it comes back.
    let mut d = ClothDesc {
        bend_compliance: 1e-5,
        gravity: STILL,
        damping: 3.0,
        ..sheet(0.45, 10)
    };
    for p in &mut d.mesh.positions {
        let t = -p.y / 0.45;
        // A parabola: no sine, the same bits everywhere.
        *p = v(p.x, -0.45 * t * (1.0 - 0.4 * t), 0.3 * t * t);
    }
    d.attachments = (0..20).map(ClothAttachment::at_rest).collect();
    let off = |sim: &ClothSim| {
        sim.positions()
            .1
            .iter()
            .zip(&d.mesh.positions)
            .map(|(a, b)| (*a - *b).length())
            .fold(0.0, f32::max)
    };
    let mut sim = ClothSim::new(&d).unwrap();
    run(&mut sim, 60, STILL, &[]);
    assert!(off(&sim) < 1e-4, "at rest it stays, {}", off(&sim));
    run(&mut sim, 20, v(0.0, 0.0, 6.0), &[]);
    let bent = off(&sim);
    assert!(bent > 0.02, "{bent}");
    run(&mut sim, 600, STILL, &[]);
    assert!(off(&sim) < 0.25 * bent, "{bent} to {}", off(&sim));
}

#[test]
fn long_range_attachments_hold_a_cape_in_a_violent_move() {
    let d = sheet(1.0, 20);
    let mut sim = ClothSim::new(&d).unwrap();
    sim.set_quality(ClothQuality::Low);
    for t in 1..60 {
        // 24 m/s with a stop and a reversal every third of a second.
        let phase = (t / 20) % 2;
        let step = f64::from(t % 20) * 0.4;
        let x = if phase == 0 { step } else { 8.0 - step };
        sim.set_frame(wp(x, 0.0, 0.0), Quat::IDENTITY).unwrap();
        sim.step(DT, STILL, &[]).unwrap();
        let p = sim.positions().1;
        for (i, at) in p.iter().enumerate().skip(20) {
            let near = (0..20)
                .map(|a| (*at - p[a]).length())
                .fold(f32::MAX, f32::min);
            // Straight down its column to the row that is held.
            let rest = (i / 20) as f32 / 19.0;
            assert!(near <= rest * 1.001 + 1e-5, "tick {t}: {near} of {rest}");
        }
    }
}

#[test]
fn cloth_stays_outside_every_shape() {
    let shapes = [
        ClothShape::Sphere { radius: 0.35 },
        ClothShape::Capsule {
            half_height: 0.3,
            radius: 0.25,
        },
        ClothShape::cuboid(v(0.4, 0.25, 0.3)),
    ];
    // Lying on its side, so the capsule's length counts.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let side = Quat {
        x: 0.0,
        y: 0.0,
        z: half,
        w: half,
    };
    for shape in shapes {
        let mut d = sheet(1.4, 24);
        for p in &mut d.mesh.positions {
            *p = v(p.x, 0.0, -p.y - 0.7);
        }
        d.attachments.clear();
        d.position = wp(0.0, 1.1, 0.0);
        d.friction = 0.6;
        let mut sim = ClothSim::new(&d).unwrap();
        let body = ClothCollider {
            rotation: side,
            ..ClothCollider::new(shape.clone(), wp(0.0, 0.5, 0.0))
        };
        let floor = ClothCollider::new(ClothShape::ground(), wp(0.0, 0.0, 0.0));
        let colliders = [body, floor];
        let mut highest = 0.0f64;
        for _ in 0..240 {
            sim.step(DT, STILL, &colliders).unwrap();
            highest = 0.0;
            for i in 0..24 * 24 {
                let p = world(&sim, i).0;
                highest = highest.max(p.y);
                // On the floor to the millimetre: it is projected last.
                assert!(p.y >= 0.01 - 1e-3, "{shape:?}: {p:?} under the floor");
                let q = v(p.x as f32, (p.y - 0.5) as f32, p.z as f32);
                let gap = match &shape {
                    ClothShape::Sphere { radius } => q.length() - radius,
                    ClothShape::Capsule {
                        half_height,
                        radius,
                    } => {
                        let x = q.x - q.x.clamp(-half_height, *half_height);
                        v(x, q.y, q.z).length() - radius
                    }
                    // The box's half extents, turned: 0.25, 0.4, 0.3.
                    ClothShape::Convex(_) => {
                        (q.x.abs() - 0.25).max(q.y.abs() - 0.4).max(q.z.abs() - 0.3)
                    }
                };
                assert!(gap >= 0.01 - 1e-3, "{shape:?}: {gap} m off the surface");
            }
        }
        assert!(highest > 0.7, "{shape:?}: it slid off, top at {highest}");
    }
}

#[test]
fn a_moving_collider_pushes_and_drags_but_does_not_throw() {
    let d = sheet(1.0, 16);
    let mut sim = ClothSim::new(&d).unwrap();
    // A ball at 6 m/s goes through where the sheet hangs.
    for t in 1..=30 {
        let ball = ClothCollider {
            velocity: v(0.0, 0.0, 6.0),
            ..ClothCollider::new(
                ClothShape::Sphere { radius: 0.2 },
                wp(0.0, -0.5, -1.5 + f64::from(t) * 0.1),
            )
        };
        let before = sim.positions().1.to_vec();
        sim.step(DT, STILL, &[ball]).unwrap();
        for (a, b) in sim.positions().1.iter().zip(&before) {
            let speed = (*a - *b).length() / DT;
            assert!(speed < 25.0, "tick {t}: {speed} m/s");
        }
    }
    let pushed = sim.positions().1.iter().map(|p| p.z).fold(0.0, f32::max);
    assert!(pushed > 0.3, "{pushed}");
}

#[test]
fn a_struck_scrap_goes_no_faster_than_what_struck_it() {
    // One triangle in the way of a ball, with no wind or weight: all its speed is from contact. A corner may go
    // faster as the scrap turns, so this is its middle.
    let mut d = ClothDesc::new(
        ClothMesh {
            positions: vec![v(-0.03, 0.02, 0.0), v(0.05, 0.03, 0.0), v(0.0, -0.06, 0.0)],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    );
    (d.gravity, d.air_drag, d.damping) = (STILL, 0.0, 0.0);
    let mut sim = ClothSim::new(&d).unwrap();
    let mut fastest = 0.0f32;
    for t in 1..=60 {
        let ball = ClothCollider {
            velocity: v(0.0, 0.0, 6.0),
            ..ClothCollider::new(
                ClothShape::Sphere { radius: 0.2 },
                wp(0.0, 0.0, -1.0 + f64::from(t) * 0.1),
            )
        };
        let before = sim.positions().1.to_vec();
        sim.step(DT, STILL, &[ball]).unwrap();
        let middle = |p: &[Vec3]| (p[0] + p[1] + p[2]) * (1.0 / 3.0);
        let moved = middle(sim.positions().1) - middle(&before);
        fastest = fastest.max(moved.length() / DT);
    }
    assert!(
        (5.8..6.06).contains(&fastest),
        "{fastest} m/s off a 6 m/s ball"
    );
}

/// How many edges pass through a triangle they share no corner with.
fn crossings(mesh: &ClothMesh, p: &[Vec3]) -> usize {
    let mut edges = std::collections::BTreeSet::new();
    for t in &mesh.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            edges.insert((a.min(b), a.max(b)));
        }
    }
    let mut found = 0;
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| p[i as usize]);
        let n = (b - a).cross(c - a);
        for (i, j) in &edges {
            if t.contains(i) || t.contains(j) {
                continue;
            }
            let (e, f) = (p[*i as usize], p[*j as usize]);
            let (de, df) = ((e - a).dot(n), (f - a).dot(n));
            if de * df >= 0.0 {
                continue;
            }
            let at = e + (f - e) * (de / (de - df));
            let inside = [(a, b), (b, c), (c, a)]
                .iter()
                .all(|(q, r)| (*r - *q).cross(at - *q).dot(n) > 0.0);
            found += usize::from(inside);
        }
    }
    found
}

#[test]
fn a_draped_sheet_does_not_pass_through_itself() {
    for mut s in gallery() {
        if !matches!(s.name, "curtain" | "sheet_on_sphere" | "sheet_on_box") {
            continue;
        }
        for t in 0..s.ticks {
            s.tick(t);
            if t % 30 == 29 {
                let n = crossings(&s.mesh, s.sim.positions().1);
                assert_eq!(n, 0, "{} after {} ticks", s.name, t + 1);
            }
        }
    }
}

#[test]
fn friction_carries_a_sheet_on_a_moving_plate() {
    let ride = |friction| {
        let mut d = sheet(0.5, 8);
        for p in &mut d.mesh.positions {
            *p = v(p.x, 0.0, -p.y);
        }
        d.attachments.clear();
        d.position = wp(0.0, 0.011, 0.0);
        d.friction = friction;
        d.air_drag = 0.0;
        let mut sim = ClothSim::new(&d).unwrap();
        for t in 1..=120 {
            let plate = ClothCollider {
                velocity: v(1.0, 0.0, 0.0),
                ..ClothCollider::new(
                    ClothShape::ground(),
                    wp(f64::from(t) * f64::from(DT), 0.0, 0.0),
                )
            };
            sim.step(DT, STILL, &[plate]).unwrap();
        }
        world(&sim, 27).0.x - f64::from(d.mesh.positions[27].x)
    };
    let (gripped, ice) = (ride(0.8), ride(0.0));
    assert!(gripped > 1.7, "{gripped} of 2 m");
    assert!(ice.abs() < 0.05, "{ice}");
}

#[test]
fn wind_lifts_a_flag_and_no_wind_blows_it_apart() {
    let d = sheet(1.0, 16);
    let lift = |speed: f32| {
        let mut sim = ClothSim::new(&d).unwrap();
        run(&mut sim, 200, v(0.0, 0.0, speed), &[]);
        let worst = stretch(&d.mesh, &sim);
        assert!(worst < 1.6, "{speed} m/s stretches it to {worst}");
        sim.positions().1[15 * 16 + 8].z
    };
    let (calm, breeze, gale) = (lift(0.0), lift(3.0), lift(20.0));
    assert!(calm.abs() < 1e-3, "{calm}");
    assert!(breeze > 0.1, "{breeze}");
    assert!(gale > breeze, "{gale}");
    // The strongest wind a step takes.
    lift(MAX_CLOTH_SPEED);

    let mut sealed = ClothSim::new(&ClothDesc {
        air_drag: 0.0,
        ..d.clone()
    })
    .unwrap();
    run(&mut sealed, 60, v(0.0, 0.0, 20.0), &[]);
    assert!(sealed.positions().1.iter().all(|p| p.z == 0.0));
}

#[test]
fn free_cloth_falls_no_faster_than_the_air_lets_it() {
    let mut d = sheet(1.0, 8);
    for p in &mut d.mesh.positions {
        *p = v(p.x, 0.0, -p.y);
    }
    d.attachments.clear();
    d.damping = 0.0;
    let fall = |d: &ClothDesc| {
        let mut sim = ClothSim::new(d).unwrap();
        run(&mut sim, 60, STILL, &[]);
        world(&sim, 27).0.y
    };
    let vacuum = fall(&ClothDesc {
        air_drag: 0.0,
        ..d.clone()
    });
    // Half g t², give or take the first-order step.
    assert!((vacuum + 4.905).abs() < 0.05, "{vacuum}");
    let flat = fall(&d);
    assert!(flat > -2.5 && flat < -1.0, "{flat}");
}

#[test]
fn seam_vertices_at_one_place_move_as_one() {
    // Two quads that share an edge by position only.
    let mesh = ClothMesh {
        positions: vec![
            v(-1.0, 0.0, 0.0),
            v(0.0, 0.0, 0.0),
            v(-1.0, -1.0, 0.0),
            v(0.0, -1.0, 0.0),
            v(-0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, -1.0, -0.0),
            v(1.0, -1.0, 0.0),
        ],
        triangles: vec![[0, 2, 3], [0, 3, 1], [4, 6, 7], [4, 7, 5]],
    };
    let mut sim = ClothSim::new(&ClothDesc::new(mesh, vec![ClothAttachment::at_rest(0)])).unwrap();
    run(&mut sim, 60, v(2.0, 0.0, 3.0), &[]);
    let p = sim.positions().1;
    assert_eq!(p.len(), 8);
    assert_eq!((p[1], p[3]), (p[4], p[6]));
    assert_ne!(p[1], v(0.0, 0.0, 0.0), "only the corner is held");
}

#[test]
fn both_sides_of_a_seam_may_be_attached() {
    let mut mesh = ClothMesh::sheet(1.0, 1.0, 5, 5);
    // The seam runs down from vertex 2, whose copy is vertex 25.
    mesh.positions.push(mesh.positions[2]);
    for t in &mut mesh.triangles {
        if t.contains(&2) && t.contains(&3) {
            *t = t.map(|i| if i == 2 { 25 } else { i });
        }
    }
    let hold = (0..5).chain([25]).map(ClothAttachment::at_rest).collect();
    let mut sim = ClothSim::new(&ClothDesc::new(mesh.clone(), hold)).unwrap();
    run(&mut sim, 60, STILL, &[]);
    let p = sim.positions().1;
    assert_eq!((p[2], p[25]), (mesh.positions[2], mesh.positions[2]));
}

#[test]
fn attachments_reach_their_targets_and_can_be_moved() {
    let mut sim = ClothSim::new(&ClothDesc {
        position: wp(100.0, 5.0, 0.0),
        ..sheet(1.0, 8)
    })
    .unwrap();
    sim.set_attachment(0, v(-0.4, 0.1, 0.0)).unwrap();
    sim.set_frame(wp(100.1, 5.0, 0.0), Quat::IDENTITY).unwrap();
    sim.step(DT, STILL, &[]).unwrap();
    let held = world(&sim, 0);
    assert!(held.distance(wp(99.7, 5.1, 0.0)) < 1e-5, "{held:?}");
    assert!(sim.set_attachment(8, STILL).is_err());
    assert!(sim.set_attachment(0, v(f32::NAN, 0.0, 0.0)).is_err());
}

#[test]
fn the_origin_follows_the_frame_and_changes_nothing() {
    // The same run 4,000 km out: whole metres, so the frame's f32 arithmetic is the same.
    let go = |x0: f64| {
        let mut sim = ClothSim::new(&ClothDesc {
            position: wp(x0, 0.0, 0.0),
            ..sheet(1.0, 12)
        })
        .unwrap();
        for t in 1..=240 {
            sim.set_frame(wp(x0 + f64::from(t) * 0.25, 0.0, 0.0), Quat::IDENTITY)
                .unwrap();
            sim.step(DT, STILL, &[]).unwrap();
        }
        let (o, p) = sim.positions();
        (o.0.x - x0, p.to_vec())
    };
    let (near, far) = (go(0.0), go(4_000_000.0));
    assert_eq!(near, far);
    assert!(near.0 > 40.0, "the origin stayed at {}", near.0);
}

#[test]
fn a_teleport_carries_the_cloth_as_it_hangs() {
    let d = sheet(1.0, 12);
    let mut sim = ClothSim::new(&d).unwrap();
    run(&mut sim, 40, v(0.0, 0.0, 6.0), &[]);
    let before = sim.positions().1.to_vec();
    // Half a turn about y.
    let turn = Quat {
        x: 0.0,
        y: 1.0,
        z: 0.0,
        w: 0.0,
    };
    let to = wp(5_000.0, 40.0, 0.0);
    sim.teleport(to, turn).unwrap();
    for (i, b) in before.iter().enumerate() {
        let want = to.offset(v(-b.x, b.y, -b.z));
        assert!(world(&sim, i).distance(want) < 1e-5);
    }
    // It goes on moving as it was: the wind turned with it gives the same next tick.
    sim.step(DT, v(0.0, 0.0, -6.0), &[]).unwrap();
    let mut stayed = ClothSim::new(&d).unwrap();
    run(&mut stayed, 41, v(0.0, 0.0, 6.0), &[]);
    for (i, b) in stayed.positions().1.iter().enumerate() {
        assert!(world(&sim, i).distance(to.offset(v(-b.x, b.y, -b.z))) < 1e-4);
    }

    // A frame that jumps farther than the carry distance does the same by itself.
    let mut jumped = ClothSim::new(&d).unwrap();
    run(&mut jumped, 40, v(0.0, 0.0, 6.0), &[]);
    jumped.set_frame(to, turn).unwrap();
    for (i, b) in before.iter().enumerate() {
        let want = to.offset(v(-b.x, b.y, -b.z));
        assert!(world(&jumped, i).distance(want) < 1e-5);
    }

    sim.reset();
    let fresh = world(&sim, 143);
    assert!(fresh.distance(to.offset(v(-0.5, -1.0, 0.0))) < 1e-5);
}

#[test]
fn bad_input_is_an_error_and_moves_nothing() {
    let good = sheet(1.0, 4);
    let nan = f32::NAN;
    type Break = fn(&mut ClothDesc);
    let breaks: [(&str, Break); 18] = [
        ("no triangles", |d| d.mesh.triangles.clear()),
        ("index", |d| d.mesh.triangles[0][0] = 16),
        ("vertex", |d| d.mesh.positions[3].x = f32::NAN),
        ("far vertex", |d| d.mesh.positions[3].x = 1e9),
        ("loose vertex", |d| d.mesh.positions.push(v(9.0, 0.0, 0.0))),
        ("position", |d| d.position = wp(f64::INFINITY, 0.0, 0.0)),
        ("rotation", |d| d.rotation.w = 2.0),
        ("attachment", |d| d.attachments[0].vertex = 16),
        ("two places", |d| {
            d.attachments[0] = ClothAttachment {
                vertex: 1,
                target: Some(STILL),
            }
        }),
        ("target", |d| {
            d.attachments[0].target = Some(v(1e6, 0.0, 0.0))
        }),
        ("stretch", |d| d.stretch_compliance = -1.0),
        ("bend", |d| d.bend_compliance = f32::INFINITY),
        ("max stretch", |d| d.max_stretch = 0.5),
        ("substeps", |d| d.substeps = 0),
        ("density", |d| d.density = 0.0),
        ("friction", |d| d.friction = -0.1),
        ("gravity", |d| d.gravity.y = f32::NAN),
        ("too many", |d| {
            d.mesh = ClothMesh::sheet(1.0, 1.0, 129, 128)
        }),
    ];
    for (name, change) in breaks {
        let mut d = good.clone();
        change(&mut d);
        assert!(ClothSim::new(&d).is_err(), "{name}");
    }

    let mut sim = ClothSim::new(&good).unwrap();
    run(&mut sim, 5, v(1.0, 0.0, 1.0), &[]);
    let before = bits(&sim);
    let at = wp(0.0, 0.0, 0.0);
    let ball = |radius| ClothCollider::new(ClothShape::Sphere { radius }, at);
    let plane = |normal| {
        let shape = ClothShape::Convex(
            [ClothPlane {
                normal,
                offset: 0.0,
            }]
            .into(),
        );
        ClothCollider::new(shape, at)
    };
    for bad in [
        ball(nan),
        ball(-1.0),
        plane(v(0.0, 2.0, 0.0)),
        ClothCollider::new(ClothShape::Convex([].into()), at),
        ClothCollider::new(ClothShape::ground(), wp(f64::NAN, 0.0, 0.0)),
        ClothCollider {
            velocity: v(1e9, 0.0, 0.0),
            ..ball(1.0)
        },
        ClothCollider {
            rotation: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            ..ball(1.0)
        },
    ] {
        assert!(
            sim.step(DT, STILL, &[ball(0.1), bad.clone()]).is_err(),
            "{bad:?}"
        );
    }
    for dt in [0.0, -DT, nan, 1.0] {
        assert!(sim.step(dt, STILL, &[]).is_err(), "dt {dt}");
    }
    assert!(sim.step(DT, v(nan, 0.0, 0.0), &[]).is_err());
    assert!(sim.step(DT, v(1e9, 0.0, 0.0), &[]).is_err());
    let many = vec![ball(0.1); MAX_CLOTH_COLLIDERS + 1];
    assert!(sim.step(DT, STILL, &many).is_err());
    assert!(sim
        .set_frame(wp(f64::NAN, 0.0, 0.0), Quat::IDENTITY)
        .is_err());
    assert!(sim
        .teleport(wp(f64::NAN, 0.0, 0.0), Quat::IDENTITY)
        .is_err());
    assert_eq!(bits(&sim), before);
}

#[test]
fn quality_scales_the_authored_substeps() {
    use euc_reflect::settings::SettingValue;
    let all = [
        ("low", ClothQuality::Low, 2),
        ("medium", ClothQuality::Medium, 4),
        ("high", ClothQuality::High, 8),
        ("ultra", ClothQuality::Ultra, 16),
    ];
    for (name, quality, substeps) in all {
        let mut cvars = euc_reflect::CVarRegistry::new();
        cvars
            .set(
                CLOTH_QUALITY_SETTING,
                "string",
                &SettingValue::Text(name.into()),
            )
            .unwrap();
        assert_eq!(ClothQuality::from_cvars(&cvars), quality);
        assert_eq!(quality.substeps(8), substeps);
    }
    assert_eq!(ClothQuality::Low.substeps(1), 1);
    assert_eq!(ClothQuality::Ultra.substeps(255), MAX_CLOTH_SUBSTEPS);
    let none = euc_reflect::CVarRegistry::new();
    assert_eq!(ClothQuality::from_cvars(&none), ClothQuality::High);
    let odd = SettingValue::Text("epic".into());
    for value in [None, Some(&odd), Some(&SettingValue::Bool(true))] {
        assert_eq!(ClothQuality::from_value(value), ClothQuality::High);
    }

    // Fewer substeps are other arithmetic, and hang much the same.
    let settle = |quality| {
        let mut sim = ClothSim::new(&sheet(1.0, 12)).unwrap();
        sim.set_quality(quality);
        run(&mut sim, 300, STILL, &[]);
        sim.positions().1[143]
    };
    let (low, ultra) = (settle(ClothQuality::Low), settle(ClothQuality::Ultra));
    assert_ne!(low, ultra);
    assert!((low - ultra).length() < 0.05, "{low:?} {ultra:?}");
}

#[test]
fn forty_capes_are_the_same_bits_on_any_number_of_workers() {
    let go = |workers: Option<usize>| {
        let mut capes = forty();
        let jobs = workers.map(JobSystem::new);
        for tick in 0..60 {
            match &jobs {
                None => {
                    for (i, (sim, at)) in capes.iter_mut().enumerate() {
                        step_one(sim, *at, i, tick);
                    }
                }
                Some(jobs) => jobs.parallel_chunks_mut(&mut capes, 1, |i, part| {
                    for (sim, at) in part {
                        step_one(sim, *at, i, tick);
                    }
                }),
            }
        }
        capes.iter().map(|(s, _)| bits(s)).collect::<Vec<_>>()
    };
    let serial = go(None);
    for workers in [0, 1, 3, 13] {
        assert!(go(Some(workers)) == serial, "{workers} workers");
    }
}

#[test]
fn a_clone_steps_on_as_the_original_does() {
    let mut a = ClothSim::new(&cape()).unwrap();
    for t in 0..30 {
        step_one(&mut a, wp(0.0, 0.0, 0.0), 0, t);
    }
    let mut b = a.clone();
    for t in 30..60 {
        step_one(&mut a, wp(0.0, 0.0, 0.0), 0, t);
    }
    for t in 30..60 {
        step_one(&mut b, wp(0.0, 0.0, 0.0), 0, t);
    }
    assert_eq!(bits(&a), bits(&b));
}

/// The gallery: six scenes, and for each the hash of every position's bits after its last tick
/// with figures a person can read. `EUC_CLOTH_GALLERY_DUMP=<dir>` writes the meshes as OBJ.
#[test]
fn cloth_gallery_matches_its_golden() {
    let mut report = String::from(
        "# scene: ticks, FNV-1a of the bits, worst stretch, lowest and highest corner (m)\n",
    );
    let dump = std::env::var_os("EUC_CLOTH_GALLERY_DUMP").map(std::path::PathBuf::from);
    for mut s in gallery() {
        let mut worst = 0.0f32;
        for t in 0..s.ticks {
            s.tick(t);
            worst = worst.max(stretch(&s.mesh, &s.sim));
        }
        let hash = bits(&s.sim)
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            });
        let (o, p) = s.sim.positions();
        let (mut lo, mut hi) = (p[0], p[0]);
        for q in p {
            lo = v(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
            hi = v(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
        }
        let (lo, hi) = (o.offset(lo).0, o.offset(hi).0);
        writeln!(
            report,
            "{}: {}, {hash:016x}, {worst:.3}, ({:.3} {:.3} {:.3}), ({:.3} {:.3} {:.3})",
            s.name, s.ticks, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
        )
        .unwrap();
        if let Some(dir) = &dump {
            let mut obj = String::new();
            for i in 0..p.len() {
                let q = world(&s.sim, i).0;
                writeln!(obj, "v {} {} {}", q.x, q.y, q.z).unwrap();
            }
            for t in &s.mesh.triangles {
                writeln!(obj, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1).unwrap();
            }
            std::fs::write(dir.join(format!("{}.obj", s.name)), obj).unwrap();
        }
    }
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/cloth_gallery.txt"
    );
    if std::env::var_os("EUC_BLESS_CLOTH_GALLERY").is_some() {
        std::fs::write(path, &report).unwrap();
    }
    let golden = std::fs::read_to_string(path).unwrap_or_default();
    assert_eq!(golden.replace("\r\n", "\n"), report);
}

#[test]
#[ignore = "a benchmark"]
fn bench_cloth_40() {
    let _alone = euc_verify_harness::bench::exclusive();
    let jobs = JobSystem::new(PhysicsWorldDesc::default().sim_job_workers());
    let mut capes = forty();
    let mut tick = 0;
    let mut step = || {
        jobs.parallel_chunks_mut(&mut capes, 1, |i, part| {
            for (sim, at) in part {
                step_one(sim, *at, i, tick);
            }
        });
        tick += 1;
    };
    for _ in 0..60 {
        step();
    }
    euc_verify_harness::bench::measure("euc_physics::bench_cloth_40", step);
}

/// The same forty capes on one thread: what a tick costs in all.
#[test]
#[ignore = "a benchmark"]
fn measure_cloth_40_serial() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mut capes = forty();
    let mut tick = 0;
    let mut step = || {
        for (i, (sim, at)) in capes.iter_mut().enumerate() {
            step_one(sim, *at, i, tick);
        }
        tick += 1;
    };
    for _ in 0..60 {
        step();
    }
    euc_verify_harness::bench::measure("euc_physics::measure_cloth_40_serial", step);
}

/// The draped sheet's tick on one thread, with and without keeping out of itself.
#[test]
#[ignore = "a benchmark"]
fn measure_self_collision() {
    let _alone = euc_verify_harness::bench::exclusive();
    for (name, self_collision) in [("on", true), ("off", false)] {
        let mut s = sheet_on_box(self_collision);
        let mut tick = 0;
        for _ in 0..120 {
            s.tick(tick);
            tick += 1;
        }
        let name = format!("euc_physics::measure_self_collision_{name}");
        euc_verify_harness::bench::measure(&name, || {
            s.tick(tick);
            tick += 1;
        });
    }
}
