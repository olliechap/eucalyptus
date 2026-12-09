//! E2 of `reviews/phys30-plan-review.md`: below `CORE_EXACT_GAP` a composite keeps PHYS-24's
//! path bit for bit, including the 1 cm handover of its parts. A compound's part whose core is
//! under `CORE_EXACT_GAP` sends the whole compound down PHYS-24's path (`as_pr1`), where a
//! neighbouring part between `CORE_EXACT_GAP` and 1 cm must still hand over at 1 cm; and 500 m
//! from a mesh's or height field's origin the rebased and unrebased nearest distances can
//! straddle `CORE_EXACT_GAP`, so PHYS-24's path meets core gaps just above it. The literal was
//! recorded on main at ee0fb236, before any PHYS-30 code (the file compiles there unchanged).

use super::*;
use crate::query::CORE_EXACT_GAP;
use rapier3d::parry::shape::{
    Compound, ConvexPolyhedron, HeightField, Shape, SharedShape, TriMesh,
};
use rapier3d::parry::utils::Array2;

/// A scene: its shape, the features (shape-local) the core's low end is placed over, straight
/// up from each, and the world offsets it is moved to.
struct Scene {
    shape: Box<dyn Shape>,
    features: Vec<Vector>,
    offsets: Vec<Vector>,
}

fn scenes() -> Vec<Scene> {
    let half = Vector::splat(0.5);
    // The neighbour's top is 4 mm under the near part's, so over the near part's edge at the
    // seam the core is `gap` from the near part and `gap` + 4 mm from the neighbour's edge.
    let neighbour = Pose::from_translation(Vector::new(1.0, -4e-3, 0.0));
    let near = (Pose::IDENTITY, SharedShape::cuboid(half.x, half.y, half.z));
    let hull = ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap();
    let features = vec![
        Vector::new(0.5, 0.5, 0.1),
        Vector::new(0.5 - 2e-3, 0.5, -0.3),
        Vector::new(0.5, 0.5, 0.5),
    ];
    let offsets = vec![Vector::ZERO, Vector::new(400.0, 0.0, -300.0)];
    let far = Vector::new(400.0, 0.0, -300.0);
    let mut v = Vec::new();
    let mut t = Vec::new();
    for i in 0..=4u32 {
        for j in 0..=4u32 {
            v.push(far + Vector::new(j as f32 - 2.0, 0.0, i as f32 - 2.0));
        }
    }
    for i in 0..4u32 {
        for j in 0..4u32 {
            let at = |i: u32, j: u32| i * 5 + j;
            t.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            t.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
        }
    }
    let on_far = vec![
        far + Vector::new(0.3, 0.0, 0.4),
        far + Vector::new(0.0, 0.0, 0.0),
        far + Vector::new(0.5, 0.0, 0.5),
    ];
    vec![
        Scene {
            shape: Box::new(Compound::new(vec![
                near.clone(),
                (neighbour, SharedShape::cuboid(half.x, half.y, half.z)),
            ])),
            features: features.clone(),
            offsets: offsets.clone(),
        },
        Scene {
            shape: Box::new(Compound::new(vec![
                near,
                (neighbour, SharedShape::new(hull)),
            ])),
            features,
            offsets,
        },
        Scene {
            shape: Box::new(TriMesh::new(v, t).unwrap()),
            features: on_far.clone(),
            offsets: vec![Vector::ZERO],
        },
        Scene {
            shape: Box::new(HeightField::new(
                Array2::repeat(11, 11, 0.0),
                Vector::new(1000.0, 1.0, 1000.0),
            )),
            features: on_far,
            offsets: vec![Vector::ZERO],
        },
    ]
}

/// Every scene at 24 yaws and tilts of 0, 30 and 60°, the core's low end straight up (in the
/// shape's frame) `gap` over each feature, for gaps under `CORE_EXACT_GAP`: distance, normals,
/// points and part index, hashed bit for bit, and how many queries returned a contact.
fn compound_neighbour_hash() -> (String, u32) {
    let capsule = Capsule::new_y(HH, R);
    let gaps = [
        1e-3f32,
        2e-3,
        CORE_EXACT_GAP - 3e-5,
        CORE_EXACT_GAP - 1e-5,
        CORE_EXACT_GAP - 1e-6,
    ];
    let mut h = blake3::Hasher::new();
    let mut contacts = 0;
    for scene in scenes() {
        for offset in &scene.offsets {
            for tilt in [0.0f32, 30.0, 60.0] {
                for k in 0..24 {
                    let yaw = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0);
                    let rot = yaw * Rotation::from_rotation_z(-tilt.to_radians());
                    let pose2 = Pose::from_parts(*offset, rot);
                    let up = rot * Vector::Y;
                    for feature in &scene.features {
                        for gap in gaps {
                            let at = Pose::from_parts(pose2 * *feature + up * (gap + HH), rot);
                            let c = crate::query::core_contact(
                                &at,
                                &capsule,
                                &pose2,
                                &*scene.shape,
                                PREDICTION,
                            );
                            if let Some(c) = c {
                                contacts += 1;
                                h.update(&c.subshape2.to_le_bytes());
                            }
                            for b in bits(c).unwrap_or_default() {
                                h.update(&b.to_le_bytes());
                            }
                        }
                    }
                }
            }
        }
    }
    (h.finalize().to_hex().to_string(), contacts)
}

#[test]
fn below_the_exact_gap_a_compounds_neighbour_keeps_phys24s_handover() {
    // PHYS-30's literal, with PHYS-31's band off: below `CORE_EXACT_GAP` the band now answers.
    let _band = crate::faults::band_off_guard();
    let (hash, contacts) = compound_neighbour_hash();
    assert_eq!(contacts, 6480, "{hash}");
    assert_eq!(
        hash, "c53bd8b283e99ca8559b7f636a581c127f55926f3e12986f78b448d95b5ded1f",
        "{contacts}"
    );
}
