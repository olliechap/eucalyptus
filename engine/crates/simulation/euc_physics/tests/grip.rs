//! PHYS-83: what touches one part of a mesh or one cell of a height field feels that part's material: it slides, bounces and rolls as
//! on ground of that material alone, and the impact names it.

use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{encode, CookedShape, HeightField, PartShape, TriMesh};
use euc_physics_format::{StaticBatchData, StaticBatchPart};

const DT: f64 = 1.0 / 60.0;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Mesh,
    Field,
    BatchMesh,
    BatchField,
}
const WAYS: [Way; 4] = [Way::Mesh, Way::Field, Way::BatchMesh, Way::BatchField];

/// The engine's step, or the backend's: with the engine's search for contacts, or with its own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Engine,
    Backend,
    BackendAlone,
}

/// Level ground of `rows` by `cols` square cells about the origin, a material for each.
#[derive(Clone)]
struct Ground {
    rows: usize,
    cols: usize,
    cell: f32,
    /// Row by row.
    ids: Vec<u16>,
    hole: Option<usize>,
    /// Whether the cells have a material each, or the whole has the first one's.
    by_cell: bool,
    entity: Option<Entity>,
}

impl Ground {
    /// Two cells side by side along x: `ids[0]` where x is below 0.
    fn two(ids: [u16; 2]) -> Ground {
        Ground {
            rows: 1,
            cols: 2,
            cell: 20.0,
            ids: ids.into(),
            hole: None,
            by_cell: true,
            entity: None,
        }
    }

    /// The same ground, all of one material.
    fn all_of(&self, id: u16) -> Ground {
        Ground {
            ids: vec![id; self.ids.len()],
            by_cell: false,
            ..self.clone()
        }
    }

    fn middle(&self, i: usize) -> [f64; 2] {
        let along = |i: usize, n: usize| (i as f64 + 0.5 - n as f64 / 2.0) * f64::from(self.cell);
        [
            along(i % self.cols, self.cols),
            along(i / self.cols, self.rows),
        ]
    }

    fn mesh(&self) -> TriMesh {
        let across = self.cols + 1;
        let vertices = (0..(self.rows + 1) * across).map(|i| {
            let along = |i: usize, n: usize| (i as f32 - n as f32 / 2.0) * self.cell;
            [
                along(i % across, self.cols),
                0.0,
                along(i / across, self.rows),
            ]
        });
        let cells = (0..self.ids.len()).filter(|i| Some(*i) != self.hole);
        let triangles = cells.clone().flat_map(|i| {
            let a = (i / self.cols * across + i % self.cols) as u32;
            let [b, c, d] = [a + 1, a + across as u32, a + across as u32 + 1];
            [[a, c, d], [a, d, b]]
        });
        let materials = cells.flat_map(|i| [self.ids[i]; 2]).collect();
        TriMesh {
            vertices: vertices.collect(),
            triangles: triangles.collect(),
            materials: self.by_cell.then_some(materials),
        }
    }

    fn field(&self) -> HeightField {
        let [rows, cols] = [self.rows as u32 + 1, self.cols as u32 + 1];
        HeightField {
            rows,
            cols,
            scale: [
                self.cell * self.cols as f32,
                1.0,
                self.cell * self.rows as f32,
            ],
            height_min: 0.0,
            height_step: 0.1,
            heights: vec![0; (rows * cols) as usize],
            holes: self.hole.map(|h| {
                let mut words = vec![0; self.ids.len().div_ceil(32)];
                words[h / 32] = 1 << (h % 32);
                words
            }),
            materials: self.by_cell.then(|| self.ids.clone()),
        }
    }

    fn lay(&self, w: &mut PhysicsWorld, way: Way) {
        let shape = match way {
            Way::Mesh | Way::BatchMesh => CookedShape::TriMesh(self.mesh()),
            Way::Field | Way::BatchField => CookedShape::HeightField(self.field()),
        };
        let shape = encode(&shape, [0; 16]).unwrap();
        // Where the cells have their own, the ground's is one that no cell has.
        let material = if self.by_cell { 0 } else { self.ids[0] };
        if matches!(way, Way::BatchMesh | Way::BatchField) {
            let part = StaticBatchPart {
                shape: PartShape::Cooked(0),
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                layer: 0,
                material,
                user_tag: 0,
            };
            let data = StaticBatchData {
                origin: [0.0; 3],
                shapes: vec![shape],
                parts: vec![part],
            };
            let batch = PreparedStaticBatch::prepare(&data, w.desc().regions.as_ref()).unwrap();
            w.insert_static_batch(&batch).unwrap();
            return;
        }
        let body = BodyDesc {
            entity: self.entity,
            ..BodyDesc::fixed(at(0.0, 0.0, 0.0))
        };
        let body = w.create_body(&body).unwrap();
        let shape = ShapeRef::Cooked(CookedShapeRef::decode(&shape).unwrap());
        let desc = ColliderDesc {
            material: PhysicsMaterialId(material),
            entity: self.entity,
            ..ColliderDesc::new(shape)
        };
        w.attach_collider(body, &desc).unwrap();
    }
}

/// A world with these materials, from id 1 on.
fn world(made: &[PhysicsMaterial], step: Step, regions: Option<f64>) -> PhysicsWorld {
    let mut desc = PhysicsWorldDesc {
        deterministic: true,
        in_house_detection: step != Step::BackendAlone,
        in_house_step: step == Step::Engine,
        regions: regions.map(|s| RegionGrid::new(at(0.0, 0.0, 0.0), s).unwrap()),
        ..PhysicsWorldDesc::default()
    };
    for m in made {
        desc.materials.add(m.clone()).unwrap();
    }
    PhysicsWorld::new(desc).unwrap()
}

fn add(w: &mut PhysicsWorld, body: BodyDesc, shape: ShapeRef) -> BodyHandle {
    let b = w.create_body(&body).unwrap();
    let shape = ColliderDesc {
        entity: body.entity,
        ..ColliderDesc::new(shape)
    };
    w.attach_collider(b, &shape).unwrap();
    b
}

fn cube(half: f32) -> ShapeRef {
    ShapeRef::cuboid(Vec3::new(half, half, half))
}

fn run(w: &mut PhysicsWorld, jobs: &JobSystem, ticks: usize) {
    for _ in 0..ticks {
        w.step(jobs, DT);
    }
}

type Moves = (WorldPos, Quat, (Vec3, Vec3));

fn moves(w: &PhysicsWorld, b: BodyHandle) -> Moves {
    let (p, q) = w.body_pose(b).unwrap();
    (p, q, w.body_velocity(b).unwrap())
}

fn materials(n: usize, of: impl Fn(f32) -> PhysicsMaterial) -> Vec<PhysicsMaterial> {
    let made = (0..n).map(|i| PhysicsMaterial {
        name: format!("m{i}"),
        ..of(i as f32)
    });
    made.collect()
}

/// Uneven ground: more columns than rows, or the other way round, a hole, and a material of its own in each cell.
fn patchwork(rows: usize, cols: usize) -> Ground {
    Ground {
        rows,
        cols,
        cell: 1.0,
        ids: (1..=(rows * cols) as u16).collect(),
        hole: Some(cols + 1),
        by_cell: true,
        entity: None,
    }
}

/// What a body on the middle of each cell does on ground with a material in each, and on ground all of that cell's material.
fn each_cell(
    ground: &Ground,
    made: &[PhysicsMaterial],
    (way, step, regions): (Way, Step, Option<f64>),
    ticks: usize,
    put: impl Fn(&mut PhysicsWorld, [f64; 2]) -> BodyHandle,
) -> Vec<(Moves, Moves)> {
    let jobs = JobSystem::new(0);
    let cells = (0..ground.ids.len()).filter(|i| Some(*i) != ground.hole);
    let cells: Vec<usize> = cells.collect();
    let go = |ground: &Ground| -> Vec<Moves> {
        let mut w = world(made, step, regions);
        ground.lay(&mut w, way);
        let bodies: Vec<_> = (cells.iter())
            .map(|i| put(&mut w, ground.middle(*i)))
            .collect();
        run(&mut w, &jobs, ticks);
        bodies.iter().map(|b| moves(&w, *b)).collect()
    };
    let mixed = go(ground);
    let one = |(n, i): (usize, &usize)| (mixed[n], go(&ground.all_of(ground.ids[*i]))[n]);
    cells.iter().enumerate().map(one).collect()
}

/// Each way to lay ground, on the engine's step and on the backend's, in a plain world and over the edges of regions.
fn each_way() -> impl Iterator<Item = (Way, Step, Option<f64>)> {
    let steps = WAYS
        .into_iter()
        .flat_map(|w| [Step::Engine, Step::Backend, Step::BackendAlone].map(|s| (w, s)));
    steps.flat_map(|(w, s)| [(w, s, None), (w, s, Some(16.0))])
}

#[test]
fn a_box_slides_on_each_cell_as_on_ground_of_its_material() {
    for (rows, cols) in [(4, 6), (5, 3)] {
        let ground = patchwork(rows, cols);
        let made = materials(rows * cols, |i| PhysicsMaterial {
            dynamic_friction: 0.3 + 0.05 * i,
            ..PhysicsMaterial::default()
        });
        for how in each_way() {
            let slid = each_cell(&ground, &made, how, 40, |w, [x, z]| {
                let body = BodyDesc {
                    linear_velocity: Vec3::new(1.2, 0.0, 0.0),
                    ..BodyDesc::dynamic(at(x - 0.3, 0.1, z))
                };
                add(w, body, cube(0.1))
            });
            for (i, (mixed, alone)) in slid.iter().enumerate() {
                assert_eq!(mixed, alone, "{how:?}: {i} of {rows} by {cols}");
            }
            // They do differ from cell to cell.
            let last = slid.last().unwrap().0 .0 .0.x - ground.middle(rows * cols - 1)[0];
            let first = slid[0].0 .0 .0.x - ground.middle(0)[0];
            assert!(first > last + 0.03, "{how:?}: {first} {last}");
        }
    }
}

#[test]
fn a_ball_bounces_as_on_ground_of_its_cells_material() {
    let ground = patchwork(3, 4);
    let made = materials(12, |i| PhysicsMaterial {
        restitution: 0.08 * i,
        restitution_combine: CombineMode::Max,
        ..PhysicsMaterial::default()
    });
    for how in each_way() {
        let went = each_cell(&ground, &made, how, 45, |w, [x, z]| {
            let body = BodyDesc::dynamic(at(x + 0.1, 1.0, z - 0.2));
            add(w, body, ShapeRef::sphere(0.1))
        });
        for (i, (mixed, alone)) in went.iter().enumerate() {
            assert_eq!(mixed, alone, "{how:?}: {i}");
        }
        let high = went.last().unwrap().0 .0 .0.y - went[0].0 .0 .0.y;
        assert!(high > 0.3, "{how:?}: {high}");
    }
}

/// Only the engine's step has rolling resistance.
#[test]
fn a_ball_rolls_as_far_as_on_ground_of_its_cells_material() {
    let ground = patchwork(4, 3);
    // The last has none of its own: it leaves it to the world.
    let made = materials(12, |i| PhysicsMaterial {
        rolling_resistance: (i < 11.0).then_some(0.04 + 0.01 * i),
        ..PhysicsMaterial::default()
    });
    for how in each_way().filter(|h| h.1 == Step::Engine) {
        let went = each_cell(&ground, &made, how, 30, |w, [x, z]| {
            let body = BodyDesc {
                linear_velocity: Vec3::new(0.5, 0.0, 0.0),
                angular_velocity: Vec3::new(0.0, 0.0, -5.0),
                ..BodyDesc::dynamic(at(x - 0.3, 0.1, z))
            };
            add(w, body, ShapeRef::sphere(0.1))
        });
        for (i, (mixed, alone)) in went.iter().enumerate() {
            assert_eq!(mixed, alone, "{how:?}: {i}");
        }
        let far = |n: usize, i: usize| went[n].0 .0 .0.x - ground.middle(i)[0];
        assert!(far(0, 0) > far(9, 10) + 0.03, "{how:?}");
        assert!(far(10, 11) > far(0, 0) + 0.01, "{how:?}");
    }
}

/// Only on the engine's step: the backend has one friction for each part it touches.
#[test]
fn a_box_over_a_border_stops_between_where_either_side_would_stop_it() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        dynamic_friction: 0.2 + 0.8 * i,
        ..PhysicsMaterial::default()
    });
    for (way, _, regions) in each_way().filter(|h| h.1 == Step::Engine) {
        let mut w = world(&made, Step::Engine, regions);
        Ground::two([1, 2]).lay(&mut w, way);
        let boxes = [-5.0, 0.0, 5.0].map(|x| {
            let body = BodyDesc {
                linear_velocity: Vec3::new(0.0, 0.0, 3.0),
                ..BodyDesc::dynamic(at(x, 0.25, 2.0))
            };
            add(&mut w, body, cube(0.25))
        });
        run(&mut w, &jobs, 60);
        let [ice, both, rough] = boxes.map(|b| moves(&w, b).0 .0.z - 2.0);
        assert!(
            rough + 0.1 < both && both < ice - 0.1,
            "{way:?} {regions:?}: {ice} {both} {rough}"
        );
    }
}

/// A box that lands on an edge over one side of the border: `lean` is the way its middle is from that edge.
fn leaning(lean: f64) -> BodyDesc {
    BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::Z, 0.3 * lean as f32),
        linear_velocity: Vec3::new(0.0, -3.0, 0.0),
        ..BodyDesc::dynamic(at(0.1 * lean, 0.6, 2.0))
    }
}

/// A box that lands flat with three of its corners on one side of the border: where `lean` is 1, on the side below 0.
fn three_to_one(lean: f64) -> BodyDesc {
    BodyDesc {
        rotation: Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_4),
        linear_velocity: Vec3::new(0.0, -3.0, 0.0),
        ..BodyDesc::dynamic(at(-0.2 * lean, 0.6, 2.0))
    }
}

#[test]
fn a_box_that_lands_on_an_edge_bounces_by_what_is_under_that_edge() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        restitution: 0.1 + 0.8 * i,
        restitution_combine: CombineMode::Max,
        ..PhysicsMaterial::default()
    });
    for (way, step, regions) in each_way() {
        for (lean, under) in [(1.0, 1), (-1.0, 2)] {
            let land = |ground: Ground| {
                let mut w = world(&made, step, regions);
                ground.lay(&mut w, way);
                let b = add(&mut w, leaning(lean), cube(0.25));
                let mut fell = -3.0;
                loop {
                    w.step(&jobs, DT);
                    let v = moves(&w, b).2 .0.y;
                    if v > fell {
                        return moves(&w, b);
                    }
                    fell = v;
                }
            };
            let two = Ground::two([1, 2]);
            let how = format!("{way:?} {step:?} {regions:?} {lean}");
            let mixed = land(two.clone());
            assert_eq!(mixed, land(two.all_of(under)), "{how}");
            assert_ne!(mixed, land(two.all_of(3 - under)), "{how}");
        }
    }
}

#[test]
fn an_impact_names_the_material_that_took_most_of_it() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |_| PhysicsMaterial::default());
    let mut ecs = World::new(WorldDesc::default());
    let [earth, thrown] = [(); 2].map(|()| ecs.spawn());
    let mut seen = 0;
    for (way, step, regions) in each_way() {
        if matches!(way, Way::BatchMesh | Way::BatchField) {
            continue;
        }
        for (lean, under) in [(1.0, 1), (-1.0, 2)] {
            for (n, body) in [leaning(lean), three_to_one(lean)].into_iter().enumerate() {
                // The backend gives a flat box one manifold, with the material of one part (`reviews/phys83-ruling.md`).
                if n == 1 && step != Step::Engine {
                    continue;
                }
                for is_ground_first in [true, false] {
                    let mut w = world(&made, step, regions);
                    let ground = Ground {
                        entity: Some(earth),
                        ..Ground::two([1, 2])
                    };
                    let body = BodyDesc {
                        entity: Some(thrown),
                        ..body.clone()
                    };
                    if is_ground_first {
                        ground.lay(&mut w, way);
                    }
                    add(&mut w, body, cube(0.25));
                    if !is_ground_first {
                        ground.lay(&mut w, way);
                    }
                    let named = (0..60).find_map(|_| {
                        w.step(&jobs, DT);
                        w.events().iter().find_map(|e| match e {
                            CollisionEvent::Impact {
                                a,
                                material_a,
                                material_b,
                                ..
                            } => Some(match *a == earth {
                                true => [*material_a, *material_b],
                                false => [*material_b, *material_a],
                            }),
                            _ => None,
                        })
                    });
                    assert_eq!(
                        named,
                        Some([PhysicsMaterialId(under), PhysicsMaterialId(0)]),
                        "{way:?} {step:?} {regions:?} {lean} {n} {is_ground_first}"
                    );
                    seen += 1;
                }
            }
        }
    }
    assert_eq!(seen, 64);
}

/// From every fifth tick of a slide over a border the rest is the same to the bit in a world that is put back to it.
#[test]
fn a_slide_over_a_border_goes_on_the_same_after_a_restore() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        dynamic_friction: 0.1 + 0.9 * i,
        restitution: 0.5 * i,
        rolling_resistance: Some(0.01 + 0.1 * i),
        ..PhysicsMaterial::default()
    });
    for (way, _, regions) in each_way().filter(|h| h.1 == Step::Engine) {
        let set = || {
            let mut w = world(&made, Step::Engine, regions);
            Ground::two([1, 2]).lay(&mut w, way);
            let slider = BodyDesc {
                linear_velocity: Vec3::new(3.0, 0.0, 1.0),
                rotation: Quat::from_axis_angle(Vec3::Y, 0.4),
                ..BodyDesc::dynamic(at(-1.0, 0.25, 2.0))
            };
            let roller = BodyDesc {
                linear_velocity: Vec3::new(2.0, 0.0, 0.5),
                angular_velocity: Vec3::new(0.0, 0.0, -10.0),
                ..BodyDesc::dynamic(at(-1.0, 0.2, 5.0))
            };
            let bodies = [
                add(&mut w, slider, cube(0.25)),
                add(&mut w, roller, ShapeRef::sphere(0.2)),
            ];
            (w, bodies)
        };
        let (mut w, bodies) = set();
        let (mut taken, mut kept) = (Vec::new(), Vec::new());
        let all = PhysicsSnapshotFilter::all();
        for tick in 0..90 {
            if tick % 5 == 0 {
                taken.push((tick, w.snapshot()));
                kept.push((tick, w.snapshot_filtered(&all).unwrap()));
            }
            w.step(&jobs, DT);
        }
        let end = bodies.map(|b| moves(&w, b));
        assert!(end[0].0 .0.x > 0.0 && end[1].0 .0.x > 0.5, "{end:?}");
        for (tick, bodies_then) in kept {
            w.restore(&bodies_then).unwrap();
            run(&mut w, &jobs, 90 - tick);
            let then = bodies.map(|b| moves(&w, b));
            assert_eq!(then, end, "{way:?} {regions:?} put back to {tick}");
        }
        for (tick, snapshot) in taken {
            let (mut other, bodies) = set();
            other.restore(&snapshot).unwrap();
            run(&mut other, &jobs, 90 - tick);
            let then = bodies.map(|b| moves(&other, b));
            assert_eq!(then, end, "{way:?} {regions:?} from {tick}");
        }
    }
}

/// A ball asleep on a material with rolling resistance, and one that wakes it: the same in a world put back to when it slept.
#[test]
fn what_sleeps_on_a_cell_wakes_with_its_material_after_a_restore() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        rolling_resistance: Some(0.2 - 0.15 * i),
        ..PhysicsMaterial::default()
    });
    for (way, _, regions) in each_way().filter(|h| h.1 == Step::Engine) {
        let set = |ground: &Ground| {
            let mut w = world(&made, Step::Engine, regions);
            ground.lay(&mut w, way);
            let still = BodyDesc::dynamic(at(1.0, 0.2, 3.0));
            let still = add(&mut w, still, ShapeRef::sphere(0.2));
            let other = BodyDesc::dynamic(at(3.0, 0.2, 3.0));
            let other = add(&mut w, other, ShapeRef::sphere(0.2));
            (w, [still, other])
        };
        let two = Ground::two([1, 2]);
        let go_on = |w: &mut PhysicsWorld, [still, other]: [BodyHandle; 2]| {
            assert_eq!(w.is_sleeping(still), Some(true));
            let [v, turn] = [Vec3::new(-4.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 20.0)];
            w.set_velocity(other, v, turn).unwrap();
            run(w, &jobs, 90);
            [still, other].map(|b| moves(w, b))
        };
        let (mut w, bodies) = set(&two);
        run(&mut w, &jobs, 120);
        let slept = w.snapshot();
        let end = go_on(&mut w, bodies);
        assert!(end[0].0 .0.x < 0.5, "{end:?}");
        let (mut again, bodies) = set(&two);
        again.restore(&slept).unwrap();
        assert_eq!(go_on(&mut again, bodies), end, "{way:?} {regions:?}");
    }
}

/// The ball and the box of the test of a sleeper below, and their ground.
fn at_rest(
    regions: Option<f64>,
    way: Way,
    made: &[PhysicsMaterial],
) -> (PhysicsWorld, [BodyHandle; 2]) {
    let mut w = world(made, Step::Engine, regions);
    Ground::two([1, 2]).lay(&mut w, way);
    let still = add(
        &mut w,
        BodyDesc::dynamic(at(-0.6, 0.2, 3.0)),
        ShapeRef::sphere(0.2),
    );
    let shot = BodyDesc {
        gravity_scale: 0.0,
        can_sleep: false,
        ..BodyDesc::dynamic(at(-9.0, 0.25, 3.0))
    };
    let shot = add(&mut w, shot, ShapeRef::sphere(0.2));
    (w, [still, shot])
}

/// Bodies put back from what they have moved to since, onto other parts of the same ground, in the world that they moved in: they go
/// on as if they had not left. A full snapshot brings its contacts whole; this one brings only the bodies' own.
#[test]
fn what_is_put_back_on_a_cell_has_that_cells_material_again() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        dynamic_friction: 0.2 + 0.7 * i,
        rolling_resistance: Some(0.02 + 0.2 * i),
        ..PhysicsMaterial::default()
    });
    let all = PhysicsSnapshotFilter::all();
    for (way, _, regions) in each_way().filter(|h| h.1 == Step::Engine) {
        let mut w = world(&made, Step::Engine, regions);
        Ground::two([1, 2]).lay(&mut w, way);
        let bodies = [
            add(&mut w, BodyDesc::dynamic(at(-3.0, 0.25, 2.0)), cube(0.25)),
            add(
                &mut w,
                BodyDesc::dynamic(at(-3.0, 0.2, 5.0)),
                ShapeRef::sphere(0.2),
            ),
        ];
        run(&mut w, &jobs, 10);
        let there = w.snapshot_filtered(&all).unwrap();
        let go_on = |w: &mut PhysicsWorld| {
            // Little enough that they are not looked at anew at once.
            for b in bodies {
                w.set_velocity(b, Vec3::new(0.0, 0.0, 0.6), Vec3::ZERO)
                    .unwrap();
            }
            run(w, &jobs, 30);
            bodies.map(|b| moves(w, b))
        };
        let stayed = go_on(&mut w);
        w.restore(&there).unwrap();
        for b in bodies {
            let (p, q) = w.body_pose(b).unwrap();
            w.teleport_body(b, p.offset(Vec3::new(6.0, 0.0, 0.0)), q)
                .unwrap();
        }
        run(&mut w, &jobs, 10);
        w.restore(&there).unwrap();
        assert_eq!(go_on(&mut w), stayed, "{way:?} {regions:?}");
    }
}

/// A sleeper that was taken off its ground, or to the other side of the border, is put back and struck, some of the times in the very
/// next tick, before anything looks at what it lies on.
#[test]
fn a_sleeper_put_back_and_struck_at_once_rolls_by_its_cells_material() {
    let jobs = JobSystem::new(0);
    let made = materials(2, |i| PhysicsMaterial {
        rolling_resistance: Some(0.02 + 0.2 * i),
        ..PhysicsMaterial::default()
    });
    let all = PhysicsSnapshotFilter::all();
    for (way, _, regions) in each_way().filter(|h| h.1 == Step::Engine) {
        for to in [Vec3::new(0.0, 3.0, 0.0), Vec3::new(1.2, 0.0, 0.0)] {
            let (mut w, [still, shot]) = at_rest(regions, way, &made);
            run(&mut w, &jobs, 120);
            assert_eq!(w.is_sleeping(still), Some(true));
            w.teleport_body(shot, at(-3.0, 0.25, 3.0), Quat::IDENTITY)
                .unwrap();
            w.set_velocity(shot, Vec3::new(6.0, 0.0, 0.0), Vec3::ZERO)
                .unwrap();
            let mut taken = Vec::new();
            for tick in 0..60 {
                if w.is_sleeping(still) == Some(true) {
                    taken.push((tick, w.snapshot_filtered(&all).unwrap()));
                }
                w.step(&jobs, DT);
            }
            assert!(taken.len() > 10 && taken.len() < 30, "{}", taken.len());
            let end = [still, shot].map(|b| moves(&w, b));
            for (tick, there) in taken {
                w.teleport_body(shot, at(-9.0, 0.25, 3.0), Quat::IDENTITY)
                    .unwrap();
                w.teleport_body(still, at(-0.6, 0.2, 3.0).offset(to), Quat::IDENTITY)
                    .unwrap();
                run(&mut w, &jobs, 5);
                w.restore(&there).unwrap();
                run(&mut w, &jobs, 60 - tick);
                let then = [still, shot].map(|b| moves(&w, b));
                assert_eq!(then, end, "{way:?} {regions:?} {to:?} from {tick}");
            }
        }
    }
}
