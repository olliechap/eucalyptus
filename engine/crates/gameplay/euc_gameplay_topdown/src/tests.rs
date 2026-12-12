use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use euc_math::Vec2;
use euc_nav::GridPath;
use euc_tilemap::{Blocker, CellClass, CellClasses, CellGrid, CollisionWorld, Moved};

use crate::*;

const DT: f32 = 1.0 / 60.0;
const OPEN: u8 = 0;
const WALL: u8 = 1;
const SLOW: u8 = 2;
const GLASS: u8 = 3;

/// A generated map of 1 m cells: `#` wall, `s` slow ground, `g` solid glass that lets rays
/// through, anything else open. Outside the map is wall.
fn world(rows: &[&str]) -> CollisionWorld {
    let mut classes = CellClasses::new();
    classes
        .set(OPEN, CellClass::OPEN)
        .set(
            SLOW,
            CellClass {
                speed: 0.5,
                path_cost: Some(2.0),
                ..CellClass::OPEN
            },
        )
        .set(
            GLASS,
            CellClass {
                solid: true,
                blocks_rays: false,
                speed: 0.0,
                path_cost: None,
            },
        );
    let mut grid = CellGrid::filled(rows[0].len() as u32, rows.len() as u32, OPEN);
    for (row, line) in rows.iter().enumerate() {
        for (col, c) in line.bytes().enumerate() {
            let value = match c {
                b'#' => WALL,
                b's' => SLOW,
                b'g' => GLASS,
                _ => OPEN,
            };
            grid.set(col as i32, row as i32, value);
        }
    }
    CollisionWorld::single(classes, 1.0, grid, WALL)
}

fn open(width: usize, height: usize) -> CollisionWorld {
    let line = ".".repeat(width);
    let rows: Vec<&str> = (0..height).map(|_| line.as_str()).collect();
    world(&rows)
}

fn walker_params() -> WalkerParams {
    WalkerParams {
        max_speed: 4.0,
        accel: 20.0,
        brake: 40.0,
        radius: 0.3,
    }
}

fn car_params() -> CarParams {
    CarParams {
        max_speed: 20.0,
        reverse_speed: 5.0,
        accel: 10.0,
        brake: 20.0,
        drag: 0.5,
        turn_rate: 3.0,
        turn_speed: 5.0,
        grip: 8.0,
        handbrake_grip: 0.5,
        radius: 0.6,
    }
}

fn near(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

/// True when a circle at `pos` would touch a solid cell, by the cells under eight points on its
/// rim and its centre.
fn touches_solid(world: &CollisionWorld, pos: Vec2, radius: f32) -> bool {
    let d = radius * std::f32::consts::FRAC_1_SQRT_2;
    [
        (0.0, 0.0),
        (radius, 0.0),
        (-radius, 0.0),
        (0.0, radius),
        (0.0, -radius),
        (d, d),
        (-d, d),
        (d, -d),
        (-d, -d),
    ]
    .iter()
    .any(|&(x, y)| world.class_at(pos + Vec2::new(x, y)).solid)
}

#[test]
fn dir8_round_trips_headings() {
    for d in Dir8::ALL {
        assert_eq!(Dir8::from_heading(d.heading()), d, "{d:?}");
        assert_eq!(Dir8::from_vector(d.vector()), Some(d), "{d:?}");
        assert_eq!(Dir8::from_vector(d.vector() * 7.5), Some(d), "{d:?}");
        assert!(near(d.vector().length(), 1.0, 1e-6));
        assert!(d.heading() > -PI && d.heading() <= PI);
    }
}

#[test]
fn dir8_from_vector_uses_tan_22_5() {
    let cases = [
        ((1.0, 0.41), Dir8::E),
        ((1.0, 0.42), Dir8::SE),
        ((0.41, 1.0), Dir8::S),
        ((0.42, 1.0), Dir8::SE),
        ((-1.0, 0.41), Dir8::W),
        ((-1.0, -0.42), Dir8::NW),
        ((0.41, -1.0), Dir8::N),
        ((0.42, -1.0), Dir8::NE),
        ((-0.42, 1.0), Dir8::SW),
        // Exactly on the boundary goes to the cardinal.
        ((1.0, 0.414_213_57), Dir8::E),
    ];
    for ((x, y), d) in cases {
        assert_eq!(Dir8::from_vector(Vec2::new(x, y)), Some(d), "({x}, {y})");
    }
    assert_eq!(Dir8::from_vector(Vec2::ZERO), None);
}

#[test]
fn dir8_rejects_non_finite_and_wraps_headings() {
    assert_eq!(Dir8::from_vector(Vec2::new(f32::NAN, 1.0)), None);
    assert_eq!(Dir8::from_vector(Vec2::new(f32::INFINITY, 0.0)), None);
    assert_eq!(Dir8::from_heading(PI), Dir8::W);
    assert_eq!(Dir8::from_heading(-PI), Dir8::W);
    assert_eq!(Dir8::from_heading(TAU + 0.1), Dir8::E);
    assert_eq!(Dir8::from_heading(-3.0 * FRAC_PI_2), Dir8::S);
    assert_eq!(Dir8::from_heading(f32::NAN), Dir8::E);
}

#[test]
fn walker_accelerates_and_brakes_to_rest() {
    let w = open(40, 5);
    let p = walker_params();
    let mut walker = Walker::new(Vec2::new(2.0, 2.5), Dir8::E);
    walker.step(&p, Vec2::new(1.0, 0.0), DT, &w);
    assert!(near(walker.vel.x, 20.0 * DT, 1e-5), "{:?}", walker.vel);
    for _ in 0..60 {
        walker.step(&p, Vec2::new(1.0, 0.0), DT, &w);
    }
    assert!(near(walker.vel.x, 4.0, 1e-5), "{:?}", walker.vel);
    // Braking at 40 m/s² stops 4 m/s in 0.1 s: six ticks.
    for _ in 0..6 {
        walker.step(&p, Vec2::ZERO, DT, &w);
    }
    assert_eq!(walker.vel, Vec2::ZERO);
    let rest = walker.pos;
    walker.step(&p, Vec2::ZERO, DT, &w);
    assert_eq!(walker.pos, rest);
}

#[test]
fn walker_brakes_when_the_wish_opposes_its_velocity() {
    let w = open(40, 5);
    let p = walker_params();
    let mut walker = Walker::new(Vec2::new(20.0, 2.5), Dir8::E);
    walker.vel = Vec2::new(4.0, 0.0);
    walker.step(&p, Vec2::new(-1.0, 0.0), DT, &w);
    assert!(
        near(walker.vel.x, 4.0 - 40.0 * DT, 1e-5),
        "{:?}",
        walker.vel
    );
    assert_eq!(walker.facing, Dir8::W);
}

#[test]
fn walker_slows_on_slow_ground() {
    let w = world(&[
        "ssssssssssssssssssss",
        "ssssssssssssssssssss",
        "ssssssssssssssssssss",
    ]);
    let p = walker_params();
    let mut walker = Walker::new(Vec2::new(2.0, 1.5), Dir8::E);
    for _ in 0..60 {
        walker.step(&p, Vec2::new(1.0, 0.0), DT, &w);
    }
    assert!(near(walker.vel.x, 2.0, 1e-5), "{:?}", walker.vel);
}

#[test]
fn walker_faces_eight_ways_and_keeps_its_aim() {
    let w = open(20, 20);
    let p = walker_params();
    let mut walker = Walker::new(Vec2::new(10.0, 10.0), Dir8::S);
    assert_eq!(walker.aim, Dir8::S.vector());
    walker.set_aim(Vec2::new(0.0, -1.0));
    for d in Dir8::ALL {
        walker.step(&p, d.vector(), DT, &w);
        assert_eq!(walker.facing, d);
        assert_eq!(walker.aim, Vec2::new(0.0, -1.0));
    }
    // A zero wish keeps the facing; a zero or broken aim keeps the aim.
    walker.step(&p, Vec2::ZERO, DT, &w);
    assert_eq!(walker.facing, Dir8::NE);
    walker.set_aim(Vec2::ZERO);
    walker.set_aim(Vec2::new(f32::NAN, 1.0));
    assert_eq!(walker.aim, Vec2::new(0.0, -1.0));
    walker.set_aim(Vec2::new(3.0, 4.0));
    assert!(near(walker.aim.x, 0.6, 1e-6) && near(walker.aim.y, 0.8, 1e-6));
}

#[test]
fn walker_slides_along_walls_without_tunnelling() {
    let w = world(&[
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
        "..........#.........",
    ]);
    let p = WalkerParams {
        max_speed: 30.0,
        accel: 200.0,
        ..walker_params()
    };
    let mut walker = Walker::new(Vec2::new(8.0, 0.5), Dir8::E);
    let wish = Vec2::new(1.0, 0.3);
    for _ in 0..20 {
        let moved = walker.step(&p, wish, DT, &w);
        assert!(walker.pos.x <= 10.0 - 0.3 + 1e-3, "{:?}", walker.pos);
        assert!(!touches_solid(&w, walker.pos, 0.29));
        if moved.blocked {
            assert!(walker.vel.x <= 1e-4, "{:?}", walker.vel);
        }
    }
    assert!(walker.pos.y > 2.0, "{:?}", walker.pos);
}

#[test]
fn walker_comes_to_rest_in_a_concave_corner() {
    let w = world(&["......#", "......#", "......#", "#######"]);
    let p = walker_params();
    let mut walker = Walker::new(Vec2::new(3.0, 1.0), Dir8::SE);
    let wish = Vec2::new(1.0, 1.0) * std::f32::consts::FRAC_1_SQRT_2;
    for _ in 0..240 {
        walker.step(&p, wish, DT, &w);
    }
    assert!(near(walker.pos.x, 6.0 - 0.3, 1e-2), "{:?}", walker.pos);
    assert!(near(walker.pos.y, 3.0 - 0.3, 1e-2), "{:?}", walker.pos);
    assert!(walker.vel.length() < 0.05, "{:?}", walker.vel);
}

#[test]
fn car_does_not_turn_standing_still() {
    let w = open(40, 40);
    let mut car = ArcadeCar::new(Vec2::new(20.0, 20.0), 0.5);
    let input = CarInput {
        steer: 1.0,
        ..Default::default()
    };
    for _ in 0..60 {
        car.step(&car_params(), input, DT, &w);
    }
    assert_eq!(car.heading, 0.5);
    assert_eq!(car.pos, Vec2::new(20.0, 20.0));
}

#[test]
fn car_steers_with_speed_and_reverses_steering_backwards() {
    let w = open(80, 80);
    let p = car_params();
    let mut car = ArcadeCar::new(Vec2::new(40.0, 40.0), 0.0);
    for _ in 0..60 {
        car.step(
            &p,
            CarInput {
                throttle: 1.0,
                ..Default::default()
            },
            DT,
            &w,
        );
    }
    let steer = CarInput {
        throttle: 1.0,
        steer: 1.0,
        handbrake: false,
    };
    car.step(&p, steer, DT, &w);
    // At or above `turn_speed` it yaws at the full rate; positive is clockwise on screen.
    assert!(near(car.heading, 3.0 * DT, 1e-5), "{}", car.heading);

    let mut back = ArcadeCar::new(Vec2::new(40.0, 40.0), 0.0);
    for _ in 0..120 {
        back.step(
            &p,
            CarInput {
                throttle: -1.0,
                ..Default::default()
            },
            DT,
            &w,
        );
    }
    assert!(
        near(back.vel.dot(back.forward()), -5.0, 1e-3),
        "{:?}",
        back.vel
    );
    back.step(
        &p,
        CarInput {
            throttle: -1.0,
            steer: 1.0,
            handbrake: false,
        },
        DT,
        &w,
    );
    assert!(near(back.heading, -3.0 * DT, 1e-5), "{}", back.heading);
}

/// Drives east at 15 m/s, then turns hard for 30 ticks; the largest lateral speed seen.
fn turn_slip(handbrake: bool) -> f32 {
    let w = open(200, 200);
    let p = car_params();
    let mut car = ArcadeCar::new(Vec2::new(100.0, 100.0), 0.0);
    car.vel = Vec2::new(15.0, 0.0);
    let mut most: f32 = 0.0;
    for _ in 0..30 {
        car.step(
            &p,
            CarInput {
                throttle: 0.0,
                steer: 1.0,
                handbrake,
            },
            DT,
            &w,
        );
        let f = car.forward();
        let side = Vec2::new(-f.y, f.x);
        most = most.max(car.vel.dot(side).abs());
    }
    most
}

#[test]
fn handbrake_lowers_grip_and_drifts() {
    let (gripped, drifting) = (turn_slip(false), turn_slip(true));
    assert!(drifting > 4.0, "{drifting}");
    assert!(drifting > 2.0 * gripped, "{drifting} vs {gripped}");
}

#[test]
fn car_hits_a_wall_without_tunnelling_and_loses_speed_into_it() {
    let w = world(&[
        "...............#....",
        "...............#....",
        "...............#....",
        "...............#....",
        "...............#....",
    ]);
    let p = CarParams {
        max_speed: 60.0,
        accel: 400.0,
        ..car_params()
    };
    let mut car = ArcadeCar::new(Vec2::new(3.0, 2.5), 0.0);
    car.vel = Vec2::new(60.0, 0.0);
    let mut hit = false;
    for _ in 0..30 {
        let moved = car.step(
            &p,
            CarInput {
                throttle: 1.0,
                ..Default::default()
            },
            DT,
            &w,
        );
        assert!(car.pos.x <= 15.0 - 0.6 + 1e-3, "{:?}", car.pos);
        if moved.blocked {
            hit = true;
            assert!(car.vel.x <= 1e-3, "{:?}", car.vel);
        }
    }
    assert!(hit);
}

#[test]
fn car_brakes_then_reverses_up_to_reverse_speed_and_coasts_under_drag() {
    let w = open(400, 20);
    let p = car_params();
    let mut car = ArcadeCar::new(Vec2::new(200.0, 10.0), 0.0);
    car.vel = Vec2::new(10.0, 0.0);
    let reverse = CarInput {
        throttle: -1.0,
        ..Default::default()
    };
    car.step(&p, reverse, DT, &w);
    assert!(near(car.vel.x, 10.0 - 20.0 * DT, 1e-4), "{:?}", car.vel);
    // 10 m/s at 20 m/s² stops in 30 ticks (31 with rounding), at exactly zero; then it
    // reverses at `accel`.
    let mut ticks = 1;
    while car.vel.x > 0.0 {
        car.step(&p, reverse, DT, &w);
        ticks += 1;
    }
    assert!((30..=31).contains(&ticks), "{ticks}");
    assert_eq!(car.vel.x, 0.0);
    car.step(&p, reverse, DT, &w);
    assert!(near(car.vel.x, -10.0 * DT, 1e-4), "{:?}", car.vel);
    for _ in 0..120 {
        car.step(&p, reverse, DT, &w);
    }
    assert!(near(car.vel.x, -5.0, 1e-4), "{:?}", car.vel);
    // No throttle: drag takes 0.5 a second of the speed, linear per tick.
    car.step(&p, CarInput::default(), DT, &w);
    assert!(
        near(car.vel.x, -5.0 * (1.0 - 0.5 * DT), 1e-4),
        "{:?}",
        car.vel
    );
}

#[test]
fn car_obeys_ground_speed() {
    let line = "s".repeat(400);
    let rows: Vec<&str> = (0..10).map(|_| line.as_str()).collect();
    let w = world(&rows);
    let p = car_params();
    let mut car = ArcadeCar::new(Vec2::new(5.0, 5.0), 0.0);
    for _ in 0..240 {
        car.step(
            &p,
            CarInput {
                throttle: 1.0,
                ..Default::default()
            },
            DT,
            &w,
        );
    }
    assert!(near(car.vel.x, 10.0, 1e-3), "{:?}", car.vel);
    // Faster than the cap: throttle adds nothing, and it falls to the cap at `brake`.
    car.vel = Vec2::new(14.0, 0.0);
    car.step(
        &p,
        CarInput {
            throttle: 1.0,
            ..Default::default()
        },
        DT,
        &w,
    );
    assert!(near(car.vel.x, 14.0 - 20.0 * DT, 1e-3), "{:?}", car.vel);
}

#[test]
fn car_heading_wraps_at_pi() {
    let w = open(200, 200);
    let p = car_params();
    let mut car = ArcadeCar::new(Vec2::new(100.0, 100.0), 3.0);
    car.vel = car.forward() * 8.0;
    let mut forward = car.forward();
    let mut crossed = false;
    let input = CarInput {
        throttle: 0.3,
        steer: 1.0,
        handbrake: false,
    };
    for _ in 0..300 {
        let before = car.heading;
        car.step(&p, input, DT, &w);
        assert!(car.heading > -PI && car.heading <= PI, "{}", car.heading);
        crossed |= before > 0.0 && car.heading < 0.0;
        let next = car.forward();
        assert!((next - forward).length() < 0.2, "{forward:?} -> {next:?}");
        forward = next;
    }
    assert!(crossed);
    assert!(near(crate::car::normalise_for_tests(-PI), PI, 1e-6));
    assert!(near(
        crate::car::normalise_for_tests(3.0 * PI + 0.25),
        -PI + 0.25,
        1e-5
    ));
    assert_eq!(ArcadeCar::new(Vec2::ZERO, f32::NAN).heading, 0.0);
    // One tick's yaw is clamped to π, and a step that lands on exactly -π wraps to π.
    let mut spin = ArcadeCar::new(Vec2::new(100.0, 100.0), 0.0);
    spin.vel = Vec2::new(8.0, 0.0);
    spin.step(
        &CarParams {
            turn_rate: 1000.0,
            turn_speed: 0.0,
            ..p
        },
        CarInput {
            steer: -1.0,
            ..Default::default()
        },
        DT,
        &w,
    );
    assert_eq!(spin.heading, PI);
}

#[test]
fn bad_parameters_never_run_away_or_go_nan() {
    let w = open(40, 40);
    let bad_walker = WalkerParams {
        max_speed: -5.0,
        accel: -10.0,
        brake: -1.0,
        radius: 0.3,
    };
    let mut walker = Walker::new(Vec2::new(20.0, 20.0), Dir8::E);
    walker.vel = Vec2::new(1.0, 0.0);
    for _ in 0..100 {
        walker.step(&bad_walker, Vec2::new(1.0, 0.0), DT, &w);
    }
    assert_eq!(walker.vel, Vec2::new(1.0, 0.0));
    walker.step(&walker_params(), Vec2::new(f32::NAN, 0.0), DT, &w);
    walker.step(&walker_params(), Vec2::new(1.0, 0.0), f32::NAN, &w);
    walker.step(&walker_params(), Vec2::new(1.0, 0.0), 0.0, &w);
    walker.step(&walker_params(), Vec2::new(1.0, 0.0), -1.0, &w);
    assert!(walker.pos.x.is_finite() && walker.vel.x.is_finite());

    let bad_car = CarParams {
        max_speed: -1.0,
        reverse_speed: -1.0,
        accel: -100.0,
        brake: -100.0,
        drag: -3.0,
        turn_rate: -2.0,
        turn_speed: 0.0,
        grip: -4.0,
        handbrake_grip: -4.0,
        radius: 0.6,
    };
    let mut car = ArcadeCar::new(Vec2::new(20.0, 20.0), 0.0);
    car.vel = Vec2::new(2.0, 1.0);
    for _ in 0..100 {
        car.step(
            &bad_car,
            CarInput {
                throttle: f32::NAN,
                steer: 5.0,
                handbrake: true,
            },
            DT,
            &w,
        );
        assert!(
            car.vel.length() <= Vec2::new(2.0, 1.0).length() + 1e-4,
            "{:?}",
            car.vel
        );
        assert!(car.heading.is_finite() && car.pos.x.is_finite());
    }
    // `turn_speed` 0 turns at the full rate with the sign of the speed, without dividing.
    let mut spin = ArcadeCar::new(Vec2::new(20.0, 20.0), 0.0);
    spin.vel = Vec2::new(0.5, 0.0);
    spin.step(
        &CarParams {
            turn_speed: 0.0,
            ..car_params()
        },
        CarInput {
            steer: 1.0,
            ..Default::default()
        },
        DT,
        &w,
    );
    assert!(near(spin.heading, 3.0 * DT, 1e-6), "{}", spin.heading);
    // A negative ground speed counts as none.
    let mut classes = CellClasses::new();
    classes.set(
        OPEN,
        CellClass {
            speed: -2.0,
            ..CellClass::OPEN
        },
    );
    let backwards = CollisionWorld::single(classes, 1.0, CellGrid::filled(10, 10, OPEN), WALL);
    let mut still = Walker::new(Vec2::new(5.0, 5.0), Dir8::E);
    still.step(&walker_params(), Vec2::new(1.0, 0.0), DT, &backwards);
    assert_eq!(still.vel, Vec2::ZERO);
}

#[test]
fn long_steps_split_instead_of_asserting() {
    let w = world(&[
        "..............................#.........",
        "..............................#.........",
        "..............................#.........",
    ]);
    // 100 m/s for 0.1 s with a 5 cm radius is 200 radii, past `move_circle`'s 32.
    let p = WalkerParams {
        max_speed: 100.0,
        accel: 1e6,
        brake: 1e6,
        radius: 0.05,
    };
    let mut walker = Walker::new(Vec2::new(1.0, 1.5), Dir8::E);
    walker.step(&p, Vec2::new(1.0, 0.0), 0.1, &w);
    assert!(near(walker.pos.x, 11.0, 1e-3), "{:?}", walker.pos);
    for _ in 0..5 {
        walker.step(&p, Vec2::new(1.0, 0.0), 0.1, &w);
    }
    assert!(near(walker.pos.x, 30.0 - 0.05, 1e-2), "{:?}", walker.pos);
    let mut car = ArcadeCar::new(Vec2::new(1.0, 1.5), 0.0);
    car.vel = Vec2::new(100.0, 0.0);
    car.step(
        &CarParams {
            max_speed: 100.0,
            radius: 0.05,
            ..car_params()
        },
        CarInput {
            throttle: 1.0,
            ..Default::default()
        },
        0.1,
        &w,
    );
    assert!(car.pos.x > 10.0 && car.pos.x < 30.0, "{:?}", car.pos);
}

fn camera() -> FollowCamera2d {
    FollowCamera2d {
        center: Vec2::new(10.0, 10.0),
        dead_zone: Vec2::new(1.0, 0.5),
        smoothing: 0.0,
        view: Vec2::new(16.0, 9.0),
        bounds: None,
    }
}

#[test]
fn camera_holds_inside_the_dead_zone() {
    let mut cam = camera();
    cam.update(Vec2::new(10.9, 10.4), 1.0 / 144.0);
    assert_eq!(cam.center, Vec2::new(10.0, 10.0));
    // Out by 0.5 m in x: the camera follows only that much.
    cam.update(Vec2::new(11.5, 10.0), 1.0 / 144.0);
    assert!(near(cam.center.x, 10.5, 1e-6) && cam.center.y == 10.0);
    // Smoothing moves part of the way.
    let mut smooth = FollowCamera2d {
        smoothing: 10.0,
        ..camera()
    };
    smooth.update(Vec2::new(13.0, 10.0), 0.05);
    let t = 1.0 - (-0.5f64).exp() as f32;
    assert!(
        near(smooth.center.x, 10.0 + 2.0 * t, 1e-5),
        "{:?}",
        smooth.center
    );
}

#[test]
fn camera_clamps_to_map_bounds() {
    let mut cam = FollowCamera2d {
        bounds: Some((Vec2::ZERO, Vec2::new(40.0, 30.0))),
        ..camera()
    };
    cam.update(Vec2::new(-5.0, -5.0), 0.016);
    assert_eq!(cam.center, Vec2::new(8.0, 4.5));
    cam.update(Vec2::new(100.0, 100.0), 0.016);
    assert_eq!(cam.center, Vec2::new(32.0, 25.5));
    // A map smaller than the view is centred.
    let mut small = FollowCamera2d {
        bounds: Some((Vec2::ZERO, Vec2::new(10.0, 6.0))),
        ..camera()
    };
    small.update(Vec2::new(9.0, 1.0), 0.016);
    assert_eq!(small.center, Vec2::new(5.0, 3.0));
}

#[test]
fn camera_origin_is_pixel_snapped() {
    let cam = FollowCamera2d {
        center: Vec2::new(8.03, 4.51),
        ..camera()
    };
    // Top-left (0.03, 0.01) m at 16 px/m is (0.48, 0.16) px.
    assert_eq!(cam.origin_px(16.0), [0, 0]);
    let left = FollowCamera2d {
        center: Vec2::new(7.97, 4.49),
        ..camera()
    };
    // (-0.03, -0.01) m is (-0.48, -0.16) px: floored, not truncated toward zero.
    assert_eq!(left.origin_px(16.0), [-1, -1]);
    assert_eq!(world_to_px(Vec2::new(-0.03, -0.01), 16.0), [-1, -1]);
    assert_eq!(world_to_px(Vec2::new(2.5, 1.0), 16.0), [40, 16]);
}

#[test]
fn camera_snaps_with_zero_smoothing_and_holds_with_zero_dt() {
    let mut cam = FollowCamera2d {
        dead_zone: Vec2::ZERO,
        ..camera()
    };
    cam.update(Vec2::new(20.0, 3.0), 0.016);
    assert_eq!(cam.center, Vec2::new(20.0, 3.0));
    for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        cam.update(Vec2::new(0.0, 0.0), dt);
        assert_eq!(cam.center, Vec2::new(20.0, 3.0), "{dt}");
    }
}

/// Drives a walker with a follower until it is within `reach` of `to`; the ticks it took.
fn walk(
    world: &CollisionWorld,
    follower: &mut GridPathFollower,
    from: Vec2,
    to: Vec2,
    ticks: u32,
    mut each: impl FnMut(&mut GridPathFollower, &Walker),
) -> Option<u32> {
    let p = walker_params();
    let mut walker = Walker::new(from, Dir8::E);
    let mut last: Option<Moved> = None;
    follower.plan(world, from, to, p.radius, 4096);
    for tick in 0..ticks {
        if follower.tick() {
            follower.plan(world, walker.pos, to, p.radius, 4096);
        }
        each(follower, &walker);
        let wish = follower.steer(walker.pos, 0.2, last.as_ref());
        last = Some(walker.step(&p, wish, DT, world));
        if (walker.pos - to).length() < 0.25 {
            return Some(tick);
        }
    }
    None
}

#[test]
fn follower_walks_a_corridor_to_the_goal() {
    let w = world(&[
        "##########",
        "#........#",
        "#######..#",
        "#######..#",
        "#######..#",
        "##########",
    ]);
    let mut follower = GridPathFollower::new(30);
    let to = Vec2::new(7.8, 4.2);
    // A path to the goal's cell ends at `to` itself, not at the cell's centre.
    follower.plan(&w, Vec2::new(1.5, 1.5), to, 0.3, 4096);
    assert_eq!(follower.points().last(), Some(&to));
    let ticks = walk(&w, &mut follower, Vec2::new(1.5, 1.5), to, 600, |_, _| {});
    assert!(ticks.is_some());
}

#[test]
fn follower_replans_on_its_cadence() {
    let mut follower = GridPathFollower::new(5);
    let fired: Vec<bool> = (0..12).map(|_| follower.tick()).collect();
    // Nothing re-plans here, so after the fifth tick every tick asks again.
    assert_eq!(&fired[..5], &[false, false, false, false, true]);
    let w = open(10, 10);
    follower.plan(&w, Vec2::new(1.5, 1.5), Vec2::new(8.5, 1.5), 0.3, 100);
    let fired: Vec<bool> = (0..10).map(|_| follower.tick()).collect();
    assert_eq!(fired.iter().position(|&f| f), Some(4));
}

#[test]
fn follower_slides_off_a_blocked_corner() {
    let w = open(20, 20);
    let mut follower = GridPathFollower::new(100);
    follower.plan(&w, Vec2::new(2.5, 2.5), Vec2::new(12.5, 2.5), 0.3, 1000);
    let blocked = Moved {
        pos: Vec2::new(2.5, 2.5),
        blocked: true,
        normal: Some(Vec2::new(-1.0, 1.0) * std::f32::consts::FRAC_1_SQRT_2),
    };
    let wish = follower.steer(Vec2::new(2.5, 2.5), 0.2, Some(&blocked));
    // Into the contact is removed: what is left runs along it, down and to the right.
    assert!(
        near(wish.dot(blocked.normal.unwrap()), 0.0, 1e-6),
        "{wish:?}"
    );
    assert!(wish.x > 0.0 && wish.y > 0.0, "{wish:?}");
    // An oblique contact leaves most of the wish: not pinned, no early re-plan.
    assert!(!follower.tick());
}

#[test]
fn follower_smoothing_respects_solid_see_through_cells() {
    // A glass wall across the middle with a gap at the bottom: rays pass it, bodies do not.
    let w = world(&[
        "..........",
        ".....g....",
        ".....g....",
        ".....g....",
        "..........",
    ]);
    let mut follower = GridPathFollower::new(100);
    let (from, to) = (Vec2::new(4.5, 2.5), Vec2::new(6.5, 2.5));
    assert!(w.line_of_sight(from, to));
    assert!(matches!(
        follower.plan(&w, from, to, 0.3, 1000),
        GridPath::Found(_)
    ));
    let points = follower.points();
    assert!(points.len() > 2, "{points:?}");
    assert_eq!((points[0], *points.last().unwrap()), (from, to));
    for pair in points.windows(2) {
        for i in 0..=50 {
            let p = pair[0].lerp(pair[1], i as f32 / 50.0);
            assert!(!touches_solid(&w, p, 0.29), "{pair:?} at {p:?}");
        }
    }
}

#[test]
fn follower_smoothing_keeps_the_radius_off_corners() {
    let w = world(&["......", "......", "###...", "###...", "###..."]);
    let radius = 0.45;
    let mut follower = GridPathFollower::new(100);
    let (from, to) = (Vec2::new(0.5, 0.5), Vec2::new(4.5, 4.5));
    assert!(matches!(
        follower.plan(&w, from, to, radius, 1000),
        GridPath::Found(_)
    ));
    let points = follower.points().to_vec();
    for pair in points.windows(2) {
        for i in 0..=100 {
            let p = pair[0].lerp(pair[1], i as f32 / 100.0);
            assert!(!touches_solid(&w, p, radius - 0.01), "{pair:?} at {p:?}");
        }
    }
}

#[test]
fn follower_plans_from_and_to_cells_under_a_blocker() {
    let mut w = open(12, 6);
    let small = |center| Blocker {
        center,
        half_extents: Vec2::new(0.2, 0.2),
        angle: 0.0,
        blocks_rays: true,
    };
    w.add_blocker(small(Vec2::new(1.5, 2.5)));
    w.add_blocker(small(Vec2::new(8.5, 2.5)));
    assert_eq!(w.path_cost((1, 2)), None);
    assert_eq!(w.path_cost((8, 2)), None);
    let mut follower = GridPathFollower::new(100);
    let (from, to) = (Vec2::new(1.1, 2.1), Vec2::new(8.5, 2.95));
    assert!(matches!(
        follower.plan(&w, from, to, 0.3, 1000),
        GridPath::Found(_)
    ));
    let points = follower.points();
    assert_eq!(points[0], from);
    // The goal cell cannot be entered: the plan ends at its neighbour nearest `to`, below it.
    assert_eq!(*points.last().unwrap(), Vec2::new(8.5, 3.5));
}

#[test]
fn follower_keeps_its_path_when_unreachable_and_is_still_with_none() {
    let w = world(&["....#...", "....#...", "....#..."]);
    let mut follower = GridPathFollower::new(100);
    assert_eq!(follower.steer(Vec2::new(1.5, 1.5), 0.2, None), Vec2::ZERO);
    assert_eq!(
        follower.plan(&w, Vec2::new(1.5, 1.5), Vec2::new(6.5, 1.5), 0.3, 1000),
        GridPath::Unreachable
    );
    assert!(follower.points().is_empty());
    assert_eq!(follower.steer(Vec2::new(1.5, 1.5), 0.2, None), Vec2::ZERO);
    follower.plan(&w, Vec2::new(1.5, 1.5), Vec2::new(3.5, 2.5), 0.3, 1000);
    let kept = follower.points().to_vec();
    assert!(!kept.is_empty());
    follower.plan(&w, Vec2::new(1.5, 1.5), Vec2::new(6.5, 1.5), 0.3, 1000);
    assert_eq!(follower.points(), kept.as_slice());
    // Start and goal in one cell: the points are `[from, to]`.
    follower.plan(&w, Vec2::new(1.2, 1.2), Vec2::new(1.8, 1.7), 0.3, 1000);
    assert_eq!(
        follower.points(),
        &[Vec2::new(1.2, 1.2), Vec2::new(1.8, 1.7)]
    );
    assert!(follower.steer(Vec2::new(1.2, 1.2), 0.1, None) != Vec2::ZERO);
}

#[test]
fn follower_replans_toward_a_moving_target_without_stepping_back() {
    let w = world(&[
        "....................",
        "....................",
        "......########......",
        "....................",
        "....................",
    ]);
    let p = walker_params();
    let mut follower = GridPathFollower::new(10);
    let mut walker = Walker::new(Vec2::new(1.5, 3.5), Dir8::E);
    let mut target = Vec2::new(18.5, 0.5);
    follower.plan(&w, walker.pos, target, p.radius, 4096);
    let mut previous = follower.steer(walker.pos, 0.2, None);
    let mut last = None;
    let mut replans = 0;
    for tick in 0..300 {
        target = Vec2::new(18.5, (0.5 + tick as f32 * 0.012).min(4.1));
        let replanned = follower.tick();
        if replanned {
            follower.plan(&w, walker.pos, target, p.radius, 4096);
            replans += 1;
        }
        let wish = follower.steer(walker.pos, 0.2, last.as_ref());
        let arriving = (walker.pos - target).length() < 1.5;
        if replanned && !arriving && previous != Vec2::ZERO && wish != Vec2::ZERO {
            assert!(
                wish.dot(previous) >= 0.0,
                "tick {tick}: {previous:?} -> {wish:?}"
            );
        }
        previous = wish;
        last = Some(walker.step(&p, wish, DT, &w));
    }
    assert!(replans >= 20);
    assert!(walker.pos.x > 15.0, "{:?}", walker.pos);
}

#[test]
fn follower_does_not_orbit_an_overshot_point() {
    let w = open(20, 5);
    let mut follower = GridPathFollower::new(100);
    follower.plan(&w, Vec2::new(1.5, 2.5), Vec2::new(10.5, 2.5), 0.3, 1000);
    // Past the end and outside `reach`: passed, so no wish back toward it.
    assert_eq!(follower.steer(Vec2::new(11.5, 2.6), 0.1, None), Vec2::ZERO);
}

#[test]
fn follower_replans_early_when_pinned() {
    let mut w = open(20, 20);
    let (from, to) = (Vec2::new(3.5, 10.5), Vec2::new(17.5, 10.5));
    let mut follower = GridPathFollower::new(1000);
    follower.plan(&w, from, to, 0.3, 4096);
    // A wall across the straight path, added after the plan.
    w.add_blocker(Blocker {
        center: Vec2::new(10.5, 10.5),
        half_extents: Vec2::new(0.6, 3.0),
        angle: 0.0,
        blocks_rays: true,
    });
    let p = walker_params();
    let mut walker = Walker::new(from, Dir8::E);
    let mut last: Option<Moved> = None;
    let mut early = 0;
    let mut arrived = false;
    for _ in 0..900 {
        if follower.tick() {
            early += 1;
            follower.plan(&w, walker.pos, to, p.radius, 4096);
        }
        let wish = follower.steer(walker.pos, 0.2, last.as_ref());
        last = Some(walker.step(&p, wish, DT, &w));
        if (walker.pos - to).length() < 0.25 {
            arrived = true;
            break;
        }
    }
    assert!(arrived, "{:?}", walker.pos);
    // One early re-plan was enough, and no more than one came within the cadence.
    assert_eq!(early, 1);
    // Held pinned head-on: the cadence plus at most one early re-plan per cadence.
    let open_world = open(20, 20);
    let mut stuck = GridPathFollower::new(10);
    stuck.plan(&open_world, from, to, 0.3, 4096);
    let head_on = Moved {
        pos: from,
        blocked: true,
        normal: Some(Vec2::new(-1.0, 0.0)),
    };
    let mut plans = 0;
    for _ in 0..33 {
        stuck.steer(from, 0.2, Some(&head_on));
        if stuck.tick() {
            plans += 1;
            stuck.plan(&open_world, from, to, 0.3, 4096);
        }
    }
    assert_eq!(plans, 6); // early at 1, cadence at 11, early at 12, 22, 23, 33
}

/// A walker, a car and a follower driven by fixed inputs; the bits of their final states.
fn run_bits() -> Vec<u32> {
    let w = world(&[
        "....................",
        "....s.....#.........",
        "....s.....#.........",
        "....s.....#.........",
        "....................",
    ]);
    let mut walker = Walker::new(Vec2::new(1.5, 2.5), Dir8::E);
    let mut car = ArcadeCar::new(Vec2::new(2.0, 4.0), 0.3);
    let mut follower = GridPathFollower::new(17);
    let to = Vec2::new(18.5, 2.5);
    follower.plan(&w, walker.pos, to, 0.3, 4096);
    let mut last = None;
    for tick in 0..240u32 {
        if follower.tick() {
            follower.plan(&w, walker.pos, to, 0.3, 4096);
        }
        let wish = follower.steer(walker.pos, 0.2, last.as_ref());
        last = Some(walker.step(&walker_params(), wish, DT, &w));
        let steer = if tick % 60 < 30 { 0.7 } else { -0.4 };
        car.step(
            &car_params(),
            CarInput {
                throttle: 0.6,
                steer,
                handbrake: tick % 90 > 70,
            },
            DT,
            &w,
        );
    }
    [
        walker.pos.x,
        walker.pos.y,
        walker.vel.x,
        walker.vel.y,
        car.pos.x,
        car.pos.y,
        car.vel.x,
        car.vel.y,
        car.heading,
    ]
    .iter()
    .map(|v| v.to_bits())
    .collect()
}

#[test]
fn ticks_repeat_exactly() {
    // Strict mode stays on for the rest of this test binary; the other tests use tolerances.
    euc_math::det::set_strict(true);
    let first = run_bits();
    assert_eq!(first, run_bits());
    // Recorded under strict mode: platform trig or a changed rule moves these bits.
    let recorded: [u32; 9] = RECORDED;
    assert_eq!(first, recorded, "{first:?}");
}

const RECORDED: [u32; 9] = [
    1098683220, 1078992263, 1081521578, 3213405713, 1092029528, 1082969083, 1059742784, 0,
    1064289991,
];

/// A world that is not a `CollisionWorld`: open ground at half speed for x < 10, and a wall
/// at x = 10 that stops a circle at its edge.
struct HalfPlane;

impl TopDownWorld for HalfPlane {
    fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved {
        let to = pos + delta;
        let limit = 10.0 - radius;
        if to.x > limit {
            Moved {
                pos: Vec2::new(limit, to.y),
                blocked: true,
                normal: Some(Vec2::new(-1.0, 0.0)),
            }
        } else {
            Moved {
                pos: to,
                blocked: false,
                normal: None,
            }
        }
    }

    fn ground_speed(&self, _pos: Vec2) -> f32 {
        0.5
    }
}

impl TopDownGrid for HalfPlane {
    fn cell_at(&self, pos: Vec2) -> (i32, i32) {
        (pos.x.floor() as i32, pos.y.floor() as i32)
    }

    fn cell_center(&self, cell: (i32, i32)) -> Vec2 {
        Vec2::new(cell.0 as f32 + 0.5, cell.1 as f32 + 0.5)
    }

    fn path_cost(&self, cell: (i32, i32)) -> Option<f32> {
        (cell.0 < 10).then_some(1.0)
    }

    fn min_path_cost(&self) -> f32 {
        1.0
    }
}

#[test]
fn movers_take_any_top_down_world() {
    let params = walker_params();
    let mut walker = Walker::new(Vec2::new(5.0, 5.0), Dir8::E);
    let mut blocked = false;
    for _ in 0..600 {
        blocked |= walker
            .step(&params, Vec2::new(1.0, 0.0), DT, &HalfPlane)
            .blocked;
    }
    assert!(blocked, "the wall stops the walker");
    assert!(
        (walker.pos.x - (10.0 - params.radius)).abs() < 1e-4,
        "{}",
        walker.pos.x
    );
    // Half-speed ground caps the walker at half its top speed before the wall.
    let mut free = Walker::new(Vec2::new(0.0, 5.0), Dir8::E);
    for _ in 0..120 {
        free.step(&params, Vec2::new(1.0, 0.0), DT, &HalfPlane);
    }
    assert!(
        free.vel.length() <= params.max_speed * 0.5 + 1e-4,
        "{}",
        free.vel.length()
    );

    let mut car = ArcadeCar::new(Vec2::new(5.0, 5.0), 0.0);
    let input = CarInput {
        throttle: 1.0,
        steer: 0.0,
        handbrake: false,
    };
    for _ in 0..600 {
        car.step(&car_params(), input, DT, &HalfPlane);
    }
    assert!(
        car.pos.x <= 10.0 - car_params().radius + 1e-4,
        "{}",
        car.pos.x
    );

    let mut follower = GridPathFollower::new(30);
    let dyn_world: &dyn TopDownGrid = &HalfPlane;
    let path = follower.plan(
        dyn_world,
        Vec2::new(1.5, 1.5),
        Vec2::new(8.5, 6.5),
        0.3,
        1000,
    );
    assert!(matches!(path, GridPath::Found(_)), "{path:?}");
}

#[test]
fn follower_plans_to_the_edge_of_a_wide_blocked_goal() {
    // A 3x3 crate with the goal at its centre, (5.5, 3.5).
    let w = world(&[
        "...........",
        "...........",
        "....###....",
        "....###....",
        "....###....",
        "...........",
        "...........",
    ]);
    let to = Vec2::new(5.5, 3.5);
    let mut follower = GridPathFollower::new(100);
    // `plan` looks one ring out, which is all crate.
    assert_eq!(
        follower.plan(&w, Vec2::new(0.5, 3.5), to, 0.3, 1000),
        GridPath::Unreachable
    );
    // Two rings reach the crate's edge. The four sides tie on distance to `to`, so the one
    // nearest the walker wins: the left from the left, the right from the right.
    for (from, edge) in [
        (Vec2::new(0.5, 3.5), Vec2::new(3.5, 3.5)),
        (Vec2::new(10.5, 3.5), Vec2::new(7.5, 3.5)),
        (Vec2::new(5.5, 0.5), Vec2::new(5.5, 1.5)),
        (Vec2::new(5.5, 6.5), Vec2::new(5.5, 5.5)),
    ] {
        assert!(matches!(
            follower.plan_near(&w, from, to, 0.3, 1000, 2),
            GridPath::Found(_)
        ));
        assert_eq!(*follower.points().last().unwrap(), edge, "from {from:?}");
    }
    // A goal off-centre goes to the side it is nearest, wherever the walker is.
    follower.plan_near(&w, Vec2::new(0.5, 3.5), Vec2::new(6.3, 3.6), 0.3, 1000, 4);
    assert_eq!(*follower.points().last().unwrap(), Vec2::new(7.5, 3.5));
}

#[test]
fn follower_looks_past_the_first_ring_with_a_candidate() {
    // A 7x7 block round the goal (6.5, 6.5) with its top-left cell (3, 3) open. That ring-3
    // corner is 4.24 cells from the goal; the open cells straight out at ring 4 are 4.0, so
    // the search must go one ring further than the first ring with a candidate.
    let mut rows = vec![".............".to_string(); 13];
    for row in rows.iter_mut().take(10).skip(3) {
        row.replace_range(3..10, "#######");
    }
    rows[3].replace_range(3..4, ".");
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let w = world(&rows);
    let (from, to) = (Vec2::new(0.5, 6.5), Vec2::new(6.5, 6.5));
    let mut follower = GridPathFollower::new(100);
    assert!(matches!(
        follower.plan_near(&w, from, to, 0.3, 1000, 6),
        GridPath::Found(_)
    ));
    // Four ring-4 cells tie at 4.0; the walker is to the left.
    assert_eq!(*follower.points().last().unwrap(), Vec2::new(2.5, 6.5));
    // Held to three rings, the corner is all there is.
    follower.plan_near(&w, from, to, 0.3, 1000, 3);
    assert_eq!(*follower.points().last().unwrap(), Vec2::new(3.5, 3.5));
}

#[test]
fn follower_is_unreachable_with_nothing_enterable_in_reach() {
    let w = world(&[
        ".......", ".#####.", ".#####.", ".#####.", ".#####.", ".#####.", ".......",
    ]);
    let mut follower = GridPathFollower::new(100);
    let (from, to) = (Vec2::new(0.5, 0.5), Vec2::new(3.5, 3.5));
    for ring in [0, 1, 2] {
        assert_eq!(
            follower.plan_near(&w, from, to, 0.3, 1000, ring),
            GridPath::Unreachable,
            "ring {ring}"
        );
    }
    assert!(matches!(
        follower.plan_near(&w, from, to, 0.3, 1000, 3),
        GridPath::Found(_)
    ));
}

// GAME-36: a scaled walk. The stamina meter's tests are in `euc_gameplay_stamina`.

#[test]
fn walker_step_scaled_by_one_is_step_and_a_sprint_is_faster() {
    let w = open(80, 5);
    let p = walker_params();
    let mut plain = Walker::new(Vec2::new(2.0, 2.5), Dir8::E);
    let mut scaled = plain;
    let mut sprint = plain;
    for _ in 0..120 {
        let a = plain.step(&p, Vec2::new(1.0, 0.0), DT, &w);
        let b = scaled.step_scaled(&p, Vec2::new(1.0, 0.0), 1.0, DT, &w);
        assert_eq!(a, b);
        assert_eq!(plain, scaled);
        sprint.step_scaled(&p, Vec2::new(1.0, 0.0), 1.5, DT, &w);
    }
    assert!(near(plain.vel.x, 4.0, 1e-5));
    assert!(near(sprint.vel.x, 6.0, 1e-5), "{:?}", sprint.vel);
    // A bad scale stops the walk instead of running away.
    let mut stuck = Walker::new(Vec2::new(2.0, 2.5), Dir8::E);
    for scale in [f32::NAN, -2.0, f32::NEG_INFINITY] {
        stuck.step_scaled(&p, Vec2::new(1.0, 0.0), scale, DT, &w);
        assert_eq!(stuck.vel, Vec2::ZERO);
    }
}

// GAME-37: perception.

fn perception_params() -> PerceptionParams {
    PerceptionParams {
        sight_range: 10.0,
        sight_half_angle: FRAC_PI_4,
        near_range: 1.0,
        reaction_s: 0.25,
        memory_s: 1.0,
    }
}

const SENSE_DT: f32 = 1.0 / 64.0;

#[test]
fn sight_needs_range_cone_and_line_of_sight() {
    let w = world(&[
        "..........",
        "..........",
        "....#.....",
        "..........",
        "..........",
    ]);
    let p = perception_params();
    let eye = Vec2::new(1.5, 2.5);
    let east = Vec2::new(1.0, 0.0);
    // Ahead and clear; ahead behind the wall; to the side outside the cone; behind but near.
    assert!(Perception::can_see(&p, &w, eye, east, Vec2::new(3.5, 3.5)));
    assert!(!Perception::can_see(&p, &w, eye, east, Vec2::new(7.5, 2.5)));
    assert!(!Perception::can_see(&p, &w, eye, east, Vec2::new(1.5, 4.5)));
    assert!(Perception::can_see(&p, &w, eye, east, Vec2::new(0.8, 2.5)));
    // Out of range in a long open world.
    let long = open(30, 3);
    assert!(Perception::can_see(
        &p,
        &long,
        Vec2::new(1.5, 1.5),
        east,
        Vec2::new(11.0, 1.5)
    ));
    assert!(!Perception::can_see(
        &p,
        &long,
        Vec2::new(1.5, 1.5),
        east,
        Vec2::new(12.0, 1.5)
    ));
    // A zero facing sees only the near ring; π sees all round.
    assert!(!Perception::can_see(
        &p,
        &w,
        eye,
        Vec2::ZERO,
        Vec2::new(3.5, 2.5)
    ));
    let all_round = PerceptionParams {
        sight_half_angle: PI,
        ..p
    };
    assert!(Perception::can_see(
        &all_round,
        &w,
        eye,
        east,
        Vec2::new(1.5, 4.5)
    ));
}

#[test]
fn awareness_waits_for_the_reaction_then_fades_from_memory() {
    let w = open(20, 5);
    let p = perception_params();
    let eye = Vec2::new(1.5, 2.5);
    let east = Vec2::new(1.0, 0.0);
    let target = Vec2::new(6.5, 2.5);
    let mut seen = Perception::new();
    // 0.25 s at 1/64 s ticks: Noticing for 15 ticks, Aware on the 16th.
    for _ in 0..15 {
        assert_eq!(
            seen.step(&p, &w, eye, east, target, &[], SENSE_DT),
            Awareness::Noticing
        );
    }
    assert_eq!(
        seen.step(&p, &w, eye, east, target, &[], SENSE_DT),
        Awareness::Aware
    );
    assert!(seen.sees());
    assert_eq!(seen.confidence(&p), 1.0);
    // The target ducks behind the NPC: still Aware, the last-known point kept, confidence
    // fading, then forgotten after a second.
    let behind = Vec2::new(-5.0, 2.5);
    for _ in 0..32 {
        assert_eq!(
            seen.step(&p, &w, eye, east, behind, &[], SENSE_DT),
            Awareness::Aware
        );
    }
    assert_eq!(seen.last_known(), Some(target));
    assert!((seen.confidence(&p) - 0.5).abs() < 1e-6);
    for _ in 0..31 {
        seen.step(&p, &w, eye, east, behind, &[], SENSE_DT);
    }
    assert_eq!(seen.awareness(), Awareness::Aware);
    assert_eq!(
        seen.step(&p, &w, eye, east, behind, &[], SENSE_DT),
        Awareness::Unaware
    );
    assert_eq!(seen.last_known(), None);
    assert_eq!(seen.confidence(&p), 0.0);
    // A glimpse shorter than the reaction restarts it.
    let mut glimpse = Perception::new();
    for _ in 0..10 {
        glimpse.step(&p, &w, eye, east, target, &[], SENSE_DT);
    }
    glimpse.step(&p, &w, eye, east, behind, &[], SENSE_DT);
    for _ in 0..15 {
        assert_eq!(
            glimpse.step(&p, &w, eye, east, target, &[], SENSE_DT),
            Awareness::Noticing
        );
    }
}

#[test]
fn sounds_are_heard_within_their_radius_through_walls() {
    let w = world(&["...#....", "...#....", "...#...."]);
    let p = perception_params();
    let eye = Vec2::new(1.5, 1.5);
    let west = Vec2::new(-1.0, 0.0);
    let hidden = Vec2::new(6.5, 1.5);
    let shot = SoundEvent {
        pos: Vec2::new(6.0, 1.5),
        radius: 5.0,
    };
    let far = SoundEvent {
        pos: Vec2::new(6.8, 0.5),
        radius: 5.0,
    };
    let mut npc = Perception::new();
    assert_eq!(
        npc.step(&p, &w, eye, west, hidden, &[far, shot], SENSE_DT),
        Awareness::Noticing
    );
    assert_eq!(npc.last_known(), Some(shot.pos));
    // Out of earshot is nothing; a direct alert is Aware at once.
    let mut deaf = Perception::new();
    let faint = SoundEvent {
        radius: 2.0,
        ..shot
    };
    assert_eq!(
        deaf.step(&p, &w, eye, west, hidden, &[faint], SENSE_DT),
        Awareness::Unaware
    );
    deaf.alert(hidden);
    assert_eq!(deaf.awareness(), Awareness::Aware);
    // Who heard it, in slice order.
    let mut out = Vec::new();
    heard_by(&shot, &[eye, hidden, Vec2::new(20.0, 0.0)], &mut out);
    assert_eq!(out, vec![0, 1]);
    // A bad step changes nothing.
    let before = npc;
    npc.step(&p, &w, eye, west, hidden, &[], f32::NAN);
    assert_eq!(npc, before);
}

#[test]
fn a_walk_arrives() {
    let w = open(12, 6);
    let p = walker_params();
    let (from, to) = (Vec2::new(1.5, 1.5), Vec2::new(9.5, 3.5));
    let mut follower = GridPathFollower::new(30);
    assert_eq!(follower.status(), FollowStatus::Idle);
    follower.plan(&w, from, to, p.radius, 4096);
    assert_eq!(follower.status(), FollowStatus::Walking);
    let mut walker = Walker::new(from, Dir8::E);
    let mut last: Option<Moved> = None;
    for _ in 0..600 {
        if follower.tick() {
            follower.plan(&w, walker.pos, to, p.radius, 4096);
        }
        let wish = follower.steer(walker.pos, 0.2, last.as_ref());
        if follower.status() == FollowStatus::Arrived {
            break;
        }
        last = Some(walker.step(&p, wish, DT, &w));
    }
    assert_eq!(follower.status(), FollowStatus::Arrived);
    assert!((walker.pos - to).length() < 0.3, "{:?}", walker.pos);
}

#[test]
fn a_walled_in_goal_is_stuck_and_a_pinned_body_gives_up() {
    // Unreachable: stuck at once.
    let w = world(&["....#...", "....#...", "....#..."]);
    let mut follower = GridPathFollower::new(100).with_give_up(3);
    follower.plan(&w, Vec2::new(1.5, 1.5), Vec2::new(6.5, 1.5), 0.3, 1000);
    assert_eq!(follower.status(), FollowStatus::Stuck);
    // Pinned head-on: walking until the third pinned steer in a row.
    let open_w = open(20, 20);
    let to = Vec2::new(12.5, 2.5);
    follower.plan(&open_w, Vec2::new(2.5, 2.5), to, 0.3, 1000);
    assert_eq!(follower.status(), FollowStatus::Walking);
    let wall = Moved {
        pos: Vec2::new(2.5, 2.5),
        blocked: true,
        normal: Some(Vec2::new(-1.0, 0.0)),
    };
    for n in 1..=3 {
        follower.steer(Vec2::new(2.5, 2.5), 0.2, Some(&wall));
        let want = if n < 3 {
            FollowStatus::Walking
        } else {
            FollowStatus::Stuck
        };
        assert_eq!(follower.status(), want, "{n}");
    }
    // A re-plan toward the same goal keeps the count; a free step resets it.
    follower.plan(&open_w, Vec2::new(2.5, 2.5), to, 0.3, 1000);
    assert_eq!(follower.status(), FollowStatus::Stuck);
    follower.steer(Vec2::new(2.5, 2.5), 0.2, None);
    assert_eq!(follower.status(), FollowStatus::Walking);
}

#[test]
fn a_new_plan_resets_the_status() {
    let w = open(20, 20);
    let mut follower = GridPathFollower::new(100).with_give_up(1);
    follower.plan(&w, Vec2::new(2.5, 2.5), Vec2::new(12.5, 2.5), 0.3, 1000);
    let wall = Moved {
        pos: Vec2::new(2.5, 2.5),
        blocked: true,
        normal: Some(Vec2::new(-1.0, 0.0)),
    };
    follower.steer(Vec2::new(2.5, 2.5), 0.2, Some(&wall));
    assert_eq!(follower.status(), FollowStatus::Stuck);
    follower.plan(&w, Vec2::new(2.5, 2.5), Vec2::new(2.5, 12.5), 0.3, 1000);
    assert_eq!(follower.status(), FollowStatus::Walking);
    // Without a give-up count a pinned body never gives up.
    let mut patient = GridPathFollower::new(100);
    patient.plan(&w, Vec2::new(2.5, 2.5), Vec2::new(12.5, 2.5), 0.3, 1000);
    for _ in 0..50 {
        patient.steer(Vec2::new(2.5, 2.5), 0.2, Some(&wall));
    }
    assert_eq!(patient.status(), FollowStatus::Walking);
}

// GAME-58: places and moving between them.

fn three_places() -> (Places<&'static str>, PlaceId, PlaceId) {
    let mut places = Places::new("outside");
    let hall = places.add("hall");
    let cellar = places.add("cellar");
    (places, hall, cellar)
}

#[test]
fn a_transition_switches_at_its_midpoint() {
    let (mut places, hall, _) = three_places();
    assert_eq!(places.active(), PlaceId(0));
    assert_eq!(places.get(hall), Some(&"hall"));
    assert!(places.go(hall, 1.0));
    assert!(places.is_moving());
    // A second go while one runs is ignored.
    assert!(!places.go(PlaceId(2), 1.0));
    let mut changes = Vec::new();
    for tick in 1..=60 {
        if let Some(change) = places.tick(DT) {
            changes.push((tick, change));
        }
        if tick < 30 {
            assert_eq!(places.active(), PlaceId(0), "tick {tick}");
        }
    }
    assert_eq!(
        changes,
        vec![(
            30,
            PlaceChange {
                from: PlaceId(0),
                to: hall,
                arrive: None,
                facing: None,
                tag: 0,
            }
        )]
    );
    assert_eq!(places.active(), hall);
    assert_eq!(*places.current(), "hall");
    assert!(!places.is_moving());
    assert_eq!(places.tick(DT), None);
    // Unknown places are refused; a zero-length move switches at the next tick, however short.
    assert!(!places.go(PlaceId(9), 1.0));
    assert!(places.go(PlaceId(0), 0.0));
    assert_eq!(places.tick(0.0).map(|c| c.to), Some(PlaceId(0)));
    assert!(!places.is_moving());
    // One tick longer than the whole move switches and ends it.
    assert!(places.go(hall, 0.5));
    assert_eq!(places.tick(2.0).map(|c| c.to), Some(hall));
    assert!(!places.is_moving());
}

#[test]
fn fade_rises_and_falls() {
    let (mut places, hall, _) = three_places();
    assert_eq!(places.fade(), 0.0);
    places.go(hall, 1.0);
    assert_eq!(places.fade(), 0.0);
    let mut fades = Vec::new();
    for _ in 0..60 {
        places.tick(DT);
        fades.push(places.fade());
    }
    let peak = fades
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert!((28..=30).contains(&peak.0), "{peak:?}");
    assert!(*peak.1 > 0.99);
    assert!(fades[..29].windows(2).all(|w| w[1] >= w[0]));
    assert!(fades[30..59].windows(2).all(|w| w[1] <= w[0]));
    assert!((fades[14] - 0.5).abs() < 0.01, "{}", fades[14]);
    // The last tick ends the move: nothing covers the screen.
    assert_eq!(places.fade(), 0.0);
    // Bad steps advance nothing.
    places.go(PlaceId(0), 1.0);
    places.tick(f32::NAN);
    places.tick(-1.0);
    assert_eq!(places.fade(), 0.0);
}

#[test]
fn going_to_the_active_place_does_nothing() {
    let (mut places, _, _) = three_places();
    assert!(!places.go(PlaceId(0), 1.0));
    assert!(!places.is_moving());
    assert_eq!(places.tick(1.0), None);
    assert_eq!(places.fade(), 0.0);
    assert_eq!(places.active(), PlaceId(0));
}

#[test]
fn exit_zones_send_to_their_place() {
    let (mut places, hall, cellar) = three_places();
    let zones = [
        ExitZone::new(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 1.0),
            hall,
            Vec2::new(5.0, 6.0),
        ),
        ExitZone {
            min: Vec2::new(4.0, 0.0),
            max: Vec2::new(5.0, 2.0),
            to: cellar,
            arrive: Vec2::new(1.0, 1.0),
            facing: Some(FRAC_PI_2),
            tag: 7,
        },
    ];
    assert_eq!(ExitZone::find(&zones, Vec2::new(2.0, 0.5)), None);
    assert_eq!(ExitZone::find(&zones, Vec2::new(f32::NAN, 0.5)), None);
    // Edges count.
    let exit = *ExitZone::find(&zones, Vec2::new(5.0, 2.0)).unwrap();
    assert_eq!(exit.to, cellar);
    assert!(places.take_exit(&exit, 0.5));
    // Standing in the zone the next tick starts nothing new.
    assert!(!places.take_exit(&exit, 0.5));
    let mut change = None;
    for _ in 0..30 {
        change = change.or(places.tick(DT));
    }
    assert_eq!(
        change,
        Some(PlaceChange {
            from: PlaceId(0),
            to: cellar,
            arrive: Some(Vec2::new(1.0, 1.0)),
            facing: Some(FRAC_PI_2),
            tag: 7,
        })
    );
    assert_eq!(places.active(), cellar);
    *places.get_mut(cellar).unwrap() = "dark cellar";
    assert_eq!(
        places.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
        vec!["outside", "hall", "dark cellar"]
    );
    assert_eq!(places.len(), 3);
}

/// Runs `ticks` fixed ticks and gathers the changes and the fades.
fn run(places: &mut Places<&'static str>, ticks: usize) -> (Vec<(usize, PlaceChange)>, Vec<f32>) {
    let mut changes = Vec::new();
    let mut fades = Vec::new();
    for tick in 1..=ticks {
        if let Some(change) = places.tick(DT) {
            changes.push((tick, change));
        }
        fades.push(places.fade());
    }
    (changes, fades)
}

#[test]
fn set_active_moves_at_once_and_drops_a_transition() {
    let (mut places, hall, cellar) = three_places();
    assert!(places.set_active(cellar));
    assert_eq!(places.active(), cellar);
    assert!(!places.is_moving());
    assert_eq!(places.tick(DT), None);
    // The active place again is fine; an unknown one changes nothing.
    assert!(places.set_active(cellar));
    assert!(!places.set_active(PlaceId(9)));
    assert_eq!(places.active(), cellar);
    // A move under way is dropped: no switch, no fade.
    assert!(places.go(hall, 1.0));
    run(&mut places, 10);
    assert!(places.fade() > 0.0);
    assert!(places.set_active(PlaceId(0)));
    assert!(!places.is_moving());
    assert_eq!(places.fade(), 0.0);
    let (changes, _) = run(&mut places, 60);
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(places.active(), PlaceId(0));
    // An unknown id leaves a move running.
    assert!(places.go(hall, 1.0));
    assert!(!places.set_active(PlaceId(9)));
    assert!(places.is_moving());
}

#[test]
fn a_hop_stays_in_the_place_and_reports_at_its_midpoint() {
    let (mut places, hall, _) = three_places();
    assert!(places.hop(1.0, Vec2::new(3.0, 4.0)));
    assert!(!places.hop(1.0, Vec2::ZERO), "one transition at a time");
    let (changes, fades) = run(&mut places, 60);
    let change = PlaceChange {
        from: PlaceId(0),
        to: PlaceId(0),
        arrive: Some(Vec2::new(3.0, 4.0)),
        facing: None,
        tag: 0,
    };
    assert_eq!(changes, vec![(30, change)]);
    assert!(change.is_hop());
    assert!(fades[29] > 0.99);
    assert!(!places.is_moving());
    // go_to carries a facing and a tag, to another place or to this one.
    let arrival = Arrival::at(Vec2::new(1.0, 2.0)).facing(PI).tag(3);
    assert!(places.go_to(hall, 0.5, arrival));
    let (changes, _) = run(&mut places, 30);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].1.to, hall);
    assert_eq!(changes[0].1.facing, Some(PI));
    assert_eq!(changes[0].1.tag, 3);
    assert!(!changes[0].1.is_hop());
    assert!(!places.go_to(PlaceId(9), 0.5, arrival));
    // A same-place exit is taken through go_to; take_exit still refuses it.
    let exit = ExitZone::new(Vec2::ZERO, Vec2::ONE, hall, Vec2::new(8.0, 8.0))
        .with_facing(FRAC_PI_4)
        .with_tag(11);
    assert!(!places.take_exit(&exit, 0.5));
    assert!(places.go_to(exit.to, 0.5, (&exit).into()));
    let (changes, _) = run(&mut places, 30);
    assert_eq!(
        changes[0].1,
        PlaceChange {
            from: hall,
            to: hall,
            arrive: Some(Vec2::new(8.0, 8.0)),
            facing: Some(FRAC_PI_4),
            tag: 11,
        }
    );
}

#[test]
fn fade_in_falls_from_one_with_no_change() {
    let (mut places, hall, _) = three_places();
    assert!(places.fade_in(0.5));
    assert_eq!(places.fade(), 1.0);
    assert!(places.is_moving());
    // Nothing else starts while it runs.
    assert!(!places.go(hall, 1.0));
    assert!(!places.fade_in(0.5));
    let (changes, fades) = run(&mut places, 30);
    assert!(changes.is_empty());
    assert!(fades[..29].windows(2).all(|w| w[1] <= w[0]), "{fades:?}");
    assert!((fades[14] - 0.5).abs() < 0.01, "{}", fades[14]);
    assert_eq!(places.fade(), 0.0);
    assert!(!places.is_moving());
    assert_eq!(places.active(), PlaceId(0));
    // A fade-in is past its midpoint: it cannot be cancelled.
    assert!(places.fade_in(0.5));
    assert!(!places.cancel());
    // A zero-length fade-in ends at the next tick.
    places.set_active(PlaceId(0));
    assert!(places.fade_in(0.0));
    assert_eq!(places.tick(DT), None);
    assert!(!places.is_moving());
}

#[test]
fn cancel_before_the_midpoint_fades_back_with_no_change() {
    let (mut places, hall, _) = three_places();
    assert!(!places.cancel(), "nothing to cancel");
    assert!(places.go(hall, 1.0));
    let (_, rise) = run(&mut places, 12);
    let top = places.fade();
    assert!(places.cancel());
    assert!(!places.cancel(), "already cancelled");
    assert!(places.is_moving());
    assert!((places.fade() - top).abs() < 1e-5);
    let (changes, fall) = run(&mut places, 30);
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(places.active(), PlaceId(0));
    assert!(!places.is_moving());
    assert_eq!(places.fade(), 0.0);
    // The fade retraces its rise.
    assert!((fall[0] - rise[10]).abs() < 1e-4, "{fall:?} {rise:?}");
    assert!(fall.windows(2).all(|w| w[1] <= w[0]));

    // From the midpoint it is too late: the move runs on.
    assert!(places.go(hall, 1.0));
    let (changes, _) = run(&mut places, 30);
    assert_eq!(changes.len(), 1);
    assert!(!places.cancel());
    assert!(places.is_moving());
    let (changes, _) = run(&mut places, 30);
    assert!(changes.is_empty());
    assert_eq!(places.active(), hall);
    assert!(!places.is_moving());
}
