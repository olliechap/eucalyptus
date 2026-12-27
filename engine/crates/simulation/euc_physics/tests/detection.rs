//! PHYS-09c: a world whose step takes its contacts from the in-house kernel. What a pair keeps from tick to
//! tick is tested beside it, in `src/detect/tests.rs`; here is what a game would see.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

const DT: f64 = 1.0 / 60.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn desc(in_house: bool) -> PhysicsWorldDesc {
    PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: in_house,
        ..PhysicsWorldDesc::default()
    }
}

fn add(w: &mut PhysicsWorld, body: &BodyDesc, shapes: &[(Vec3, ShapeRef)]) -> BodyHandle {
    let b = w.create_body(body).unwrap();
    for (place, shape) in shapes {
        let mut c = ColliderDesc::new(shape.clone());
        c.local.translation = *place;
        w.attach_collider(b, &c).unwrap();
    }
    b
}

/// A flat sheet of `n` by `n` cells of a metre round its middle, facing up or down.
fn sheet(n: u32, up: bool) -> ShapeRef {
    let side = n + 1;
    let half = n as f32 * 0.5;
    let vertices = (0..side * side)
        .map(|i| Vec3::new((i % side) as f32 - half, 0.0, (i / side) as f32 - half))
        .collect();
    let mut indices = Vec::new();
    for i in (0..side * n).filter(|i| i % side != n) {
        for [a, b, c] in [[i, i + side, i + 1], [i + 1, i + side, i + side + 1]] {
            indices.push(if up { [a, b, c] } else { [a, c, b] });
        }
    }
    ShapeRef::TriMesh { vertices, indices }
}

fn hull(size: f32) -> ShapeRef {
    let ring = |y: f32| {
        (0..7).map(move |i| {
            let (sin, cos) = (i as f32 * 0.9).sin_cos();
            Vec3::new(sin * size, y * size, cos * size)
        })
    };
    ShapeRef::ConvexHull {
        points: ring(-0.6).chain(ring(0.5)).collect(),
    }
}

/// Every kind of shape, falling on a sheet, terrain and a box, near the edge of a region when there are
/// any.
fn heap(w: &mut PhysicsWorld) -> Vec<BodyHandle> {
    add(
        w,
        &BodyDesc::fixed(at(0.0, 0.0, 0.0)),
        &[(Vec3::ZERO, sheet(8, true))],
    );
    let terrain = ShapeRef::HeightField {
        rows: 17,
        cols: 17,
        heights: (0..17 * 17).map(|i| 0.05 * (i % 3) as f32).collect(),
        scale: Vec3::new(8.0, 1.0, 8.0),
    };
    add(
        w,
        &BodyDesc::fixed(at(8.0, 0.0, 0.0)),
        &[(Vec3::ZERO, terrain)],
    );
    let slab = ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0));
    add(
        w,
        &BodyDesc::fixed(at(0.0, -1.5, 0.0)),
        &[(Vec3::ZERO, slab)],
    );
    let ball = ShapeRef::sphere(0.25);
    let dumb_bell = vec![
        (Vec3::new(-0.3, 0.0, 0.0), ball.clone()),
        (Vec3::ZERO, ShapeRef::cuboid(Vec3::new(0.3, 0.08, 0.08))),
        (Vec3::new(0.3, 0.0, 0.0), hull(0.2)),
    ];
    let things = [
        vec![(Vec3::ZERO, ball)],
        vec![(Vec3::ZERO, ShapeRef::capsule(0.2, 0.15))],
        vec![(Vec3::ZERO, ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.25)))],
        vec![(
            Vec3::ZERO,
            ShapeRef::Cylinder {
                half_height: 0.25,
                radius: 0.2,
            },
        )],
        vec![(Vec3::ZERO, hull(0.3))],
        dumb_bell,
    ];
    (0..60)
        .map(|i| {
            let (x, z) = ((i % 6) as f32 * 1.9 - 1.5, (i / 6 % 3) as f32 - 1.0);
            let mut body = BodyDesc::dynamic(at(x, 0.5 + (i / 18) as f32 * 0.7, z));
            body.rotation = Quat::from_axis_angle(Vec3::new(0.6, 0.0, 0.8), 0.1 * i as f32);
            add(w, &body, &things[i % 6])
        })
        .collect()
}

/// Things that slide over the borders of terrain tiles and of slabs, each a body of its own (PHYS-09d).
fn slide(w: &mut PhysicsWorld) -> Vec<BodyHandle> {
    for i in 0..12 {
        let middle = 2.0 * (i % 6) as f32 - 5.0;
        let (shape, z, y) = if i < 6 {
            let terrain = ShapeRef::HeightField {
                rows: 5,
                cols: 5,
                heights: (0..25)
                    .map(|k| 0.05 * (k % 5 % 4 / 2) as f32 + 0.02 * (k / 5) as f32)
                    .collect(),
                scale: Vec3::new(2.0, 1.0, 4.0),
            };
            (terrain, 2.0, 0.0)
        } else {
            (ShapeRef::cuboid(Vec3::new(1.0, 0.5, 2.0)), -2.0, -0.5)
        };
        add(
            w,
            &BodyDesc::fixed(at(middle, y, z)),
            &[(Vec3::ZERO, shape)],
        );
    }
    let shapes = [
        ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.25)),
        hull(0.3),
        ShapeRef::Cylinder {
            half_height: 0.2,
            radius: 0.3,
        },
    ];
    (0..36)
        .map(|i| {
            let (x, z) = ((i % 6) as f32 * 1.5 - 4.5, (i / 6) as f32 * 1.2 - 3.0);
            let mut body = BodyDesc::dynamic(at(x, 0.4, z));
            body.linear_velocity = Vec3::new(4.0 - 1.5 * (i % 6) as f32, 0.0, 0.0);
            add(w, &body, &[(Vec3::ZERO, shapes[i % 3].clone())])
        })
        .collect()
}

fn hashes(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) -> Vec<u64> {
    (0..ticks)
        .map(|_| {
            w.step(jobs, DT);
            w.state_hash()
        })
        .collect()
}

/// A full snapshot has what the pairs keep, so it goes on bit for bit in the same world, in another, and
/// in both on a grid of regions, whatever the world has seen since.
#[test]
fn a_full_snapshot_goes_on_bit_for_bit() {
    let jobs = JobSystem::new(0);
    type Scene = fn(&mut PhysicsWorld) -> Vec<BodyHandle>;
    let grid = RegionGrid::new(at(-125.0, 0.0, 0.0), 256.0).unwrap();
    let scenes: [(Scene, usize); 3] = [(heap, 50), (slide, 12), (slide, 40)];
    for (scene, ticks) in scenes {
        for regions in [None, Some(grid)] {
            let desc = PhysicsWorldDesc {
                regions,
                ..desc(true)
            };
            let mut w = PhysicsWorld::new(desc.clone()).unwrap();
            scene(&mut w);
            hashes(&mut w, &jobs, ticks);
            let snapshot = w.snapshot();
            let then = hashes(&mut w, &jobs, 60);
            w.restore(&snapshot).unwrap();
            assert_eq!(hashes(&mut w, &jobs, 60), then);
            // One with shapes of its own already, one that has never seen a shape, and the first is gone.
            let mut others = [(); 2].map(|()| PhysicsWorld::new(desc.clone()).unwrap());
            scene(&mut others[0]);
            hashes(&mut others[0], &jobs, 7);
            drop(w);
            for other in &mut others {
                other.restore(&snapshot).unwrap();
                assert_eq!(hashes(other, &jobs, 60), then);
            }
        }
    }
}

/// The heap comes to rest on what is below it: all but a few of the round ones, which roll away.
///
/// On the in-house step a few of the others still tremble after 18 s in 7 of 60 starts, 1 mm apart: up to 4 of them, which
/// go up to 12 mm in 10 s more (PHYS-75).
#[test]
fn a_heap_of_every_shape_settles() {
    let jobs = JobSystem::new(0);
    let mut w = PhysicsWorld::new(desc(true)).unwrap();
    let bodies = heap(&mut w);
    let place = |w: &PhysicsWorld, i: usize| w.body_pose(bodies[i]).unwrap().0;
    let all_are_up = |w: &PhysicsWorld| {
        for i in 0..bodies.len() {
            let p = place(w, i).0;
            // Or it rolled over the edge of the slab.
            let is_off = p.x.abs().max(p.z.abs()) > 20.0;
            assert!(p.y > -0.95 || is_off, "{i} at {p:?}");
        }
    };
    // A dumb-bell on its round end rocks for up to 18 s.
    hashes(&mut w, &jobs, 1080);
    all_are_up(&w);
    let awake: Vec<_> = (0..bodies.len())
        .filter(|i| !matches!(i % 6, 0 | 1 | 3) && w.is_sleeping(bodies[*i]) != Some(true))
        .map(|i| (i, place(&w, i)))
        .collect();
    let most = if w.desc().in_house_step { 4 } else { 0 };
    assert!(awake.len() <= most, "{awake:?} still move");
    hashes(&mut w, &jobs, 600);
    all_are_up(&w);
    for (i, was) in awake {
        let went = place(&w, i).distance(was);
        assert!(went < 0.03, "{i} goes {went} m");
    }
}

/// A sheet one triangle thick holds what lies on it and what is pressed up against it, whichever way its
/// triangles face.
#[test]
fn a_sheet_holds_from_both_sides() {
    let jobs = JobSystem::new(0);
    for up in [true, false] {
        for pull in [-9.81, 9.81] {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                gravity: Vec3::new(0.0, pull, 0.0),
                ..desc(true)
            })
            .unwrap();
            add(
                &mut w,
                &BodyDesc::fixed(at(0.0, 0.0, 0.0)),
                &[(Vec3::ZERO, sheet(6, up))],
            );
            let side = -pull.signum();
            let half = Vec3::new(0.3, 0.2, 0.3);
            let shapes = [ShapeRef::sphere(0.2), ShapeRef::cuboid(half), hull(0.4)];
            let bodies: Vec<_> = (0..)
                .zip(shapes)
                .map(|(i, shape)| {
                    let place = at(i as f32 * 1.5 - 1.4, side * 0.6, 0.2);
                    add(&mut w, &BodyDesc::dynamic(place), &[(Vec3::ZERO, shape)])
                })
                .collect();
            hashes(&mut w, &jobs, 240);
            for b in bodies {
                let y = w.body_pose(b).unwrap().0 .0.y * f64::from(side);
                assert!(
                    (0.18..0.4).contains(&y),
                    "up {up}, pull {pull}: {b:?} at {y}"
                );
            }
        }
    }
}

/// A mesh or a height field on a dynamic body is refused with a way out, and only with in-house detection
/// on. On a sensor, or on a body that is not pushed, it is as it was.
#[test]
fn a_surface_on_a_dynamic_body_is_refused() {
    let terrain = ShapeRef::HeightField {
        rows: 2,
        cols: 2,
        heights: vec![0.0; 4],
        scale: Vec3::ONE,
    };
    for shape in [sheet(1, true), terrain] {
        for in_house in [false, true] {
            let mut w = PhysicsWorld::new(desc(in_house)).unwrap();
            let kinds = [BodyKind::Dynamic, BodyKind::Kinematic, BodyKind::Static];
            for (kind, sensor) in kinds.into_iter().flat_map(|k| [(k, false), (k, true)]) {
                let b = w
                    .create_body(&BodyDesc::new(kind, at(0.0, 0.0, 0.0)))
                    .unwrap();
                let mut c = ColliderDesc::new(shape.clone());
                c.sensor = sensor;
                let got = w.attach_collider(b, &c);
                if in_house && kind == BodyKind::Dynamic && !sensor {
                    let why = got.unwrap_err().to_string();
                    assert!(why.contains("use a compound of convex parts"), "{why}");
                    assert!(w.colliders_of(b).is_empty());
                } else {
                    assert!(got.is_ok(), "{in_house} {kind:?} {sensor}: {got:?}");
                }
            }
        }
    }
}

/// The calls that make, swap and let go of many at once refuse the same, and change nothing.
#[test]
fn the_bulk_calls_refuse_a_surface_that_would_be_dynamic() {
    let jobs = JobSystem::new(0);
    let refused = |got: Result<(), PhysicsError>| {
        let why = got.unwrap_err().to_string();
        assert!(why.contains("use a compound of convex parts"), "{why}");
    };
    let grid = RegionGrid::new(at(-125.0, 0.0, 0.0), 256.0).unwrap();
    for (regions, in_house) in [(None, true), (Some(grid), true), (None, false)] {
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            regions,
            ..desc(in_house)
        })
        .unwrap();
        let mesh = ColliderDesc::new(sheet(1, true));
        let sensor = ColliderDesc {
            sensor: true,
            ..mesh.clone()
        };
        let place = at(0.0, 0.0, 0.0);
        let moving = BodyDesc::dynamic(place);
        w.create_bodies(&[
            (moving.clone(), std::slice::from_ref(&sensor)),
            (BodyDesc::fixed(place), std::slice::from_ref(&mesh)),
        ])
        .unwrap();
        let fixed = w.create_body(&BodyDesc::fixed(place)).unwrap();
        let sheets = [(); 2].map(|()| w.attach_collider(fixed, &mesh).unwrap());
        let cube = ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.2, 0.2, 0.2)));
        let one = [cube];
        let made = w.create_bodies(&[(moving.clone(), &one)]).unwrap();
        let (body, cube) = (made[0].body, made[0].colliders[0]);
        w.step(&jobs, DT);
        assert_eq!(w.freeze_to_count(&[body], 0).unwrap(), [body]);
        let before = w.bodies();
        let meshes = std::slice::from_ref(&mesh);
        let results = [
            w.create_bodies(&[(moving.clone(), meshes)]).map(|_| ()),
            w.detach_children(&sheets[..1], &moving).map(|_| ()),
            w.replace_static_with_compound(cube, meshes).map(|_| ()),
            w.attach_collider(body, &mesh).map(|_| ()),
        ];
        if !in_house {
            assert!(results.iter().take(2).all(Result::is_ok), "{results:?}");
            continue;
        }
        results.into_iter().for_each(refused);
        assert_eq!(w.bodies(), before);
        assert_eq!(w.colliders_of(fixed), sheets);
        assert_eq!(w.colliders_of(body), [cube]);
        // A body that is moved but not pushed may have one.
        let carried = BodyDesc::new(BodyKind::Kinematic, place);
        w.detach_children(&sheets[..1], &carried).unwrap();
        w.unfreeze_bodies(&[body], 1).unwrap();
        w.step(&jobs, DT);
    }
}

/// Two worlds that take each other's snapshots at once, on two threads, both go on.
#[test]
fn worlds_can_restore_each_other_at_once() {
    let make = |lift: f32| {
        let mut w = PhysicsWorld::new(desc(true)).unwrap();
        for i in 0..40 {
            let shape = ShapeRef::TriMesh {
                vertices: vec![Vec3::ZERO, Vec3::Z, Vec3::new(1.0 + i as f32, lift, 0.0)],
                indices: vec![[0, 1, 2]],
            };
            add(
                &mut w,
                &BodyDesc::fixed(at(0.0, 0.0, 0.0)),
                &[(Vec3::ZERO, shape)],
            );
        }
        let snapshot = w.snapshot();
        (w, snapshot)
    };
    let ((mut a, of_a), (mut b, of_b)) = (make(0.1), make(0.2));
    let (done, wait) = std::sync::mpsc::channel();
    let threads = [
        (a.snapshot(), of_b, done.clone()),
        (b.snapshot(), of_a, done),
    ];
    let [one, two] = threads;
    let run = |w: &mut PhysicsWorld,
               (own, theirs, done): (
        PhysicsSnapshot,
        PhysicsSnapshot,
        std::sync::mpsc::Sender<()>,
    )| {
        for _ in 0..20_000 {
            w.restore(&theirs).unwrap();
            w.restore(&own).unwrap();
        }
        done.send(()).unwrap();
    };
    // Not scoped: were they to stop for good, the test has to fail and not wait for them.
    std::thread::spawn(move || run(&mut a, one));
    std::thread::spawn(move || run(&mut b, two));
    for _ in 0..2 {
        let limit = std::time::Duration::from_secs(100);
        wait.recv_timeout(limit)
            .expect("the two worlds wait for each other");
    }
}

/// Nothing but a setting (`tests/physics.rs`) or a test turns it off.
#[test]
fn it_is_on_by_default() {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    let is_whole = !is("EUC_PHYSICS_STEP", "backend");
    let desc = PhysicsWorldDesc::default();
    assert_eq!(desc.in_house_step, is_whole);
    let is_on = is_whole || is("EUC_PHYSICS_DETECTION", "in-house");
    assert_eq!(desc.in_house_detection, is_on);
}
