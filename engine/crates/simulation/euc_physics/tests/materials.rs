//! Per-triangle physical materials (PHYS-02): one level mesh with concrete, metal and glass,
//! reported by ray, sweep and triangle queries.

use std::sync::Arc;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn material(name: &str, surface: u16) -> PhysicsMaterial {
    PhysicsMaterial {
        name: name.into(),
        surface: SurfaceType(surface),
        ..PhysicsMaterial::default()
    }
}

/// A 20 x 10 m floor at y = 0 in four triangles (concrete for x < 0, metal for x > 0) and a
/// glass wall triangle facing +Z at z = -4.
fn level() -> ShapeRef {
    ShapeRef::TriMesh {
        vertices: vec![
            Vec3::new(-10.0, 0.0, -5.0),
            Vec3::new(0.0, 0.0, -5.0),
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(-10.0, 0.0, 5.0),
            Vec3::new(10.0, 0.0, -5.0),
            Vec3::new(10.0, 0.0, 5.0),
            Vec3::new(-3.0, 0.0, -4.0),
            Vec3::new(3.0, 0.0, -4.0),
            Vec3::new(0.0, 4.0, -4.0),
        ],
        indices: vec![[0, 2, 1], [0, 3, 2], [1, 5, 4], [1, 2, 5], [6, 7, 8]],
    }
}

struct Scene {
    world: PhysicsWorld,
    mesh: ColliderHandle,
    ids: [PhysicsMaterialId; 3],
}

fn scene(per_triangle: bool) -> Scene {
    let mut desc = PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    };
    let ids = [
        desc.materials.add(material("concrete", 1)).unwrap(),
        desc.materials.add(material("metal", 2)).unwrap(),
        desc.materials.add(material("glass", 3)).unwrap(),
    ];
    let [concrete, metal, glass] = ids;
    let mut world = PhysicsWorld::new(desc).unwrap();
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let mesh = world
        .attach_collider(
            body,
            &ColliderDesc {
                material: concrete,
                triangle_materials: per_triangle
                    .then(|| Arc::from([concrete, concrete, metal, metal, glass].as_slice())),
                ..ColliderDesc::new(level())
            },
        )
        .unwrap();
    Scene { world, mesh, ids }
}

fn down(x: f64, z: f64) -> Ray {
    Ray::new(wp(x, 5.0, z), Vec3::new(0.0, -1.0, 0.0), 10.0)
}

#[test]
fn ray_hit_reports_triangle_material() {
    let s = scene(true);
    let [concrete, metal, glass] = s.ids;
    let q = s.world.query();
    let f = QueryFilter::default();
    for (x, z, want) in [
        (-5.0, 2.0, concrete),
        (-1.0, -3.0, concrete),
        (5.0, 2.0, metal),
        (1.0, 4.5, metal),
    ] {
        let hit = q.raycast(&down(x, z), &f).unwrap();
        assert_eq!(hit.collider, s.mesh);
        assert_eq!(hit.material, want, "at {x}, {z}");
    }
    // The glass wall, from in front and from behind (a back face).
    let front = Ray::new(wp(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 10.0);
    let hit = q.raycast(&front, &f).unwrap();
    assert!((hit.distance - 4.0).abs() < 1e-4);
    assert_eq!(hit.material, glass);
    let back = Ray::new(wp(0.0, 1.0, -4.5), Vec3::new(0.0, 0.0, 1.0), 10.0);
    assert_eq!(q.raycast(&back, &f).unwrap().material, glass);
    // From below the floor: the back of a metal triangle.
    let up = Ray::new(wp(5.0, -1.0, 0.0), Vec3::new(0.0, 1.0, 0.0), 10.0);
    assert_eq!(q.raycast(&up, &f).unwrap().material, metal);
    // The surface type follows the material.
    let surface = |id| s.world.desc().materials.get(id).surface;
    assert_eq!(
        surface(q.raycast(&down(5.0, 0.0), &f).unwrap().material),
        SurfaceType(2)
    );
}

#[test]
fn sweep_hit_reports_triangle_material() {
    let s = scene(true);
    let [concrete, metal, glass] = s.ids;
    let q = s.world.query();
    let f = QueryFilter::default();
    let ball = ShapeRef::sphere(0.25);
    let fall = |x: f64, z: f64| {
        q.sweep(
            &ball,
            wp(x, 3.0, z),
            Quat::IDENTITY,
            Vec3::new(0.0, -1.0, 0.0),
            10.0,
            &f,
        )
        .unwrap()
    };
    assert_eq!(fall(-6.0, 1.0).material, concrete);
    assert_eq!(fall(6.0, 1.0).material, metal);
    assert!((fall(6.0, 1.0).distance - 2.75).abs() < 1e-3);
    // A projectile into the glass.
    let shot = Projectile {
        from: wp(0.5, 1.0, 0.0),
        velocity: Vec3::new(0.0, 0.0, -60.0),
        radius: 0.05,
        dt: 1.0 / 10.0,
    };
    assert_eq!(q.sweep_projectile(&shot, &f).unwrap().material, glass);
    // A capsule sliding along the floor into the wall's foot hits the wall.
    let wall = q
        .sweep(
            &ShapeRef::capsule(0.5, 0.3),
            wp(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(0.0, 0.0, -1.0),
            10.0,
            &f,
        )
        .unwrap();
    assert_eq!(wall.material, glass);
}

#[test]
fn triangle_queries_carry_each_triangles_material() {
    let s = scene(true);
    let [concrete, metal, glass] = s.ids;
    let mut tris = Vec::new();
    s.world.query().triangles(
        wp(-20.0, -1.0, -20.0),
        wp(20.0, 10.0, 20.0),
        wp(0.0, 0.0, 0.0),
        &QueryFilter::default(),
        &mut tris,
    );
    let got: Vec<PhysicsMaterialId> = tris.iter().map(|t| t.material).collect();
    assert_eq!(got, vec![concrete, concrete, metal, metal, glass]);
}

#[test]
fn meshes_without_triangle_materials_keep_one() {
    let s = scene(false);
    let [concrete, ..] = s.ids;
    let q = s.world.query();
    for x in [-5.0, 5.0] {
        assert_eq!(
            q.raycast(&down(x, 0.0), &QueryFilter::default())
                .unwrap()
                .material,
            concrete
        );
    }
    // A count that does not match, or materials on a shape that is not a mesh, is refused.
    let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let ids: Arc<[PhysicsMaterialId]> = Arc::from([PhysicsMaterialId::DEFAULT; 2].as_slice());
    for shape in [level(), ShapeRef::cuboid(Vec3::new(1.0, 1.0, 1.0))] {
        let err = world
            .attach_collider(
                body,
                &ColliderDesc {
                    triangle_materials: Some(Arc::clone(&ids)),
                    ..ColliderDesc::new(shape)
                },
            )
            .unwrap_err();
        assert!(matches!(err, PhysicsError::InvalidShape(_)), "{err}");
    }
}

#[test]
fn ecs_colliders_take_triangle_materials() {
    let mut ecs = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let mut desc = PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    };
    let metal = desc.materials.add(material("metal", 2)).unwrap();
    PhysicsPlugin::new(desc).install(&mut ecs).unwrap();
    let e = ecs.spawn();
    ecs.insert(e, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    ecs.insert(
        e,
        Collider {
            triangle_materials: vec![
                PhysicsMaterialId::DEFAULT,
                PhysicsMaterialId::DEFAULT,
                metal,
                metal,
                PhysicsMaterialId::DEFAULT,
            ],
            ..Collider::new(level())
        },
    )
    .unwrap();
    ecs.run_schedule();
    let physics = ecs.resource::<PhysicsWorld>().unwrap();
    let q = physics.query();
    let f = QueryFilter::default();
    assert_eq!(q.raycast(&down(5.0, 0.0), &f).unwrap().material, metal);
    assert_eq!(
        q.raycast(&down(-5.0, 0.0), &f).unwrap().material,
        PhysicsMaterialId::DEFAULT
    );
    // It round-trips as data, and colliders without it write nothing extra.
    let text = serde_json::to_string(ecs.get::<Collider>(e).unwrap()).unwrap();
    assert!(text.contains("triangle_materials"));
    let plain = serde_json::to_string(&Collider::new(ShapeRef::sphere(1.0))).unwrap();
    assert!(!plain.contains("triangle_materials"));
}

const ROWS: u32 = 5;
const COLS: u32 = 8;
/// The cell cut out of [`field`]: early, so that most triangles come after it.
const HOLE: (u32, u32) = (1, 2);

/// A field of 5 by 8 samples, 1 m apart, about the origin, with bumps up to 0.4 m, one hole and
/// a different material in every cell: cell `(row, col)` has id `1 + row * 7 + col`.
fn field(cell_materials: bool) -> Vec<u8> {
    let cells = (ROWS - 1) * (COLS - 1);
    let heights = (0..ROWS * COLS).map(|i| ((i * 37) % 5) as u16);
    let field = euc_physics_format::HeightField {
        rows: ROWS,
        cols: COLS,
        scale: [(COLS - 1) as f32, 1.0, (ROWS - 1) as f32],
        height_min: 0.0,
        height_step: 0.1,
        heights: heights.collect(),
        holes: Some(vec![1 << (HOLE.0 * (COLS - 1) + HOLE.1)]),
        materials: cell_materials.then(|| (1..=cells as u16).collect()),
    };
    euc_physics_format::encode(
        &euc_physics_format::CookedShape::HeightField(field),
        [0; 16],
    )
    .unwrap()
}

fn cell_material(row: u32, col: u32) -> PhysicsMaterialId {
    PhysicsMaterialId((1 + row * (COLS - 1) + col) as u16)
}

/// Every cell, and its middle.
fn field_cells() -> impl Iterator<Item = ((u32, u32), [f64; 2])> {
    (0..ROWS - 1).flat_map(|row| {
        (0..COLS - 1).map(move |col| ((row, col), [f64::from(col) - 3.0, f64::from(row) - 1.5]))
    })
}

/// A world with the field at the origin, as a collider or as a part of a static batch.
fn field_world(cell_materials: bool, batch: bool) -> PhysicsWorld {
    let mut desc = PhysicsWorldDesc::default();
    for id in 1..=(ROWS - 1) * (COLS - 1) {
        desc.materials
            .add(material(&format!("m{id}"), id as u16))
            .unwrap();
    }
    let mut world = PhysicsWorld::new(desc).unwrap();
    let shape = field(cell_materials);
    if batch {
        let data = euc_physics_format::StaticBatchData {
            origin: [0.0; 3],
            shapes: vec![shape],
            parts: vec![euc_physics_format::StaticBatchPart {
                shape: euc_physics_format::PartShape::Cooked(0),
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                layer: 0,
                material: 0,
                user_tag: 0,
            }],
        };
        let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
        world.insert_static_batch(&batch).unwrap();
    } else {
        let body = world
            .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
            .unwrap();
        let shape = ShapeRef::Cooked(CookedShapeRef::decode(&shape).unwrap());
        world
            .attach_collider(body, &ColliderDesc::new(shape))
            .unwrap();
    }
    world
}

#[test]
fn a_height_fields_hits_report_the_cells_material() {
    let f = QueryFilter::default();
    let fall = Vec3::new(0.0, -1.0, 0.0);
    for batch in [false, true] {
        let world = field_world(true, batch);
        let q = world.query();
        let sweep = |shape: &ShapeRef, x: f64, z: f64, way: Vec3| {
            q.sweep(shape, wp(x, 3.0, z), Quat::IDENTITY, way, 10.0, &f)
        };
        for ((row, col), [x, z]) in field_cells() {
            // One point in each of the cell's triangles.
            for off in [-0.25, 0.25] {
                let ray = q.raycast(&down(x + off, z + off), &f);
                let ball = sweep(&ShapeRef::sphere(0.02), x + off, z + off, fall);
                let at = format!("batch {batch}, cell {row} {col}, {off}");
                if (row, col) == HOLE {
                    assert!(ray.is_none() && ball.is_none(), "{at}");
                } else {
                    assert_eq!(ray.unwrap().material, cell_material(row, col), "{at}");
                    assert_eq!(ball.unwrap().material, cell_material(row, col), "{at}");
                }
            }
        }
        // From below too: the back faces.
        let up = Ray::new(wp(2.0, -5.0, 0.5), Vec3::new(0.0, 1.0, 0.0), 10.0);
        assert_eq!(q.raycast(&up, &f).unwrap().material, cell_material(2, 5));
        // A capsule, thin enough to land in the cell it falls on.
        for (row, col) in [(0, 0), (0, 6), (3, 0), (3, 6), (2, 4)] {
            let (x, z) = (f64::from(col) - 3.0, f64::from(row) - 1.5);
            let hit = sweep(&ShapeRef::capsule(0.5, 0.02), x + 0.25, z + 0.25, fall).unwrap();
            assert_eq!(
                hit.material,
                cell_material(row, col),
                "batch {batch}, {row} {col}"
            );
        }
    }
}

#[test]
fn a_character_stands_on_the_cells_material() {
    let world = field_world(true, true);
    let (shape, settings) = (
        CharacterShape {
            radius: 0.1,
            ..CharacterShape::default()
        },
        MoveSettings::default(),
    );
    for ((row, col), [x, z]) in field_cells().filter(|(cell, _)| *cell != HOLE) {
        let ray = down(x, z + 0.2);
        let floor = world.query().raycast(&ray, &QueryFilter::default());
        let at = wp(x, floor.unwrap().position.0.y + 0.1, z + 0.2);
        let fall = Vec3::new(0.0, -0.2, 0.0);
        let r = move_and_slide(
            &world.query(),
            &shape,
            at,
            fall,
            &settings,
            &QueryFilter::default(),
        );
        let ground = r
            .grounded
            .unwrap_or_else(|| panic!("in the air at {row} {col}"));
        assert_eq!(ground.material, cell_material(row, col), "{row} {col}");
    }
}

#[test]
fn triangle_queries_carry_each_cells_material() {
    for batch in [false, true] {
        let world = field_world(true, batch);
        let mut tris = Vec::new();
        world.query().triangles(
            wp(-20.0, -10.0, -20.0),
            wp(20.0, 10.0, 20.0),
            wp(0.0, 0.0, 0.0),
            &QueryFilter::default(),
            &mut tris,
        );
        assert_eq!(tris.len(), 2 * 27);
        for t in &tris {
            let middle = (t.corners[0] + t.corners[1] + t.corners[2]) / 3.0;
            let (row, col) = ((middle.z + 2.0) as u32, (middle.x + 3.5) as u32);
            assert_ne!((row, col), HOLE);
            assert_eq!(t.material, cell_material(row, col), "{row} {col}");
        }
    }
}

#[test]
fn a_height_field_without_cell_materials_keeps_one() {
    for batch in [false, true] {
        let world = field_world(false, batch);
        for ((row, col), [x, z]) in field_cells().filter(|(cell, _)| *cell != HOLE) {
            let hit = world
                .query()
                .raycast(&down(x, z + 0.1), &QueryFilter::default());
            assert_eq!(
                hit.unwrap().material,
                PhysicsMaterialId::DEFAULT,
                "{row} {col}"
            );
        }
    }
    // A mesh's materials are its own; a field gives none by triangle, and takes none.
    let shape = CookedShapeRef::decode(&field(true)).unwrap();
    assert!(shape.triangle_materials().is_none());
    let desc = ColliderDesc {
        triangle_materials: Some(Arc::from([PhysicsMaterialId::DEFAULT; 28].as_slice())),
        ..ColliderDesc::new(ShapeRef::Cooked(shape))
    };
    assert!(desc.validate_triangle_materials().is_err());
}
