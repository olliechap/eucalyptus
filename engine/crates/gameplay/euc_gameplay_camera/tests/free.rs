//! The free camera (GAME-75): it goes where it is steered, never into a wall or out of its range,
//! and out of whatever it starts in.

use std::sync::Arc;

use euc_gameplay_camera::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};

const DT: f32 = 1.0 / 60.0;
const RADIUS: f32 = 0.2;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::ORIGIN.offset(Vec3::new(x, y, z))
}

/// Boxes as centre, half extents and yaw.
fn scene(boxes: &[(Vec3, Vec3, f32)]) -> Arc<SceneQuery> {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for (centre, half, yaw) in boxes {
        let mut desc = BodyDesc::new(BodyKind::Static, WorldPos::ORIGIN.offset(*centre));
        desc.rotation = Quat::from_axis_angle(Vec3::UP, *yaw);
        let body = physics.create_body(&desc).unwrap();
        physics
            .attach_collider(body, &ColliderDesc::new(ShapeRef::cuboid(*half)))
            .unwrap();
    }
    physics.query()
}

/// A wall across x whose near face is at `z`, `thick` deep towards -Z.
fn wall(z: f32, thick: f32) -> (Vec3, Vec3, f32) {
    let half = thick * 0.5;
    (
        Vec3::new(0.0, 0.0, z - half),
        Vec3::new(20.0, 20.0, half),
        0.0,
    )
}

fn everywhere() -> FreeCameraRange {
    FreeCameraRange::Sphere {
        centre: WorldPos::ORIGIN,
        radius_m: 1000.0,
    }
}

/// Level, looking down -Z.
fn camera(position: WorldPos) -> FreeCamera {
    FreeCamera {
        position,
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        fov_deg: 60.0,
    }
}

fn ahead() -> FreeCameraInput {
    FreeCameraInput {
        forward: 1.0,
        ..FreeCameraInput::default()
    }
}

fn fly(
    camera: &mut FreeCamera,
    query: &SceneQuery,
    range: &FreeCameraRange,
    input: &FreeCameraInput,
    dt: f32,
) -> CameraView {
    let params = FreeCameraParams::default();
    camera.update(query, &QueryFilter::default(), &params, range, input, dt)
}

fn overlaps(query: &SceneQuery, p: WorldPos, radius: f32) -> bool {
    let mut out = Vec::new();
    let ball = ShapeRef::sphere(radius);
    query.overlap(&ball, p, Quat::IDENTITY, &QueryFilter::default(), &mut out);
    !out.is_empty()
}

fn rel(c: &FreeCamera) -> Vec3 {
    c.position.relative_to(WorldPos::ORIGIN)
}

#[test]
fn it_flies_the_way_it_looks_and_up_the_way_the_world_is() {
    let q = scene(&[]);
    let mut c = camera(at(0.0, 0.0, 0.0));
    for _ in 0..60 {
        fly(&mut c, &q, &everywhere(), &ahead(), DT);
    }
    assert!((rel(&c) - Vec3::new(0.0, 0.0, -4.0)).length() < 1e-3);
    // Turned right it looks along +X; pitched down, up is still the world's.
    let turn = FreeCameraInput {
        turn_right: std::f32::consts::FRAC_PI_2,
        turn_up: -1.0,
        ..FreeCameraInput::default()
    };
    let view = fly(&mut c, &q, &everywhere(), &turn, DT);
    let looks = view.rotation.rotate(-Vec3::Z);
    assert!(looks.x > 0.5 && looks.y < -0.8 && looks.z.abs() < 1e-5);
    let mut c = FreeCamera {
        position: at(0.0, 0.0, 0.0),
        ..c
    };
    let up = FreeCameraInput {
        up: 1.0,
        fast: true,
        ..FreeCameraInput::default()
    };
    for _ in 0..60 {
        fly(&mut c, &q, &everywhere(), &up, DT);
    }
    assert!((rel(&c) - Vec3::new(0.0, 16.0, 0.0)).length() < 1e-2);
    // Every way at once is no faster.
    let mut c = camera(at(0.0, 0.0, 0.0));
    let all = FreeCameraInput {
        right: 9.0,
        up: 1.0,
        forward: 1.0,
        ..FreeCameraInput::default()
    };
    fly(&mut c, &q, &everywhere(), &all, 0.05);
    assert!((rel(&c).length() - 0.2).abs() < 1e-4);
}

#[test]
fn it_starts_level_where_the_view_was() {
    for (yaw, pitch) in [(0.0, 0.0), (2.5, -0.7), (-1.2, 1.3), (3.0, 0.2)] {
        let rotation = Quat::from_axis_angle(Vec3::UP, yaw) * Quat::from_axis_angle(Vec3::X, pitch);
        let view = CameraView {
            position: at(1.0, 2.0, 3.0),
            // A shake's lean is left behind.
            rotation: rotation * Quat::from_axis_angle(Vec3::Z, 0.1),
            fov_deg: 55.0,
            mode: CameraMode::FirstPerson,
        };
        let c = FreeCamera::from_view(&view);
        assert!(
            (c.yaw - yaw).abs() < 1e-3 && (c.pitch - pitch).abs() < 1e-3,
            "{c:?}"
        );
        assert_eq!((c.position, c.fov_deg, c.roll), (view.position, 55.0, 0.0));
        assert_eq!(c.view().mode, CameraMode::ThirdPerson);
    }
    // Straight down with the picture's top to -Z.
    let down = CameraView {
        rotation: Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2),
        ..camera(at(0.0, 0.0, 0.0)).view()
    };
    let c = FreeCamera::from_view(&down);
    assert!(c.yaw.abs() < 1e-3 && (c.pitch + std::f32::consts::FRAC_PI_2).abs() < 1e-3);
}

#[test]
fn the_look_the_lean_and_the_lens_have_limits() {
    let q = scene(&[]);
    let mut c = camera(at(0.0, 0.0, 0.0));
    let much = FreeCameraInput {
        turn_up: 9.0,
        lean_right: 9.0,
        widen_deg: 900.0,
        ..FreeCameraInput::default()
    };
    let view = fly(&mut c, &q, &everywhere(), &much, DT);
    let p = FreeCameraParams::default();
    assert_eq!(c.pitch, p.max_pitch_deg.to_radians());
    assert_eq!(c.roll, p.max_roll_deg.to_radians());
    assert_eq!(view.fov_deg, p.max_fov_deg);
    // Leaning right, the picture's top goes to the right.
    c.pitch = 0.0;
    assert!(c.view().rotation.rotate(Vec3::UP).x > 0.5);
    let little = FreeCameraInput {
        turn_up: -99.0,
        lean_right: -99.0,
        widen_deg: -900.0,
        ..FreeCameraInput::default()
    };
    fly(&mut c, &q, &everywhere(), &little, DT);
    assert_eq!(
        (c.pitch, c.fov_deg),
        (-p.max_pitch_deg.to_radians(), p.min_fov_deg)
    );

    // What is no number is nothing, and a hitch is a tenth of a second.
    let before = c;
    let odd = FreeCameraInput {
        right: f32::NAN,
        up: f32::INFINITY,
        forward: f32::NAN,
        turn_right: f32::NAN,
        turn_up: f32::INFINITY,
        lean_right: f32::NAN,
        widen_deg: f32::NAN,
        fast: false,
    };
    fly(&mut c, &q, &everywhere(), &odd, DT);
    assert_eq!(c, before);
    for dt in [f32::NAN, -1.0, 0.0] {
        fly(&mut c, &q, &everywhere(), &ahead(), dt);
        assert_eq!(c, before);
    }
    fly(&mut c, &q, &everywhere(), &ahead(), 60.0);
    let moved = c.position.relative_to(before.position).length();
    assert!((moved - 0.4).abs() < 1e-4, "{moved}");
}

#[test]
fn it_stops_at_a_wall_and_slides_along_it() {
    let q = scene(&[wall(-3.0, 0.05)]);
    let mut c = camera(at(0.0, 0.0, 0.0));
    let fast = FreeCameraInput {
        fast: true,
        ..ahead()
    };
    for _ in 0..60 {
        fly(&mut c, &q, &everywhere(), &fast, 0.1);
        assert!(c.position.0.z > -3.0 + f64::from(RADIUS));
    }
    assert!((c.position.0.z + 2.79).abs() < 1e-3, "{:?}", c.position);
    // At an angle it keeps the part along the wall.
    c.yaw = -std::f32::consts::FRAC_PI_4;
    let x = c.position.0.x;
    for _ in 0..60 {
        fly(&mut c, &q, &everywhere(), &ahead(), DT);
    }
    let slid = c.position.0.x - x;
    assert!((slid - 4.0 * 0.5f64.sqrt()).abs() < 0.05, "{slid}");
}

#[test]
fn a_corner_holds_it_still() {
    let side = (Vec3::new(3.05, 0.0, 0.0), Vec3::new(0.05, 20.0, 20.0), 0.0);
    let q = scene(&[wall(-3.0, 0.1), side]);
    let mut c = camera(at(0.0, 0.0, 0.0));
    c.yaw = -0.6;
    for _ in 0..300 {
        fly(&mut c, &q, &everywhere(), &ahead(), DT);
    }
    let held = rel(&c);
    assert!(
        (held - Vec3::new(2.79, 0.0, -2.79)).length() < 0.02,
        "{held:?}"
    );
    for _ in 0..30 {
        fly(&mut c, &q, &everywhere(), &ahead(), DT);
        assert!((rel(&c) - held).length() < 1e-3);
    }
}

#[test]
fn it_never_enters_a_wall_or_leaves_its_range() {
    // A room of 12 m, open above its range, with turned boxes and thin posts in it.
    let mut boxes = vec![(Vec3::new(0.0, -3.5, 0.0), Vec3::new(8.0, 0.5, 8.0), 0.0)];
    for (x, z, hx, hz) in [
        (6.0, 0.0, 0.1, 6.0),
        (-6.0, 0.0, 0.1, 6.0),
        (0.0, 6.0, 6.0, 0.1),
    ] {
        boxes.push((Vec3::new(x, 0.0, z), Vec3::new(hx, 3.0, hz), 0.0));
    }
    let mut seed = 0x9e37_79b9_u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    for _ in 0..25 {
        let centre = Vec3::new(random() * 5.0, random() * 2.5, random() * 5.0);
        if centre.length() > 1.2 {
            let half = Vec3::new(0.05 + random().abs() * 0.6, 0.05 + random().abs(), 0.05);
            boxes.push((centre, half, random() * 3.0));
        }
    }
    let q = scene(&boxes);
    let ranges = [
        FreeCameraRange::Sphere {
            centre: at(0.0, 0.0, 0.0),
            radius_m: 7.0,
        },
        FreeCameraRange::Box {
            min: at(-5.0, -3.0, -8.0),
            max: at(9.0, 2.0, 9.0),
        },
    ];
    for range in ranges {
        let mut c = camera(at(0.0, 0.0, 0.0));
        let mut input = FreeCameraInput::default();
        let (mut far, mut path) = (0.0f32, 0.0);
        for frame in 0..4000 {
            if frame % 12 == 0 {
                input = FreeCameraInput {
                    right: random(),
                    up: random(),
                    forward: random(),
                    fast: random() > 0.0,
                    turn_right: random() * 0.2,
                    turn_up: random() * 0.1,
                    ..FreeCameraInput::default()
                };
            }
            let before = c.position;
            fly(&mut c, &q, &range, &input, 0.002 + random().abs() * 0.098);
            assert!(
                !overlaps(&q, c.position, RADIUS),
                "frame {frame}: {:?}",
                c.position
            );
            assert!(!overlaps(&q, c.position, RADIUS * 0.5));
            let near = range.nearest(c.position).relative_to(c.position).length();
            assert!(near < 1e-6, "frame {frame} {near}");
            path += c.position.relative_to(before).length();
            far = far.max(rel(&c).length());
        }
        assert!(path > 500.0 && far > 4.0, "it got about: {path} {far}");
    }
}

#[test]
fn the_way_is_the_same_at_any_frame_rate() {
    let post = (Vec3::new(0.3, 0.0, -2.0), Vec3::new(0.4, 5.0, 0.4), 0.5);
    let q = scene(&[wall(-5.0, 0.2), post]);
    let end = |fps: u32| {
        let mut c = camera(at(0.0, 0.0, 0.0));
        c.yaw = -0.2;
        for _ in 0..fps * 3 {
            fly(&mut c, &q, &everywhere(), &ahead(), 1.0 / fps as f32);
        }
        rel(&c)
    };
    let slow = end(30);
    for fps in [60, 144] {
        assert!(
            (end(fps) - slow).length() < 0.05,
            "{fps}: {:?} {slow:?}",
            end(fps)
        );
    }
}

#[test]
fn started_in_something_it_gets_out_and_no_deeper() {
    // Its ball reaches 5 cm into the wall in front.
    let q = scene(&[wall(-3.0, 1.0)]);
    let start = at(0.0, 0.0, -2.85);
    let mut c = camera(start);
    for _ in 0..30 {
        fly(&mut c, &q, &everywhere(), &ahead(), DT);
    }
    assert_eq!(c.position, start, "no deeper");
    // Along the wall it is not stuck, and comes clear of it.
    let aside = FreeCameraInput {
        right: 1.0,
        ..FreeCameraInput::default()
    };
    for _ in 0..30 {
        fly(&mut c, &q, &everywhere(), &aside, DT);
    }
    assert!((c.position.0.x - 2.0).abs() < 0.05, "{:?}", c.position);
    assert!(!overlaps(&q, c.position, RADIUS));
    // And back out.
    let mut c = camera(start);
    let back = FreeCameraInput {
        forward: -1.0,
        ..FreeCameraInput::default()
    };
    for _ in 0..30 {
        fly(&mut c, &q, &everywhere(), &back, DT);
    }
    assert!(c.position.0.z > -1.2, "{:?}", c.position);
}

/// Its middle is just through a thin wall, which its ball still touches, and it flies at a second
/// one: the first must not hide it, whichever was made first.
#[test]
fn getting_out_of_one_thin_wall_it_does_not_go_through_the_next() {
    for gap in [0.02f32, 0.05, 0.1, 0.3] {
        for (dt, swapped) in [(0.1, false), (0.1, true), (DT, false), (DT, true)] {
            let mut walls = [wall(0.0, 0.05), wall(-0.05 - gap, 0.05)];
            if swapped {
                walls.reverse();
            }
            let q = scene(&walls);
            let mut c = camera(at(0.0, 0.0, -0.06));
            for frame in 0..240 {
                // To one side and the other: the walls end 20 m from the middle.
                c.yaw = if frame % 2 == 0 { 0.3 } else { -0.3 };
                let input = FreeCameraInput {
                    fast: frame % 6 < 2,
                    ..ahead()
                };
                fly(&mut c, &q, &everywhere(), &input, dt);
                let z = c.position.0.z;
                assert!(z > f64::from(-0.05 - gap), "gap {gap}, dt {dt}: at {z}");
            }
        }
    }
}

/// With its middle in a solid it stays, also where a second one touches the first.
#[test]
fn started_deep_in_a_wall_it_stays() {
    for gap in [0.0f32, 0.02, 0.05] {
        for swapped in [false, true] {
            let mut walls = [wall(0.0, 0.1), wall(-0.1 - gap, 0.1)];
            if swapped {
                walls.reverse();
            }
            let q = scene(&walls);
            let start = at(0.0, 0.0, -0.09);
            let mut c = camera(start);
            for _ in 0..60 {
                fly(&mut c, &q, &everywhere(), &ahead(), DT);
            }
            assert_eq!(c.position, start, "gap {gap}");
        }
    }
}

#[test]
fn outside_its_range_it_comes_back_but_through_no_wall() {
    let range = FreeCameraRange::Box {
        min: at(-5.0, -5.0, -5.0),
        max: at(5.0, 5.0, 5.0),
    };
    let still = FreeCameraInput::default();
    let mut c = camera(at(1.0, 2.0, 9.0));
    fly(&mut c, &scene(&[]), &range, &still, DT);
    assert_eq!(c.position, at(1.0, 2.0, 5.0));
    // Free of the wall between, and touching it: its ball reaches 5 cm into it.
    let q = scene(&[wall(7.0, 0.1)]);
    for z in [9.0, 7.15] {
        for input in [still, ahead()] {
            let mut c = camera(at(0.0, 0.0, z));
            for _ in 0..60 {
                fly(&mut c, &q, &range, &input, 0.1);
                assert!(c.position.0.z > 7.1, "{:?}", c.position);
            }
        }
    }
    // Touching a floor out there, it slides back over it.
    let floor = (Vec3::new(0.0, -0.5, 8.0), Vec3::new(20.0, 0.5, 20.0), 0.0);
    let q = scene(&[floor]);
    let mut c = camera(at(0.0, 0.15, 9.0));
    for _ in 0..60 {
        fly(&mut c, &q, &range, &still, DT);
    }
    assert!((c.position.0.z - 5.0).abs() < 1e-3, "{:?}", c.position);
}

#[test]
fn ranges_and_numbers_that_hold_nothing_are_refused() {
    let nan = at(0.0, f32::NAN, 0.0);
    let o = WorldPos::ORIGIN;
    for range in [
        FreeCameraRange::Sphere {
            centre: o,
            radius_m: 0.0,
        },
        FreeCameraRange::Sphere {
            centre: o,
            radius_m: f32::NAN,
        },
        FreeCameraRange::Sphere {
            centre: nan,
            radius_m: 1.0,
        },
        FreeCameraRange::Box {
            min: at(1.0, 0.0, 0.0),
            max: o,
        },
        FreeCameraRange::Box { min: nan, max: o },
    ] {
        assert!(range.validate().is_err(), "{range:?}");
    }
    let ok = FreeCameraParams::default();
    ok.validate().unwrap();
    for bad in [
        FreeCameraParams { speed: 0.0, ..ok },
        FreeCameraParams {
            fast_factor: f32::NAN,
            ..ok
        },
        FreeCameraParams {
            collision_radius: 0.0,
            ..ok
        },
        FreeCameraParams {
            max_pitch_deg: 90.0,
            ..ok
        },
        FreeCameraParams {
            max_roll_deg: -1.0,
            ..ok
        },
        FreeCameraParams {
            min_fov_deg: 80.0,
            max_fov_deg: 70.0,
            ..ok
        },
        FreeCameraParams {
            max_fov_deg: 180.0,
            ..ok
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}
