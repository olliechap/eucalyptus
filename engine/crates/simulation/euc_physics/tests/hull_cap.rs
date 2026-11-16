//! PHYS-24's hull cap (`reviews/phys24-plan-review.md`, Addendum 3, T5 and T8): a convex hull
//! whose largest half-extent is over 10 m is refused when it is cooked and when it is registered,
//! alone or as a compound's part, because contacts against a larger hull are not exact. Since
//! PHYS-29 a composite or hull far from its own origin is exact and draws no warning; a collider
//! reaching past the measured world extent (1 km) is warned about and counted (S8).

use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::{encode, ConvexHull, CookedShape, MAX_HULL_HALF_EXTENT_M};

fn world() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn attach(world: &mut PhysicsWorld, shape: ShapeRef) -> Result<ColliderHandle, PhysicsError> {
    let body = world
        .create_body(&BodyDesc::fixed(WorldPos(DVec3::new(0.0, 0.0, 0.0))))
        .unwrap();
    world.attach_collider(body, &ColliderDesc::new(shape))
}

/// A box hull's corners and its 12 outward triangles, centred on `centre`.
fn box_hull(centre: [f32; 3], half: [f32; 3]) -> ConvexHull {
    let vertices = (0..8)
        .map(|i| {
            let s = |bit: i32, k: usize| centre[k] + if i & bit == 0 { -half[k] } else { half[k] };
            [s(1, 0), s(2, 1), s(4, 2)]
        })
        .collect();
    let triangles = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ];
    ConvexHull {
        vertices,
        triangles,
    }
}

fn points(hull: &ConvexHull) -> Vec<Vec3> {
    hull.vertices
        .iter()
        .map(|p| Vec3::new(p[0], p[1], p[2]))
        .collect()
}

fn cooked(shape: &CookedShape) -> ShapeRef {
    ShapeRef::Cooked(CookedShapeRef::decode(&encode(shape, [0; 16]).unwrap()).unwrap())
}

fn refusal(r: Result<ColliderHandle, PhysicsError>) -> String {
    match r {
        Err(PhysicsError::InvalidShape(why)) => why,
        other => panic!("expected the hull to be refused, got {other:?}"),
    }
}

#[test]
fn a_hull_at_the_cap_is_registered_and_one_over_it_is_refused() {
    let cap = MAX_HULL_HALF_EXTENT_M;
    let mut w = world();
    let at = box_hull([0.0; 3], [0.5, 2.0, cap]);
    attach(
        &mut w,
        ShapeRef::ConvexHull {
            points: points(&at),
        },
    )
    .unwrap();
    attach(&mut w, cooked(&CookedShape::Convex(at))).unwrap();
    let over = box_hull([0.0; 3], [0.5, 2.0, cap + 0.01]);
    let text = "convex hull half-extent 10.01 m is over the 10 m cap; contacts against it would \
                not be exact, so build it from boxes or as a triangle mesh";
    let over_ref = ShapeRef::ConvexHull {
        points: points(&over),
    };
    // `validate` refuses it with the same text; registration names the entity and the body.
    match over_ref.validate() {
        Err(PhysicsError::InvalidShape(why)) => assert_eq!(why, text),
        other => panic!("validate let an over-cap hull through: {other:?}"),
    }
    let why = refusal(attach(&mut w, over_ref));
    assert!(
        why.starts_with("entity None, body BodyHandle") && why.ends_with(&format!(": {text}")),
        "{why}"
    );
    refusal(attach(&mut w, cooked(&CookedShape::Convex(over))));
    // Off-centre is capped by its own extent, not its distance from the origin; a hull 40 m from
    // its own origin is exact since PHYS-29 (D6) and draws no warning.
    attach(
        &mut w,
        cooked(&CookedShape::Convex(box_hull([40.0, 0.0, 0.0], [1.0; 3]))),
    )
    .unwrap();
    assert_eq!(w.stats().colliders, 3);
    assert_eq!(w.beyond_world_extent(), 0);
}

#[test]
fn a_compound_with_one_hull_part_over_the_cap_is_refused_and_named() {
    let mut w = world();
    let parts = vec![
        box_hull([0.0; 3], [1.0; 3]),
        box_hull([0.0, 3.0, 0.0], [12.0, 0.5, 0.5]),
    ];
    let why = refusal(attach(&mut w, cooked(&CookedShape::Compound(parts))));
    // The part is numbered in the loaded shape's canonical order, not the order written.
    assert!(
        why.starts_with("entity None, body BodyHandle")
            && why.contains(": part ")
            && why.contains(": convex hull half-extent 12 m is over the 10 m cap"),
        "{why}"
    );
    assert_eq!(w.stats().colliders, 0);
}

#[test]
fn a_cuboid_is_never_capped() {
    let mut w = world();
    attach(&mut w, ShapeRef::cuboid(Vec3::new(500.0, 0.5, 500.0))).unwrap();
    assert_eq!(w.beyond_world_extent(), 0);
}

#[test]
fn a_composite_far_from_its_origin_is_neither_refused_nor_counted() {
    // PHYS-29 (D8): a composite's parts are queried in a frame centred on the query, so how far
    // they sit from its own origin no longer matters; only the world extent is warned about.
    let mut w = world();
    let floor = |x: f32| ShapeRef::TriMesh {
        vertices: vec![
            Vec3::new(x - 5.0, 0.0, -5.0),
            Vec3::new(x + 5.0, 0.0, -5.0),
            Vec3::new(x + 5.0, 0.0, 5.0),
            Vec3::new(x - 5.0, 0.0, 5.0),
        ],
        indices: vec![[0, 2, 1], [0, 3, 2]],
    };
    attach(&mut w, floor(0.0)).unwrap();
    attach(&mut w, floor(300.0)).unwrap();
    attach(
        &mut w,
        ShapeRef::HeightField {
            rows: 5,
            cols: 5,
            heights: vec![0.0; 25],
            scale: Vec3::new(1990.0, 1.0, 1990.0),
        },
    )
    .unwrap();
    assert_eq!(w.stats().colliders, 3);
    assert_eq!(w.beyond_world_extent(), 0);
}

#[test]
fn a_collider_past_the_world_extent_is_counted_not_refused() {
    // S8: past 1 km from the physics origin contacts are not measured, so a collider reaching
    // there draws one load-time warning and is counted, of any shape; nothing is refused.
    let mut w = world();
    let at = |w: &mut PhysicsWorld, x: f64, shape: ShapeRef| {
        let body = w
            .create_body(&BodyDesc::fixed(WorldPos(DVec3::new(x, 0.0, 0.0))))
            .unwrap();
        w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
    };
    at(&mut w, 998.0, ShapeRef::cuboid(Vec3::new(1.0, 1.0, 1.0)));
    assert_eq!(w.beyond_world_extent(), 0);
    at(&mut w, 999.5, ShapeRef::cuboid(Vec3::new(1.0, 1.0, 1.0)));
    assert_eq!(w.beyond_world_extent(), 1);
    // A big box at the origin reaching past it, on any axis.
    at(&mut w, 0.0, ShapeRef::cuboid(Vec3::new(1.0, 1001.0, 1.0)));
    assert_eq!(w.beyond_world_extent(), 2);
    assert_eq!(w.stats().colliders, 3);
}
