//! Cooked `.mphys` colliders (PHYS-16): compound, trimesh and heightfield shapes load into a
//! world, report what was cooked, share backend shapes and refuse hostile bytes.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::*;
use euc_physics_cook::{
    cook_convex, cook_heightfield, cook_trimesh, ConvexMode, CookBudgets, DecompositionSettings,
    HeightfieldInput, MeshInput,
};
use euc_physics_format::{encode, ConvexHull, CookedShape};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn world() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn down(x: f64, z: f64) -> Ray {
    Ray::new(wp(x, 20.0, z), Vec3::new(0.0, -1.0, 0.0), 40.0)
}

/// Appends an axis-aligned box from `min` to `max`, outward and counter-clockwise.
fn add_box(
    positions: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[u32; 3]>,
    min: [f32; 3],
    max: [f32; 3],
) {
    let base = positions.len() as u32;
    for i in 0..8u32 {
        positions.push([
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]);
    }
    for t in [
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
    ] {
        triangles.push([base + t[0], base + t[1], base + t[2]]);
    }
}

/// Two triangles making a floor from -5 to 5 m on X and Z at `y`.
fn floor(y: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    (
        vec![
            [-5.0, y, -5.0],
            [5.0, y, -5.0],
            [5.0, y, 5.0],
            [-5.0, y, 5.0],
        ],
        vec![[0, 2, 1], [0, 3, 2]],
    )
}

fn cooked_floor(materials: Option<&[u16]>) -> CookedShapeRef {
    let (positions, triangles) = floor(0.0);
    let cooked = cook_trimesh(
        &MeshInput {
            positions: &positions,
            triangles: &triangles,
            materials,
        },
        &CookBudgets::default(),
    )
    .unwrap();
    CookedShapeRef::decode(&cooked.bytes).unwrap()
}

#[test]
fn cooked_compound_ray_hits_each_part() {
    // Two boxes 3 m apart: a decomposition keeps them as separate parts.
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    add_box(
        &mut positions,
        &mut triangles,
        [-2.0, 0.0, -0.5],
        [-1.0, 1.0, 0.5],
    );
    add_box(
        &mut positions,
        &mut triangles,
        [1.0, 0.0, -0.5],
        [2.0, 2.0, 0.5],
    );
    let cooked = cook_convex(
        &MeshInput {
            positions: &positions,
            triangles: &triangles,
            materials: None,
        },
        &ConvexMode::Decompose(DecompositionSettings::default()),
        &CookBudgets::default(),
    )
    .unwrap();
    let shape = CookedShapeRef::decode(&cooked.bytes).unwrap();
    let CookedShape::Compound(parts) = shape.shape() else {
        panic!("expected a compound, got {:?}", shape.kind());
    };
    assert!(parts.len() >= 2);

    let mut world = world();
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let collider = world
        .attach_collider(body, &ColliderDesc::new(ShapeRef::Cooked(shape.clone())))
        .unwrap();
    let q = world.query();
    for part in parts {
        let n = part.vertices.len() as f32;
        let centre = part.vertices.iter().fold([0.0f32; 3], |a, v| {
            [a[0] + v[0] / n, a[1] + v[1] / n, a[2] + v[2] / n]
        });
        let top = part.vertices.iter().map(|v| v[1]).fold(f32::MIN, f32::max);
        let hit = q
            .raycast(
                &down(f64::from(centre[0]), f64::from(centre[2])),
                &QueryFilter::default(),
            )
            .expect("the ray hits the part");
        assert_eq!(hit.collider, collider);
        assert!(
            (hit.position.0.y as f32 - top).abs() < 0.02,
            "hit at {} for a part topped at {top}",
            hit.position.0.y
        );
    }
    // Between the boxes there is nothing.
    assert!(q
        .raycast(&down(0.0, 0.0), &QueryFilter::default())
        .is_none());
}

#[test]
fn cooked_trimesh_reports_cooked_materials() {
    let shape = cooked_floor(Some(&[3, 7]));
    assert_eq!(
        shape.triangle_materials().map(|m| m.to_vec()),
        Some(vec![PhysicsMaterialId(3), PhysicsMaterialId(7)])
    );
    let mut world = world();
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .attach_collider(body, &ColliderDesc::new(ShapeRef::Cooked(shape.clone())))
        .unwrap();
    // The collider's own materials win over the cooked ones.
    let other = world
        .create_body(&BodyDesc::fixed(wp(20.0, 0.0, 0.0)))
        .unwrap();
    world
        .attach_collider(
            other,
            &ColliderDesc {
                triangle_materials: Some(vec![PhysicsMaterialId(9); 2].into()),
                ..ColliderDesc::new(ShapeRef::Cooked(shape.clone()))
            },
        )
        .unwrap();
    // A count that does not match the cooked triangles is refused.
    assert!(world
        .attach_collider(
            other,
            &ColliderDesc {
                triangle_materials: Some(vec![PhysicsMaterialId(9); 3].into()),
                ..ColliderDesc::new(ShapeRef::Cooked(shape.clone()))
            },
        )
        .is_err());

    let q = world.query();
    let f = QueryFilter::default();
    let mut seen: Vec<u16> = [(-4.0, 3.0), (4.0, -3.0), (3.0, 4.0), (-3.0, -4.0)]
        .iter()
        .map(|(x, z)| q.raycast(&down(*x, *z), &f).unwrap().material.0)
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, vec![3, 7]);
    assert_eq!(
        q.raycast(&down(20.0, 1.0), &f).unwrap().material,
        PhysicsMaterialId(9)
    );
}

#[test]
fn cooked_heightfield_matches_source_within_half_step() {
    let (rows, cols) = (9u32, 7u32);
    let heights: Vec<f32> = (0..rows * cols)
        .map(|i| ((i * 37) % 23) as f32 * 0.125 - 1.0)
        .collect();
    let mut holes = vec![false; ((rows - 1) * (cols - 1)) as usize];
    holes[(4 * (cols - 1) + 3) as usize] = true;
    let scale = [16.0f32, 2.0, 24.0];
    let cooked = cook_heightfield(
        &HeightfieldInput {
            rows,
            cols,
            heights: &heights,
            scale,
            holes: Some(&holes),
            materials: None,
        },
        &CookBudgets::default(),
    )
    .unwrap();
    let shape = CookedShapeRef::decode(&cooked.bytes).unwrap();
    let CookedShape::HeightField(field) = shape.shape() else {
        panic!("expected a height field");
    };
    let step = field.height_step;
    let mut world = world();
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world
        .attach_collider(body, &ColliderDesc::new(ShapeRef::Cooked(shape.clone())))
        .unwrap();
    let q = world.query();
    let f = QueryFilter::default();
    let max_h = heights.iter().fold(0.0f32, |a, h| a.max(h.abs()));
    let tolerance = (step / 2.0 + 2.0 * f32::EPSILON * max_h) * scale[1] + 1e-4;
    for r in 0..rows {
        for c in 0..cols {
            // Next to a hole the sample's own cells may be gone; skip those corners.
            let x = -scale[0] / 2.0 + c as f32 * scale[0] / (cols - 1) as f32;
            let z = -scale[2] / 2.0 + r as f32 * scale[2] / (rows - 1) as f32;
            let near_hole = (r == 4 || r == 5) && (c == 3 || c == 4);
            if near_hole {
                continue;
            }
            let hit = q.raycast(&down(f64::from(x), f64::from(z)), &f).unwrap();
            let source = heights[(r * cols + c) as usize] * scale[1];
            assert!(
                (hit.position.0.y as f32 - source).abs() <= tolerance,
                "sample ({r}, {c}): {} against {source}",
                hit.position.0.y
            );
        }
    }
    // The middle of the hole cell has nothing under it.
    let x = -scale[0] / 2.0 + 3.5 * scale[0] / (cols - 1) as f32;
    let z = -scale[2] / 2.0 + 4.5 * scale[2] / (rows - 1) as f32;
    assert!(q.raycast(&down(f64::from(x), f64::from(z)), &f).is_none());
}

#[test]
fn identical_cooked_shapes_share_one_backend_shape() {
    let (positions, triangles) = floor(0.0);
    let cooked = cook_trimesh(
        &MeshInput {
            positions: &positions,
            triangles: &triangles,
            materials: None,
        },
        &CookBudgets::default(),
    )
    .unwrap();
    // Decoded twice: two refs, equal by content.
    let a = CookedShapeRef::decode(&cooked.bytes).unwrap();
    let b = CookedShapeRef::decode(&cooked.bytes).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.hash(), cooked.hash);

    let mut world = world();
    let mut colliders = Vec::new();
    for (i, shape) in [&a, &b, &a].into_iter().enumerate() {
        let body = world
            .create_body(&BodyDesc::fixed(wp(i as f64 * 20.0, 0.0, 0.0)))
            .unwrap();
        colliders.push(
            world
                .attach_collider(body, &ColliderDesc::new(ShapeRef::Cooked(shape.clone())))
                .unwrap(),
        );
    }
    assert_eq!(world.cooked_shape_count(), 1);
    let body = world
        .create_body(&BodyDesc::fixed(wp(0.0, 10.0, 0.0)))
        .unwrap();
    let raised = world
        .attach_collider(
            body,
            &ColliderDesc::new(ShapeRef::Cooked(cooked_floor(Some(&[1, 1])))),
        )
        .unwrap();
    assert_eq!(world.cooked_shape_count(), 2);
    world.detach_collider(raised).unwrap();
    for c in colliders {
        world.detach_collider(c).unwrap();
    }
    world.step(&JobSystem::new(0), 1.0 / 60.0);
    assert_eq!(world.cooked_shape_count(), 0);
}

#[test]
fn hostile_cooked_bytes_are_an_error() {
    let good = cooked_floor(None);
    let bytes = good.bytes().to_vec();
    assert!(CookedShapeRef::decode(&[]).is_err());
    assert!(CookedShapeRef::decode(&bytes[..bytes.len() - 1]).is_err());
    // Every byte but the cook fingerprint (24..40), which is a label, not checked data.
    for at in (0..bytes.len())
        .step_by(7)
        .filter(|at| !(24..40).contains(at))
    {
        let mut bad = bytes.clone();
        bad[at] ^= 0x5a;
        assert!(CookedShapeRef::decode(&bad).is_err(), "byte {at} flipped");
    }
    // A well-formed file whose hull is open: the format takes it, the loader refuses it.
    let open = CookedShape::Convex(ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [0, 2, 1]],
    });
    if let Ok(file) = encode(&open, [0; 16]) {
        assert!(CookedShapeRef::decode(&file).is_err());
    }
    // A concave "hull": a tetrahedron with one face pushed in.
    let dented = CookedShape::Convex(ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.2, 0.2, 0.2],
        ],
        triangles: vec![
            [0, 2, 1],
            [0, 1, 3],
            [0, 3, 2],
            [1, 2, 4],
            [2, 3, 4],
            [3, 1, 4],
        ],
    });
    let file = encode(&dented, [0; 16]).unwrap();
    assert!(CookedShapeRef::decode(&file).is_err());
}

#[test]
fn cooked_shapes_serialize_as_their_bytes() {
    let shape = ShapeRef::Cooked(cooked_floor(Some(&[2, 4])));
    let json = serde_json::to_string(&shape).unwrap();
    let back: ShapeRef = serde_json::from_str(&json).unwrap();
    assert_eq!(back, shape);
    let ShapeRef::Cooked(cooked) = &back else {
        panic!("expected a cooked shape");
    };
    assert_eq!(cooked.triangle_materials().map(|m| m.len()), Some(2));
    // Bytes that do not decode do not deserialize.
    assert!(serde_json::from_str::<ShapeRef>(r#"{"Cooked":[1,2,3]}"#).is_err());
}
