//! PHYS-29's triangle cap (`reviews/phys29-plan-review.md`, D5): a triangle mesh's or height
//! field's triangle whose longest edge is over 1 km is refused when it is registered, by
//! `ShapeRef::validate` and `attach_collider`, with the cooker's text; registration names the
//! entity and the body.

use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_format::MAX_TRIANGLE_EDGE_M;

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

fn refusal(r: Result<ColliderHandle, PhysicsError>) -> String {
    match r {
        Err(PhysicsError::InvalidShape(why)) => why,
        other => panic!("expected the shape to be refused, got {other:?}"),
    }
}

/// A square of side `s` in two triangles; the second one's longest edge is the diagonal.
fn square(s: f32) -> ShapeRef {
    ShapeRef::TriMesh {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(s, 0.0, 0.0),
            Vec3::new(s, 0.0, s),
            Vec3::new(0.0, 0.0, s),
        ],
        indices: vec![[0, 1, 3], [0, 2, 1]],
    }
}

#[test]
fn a_triangle_at_the_cap_is_registered_and_one_over_it_is_refused() {
    assert_eq!(MAX_TRIANGLE_EDGE_M, 1000.0);
    let mut w = world();
    // 700 m: a diagonal of 989.9 m.
    square(700.0).validate().unwrap();
    attach(&mut w, square(700.0)).unwrap();
    // 800 m: a diagonal of 1131.4 m, in triangle 1 (triangle 0's longest edge is too).
    let text = "triangle 0: longest edge 1131.3708 m is over the 1000 m cap; contacts against it \
                would not be exact, so split it";
    match square(800.0).validate() {
        Err(PhysicsError::InvalidShape(why)) => assert_eq!(why, text),
        other => panic!("validate let an over-cap triangle through: {other:?}"),
    }
    let why = refusal(attach(&mut w, square(800.0)));
    assert!(
        why.starts_with("entity None, body BodyHandle") && why.ends_with(&format!(": {text}")),
        "{why}"
    );
    assert_eq!(w.stats().colliders, 1);
}

#[test]
fn the_refusal_names_the_triangle_over_the_cap() {
    // Only the third triangle is over the cap.
    let mesh = ShapeRef::TriMesh {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1200.0, 0.0, 0.0),
        ],
        indices: vec![[0, 2, 1], [0, 2, 1], [0, 2, 3]],
    };
    let why = refusal(attach(&mut world(), mesh));
    assert!(
        why.contains(": triangle 2: longest edge 1200.0004 m"),
        "{why}"
    );
}

#[test]
fn a_height_field_cell_over_the_cap_is_refused_by_its_triangles() {
    let mut w = world();
    let field = |cell: f32, heights: Vec<f32>| ShapeRef::HeightField {
        rows: 3,
        cols: 3,
        heights,
        scale: Vec3::new(2.0 * cell, 1.0, 2.0 * cell),
    };
    // 700 m cells: a 989.9 m diagonal.
    attach(&mut w, field(700.0, vec![0.0; 9])).unwrap();
    let why = refusal(attach(&mut w, field(750.0, vec![0.0; 9])));
    assert!(
        why.contains(": height field cell (row 0, column 0): longest edge 1060.66"),
        "{why}"
    );
    // A sample 500 m up: the first cell with it on its diagonal is over the cap.
    let mut heights = vec![0.0; 9];
    heights[2 * 3 + 1] = 500.0;
    let why = refusal(attach(&mut w, field(700.0, heights)));
    assert!(
        why.contains(": height field cell (row 1, column 1): longest edge 1109.05"),
        "{why}"
    );
    assert_eq!(w.stats().colliders, 1);
}
