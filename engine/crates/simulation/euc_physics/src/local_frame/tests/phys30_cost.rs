//! E1's cost bar (V6 of `reviews/phys30-ver22-pr565-review.md`): `core_contact` on single shapes at
//! resting core gaps, in the shipped build, to run on main and on PHYS-30 back to back. Run
//! with `cargo test --release -p euc_physics --lib phys30_contact_cost -- --ignored
//! --nocapture`.

use super::*;
use rapier3d::parry::shape::{ConvexPolyhedron, Shape};

#[test]
#[ignore = "a benchmark"]
fn phys30_contact_cost() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    use euc_verify_harness::bench::measure;
    let capsule = Capsule::new_y(HH, R);
    let hull = |h: f32| ConvexPolyhedron::from_convex_hull(&box_points(Vector::splat(h))).unwrap();
    let shapes: Vec<(&str, Box<dyn Shape>, f32)> = vec![
        ("box 1 m", Box::new(Cuboid::new(Vector::splat(0.5))), 0.5),
        ("box 10 m", Box::new(Cuboid::new(Vector::splat(5.0))), 5.0),
        ("hull 2 m", Box::new(hull(1.0)), 1.0),
        ("hull 10 m", Box::new(hull(5.0)), 5.0),
    ];
    // Resting: the capsule a skin off the face (core gap r + skin); and 5 mm of core gap, in
    // the band PHYS-30 moved, where the cost is expected to fall.
    for (gap_name, gap) in [("resting", R + SKIN), ("band 5e-3", 5e-3)] {
        for (name, shape, h) in &shapes {
            for (place, at) in [
                (
                    "top",
                    Pose::from_translation(Vector::new(0.1, h + HH + gap, 0.2)),
                ),
                (
                    "side",
                    Pose::from_translation(Vector::new(h + gap, 0.0, 0.2)),
                ),
            ] {
                let pose2 = Pose::IDENTITY;
                measure(
                    &format!("euc_physics::phys30_cost::{gap_name}::{name}::{place}"),
                    || {
                        for _ in 0..20_000 {
                            std::hint::black_box(crate::query::core_contact(
                                std::hint::black_box(&at),
                                &capsule,
                                &pose2,
                                &**shape,
                                PREDICTION,
                            ));
                        }
                    },
                );
            }
        }
    }
}
