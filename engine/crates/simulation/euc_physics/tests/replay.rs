//! Body-state snapshots of bodies that touch and are joined (PHYS-10e): on the in-house step a restore brings back their
//! contacts and what their joints hold, so what comes after it comes again bit for bit.

use euc_ecs::{World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;
use euc_verify_harness::bench::measure;

const DT: f64 = 1.0 / 60.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x.into(), y.into(), z.into()))
}

fn moved(by: Vec3) -> Transform {
    Transform {
        translation: by,
        ..Transform::IDENTITY
    }
}

/// A heap that falls on a floor and a lift: boxes, balls, capsules and dumb-bells, chains of ball joints and hinges, and a
/// flail that hangs from the world.
struct Heap {
    world: PhysicsWorld,
    lift: BodyHandle,
    tick: u32,
    /// The contacts begun and ended in the last run. Which pairs have told of an impact already is not in a body-state snapshot,
    /// so impacts are told more often after one.
    touches: Vec<CollisionEvent>,
}

impl Heap {
    /// On a grid of regions of `size` metres with a corner `off` from the middle of the heap, or on none.
    fn new(grid: Option<(f64, Vec3)>) -> Heap {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: true,
            in_house_step: true,
            regions: grid
                .map(|(size, off)| RegionGrid::new(WorldPos::ORIGIN.offset(off), size).unwrap()),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let mut names = World::new(WorldDesc::default());
        let slab = |x, y, z| ColliderDesc::new(ShapeRef::cuboid(Vec3::new(x, y, z)));
        let floor = world
            .create_body(&BodyDesc::fixed(at(0.0, -0.5, 0.0)))
            .unwrap();
        world
            .attach_collider(floor, &slab(20.0, 0.5, 20.0))
            .unwrap();
        let lift = world
            .create_body(&BodyDesc::kinematic(at(0.0, 0.2, 0.0)))
            .unwrap();
        world.attach_collider(lift, &slab(0.8, 0.1, 0.8)).unwrap();
        let mut last = None;
        for i in 0..40u32 {
            let [x, z] = [i * 7 % 5, i * 3 % 4].map(|k| k as f32 * 0.55 - 1.1);
            let place = at(x, 0.8 + (i / 8) as f32 * 0.7, z);
            let named = BodyDesc {
                entity: Some(names.spawn()),
                ..BodyDesc::dynamic(place)
            };
            let b = world.create_body(&named).unwrap();
            let turn = Quat::from_axis_angle(Vec3::new(0.6, 0.0, 0.8), i as f32 * 0.7);
            world.teleport_body(b, place, turn).unwrap();
            let ball = |x| ColliderDesc {
                local: moved(Vec3::new(x, 0.0, 0.0)),
                ..ColliderDesc::new(ShapeRef::sphere(0.15))
            };
            let shapes = match i % 4 {
                0 => vec![slab(0.25, 0.15, 0.2)],
                1 => vec![ball(0.0)],
                2 => vec![ColliderDesc::new(ShapeRef::capsule(0.2, 0.12))],
                _ => vec![ball(-0.2), ball(0.2)],
            };
            for s in &shapes {
                world.attach_collider(b, s).unwrap();
            }
            let kind = match i % 3 {
                0 => JointKind::Revolute {
                    axis: Vec3::X,
                    limits: Some([-0.5, 0.8]),
                },
                1 => JointKind::Spherical,
                _ => JointKind::Fixed,
            };
            let ends = |a: f32, b: f32| [a, b].map(|y| moved(Vec3::new(0.0, y, 0.0)));
            if let Some(last) = last.filter(|_| i % 8 > 4) {
                let [frame_a, frame_b] = ends(0.25, -0.25);
                let joint = JointDesc {
                    frame_a,
                    frame_b,
                    ..JointDesc::new(last, Some(b), kind)
                };
                world.create_joint(&joint).unwrap();
            }
            if i == 39 {
                let frame_b = moved(Vec3::new(0.3, 3.5, 0.2));
                let joint = JointDesc {
                    frame_b,
                    ..JointDesc::new(b, None, JointKind::Distance { max: 1.0 })
                };
                world.create_joint(&joint).unwrap();
            }
            last = Some(b);
        }
        Heap {
            world,
            lift,
            tick: 0,
            touches: Vec::new(),
        }
    }

    fn step(&mut self, jobs: &JobSystem) {
        self.tick += 1;
        let up = at(0.0, 0.2 + 0.1 * (self.tick as f32 * 0.1).sin(), 0.0);
        self.world
            .set_kinematic_target(self.lift, up, Quat::IDENTITY)
            .unwrap();
        self.world.step(jobs, DT);
    }

    fn run(&mut self, jobs: &JobSystem, ticks: u32) -> Vec<Vec<BodyState>> {
        self.touches.clear();
        let moving = PhysicsSnapshotFilter::moving();
        (0..ticks)
            .map(|_| {
                self.step(jobs);
                let touches = self
                    .world
                    .events()
                    .iter()
                    .filter(|e| !matches!(e, CollisionEvent::Impact { .. }));
                self.touches.extend(touches.cloned());
                self.world.snapshot_filtered(&moving).unwrap().bodies()
            })
            .collect()
    }
}

/// The furthest that any body is in one of the runs from where it is in the other, in metres.
fn apart(a: &[Vec<BodyState>], b: &[Vec<BodyState>], grid: Option<RegionGrid>) -> f32 {
    let place = |s: &BodyState| {
        let origin = grid.map_or(WorldPos::ORIGIN, |g| g.origin(s.region));
        origin.offset(s.translation)
    };
    let pairs = a.iter().flatten().zip(b.iter().flatten());
    pairs
        .map(|(a, b)| place(a).relative_to(place(b)).length())
        .fold(0.0, f32::max)
}

/// Takes snapshots as the heap falls, settles and sleeps, and goes back to each from other states of the world. Gives how far
/// it was out at the worst from the tick `counted` on, when it went back at once, and when it did after a second more.
fn goes_back(grid: Option<(f64, Vec3)>, counted: u32) -> [f32; 2] {
    let jobs = JobSystem::new(0);
    let mut heap = Heap::new(grid);
    let grid = grid.map(|(size, off)| RegionGrid::new(WorldPos::ORIGIN.offset(off), size).unwrap());
    let mut worst = [0.0f32; 2];
    for (from, all) in [
        (1, true),
        (20, false),
        (45, true),
        (100, false),
        (300, false),
    ] {
        while heap.tick < from {
            heap.step(&jobs);
        }
        let filter = if all {
            PhysicsSnapshotFilter::all()
        } else {
            PhysicsSnapshotFilter::moving()
        };
        let snapshot = heap.world.snapshot_filtered(&filter).unwrap();
        let bytes = PhysicsSnapshot::from_bytes(&snapshot.to_bytes()).unwrap();
        assert_eq!(bytes.to_bytes(), snapshot.to_bytes(), "tick {from}");
        if all {
            let full = heap.world.snapshot().to_bytes();
            assert_eq!(full, snapshot.to_bytes(), "a full one's, from tick {from}");
        }
        let first = heap.run(&jobs, 12);
        let touches = std::mem::take(&mut heap.touches);
        for (snapshot, after) in [(&snapshot, 0), (&bytes, 0), (&bytes, 60)] {
            heap.run(&jobs, after);
            heap.world.restore(snapshot).unwrap();
            heap.tick = from;
            let again = heap.run(&jobs, 12);
            if first == again {
                assert_eq!(touches, heap.touches, "from tick {from}");
            }
            let out = apart(&first, &again, grid);
            println!("{out} m from tick {from}, {after} later");
            let worst = &mut worst[usize::from(after > 0)];
            if from >= counted && first != again {
                *worst = worst.max(out.max(1e-9));
            }
        }
        heap.world.restore(&snapshot).unwrap();
        heap.tick = from;
    }
    worst
}

#[test]
fn a_heap_goes_back_bit_for_bit() {
    assert_eq!(goes_back(None, 0), [0.0; 2]);
}

/// The heap lies in one region of the grid, near two edges. Within a second a body rolls over an edge, and what crosses one has a
/// new handle in the backend, so that a contact may be worked out the other way round.
#[test]
fn a_heap_in_a_region_goes_back_bit_for_bit() {
    let [soon, late] = goes_back(Some((8.0, Vec3::new(3.0, 0.0, 3.0))), 0);
    assert_eq!(soon, 0.0);
    assert!(late < 1e-4, "{late} m");
}

/// The heap lies on the corner of four regions, and its bodies go from one to another as they meet. Until it has settled,
/// the order that a body's first contacts are solved in, which goes by the backend's handles, sets where the body goes: up to 65 mm
/// away in 12 ticks. So the count begins when it has: of 150 such heaps, 24 are over 0.1 mm away from tick 100 on and 5 from tick 300 on.
#[test]
fn a_heap_on_a_corner_goes_back_closely() {
    for (counted, most) in [(100, 0.1), (300, 1e-4)] {
        let [soon, late] = goes_back(Some((8.0, Vec3::ZERO)), counted);
        assert!(
            soon.max(late) < most,
            "from tick {counted}: {soon} and {late} m"
        );
    }
}

/// A body that is gone, and a joint, are left out, and the rest go back with what they still touch. The
/// lift is told to go on from where it was later, so what it did before going back must not show.
/// On regions about one try in 50 differs by less than 0.0001 mm, by a body near an edge (PHYS-82), and these three do not.
#[test]
fn what_is_gone_is_left_out() {
    let jobs = JobSystem::new(0);
    let grids = [None, Some((8.0, Vec3::new(3.0, 0.0, 3.0)))];
    for (grid, tick) in grids.iter().flat_map(|g| [60, 68, 78].map(|t| (*g, t))) {
        let mut heap = Heap::new(grid);
        heap.run(&jobs, tick);
        let snapshot = heap
            .world
            .snapshot_filtered(&PhysicsSnapshotFilter::moving())
            .unwrap();
        heap.run(&jobs, 5);
        let gone = snapshot.bodies()[17].handle;
        heap.world.destroy_body(gone).unwrap();
        let mut present = PhysicsSnapshot::default();
        let left_out = heap.world.restore_present(&snapshot, &mut present).unwrap();
        assert_eq!(left_out, 1);
        assert_eq!(present.bodies().len(), snapshot.bodies().len() - 1);
        let first = heap.run(&jobs, 12);
        heap.world.restore(&present).unwrap();
        heap.tick -= 12;
        let is_same = first == heap.run(&jobs, 12);
        assert!(is_same, "{grid:?} at {tick}");
    }
}

impl Heap {
    /// Does to the world, between a snapshot and its restore, what a game may: a body goes and another takes its slot, one of a
    /// dumb-bell's balls is taken for a new one, a body near the middle gets a collider more, and two are joined.
    fn disturb(&mut self, round: usize) {
        let moving = PhysicsSnapshotFilter::moving();
        let bodies = self.world.snapshot_filtered(&moving).unwrap().bodies();
        let mut dynamic = bodies.iter().filter(|b| b.kind == BodyKind::Dynamic);
        let gone = dynamic.nth(4 + round * 5).unwrap();
        let [bell, near, a, b] = [3, 8, 11, 16].map(|i| dynamic.clone().nth(i + round).unwrap());
        self.world.destroy_body(gone.handle).unwrap();
        let there = self
            .world
            .create_body(&BodyDesc::dynamic(at(0.1, 2.5, 0.1)))
            .unwrap();
        let ball = ColliderDesc::new(ShapeRef::sphere(0.2));
        self.world.attach_collider(there, &ball).unwrap();
        let old = self.world.colliders_of(bell.handle)[0];
        self.world.detach_collider(old).unwrap();
        for body in [bell, near] {
            let more = ColliderDesc {
                local: moved(Vec3::new(0.0, 0.1, 0.0)),
                ..ball.clone()
            };
            self.world.attach_collider(body.handle, &more).unwrap();
        }
        let joint = JointDesc::new(a.handle, Some(b.handle), JointKind::Distance { max: 2.0 });
        self.world.create_joint(&joint).unwrap();
    }
}

/// Goes back three times as the heap falls and settles, to a snapshot of one in `every` of the bodies that move, and gives all that can
/// be seen of it: the snapshot, the world that has gone back, and what it does after.
fn seen_going_back(grid: Option<(f64, Vec3)>, every: usize, is_disturbed: bool) -> Vec<Vec<u8>> {
    let jobs = JobSystem::new(0);
    let mut heap = Heap::new(grid);
    let mut seen = Vec::new();
    for (round, ticks) in [40, 30, 60].into_iter().enumerate() {
        heap.run(&jobs, ticks);
        let moving = PhysicsSnapshotFilter::moving();
        let all = heap.world.snapshot_filtered(&moving).unwrap().bodies();
        let some = all.iter().step_by(every).map(|b| b.handle).collect();
        let some = PhysicsSnapshotFilter {
            bodies: BodySelection::Only(some),
        };
        let snapshot = heap.world.snapshot_filtered(&some).unwrap();
        heap.run(&jobs, 9);
        if is_disturbed {
            heap.disturb(round);
            heap.run(&jobs, 2);
            heap.disturb(round);
        }
        let mut present = PhysicsSnapshot::default();
        heap.world.restore_present(&snapshot, &mut present).unwrap();
        let back = heap.world.snapshot_filtered(&moving).unwrap();
        let after = heap.run(&jobs, 9);
        seen.extend([snapshot.to_bytes(), present.to_bytes(), back.to_bytes()]);
        seen.push(format!("{after:?} {:?}", heap.touches).into_bytes());
    }
    seen
}

/// What bodies touch is found by a look at each of them or at all that touches, whichever is sooner, and it is the same: in the
/// snapshot, in the world that goes back to it, and after.
#[cfg(feature = "test-faults")]
#[test]
fn either_way_to_look_finds_the_same() {
    for grid in [None, Some((8.0, Vec3::ZERO)), Some((2.0, Vec3::ZERO))] {
        for (every, is_disturbed) in [1, 3, 20].into_iter().flat_map(|n| [(n, false), (n, true)]) {
            let runs = [0, usize::MAX].map(|times| {
                let was = faults::set_looks(Some(times));
                let seen = seen_going_back(grid, every, is_disturbed);
                faults::set_looks(was);
                seen
            });
            let is_same = runs[0] == runs[1];
            assert!(is_same, "{grid:?}, one in {every}, {is_disturbed}");
        }
    }
}

/// No bytes cause a panic: they are refused, or a world goes on from them.
#[test]
fn hostile_contacts_never_panic() {
    let jobs = JobSystem::new(0);
    for grid in [None, Some((8.0, Vec3::ZERO))] {
        let mut heap = Heap::new(grid);
        heap.run(&jobs, 60);
        let filter = PhysicsSnapshotFilter::moving();
        let good = heap.world.snapshot_filtered(&filter).unwrap();
        let bytes = good.to_bytes();
        assert!((0..bytes.len())
            .step_by(7)
            .all(|n| PhysicsSnapshot::from_bytes(&bytes[..n]).is_err()));
        let mut read = 0;
        for i in 0..600usize {
            let mut bad = bytes.clone();
            let at = i.wrapping_mul(2_654_435_761) % bytes.len();
            bad[at] = [0, 1, 0x7f, 0x80, 0xff][i % 5];
            let Ok(snapshot) = PhysicsSnapshot::from_bytes(&bad) else {
                continue;
            };
            if heap.world.restore(&snapshot).is_ok() {
                read += 1;
                heap.world.step(&jobs, DT);
            }
        }
        assert!(read > 50, "{read}");
        heap.world.restore(&good).unwrap();
    }
}

/// No regions, inside one, and on a corner of four.
const GRIDS: [Option<(f64, Vec3)>; 3] = [
    None,
    Some((
        64.0,
        Vec3 {
            x: 30.0,
            y: 0.0,
            z: 30.0,
        },
    )),
    Some((64.0, Vec3::ZERO)),
];

/// A floor and what a test puts on it.
struct Bench {
    world: PhysicsWorld,
    names: World,
    jobs: JobSystem,
}

impl Bench {
    fn new(grid: Option<(f64, Vec3)>) -> Bench {
        let world = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            in_house_detection: true,
            in_house_step: true,
            regions: grid
                .map(|(size, off)| RegionGrid::new(WorldPos::ORIGIN.offset(off), size).unwrap()),
            ..PhysicsWorldDesc::default()
        });
        let mut bench = Bench {
            world: world.unwrap(),
            names: World::new(WorldDesc::default()),
            jobs: JobSystem::new(0),
        };
        let floor = BodyDesc::fixed(at(0.0, -0.5, 0.0));
        bench.add(floor, Vec3::new(20.0, 0.5, 20.0));
        bench
    }

    fn add(&mut self, body: BodyDesc, half: Vec3) -> BodyHandle {
        let entity = Some(self.names.spawn());
        let b = self
            .world
            .create_body(&BodyDesc { entity, ..body })
            .unwrap();
        let shape = ColliderDesc::new(ShapeRef::cuboid(half));
        self.world.attach_collider(b, &shape).unwrap();
        b
    }

    /// Steps, and gives how many contacts began and ended.
    fn run(&mut self, ticks: u32) -> [usize; 2] {
        let mut told = [0; 2];
        for _ in 0..ticks {
            self.world.step(&self.jobs, DT);
            for e in self.world.events() {
                told[0] += usize::from(matches!(e, CollisionEvent::ContactBegin { .. }));
                told[1] += usize::from(matches!(e, CollisionEvent::ContactEnd { .. }));
            }
        }
        told
    }

    fn height(&self, b: BodyHandle) -> f64 {
        self.world.body_pose(b).unwrap().0 .0.y
    }

    fn only(&self, bodies: Vec<BodyHandle>) -> PhysicsSnapshot {
        let filter = PhysicsSnapshotFilter::only(bodies);
        self.world.snapshot_filtered(&filter).unwrap()
    }
}

/// A box that slept on one that is destroyed before the restore falls, as when a body is despawned inside a rollback's window.
#[test]
fn what_slept_on_the_gone_falls() {
    for (grid, between) in GRIDS.into_iter().flat_map(|g| [0, 1, 5].map(|n| (g, n))) {
        for is_subset in [false, true] {
            let what = format!("{grid:?} {between} {is_subset}");
            let mut b = Bench::new(grid);
            let low = b.add(BodyDesc::dynamic(at(1.0, 0.5, 1.0)), Vec3::ONE * 0.5);
            let high = b.add(BodyDesc::dynamic(at(1.0, 1.2, 1.0)), Vec3::ONE * 0.2);
            b.run(200);
            assert_eq!(b.world.is_sleeping(high), Some(true));
            let snapshot = b.only(vec![low, high]);
            b.world.destroy_body(low).unwrap();
            let mut ended = b.run(between)[1];
            let mut present = PhysicsSnapshot::default();
            b.world.restore_present(&snapshot, &mut present).unwrap();
            if is_subset {
                for _ in 0..60 {
                    b.world.step_subset(&b.jobs, DT, &[high]).unwrap();
                }
            } else {
                ended += b.run(60)[1];
                assert_eq!(
                    ended, 2,
                    "the low one's with the floor and the high one: {what}"
                );
            }
            let y = b.height(high);
            assert!((y - 0.2).abs() < 0.01, "{what}: {y}");
        }
    }
}

/// A box goes back to a block that has gone elsewhere and that the snapshot leaves out: their contact ends, the box falls, and
/// when both are back the contact begins again.
#[test]
fn a_contact_that_is_not_there_ends() {
    for (grid, can_sleep) in GRIDS
        .into_iter()
        .flat_map(|g| [false, true].map(|s| (g, s)))
    {
        for away in [1, 30] {
            let what = format!("{grid:?} {can_sleep} {away}");
            let mut b = Bench::new(grid);
            let block = b.add(BodyDesc::kinematic(at(1.0, 1.0, 1.0)), Vec3::ONE * 0.5);
            let place = at(1.0, 1.7, 1.0);
            let desc = BodyDesc {
                can_sleep,
                ..BodyDesc::dynamic(place)
            };
            let on = b.add(desc, Vec3::ONE * 0.2);
            b.run(200);
            assert_eq!(b.world.is_sleeping(on), Some(can_sleep));
            let snapshot = b.only(vec![on]);
            let (from, turn) = b.world.body_pose(block).unwrap();
            let elsewhere = at(1.0, 9.0, 12.0);
            b.world.teleport_body(block, elsewhere, turn).unwrap();
            b.run(away);
            b.world.restore(&snapshot).unwrap();
            assert_eq!(b.run(3), [0, 1], "{what}");
            assert!(b.height(on) < 1.695, "{what}");
            b.world.teleport_body(block, from, turn).unwrap();
            b.world.teleport_body(on, place, turn).unwrap();
            b.world.set_velocity(on, Vec3::ZERO, Vec3::ZERO).unwrap();
            assert_eq!(b.run(20), [1, 0], "{what}");
        }
    }
}

/// A joint made since the snapshot stays, and holds nothing at a restore, so all restores of one go on alike.
#[test]
fn a_joint_made_since_starts_afresh() {
    for grid in GRIDS {
        let mut b = Bench::new(grid);
        let high = b.add(BodyDesc::dynamic(at(1.0, 3.0, 1.0)), Vec3::ONE * 0.2);
        let low = b.add(BodyDesc::dynamic(at(1.0, 2.0, 1.0)), Vec3::ONE * 0.3);
        let rope = JointDesc {
            frame_b: moved(Vec3::new(1.3, 4.0, 1.0)),
            ..JointDesc::new(high, None, JointKind::Distance { max: 1.1 })
        };
        b.world.create_joint(&rope).unwrap();
        b.run(5);
        let snapshot = b.only(vec![high, low]);
        let link = JointDesc {
            frame_a: moved(Vec3::Y * -0.5),
            frame_b: moved(Vec3::Y * 0.5),
            ..JointDesc::new(high, Some(low), JointKind::Spherical)
        };
        b.world.create_joint(&link).unwrap();
        let runs = [3, 40, 0].map(|before| {
            b.run(before);
            b.world.restore(&snapshot).unwrap();
            [(); 12].map(|()| {
                b.run(1);
                b.only(vec![high, low]).bodies()
            })
        });
        assert!(runs[0] == runs[1] && runs[1] == runs[2], "{grid:?}");
    }
}

/// A contact is put back with a body that no step has seen yet, and the other body goes before a step does.
#[test]
fn a_contact_with_the_unseen_may_go() {
    for grid in GRIDS {
        let mut b = Bench::new(grid);
        let low = b.add(BodyDesc::dynamic(at(1.0, 0.2, 1.0)), Vec3::ONE * 0.2);
        let far = b.add(BodyDesc::dynamic(at(5.0, 0.2, 1.0)), Vec3::ONE * 0.2);
        let high = b.add(BodyDesc::dynamic(at(1.0, 0.61, 1.0)), Vec3::ONE * 0.2);
        let unseen = b.world.snapshot();
        b.run(30);
        let snapshot = b.only(vec![low]);
        b.world.restore(&unseen).unwrap();
        b.world.restore(&snapshot).unwrap();
        b.world.destroy_body(low).unwrap();
        b.world.step_subset(&b.jobs, DT, &[far]).unwrap();
        b.run(60);
        let y = b.height(high);
        assert!((y - 0.2).abs() < 0.01, "{grid:?}: {y}");
    }
}

/// A restore costs by what it restores: 20 bodies among 20,000 loose statics.
#[test]
#[ignore = "a benchmark"]
fn bench_restore_among_statics() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut b = Bench::new(Some((64.0, Vec3::new(30.0, 0.0, 30.0))));
    for i in 0..20_000u32 {
        let place = at((i % 200) as f32 - 100.0, -0.5, (i / 200) as f32 - 50.0);
        b.add(BodyDesc::fixed(place), Vec3::ONE * 0.5);
    }
    let few = (0..20).map(|i| BodyDesc::dynamic(at(i as f32 * 0.5, 0.2, 0.5)));
    let few: Vec<BodyHandle> = few.map(|d| b.add(d, Vec3::ONE * 0.2)).collect();
    b.run(10);
    let snapshot = b.only(few);
    b.run(1);
    measure("euc_physics::bench_restore_among_statics", || {
        b.world.restore(&snapshot).unwrap();
    });
}
