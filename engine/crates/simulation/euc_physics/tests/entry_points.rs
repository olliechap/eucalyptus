//! PHYS-24's C8: the other entry points that test shapes against static geometry, measured on
//! the same rows as the character capsule's contact (`reviews/phys24-plan-review.md`, C8 and the
//! addendum's §8). PHYS-24 does not change either path. Since PHYS-27 a projectile's ball is
//! swept exactly in `f64` (`ball_cast.rs`), with parry's shape cast under the `phys27` switch;
//! overlaps use parry's intersection test (GJK only, a height field triangle by triangle since
//! PHYS-28). These rows say how exact they are, so a later change to either is measured against
//! them.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::*;

/// A world-space vector in `f64`, for exact setups.
#[derive(Clone, Copy, Debug, PartialEq)]
struct D(f64, f64, f64);

impl D {
    const ZERO: D = D(0.0, 0.0, 0.0);
    const Y: D = D(0.0, 1.0, 0.0);

    fn of(v: Vec3) -> D {
        D(v.x.into(), v.y.into(), v.z.into())
    }

    fn f32(self) -> Vec3 {
        Vec3::new(self.0 as f32, self.1 as f32, self.2 as f32)
    }
}

impl std::ops::Add for D {
    type Output = D;
    fn add(self, o: D) -> D {
        D(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}

impl std::ops::Mul<f64> for D {
    type Output = D;
    fn mul(self, k: f64) -> D {
        D(self.0 * k, self.1 * k, self.2 * k)
    }
}

fn wp(v: D) -> WorldPos {
    WorldPos(DVec3::new(v.0, v.1, v.2))
}

/// One face to test against: the world it is in, a point on the face, the face's outward normal
/// (towards the shape), a tangent along it and how far the face runs along the tangent.
struct Face {
    label: &'static str,
    world: PhysicsWorld,
    point: D,
    normal: D,
    tangent: D,
    length: f64,
}

fn world() -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn fixed(world: &mut PhysicsWorld, at: D, rot: Quat, shape: ShapeRef) {
    let body = world
        .create_body(&BodyDesc {
            rotation: rot,
            ..BodyDesc::fixed(wp(at))
        })
        .unwrap();
    world
        .attach_collider(body, &ColliderDesc::new(shape))
        .unwrap();
}

fn box_points(half: Vec3) -> Vec<Vec3> {
    let mut p = Vec::new();
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                p.push(Vec3::new(x * half.x, y * half.y, z * half.z));
            }
        }
    }
    p
}

/// A wall whose face, through the origin, faces the yawed −X, of each kind, plus a height-field
/// floor whose surface is `y = 0`. The walls are 200 m long but for the hull, which is at
/// PHYS-24's 10 m cap (`MAX_HULL_HALF_EXTENT_M`): a larger hull is refused.
fn faces(yaw_deg: f32) -> Vec<Face> {
    let rot = Quat::from_axis_angle(Vec3::Y, yaw_deg.to_radians());
    let hx = 0.5f32;
    let half = Vec3::new(hx, 4.0, 100.0);
    let hull_half = Vec3::new(hx, 4.0, euc_physics_format::MAX_HULL_HALF_EXTENT_M);
    let centre = D::of(rot.rotate(Vec3::new(hx, 0.0, 0.0)));
    let n = rot.rotate(-Vec3::X);
    let t = rot.rotate(Vec3::Z);
    let d = D::of;
    let mut out = Vec::new();
    for (label, shape, at, length) in [
        ("cuboid wall", ShapeRef::cuboid(half), centre, half.z),
        (
            "convex hull (box) wall, 20 m",
            ShapeRef::ConvexHull {
                points: box_points(hull_half),
            },
            centre,
            hull_half.z,
        ),
        (
            "trimesh wall",
            ShapeRef::TriMesh {
                vertices: vec![
                    Vec3::new(0.0, -4.0, -100.0),
                    Vec3::new(0.0, 4.0, -100.0),
                    Vec3::new(0.0, 4.0, 100.0),
                    Vec3::new(0.0, -4.0, 100.0),
                ],
                indices: vec![[0, 1, 2], [0, 2, 3]],
            },
            D::ZERO,
            100.0,
        ),
    ] {
        let mut w = world();
        fixed(&mut w, at, rot, shape);
        out.push(Face {
            label,
            world: w,
            point: D::ZERO,
            normal: d(n),
            tangent: d(t),
            length: length.into(),
        });
    }
    let mut w = world();
    fixed(
        &mut w,
        D::ZERO,
        rot,
        ShapeRef::HeightField {
            rows: 9,
            cols: 9,
            heights: vec![0.0; 81],
            scale: Vec3::new(400.0, 1.0, 400.0),
        },
    );
    out.push(Face {
        label: "height-field floor",
        world: w,
        point: D::ZERO,
        normal: D::Y,
        tangent: d(t),
        length: 200.0,
    });
    out
}

/// The worst errors over a row's cases. `short` is how far from the face the ball stopped, along
/// the face's normal, when it stopped early; `through` how far past the face it went.
#[derive(Default, Debug)]
struct Row {
    cases: u32,
    missed: u32,
    short: f64,
    through: f64,
    deg: f32,
}

/// A ball of `radius` starting `gap` off the face, moving into it at `angle` off the face. The
/// exact travel to the touch is `gap / sin(angle)`. A case whose touch would be past the face's
/// end is not counted.
fn sweep(face: &Face, radius: f32, gap: f64, angle_deg: f64, row: &mut Row) {
    let a = angle_deg.to_radians();
    let from = face.point + face.normal * (f64::from(radius) + gap) + face.tangent * 0.37;
    let dir = face.normal * -a.sin() + face.tangent * a.cos();
    let exact = gap / a.sin();
    if 0.37 + exact * a.cos() + f64::from(radius) > face.length {
        return;
    }
    let speed = 300.0f32;
    let dt = ((exact + 0.5) / f64::from(speed)) as f32;
    let shot = Projectile {
        from: wp(from),
        velocity: dir.f32() * speed,
        radius,
        dt,
    };
    row.cases += 1;
    let q = face.world.query();
    let Some(hit) = q.sweep_projectile(&shot, &QueryFilter::default()) else {
        row.missed += 1;
        return;
    };
    let off = (exact - f64::from(hit.distance)) * a.sin();
    row.short = row.short.max(off);
    row.through = row.through.max(-off);
    let deg = hit
        .normal
        .dot(face.normal.f32())
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    row.deg = row.deg.max(deg);
}

const FAR_GAPS: [f64; 3] = [1.0, 0.1, 0.01];
/// A muzzle against a wall: starts within 2e-3 m of the surface (the addendum's §8).
const NEAR_GAPS: [f64; 5] = [2e-3, 1e-3, 5e-4, 2e-4, 1e-4];
const ANGLES: [f64; 5] = [1.0, 5.0, 30.0, 60.0, 90.0];
const YAWS: [f32; 3] = [0.0, 17.0, 63.0];
const RADII: [f32; 3] = [0.02, 0.05, 0.2];

fn sweep_rows(gaps: &[f64], angles: &[f64]) -> Vec<(String, Row)> {
    let mut rows = Vec::new();
    for radius in RADII {
        for kind in 0..4 {
            let mut row = Row::default();
            let mut label = "";
            for yaw in YAWS {
                let face = faces(yaw).swap_remove(kind);
                label = face.label;
                for &gap in gaps {
                    for &angle in angles {
                        sweep(&face, radius, gap, angle, &mut row);
                    }
                }
            }
            rows.push((format!("{label}, ball r = {radius} m"), row));
        }
    }
    rows
}

/// The character's step-up probe (`euc_gameplay`'s `clear_at`), a capsule a skin thinner than the
/// pawn, standing `gap` off the face (overlapping when negative). Whether the overlap test got
/// it wrong: it should report the face exactly when the gap is below zero.
fn overlap_wrong(face: &Face, probe: &ShapeRef, reach: (f64, f64), gap: f64) -> bool {
    // The probe's nearest point to a wall is its side; to the floor, its bottom.
    let reach = if face.normal == D::Y {
        reach.1
    } else {
        reach.0
    };
    let at = face.point + face.normal * (reach + gap) + face.tangent * 0.37;
    let mut out = Vec::new();
    face.world.query().overlap(
        probe,
        wp(at),
        Quat::IDENTITY,
        &QueryFilter::default(),
        &mut out,
    );
    out.is_empty() == (gap < 0.0)
}

fn probe() -> (ShapeRef, (f64, f64)) {
    let (hh, r) = (0.55f32, 0.33f32);
    (ShapeRef::capsule(hh, r), (f64::from(r), f64::from(hh + r)))
}

const OVERLAP_GAPS: [f64; 8] = [-1e-2, -1e-3, -1e-4, -1e-5, 1e-5, 1e-4, 1e-3, 1e-2];

#[test]
fn canary_a_ball_cast_stops_short_of_a_large_wall() {
    // parry's ball cast stops short of a 200 m cuboid wall, more so the larger the wall
    // (`ci-logs/phys24-entry-points.md`); since PHYS-27 projectiles no longer take it, and its
    // `phys27` switch puts it back. It pins parry's wrong value on purpose: a parry bump that
    // moves it fails here and gets looked at.
    let was = euc_physics::faults::set_exact_ball_off(true);
    let mut row = Row::default();
    for yaw in YAWS {
        sweep(&faces(yaw).swap_remove(0), 0.02, 0.1, 90.0, &mut row);
    }
    euc_physics::faults::set_exact_ball_off(was);
    assert!(row.missed == 0 && row.short > 5e-3, "{row:?}");
}

#[test]
fn a_ball_sweep_is_exact_on_a_large_surface() {
    // PHYS-27: every projectile row of PHYS-24's C8 (a 200 m cuboid and trimesh wall, a hull at
    // its 10 m cap and an 800 m height-field floor; balls of 2, 5 and 20 cm; three yaws; five
    // angles from 1° to 90°) touches the face within 0.1 mm along the normal with the face's
    // normal within 0.1°, from 1 m to 1 cm away and from a muzzle 2 mm to 0.1 mm off it, and
    // none is missed.
    for (gaps, angles) in [(&FAR_GAPS[..], &ANGLES[..]), (&NEAR_GAPS[..], &ANGLES[..])] {
        for (label, row) in sweep_rows(gaps, angles) {
            assert!(
                row.missed == 0 && row.short <= 1e-4 && row.through <= 1e-4 && row.deg <= 0.1,
                "{label}, gaps {gaps:?}: {row:?}"
            );
        }
    }
}

#[test]
fn an_overlapping_probe_is_never_missed_against_a_wall() {
    // Against the cuboid, hull and trimesh walls an overlap is never missed. A probe 1 cm or
    // less clear of a box or hull can be reported as touching, which is conservative; the
    // trimesh wall is exact at every gap.
    let (shape, reach) = probe();
    for yaw in YAWS {
        for face in faces(yaw).into_iter().take(3) {
            for gap in OVERLAP_GAPS {
                if gap < 0.0 || face.label == "trimesh wall" {
                    assert!(
                        !overlap_wrong(&face, &shape, reach, gap),
                        "{} at {yaw}°, gap {gap}",
                        face.label
                    );
                }
            }
        }
    }
}

#[test]
fn a_ball_overlap_is_exact_everywhere() {
    let ball = ShapeRef::sphere(0.33);
    for yaw in YAWS {
        for face in faces(yaw) {
            for gap in OVERLAP_GAPS {
                assert!(
                    !overlap_wrong(&face, &ball, (0.33, 0.33), gap),
                    "{} at {yaw}°, gap {gap}",
                    face.label
                );
            }
        }
    }
}

#[test]
fn a_probe_overlapping_a_height_field_is_reported() {
    // PHYS-28: parry's intersection test has no capsule, box, hull or cylinder against a height
    // field (`Unsupported`), so `overlap` tests the field's triangles under the probe. An overlap
    // is never missed, and a probe 1 cm clear is not reported; nothing is refused along the way.
    let half = Vec3::new(0.3, 0.4, 0.25);
    let probes: [(&str, ShapeRef, f64); 4] = [
        ("capsule", ShapeRef::capsule(0.55, 0.33), 0.88),
        ("box", ShapeRef::cuboid(half), 0.4),
        (
            "hull",
            ShapeRef::ConvexHull {
                points: box_points(half),
            },
            0.4,
        ),
        (
            "cylinder",
            ShapeRef::Cylinder {
                half_height: 0.5,
                radius: 0.3,
            },
            0.5,
        ),
    ];
    let errors = euc_physics::query_errors();
    for yaw in YAWS {
        let floor = faces(yaw).swap_remove(3);
        for (label, shape, down) in &probes {
            for gap in OVERLAP_GAPS.into_iter().chain([-0.2]) {
                if gap < 0.0 || gap >= 1e-2 {
                    assert!(
                        !overlap_wrong(&floor, shape, (0.0, *down), gap),
                        "{label} at {yaw}°, gap {gap}"
                    );
                }
            }
        }
    }
    assert_eq!(
        euc_physics::query_errors(),
        errors,
        "a pair query was refused"
    );
}

/// The table for `ci-logs/phys24-entry-points.md`:
/// `cargo test -p euc_physics --test entry_points -- --ignored --nocapture`.
#[test]
#[ignore = "measurement: prints PHYS-24's C8 table"]
fn entry_point_table() {
    println!("Projectile sweeps: 3 yaws, 5 angles (1°, 5°, 30°, 60°, 90° off the face).");
    println!();
    println!("| Projectile sweep | Start gaps | Cases | Missed | Worst stop short of the face (m) | Worst past the face (m) | Worst normal error (°) |");
    println!("|---|---|---|---|---|---|---|");
    for (gaps, name) in [
        (&FAR_GAPS[..], "0.01 to 1 m"),
        (&NEAR_GAPS[..], "1e-4 to 2e-3 m"),
    ] {
        for (label, row) in sweep_rows(gaps, &ANGLES) {
            println!(
                "| {label} | {name} | {} | {} | {:.2e} | {:.2e} | {:.3} |",
                row.cases, row.missed, row.short, row.through, row.deg
            );
        }
    }
    println!();
    println!("Projectile sweeps by angle, every shape, radius and yaw, from 0.01 to 1 m:");
    println!();
    println!("| Angle off the face | Worst stop short (m) | Worst past (m) |");
    println!("|---|---|---|");
    for angle in ANGLES {
        let (mut short, mut through) = (0.0f64, 0.0f64);
        for (_, row) in sweep_rows(&FAR_GAPS, &[angle]) {
            short = short.max(row.short);
            through = through.max(row.through);
        }
        println!("| {angle}° | {short:.2e} | {through:.2e} |");
    }
    println!();
    let ball = (ShapeRef::sphere(0.33), (0.33, 0.33));
    let (capsule, reach) = probe();
    for (name, shape, reach) in [
        ("step-up probe capsule", &capsule, reach),
        ("ball r = 0.33 m", &ball.0, ball.1),
    ] {
        println!("| Overlap, {name} | Gap (m) | Wrong of 3 yaws |");
        println!("|---|---|---|");
        for kind in 0..4 {
            for gap in OVERLAP_GAPS {
                let mut wrong = 0;
                let mut label = "";
                for yaw in YAWS {
                    let face = faces(yaw).swap_remove(kind);
                    label = face.label;
                    wrong += u32::from(overlap_wrong(&face, shape, reach, gap));
                }
                println!("| {label} | {gap:+e} | {wrong} |");
            }
        }
        println!();
    }
}
