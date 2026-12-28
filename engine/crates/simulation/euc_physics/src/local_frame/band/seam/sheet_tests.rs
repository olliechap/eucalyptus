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

thread_local! {
    /// Leaves sheets out, as before PHYS-50, to compare with.
    pub(super) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a core is not to be in: boxes, the space under floors, and that behind walls that are sheets.
#[derive(Default)]
struct Yard {
    /// Middle and half size.
    boxes: Vec<(Vec3, Vec3)>,
    /// Extent along x and z, height at the origin and slopes: a floor whose front is its top.
    floors: Vec<([f32; 4], [f32; 3], bool)>,
    /// Sheets at this x with their front to +x, over this z and y extent.
    walls: Vec<(f32, [f32; 4])>,
    /// Boxes with their fronts out, closed, all in one mesh: middle and half size.
    slabs: Vec<(Vec3, Vec3)>,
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
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for (m, h) in &self.slabs {
            let side = |i: u32, h: f32| if i == 0 { -h } else { h };
            let corner =
                |i: u32| *m + Vec3::new(side(i & 1, h.x), side(i & 2, h.y), side(i & 4, h.z));
            #[rustfmt::skip]
            let sides = [
                [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
                [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
            ];
            let first = vertices.len() as u32;
            indices.extend(sides.map(|t: [u32; 3]| t.map(|i| first + i)));
            vertices.extend((0..8).map(corner));
        }
        if !indices.is_empty() {
            add(Vec3::ZERO, ShapeRef::TriMesh { vertices, indices });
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
        for (m, h) in self.boxes.iter().chain(&self.slabs) {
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
        ..Yard::default()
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
        ..Yard::default()
    };
    all_of.push(("panel on mesh wall", panel));
    all_of.push(("floor to mesh wall", floor_to_wall));
    all_of.push(("panel 20 cm before mesh wall", panel_before_wall));
    all_of.push(("corner of field, mesh wall and wall", corner));
    all_of
}

/// Numbers at random, the same each time.
struct Dice(u64);

impl Dice {
    fn between(&mut self, lo: f32, hi: f32) -> f32 {
        let s = &mut self.0;
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        lo + (hi - lo) * ((*s >> 40) as f32 / (1u32 << 24) as f32)
    }

    /// The origin or 500 m out by turns, turned at random.
    fn place(&mut self, round: u32) -> Place {
        Place {
            far: if round.is_multiple_of(2) { 0.0 } else { 500.0 },
            turn: Quat::from_axis_angle(Vec3::Y, self.between(-3.0, 3.0)),
        }
    }
}

/// [`Yard::leaves`] with sheets left out where pushes lead, as before PHYS-50.
fn leaves_before(world: &PhysicsWorld, place: Place, foot: Vec3) -> Vec3 {
    OFF.set(true);
    let end = Yard::leaves(world, place, foot, 8);
    OFF.set(false);
    end
}

/// None is left in a solid, under a floor or behind a wall, and one in the nearer third of a wall goes back. From half of the
/// places in a panel that stands against a mesh wall one went through it, before a push looked for sheets.
#[test]
fn nothing_is_gone_through_from_a_solid_by_a_sheet() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for round in 0..10 {
        let place = dice.place(round);
        let thick = dice.between(0.1, 0.5);
        for (name, yard) in scenes(thick, dice.between(-1.0, 1.0)) {
            let world = yard.build(place);
            let mut left = 25;
            while left > 0 {
                let (x, y) = (dice.between(-0.4, 0.8), dice.between(-0.5, 0.3));
                let foot = Vec3::new(x, y, dice.between(-2.0, 2.0));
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

/// A push out of the wall and uphill ends under the ground, and the next look finds the way up: that is no reason to go
/// through the wall. (One that sinks into ground that falls away through the wall is pushed out along the ground's front,
/// and so through it, as it always was.)
#[test]
fn a_slope_sends_none_through_a_wall() {
    let mut dice = Dice(0x2545_f491_4f6c_dd1d);
    for round in 0..12 {
        let place = dice.place(round);
        let thick = dice.between(0.1, 0.4);
        for (name, yard) in scenes(thick, dice.between(-1.4, 1.4)) {
            if !name.starts_with("wall on sloped") {
                continue;
            }
            let world = yard.build(place);
            for _ in 0..25 {
                let (x, z) = (dice.between(0.0, thick / 3.0), dice.between(-1.0, 1.0));
                let floor = height(yard.floors[0].1, x, z);
                let foot = Vec3::new(x, floor - dice.between(-0.1, 0.17), z);
                let end = Yard::leaves(&world, place, foot, 8);
                let was = leaves_before(&world, place, foot);
                let is_through = end.x > thick && was.x < thick;
                assert!(
                    !is_through,
                    "{name} {thick}: {foot:?} to {end:?}, was {was:?}"
                );
            }
        }
    }
}

/// A closed mesh floor is behind the core from below as well as from above.
#[test]
fn a_closed_mesh_floor_leads_through_no_wall() {
    let mut dice = Dice(0x1234_5678_9abc_def1);
    let v = Vec3::new;
    for round in 0..16 {
        let place = dice.place(round);
        let (thick, deep) = (dice.between(0.08, 0.4), dice.between(0.6, 1.1));
        let floor = (v(-2.0, -deep / 2.0, 0.0), v(2.0, deep / 2.0, 4.0));
        let beside = |boxes| Yard {
            boxes,
            slabs: vec![floor],
            ..Yard::default()
        };
        let wall = beside(vec![(v(thick / 2.0, 0.5, 0.0), v(thick / 2.0, 2.5, 4.0))]);
        let level = beside(vec![(v(2.0, -0.5, 0.0), v(2.0, 0.5, 4.0))]);
        let (by_wall, by_level) = (wall.build(place), level.build(place));
        for _ in 0..25 {
            let (x, z) = (dice.between(-0.4, thick / 2.0), dice.between(-1.0, 1.0));
            let foot = v(x, -dice.between(-0.05, 0.17), z);
            let end = Yard::leaves(&by_wall, place, foot, 8);
            let was = leaves_before(&by_wall, place, foot);
            let is_through = end.x > thick && was.x < thick && wall.depth(was) < 0.05;
            assert!(
                !is_through,
                "{thick} {deep}: {foot:?} to {end:?}, was {was:?}"
            );
            let foot = v(x, foot.y.min(-1e-4), z);
            let end = Yard::leaves(&by_level, place, foot, 8);
            assert!(end.y > 0.3, "{thick} {deep}: {foot:?} to {end:?}");
        }
    }
}

/// PHYS-80: the core in the top of a slab goes through its underside too if that is thinner than the core is deep, and is
/// behind it if not. Neither is a reason to go down.
#[test]
fn a_thin_closed_mesh_is_left_by_its_top() {
    let mut dice = Dice(0x5eed_0f80_1234_5678);
    let v = Vec3::new;
    for round in 0..20 {
        let place = dice.place(round);
        let (thick, wide) = (dice.between(0.08, 0.4), dice.between(0.05, 0.2));
        let slab = |at: f32, x: f32| Yard {
            slabs: vec![(v(at, -thick / 2.0, 0.0), v(x, thick / 2.0, 4.0))],
            ..Yard::default()
        };
        let mut on = slab(0.0, 4.0);
        on.boxes = vec![(v(wide, 1.5, 0.0), v(wide, 1.5, 4.0))];
        let mut beside = slab(-2.0, 2.0);
        beside.boxes = vec![(v(wide, 0.5, 0.0), v(wide, 2.5, 4.0))];
        for (name, yard) in [
            ("alone", slab(0.0, 4.0)),
            ("wall on", on),
            ("beside", beside),
        ] {
            let world = yard.build(place);
            for _ in 0..25 {
                let (x, z) = (dice.between(-0.4, wide), dice.between(-1.0, 1.0));
                let foot = v(x, -dice.between(1e-4, 0.17), z);
                let end = Yard::leaves(&world, place, foot, 8);
                let deep = yard.depth(end);
                assert!(
                    end.y > 0.0 && deep < 0.01,
                    "{name} {thick}: {foot:?} to {end:?}"
                );
            }
        }
    }
}

/// A head in the underside of a ceiling goes back down, and a foot in the floor of a room stays in the room.
#[test]
fn a_closed_mesh_room_keeps_who_is_in_it() {
    let mut dice = Dice(0x0c10_5ed0_4004_0001);
    let v = Vec3::new;
    let tall = 2.0 * SHAPE.half_height;
    for round in 0..20 {
        let place = dice.place(round);
        let t = dice.between(0.03, 0.2);
        let ceiling = Yard {
            slabs: vec![(v(0.0, t, 0.0), v(4.0, t, 4.0))],
            ..Yard::default()
        };
        let world = ceiling.build(place);
        for _ in 0..25 {
            let (x, z) = (dice.between(-1.0, 1.0), dice.between(-1.0, 1.0));
            let foot = v(x, dice.between(0.01, 0.5) - tall, z);
            let end = Yard::leaves(&world, place, foot, 8);
            assert!(end.y < -tall, "{t}: {foot:?} to {end:?}");
        }
        // Three metres wide and high, from the floor's top at 0.
        let (w, o) = (1.5, 1.5 + 2.0 * t);
        let room = Yard {
            slabs: vec![
                (v(0.0, -t, 0.0), v(o, t, o)),
                (v(0.0, 3.0 + t, 0.0), v(o, t, o)),
                (v(-w - t, 1.5, 0.0), v(t, 1.5, o)),
                (v(w + t, 1.5, 0.0), v(t, 1.5, o)),
                (v(0.0, 1.5, -w - t), v(w, 1.5, t)),
                (v(0.0, 1.5, w + t), v(w, 1.5, t)),
            ],
            ..Yard::default()
        };
        let world = room.build(place);
        for i in 0..25 {
            let by_wall = w - dice.between(0.0, 0.3);
            let x = if i % 2 == 0 { by_wall } else { -by_wall };
            let z = [by_wall, dice.between(-1.0, 1.0)][i % 5 % 2];
            let foot = v(x, -dice.between(1e-4, 0.17), z);
            let end = Yard::leaves(&world, place, foot, 8);
            let is_in = end.x.abs() < w && end.z.abs() < w && (0.0..0.6).contains(&end.y);
            assert!(is_in, "{t}: {foot:?} to {end:?}");
        }
    }
}

/// Where a sheet is all there is, the answer is the band's own.
#[test]
fn a_sheet_alone_keeps_its_bits() {
    let mut dice = Dice(0x0bad_cafe_dead_beef);
    let slab = Yard {
        slabs: vec![(Vec3::new(0.0, -0.4, 0.0), Vec3::new(4.0, 0.4, 4.0))],
        ..Yard::default()
    };
    for round in 0..4 {
        let place = dice.place(round);
        let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
        let desc = BodyDesc {
            rotation: place.turn,
            ..BodyDesc::fixed(place.at(Vec3::ZERO))
        };
        let body = world.create_body(&desc).unwrap();
        let hills = ShapeRef::HeightField {
            rows: 33,
            cols: 33,
            heights: (0..33 * 33).map(|_| dice.between(-0.15, 0.15)).collect(),
            scale: Vec3::new(8.0, 1.0, 8.0),
        };
        world
            .attach_collider(body, &ColliderDesc::new(hills))
            .unwrap();
        world.step(&JobSystem::new(0), 1.0 / 60.0);
        for world in [&world, &slab.build(place)] {
            let mut moved = 0;
            for _ in 0..100 {
                let (x, z) = (dice.between(-2.0, 2.0), dice.between(-2.0, 2.0));
                let foot = Vec3::new(x, -dice.between(0.0, 0.3), z);
                let end = Yard::leaves(world, place, foot, 8);
                assert_eq!(end, leaves_before(world, place, foot), "{foot:?}");
                moved += u32::from(end != foot);
            }
            assert!(moved > 50, "{moved}");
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
            (500.0, 3.1),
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
