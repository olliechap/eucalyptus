//! PHYS-50: a core that has sunk in where a solid stands beside, on or against a height field or a mesh.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::character::{move_and_slide, CharacterShape, MoveSettings};
use crate::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef};

const SHAPE: CharacterShape = CharacterShape {
    radius: 0.35,
    half_height: 0.55,
    skin: 0.02,
};

/// What a core is not to be in: boxes, the space under floors, and that behind walls that are sheets.
#[derive(Default)]
struct Yard {
    /// Middle and half size.
    boxes: Vec<(Vec3, Vec3)>,
    /// Extent along x and z, height at the origin and slopes: a floor whose front is its top.
    floors: Vec<([f32; 4], [f32; 3], bool)>,
    /// Sheets at this x with their front to +x, over this z and y extent.
    walls: Vec<(f32, [f32; 4])>,
}

/// Where a yard stands and how it is turned.
#[derive(Clone, Copy)]
struct Place {
    far: f64,
    turn: Quat,
}

impl Place {
    fn at(&self, p: Vec3) -> WorldPos {
        WorldPos(DVec3::new(self.far, 0.0, self.far)).offset(self.turn.rotate(p))
    }
}

fn height([at, dx, dz]: [f32; 3], x: f32, z: f32) -> f32 {
    at + dx * x + dz * z
}

impl Yard {
    fn build(&self, place: Place) -> PhysicsWorld {
        let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
        let mut add = |at: Vec3, shape: ShapeRef| {
            let desc = BodyDesc {
                rotation: place.turn,
                ..BodyDesc::fixed(place.at(at))
            };
            let body = world.create_body(&desc).unwrap();
            world
                .attach_collider(body, &ColliderDesc::new(shape))
                .unwrap();
        };
        for (middle, half) in &self.boxes {
            add(*middle, ShapeRef::cuboid(*half));
        }
        for ([x0, x1, z0, z1], plane, is_field) in &self.floors {
            let (cols, rows) = (9u32, 9u32);
            let x = |i: u32| x0 + (x1 - x0) * i as f32 / 8.0;
            let z = |i: u32| z0 + (z1 - z0) * i as f32 / 8.0;
            let grid = |r: u32, c: u32| height(*plane, x(c), z(r));
            let places = (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c)));
            if *is_field {
                let middle = Vec3::new((x0 + x1) / 2.0, 0.0, (z0 + z1) / 2.0);
                let shape = ShapeRef::HeightField {
                    rows,
                    cols,
                    heights: places.map(|(r, c)| grid(r, c)).collect(),
                    scale: Vec3::new(x1 - x0, 1.0, z1 - z0),
                };
                add(middle, shape);
            } else {
                let cells = (0..rows - 1).flat_map(|r| (0..cols - 1).map(move |c| r * cols + c));
                let shape = ShapeRef::TriMesh {
                    vertices: places
                        .map(|(r, c)| Vec3::new(x(c), grid(r, c), z(r)))
                        .collect(),
                    indices: cells
                        .flat_map(|i| [[i, i + cols, i + 1], [i + 1, i + cols, i + cols + 1]])
                        .collect(),
                };
                add(Vec3::ZERO, shape);
            }
        }
        for (x, [z0, z1, y0, y1]) in &self.walls {
            let corners = [(*y0, *z0), (*y1, *z0), (*y1, *z1), (*y0, *z1)];
            let shape = ShapeRef::TriMesh {
                vertices: corners.map(|(y, z)| Vec3::new(*x, y, z)).to_vec(),
                indices: vec![[0, 1, 2], [0, 2, 3]],
            };
            add(Vec3::ZERO, shape);
        }
        world.step(&JobSystem::new(0), 1.0 / 60.0);
        world
    }

    /// How deep a core with its foot there is in a box, under a floor or behind a wall; at most zero if it is free.
    fn depth(&self, foot: Vec3) -> f32 {
        let tall = 2.0 * SHAPE.half_height;
        let mut most = 0.0f32;
        for (m, h) in &self.boxes {
            let x = h.x - (foot.x - m.x).abs();
            let z = h.z - (foot.z - m.z).abs();
            let y = (m.y + h.y - foot.y).min(foot.y + tall - (m.y - h.y));
            most = most.max(x.min(y).min(z));
        }
        for ([x0, x1, z0, z1], plane, _) in &self.floors {
            if (*x0..*x1).contains(&foot.x) && (*z0..*z1).contains(&foot.z) {
                most = most.max(height(*plane, foot.x, foot.z) - foot.y);
            }
        }
        for (x, [z0, z1, ..]) in &self.walls {
            if (*z0..*z1).contains(&foot.z) {
                most = most.max(x - foot.x);
            }
        }
        most
    }

    /// Where one that stands still with the foot of its core there is after a few ticks.
    fn leaves(world: &PhysicsWorld, place: Place, foot: Vec3, ticks: u32) -> Vec3 {
        let down = Vec3::new(0.0, SHAPE.radius, 0.0);
        let mut at = place.at(foot - down);
        let query = world.query();
        let (filter, settings) = (QueryFilter::default(), MoveSettings::default());
        for _ in 0..ticks {
            at = move_and_slide(&query, &SHAPE, at, Vec3::ZERO, &settings, &filter).position;
        }
        let way = at.relative_to(place.at(Vec3::ZERO));
        place.turn.inverse().rotate(way) + down
    }
}

fn scenes(t: f32, s: f32) -> Vec<(&'static str, Yard)> {
    let v = Vec3::new;
    let side = [-6.0, 0.0, -6.0, 6.0];
    let all = [-6.0, 6.0, -6.0, 6.0];
    let (level, slope) = ([0.0; 3], [0.0, 0.5 * s, 0.3]);
    let block = (v(1.5, -1.0, 0.0), v(1.5, 1.0, 5.0));
    let wall = (v(t / 2.0, 0.5, 0.0), v(t / 2.0, 1.5, 5.0));
    let yard = |boxes: Vec<(Vec3, Vec3)>, floors: Vec<([f32; 4], [f32; 3], bool)>| Yard {
        boxes,
        floors,
        walls: Vec::new(),
    };
    let mut all_of = Vec::new();
    for (is_field, names) in [
        (
            true,
            [
                "block beside field",
                "wall beside field",
                "wall on field",
                "wall on sloped field",
                "block in sloped field",
            ],
        ),
        (
            false,
            [
                "block beside mesh",
                "wall beside mesh",
                "wall on mesh",
                "wall on sloped mesh",
                "block in sloped mesh",
            ],
        ),
    ] {
        let parts = [
            yard(vec![block], vec![(side, level, is_field)]),
            yard(vec![wall], vec![(side, level, is_field)]),
            yard(vec![wall], vec![(all, level, is_field)]),
            yard(vec![wall], vec![(all, slope, is_field)]),
            yard(
                vec![(v(0.0, 0.0, 0.0), v(1.0, 0.6, 1.5))],
                vec![(all, slope, is_field)],
            ),
        ];
        all_of.extend(names.into_iter().zip(parts));
    }
    let panel = Yard {
        boxes: vec![(v(t / 2.0, 0.0, 0.0), v(t / 2.0, 3.0, 5.0))],
        walls: vec![(0.0, [-5.0, 5.0, -3.0, 3.0])],
        ..Yard::default()
    };
    let floor_to_wall = Yard {
        boxes: vec![(v(2.0, -0.5, 0.0), v(2.0, 0.5, 5.0))],
        walls: vec![(0.0, [-5.0, 5.0, -3.0, 3.0])],
        ..Yard::default()
    };
    let panel_before_wall = Yard {
        boxes: vec![(v(0.2 + t / 2.0, 0.0, 0.0), v(t / 2.0, 3.0, 5.0))],
        walls: vec![(0.0, [-5.0, 5.0, -3.0, 3.0])],
        ..Yard::default()
    };
    let corner = Yard {
        boxes: vec![(v(3.0, 0.0, 0.3 + t), v(3.0, 3.0, t))],
        walls: vec![(0.0, [-5.0, 5.0, -3.0, 3.0])],
        floors: vec![(all, level, true)],
    };
    all_of.push(("panel on mesh wall", panel));
    all_of.push(("floor to mesh wall", floor_to_wall));
    all_of.push(("panel 20 cm before mesh wall", panel_before_wall));
    all_of.push(("corner of field, mesh wall and wall", corner));
    all_of
}

/// None is left in a solid, under a floor or behind a wall. One from in front of a mesh wall went through it from half of
/// the places in a panel that stands against it, before a push looked for sheets.
#[test]
fn nothing_is_gone_through_from_a_solid_by_a_sheet() {
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |lo: f32, hi: f32| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        lo + (hi - lo) * ((s >> 40) as f32 / (1u32 << 24) as f32)
    };
    for round in 0..10 {
        let place = Place {
            far: if round % 2 == 0 { 0.0 } else { 500.0 },
            turn: Quat::from_axis_angle(Vec3::Y, next(-3.0, 3.0)),
        };
        for (name, yard) in scenes(next(0.1, 0.5), next(-1.0, 1.0)) {
            let world = yard.build(place);
            let mut left = 25;
            while left > 0 {
                let foot = Vec3::new(next(-0.4, 0.8), next(-0.5, 0.3), next(-2.0, 2.0));
                let is_behind = yard.walls.iter().any(|w| foot.x < w.0);
                if !(1e-5..0.6).contains(&yard.depth(foot)) || is_behind {
                    continue;
                }
                left -= 1;
                let end = Yard::leaves(&world, place, foot, 8);
                let deep = yard.depth(end);
                assert!(deep < 0.01, "{name}: {foot:?} to {end:?}, {deep} deep");
            }
        }
    }
}

/// D31's rows: beside the edge of a level floor whose top is that of the block, sunk by up to half its radius.
#[test]
fn a_block_flush_with_a_floor_is_left_by_its_top() {
    for (name, mut yard) in scenes(0.3, 0.0) {
        if !["block beside field", "block beside mesh"].contains(&name) {
            continue;
        }
        // Down to where the least push out of the block is up, too.
        yard.boxes[0].1.x = 1.5;
        for (far, yaw) in [
            (0.0, 0.0),
            (0.0, 1.571),
            (500.0, 0.0),
            (500.0, 0.7),
            (500.0, 3.142),
        ] {
            let place = Place {
                far,
                turn: Quat::from_axis_angle(Vec3::Y, yaw),
            };
            let world = yard.build(place);
            for sunk in [1e-5f32, 1e-3, 0.01, 0.05, 0.165] {
                for aside in [-0.02f32, -1e-3, -1e-5, 0.0, 1e-5, 1e-3, 0.02] {
                    let foot = Vec3::new(aside, -sunk, 0.3);
                    let end = Yard::leaves(&world, place, foot, 4);
                    let way = end - foot;
                    let is_up = way.x.hypot(way.z) < 1e-3 && end.y > SHAPE.radius - 1e-3;
                    assert!(is_up, "{name} {far} {yaw} {sunk} {aside}: {way:?}");
                }
            }
        }
    }
}
