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
