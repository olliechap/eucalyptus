//! Cases that PHYS-10a's review broke: bodies held to a plane, hard presses, high spin and towers a little askew.

use super::*;

fn floor(w: &mut World) {
    w.ground(vec3(0.0, -0.5, 0.0), vec3(50.0, 0.5, 50.0), Quat::IDENTITY);
}

/// Bodies that may not move along one axis, nor turn out of the plane, rub as others do.
#[test]
fn a_body_held_to_a_plane_has_friction() {
    for (free, turns, speed) in [
        (vec3(1.0, 1.0, 0.0), Vec3::Z, vec3(3.0, 0.0, 0.0)),
        (vec3(1.0, 1.0, 0.0), Vec3::ZERO, vec3(3.0, 0.0, 0.0)),
        (vec3(0.0, 1.0, 1.0), Vec3::X, vec3(0.0, 0.0, 3.0)),
    ] {
        let mut w = World::new();
        floor(&mut w);
        let c = w.cube(vec3(0.0, 0.25, 0.0), vec3(0.5, 0.25, 0.5));
        w.bodies[c].inverse_mass = each(w.bodies[c].inverse_mass, free);
        w.bodies[c].turns = turns;
        w.bodies[c].linear = speed;
        w.settle(180);
        let b = &w.bodies[c];
        let (went, theory) = (b.centre.x.hypot(b.centre.z), 9.0 / (2.0 * 0.5 * 9.81));
        println!("held {free:?} {turns:?}: slid {went}, {theory} by theory");
        assert!((went - theory).abs() < theory * 0.05 && b.linear.length() < 0.01);
    }
}

/// A force that lasts is no knock, however hard.
#[test]
fn a_stack_stands_under_a_hard_press() {
    for (substeps, times) in [(4, 30.0), (4, 100.0), (2, 13.0)] {
        let mut w = World::new();
        w.settings.substeps = substeps;
        floor(&mut w);
        for i in 0..3 {
            w.cube(vec3(0.0, 0.5 + i as f32, 0.0), vec3(0.5, 0.5, 0.5));
        }
        w.bodies[3].force = vec3(0.0, -9.81 * times / w.bodies[3].inverse_mass.x, 0.0);
        w.settle(600);
        let top = w.bodies[3].centre;
        println!("pressed by {times} times its weight, {substeps} substeps: {top:?}");
        assert!(top.x.hypot(top.z) < 0.01 && top.y > 2.45);
    }
}

/// Sticks and slats thrown spinning on the floor: no tick gives them energy.
#[test]
fn spinning_bodies_gain_nothing_when_they_hit() {
    let mut rng = Rng::stream(11, StreamId(0));
    for friction in [0.0, 0.5, 2.0] {
        for spin in [20.0, 50.0, 100.0] {
            let (mut gained, mut most) = (0, 0.0f64);
            for _ in 0..100 {
                let mut w = World::new();
                floor(&mut w);
                w.friction = friction;
                let mut b = |a: f32, c: f32| between(&mut rng, a, c);
                let half = vec3(b(0.02, 0.1), b(0.02, 0.3), b(0.3, 1.0));
                let c = w.cube(vec3(0.0, 1.5, 0.0), half);
                w.bodies[c].linear = vec3(b(-5.0, 5.0), -2.0, 0.0);
                let angle = b(0.0, 3.0);
                w.bodies[c].rotation = Quat::from_axis_angle(direction(&mut rng), angle);
                w.bodies[c].angular = direction(&mut rng) * spin;
                let first = w.energy();
                let (mut last, mut tick) = (first, 0.0f64);
                for _ in 0..240 {
                    w.step();
                    let now = w.energy();
                    tick = tick.max((now - last) / first);
                    last = now;
                }
                gained += usize::from(tick > 0.01);
                most = most.max(tick);
            }
            println!("friction {friction}, {spin} rad/s: {gained} of 100 gained over 1% in a tick, at most {most:.3}");
            assert_eq!(gained, 0);
        }
    }
}

/// A free body keeps its energy at any spin.
#[test]
fn fast_spin_does_not_blow_up() {
    let mut rng = Rng::stream(5, StreamId(0));
    for half in [vec3(0.2, 0.5, 1.0), vec3(0.01, 0.1, 1.0)] {
        for spin in [300.0, 500.0, 1_000.0, 10_000.0] {
            let (mut gained, mut most) = (0, 1.0f64);
            for _ in 0..50 {
                let mut w = World::new();
                w.settings.gravity = Vec3::ZERO;
                let c = w.cube(Vec3::ZERO, half);
                w.bodies[c].angular = direction(&mut rng) * spin;
                let first = w.energy();
                for _ in 0..120 {
                    w.step();
                }
                let end = w.energy() / first;
                gained += usize::from(end.is_nan() || end >= 1.05);
                most = most.max(end);
            }
            println!("{half:?} at {spin} rad/s: {gained} of 50 gained, at most {most:.2e} times");
            assert_eq!(gained, 0);
        }
    }
}

/// Towers of twenty whose boxes are up to 2 mm off to either side, for one tower proves little.
#[test]
fn towers_a_little_askew_stand() {
    let mut rng = Rng::stream(77, StreamId(0));
    let count = if cfg!(debug_assertions) { 4 } else { 24 };
    let (mut awake, mut most) = (0, [0.0f32; 2]);
    for _ in 0..count {
        let mut w = World::new();
        floor(&mut w);
        for i in 0..20 {
            let mut off = || between(&mut rng, -0.002, 0.002);
            w.cube(vec3(off(), 0.5 + i as f32, off()), vec3(0.5, 0.5, 0.5));
        }
        let from: Vec<Vec3> = w.bodies.iter().map(|b| b.centre).collect();
        let side = |w: &World| {
            let off = w.bodies.iter().zip(&from).map(|(b, f)| b.centre - *f);
            off.map(|d| d.x.hypot(d.z)).fold(0.0, f32::max)
        };
        let still = w.settle(600);
        awake += usize::from(still[1..].iter().any(|s| *s < 30));
        most[0] = most[0].max(side(&w));
        w.settle(1_200);
        most[1] = most[1].max(side(&w));
    }
    println!("of {count} towers {awake} awake after 10 s, leaning {most:?} m after 10 s and 30 s");
    assert!(awake == 0 && most[0] < 0.01 && most[1] < 0.01);
}

/// Many heaps, for four hide what a change to the knocks costs.
#[test]
fn many_heaps_gain_nothing() {
    let mut rng = Rng::stream(100, StreamId(0));
    let (mut awake, mut most) = (0, 0.0f64);
    for _ in 0..if cfg!(debug_assertions) { 4 } else { 32 } {
        let mut w = World::new();
        floor(&mut w);
        for i in 0..40 {
            let half = [0; 3].map(|_| between(&mut rng, 0.15, 0.5));
            let place = vec3(
                (i % 3) as f32 - 1.0,
                1.0 + (i / 3) as f32 * 1.8,
                (i % 2) as f32 - 0.5,
            );
            let c = w.cube(place, vec3(half[0], half[1], half[2]));
            let angle = between(&mut rng, 0.0, 3.0);
            w.bodies[c].rotation = Quat::from_axis_angle(direction(&mut rng), angle);
        }
        let first = w.energy();
        let mut last = first;
        for _ in 0..900 {
            w.step();
            let now = w.energy();
            most = most.max((now - last) / first);
            last = now;
        }
        let still = w.settle(120);
        awake += usize::from(still[1..].iter().any(|s| *s < 30));
    }
    println!("heaps: {awake} awake, gained at most {most:.2e} in a tick");
    assert!(awake == 0 && most < 1e-3);
}

/// A mass at the end of what a body may be given.
#[test]
fn very_heavy_bodies_stay_finite() {
    for density in [1e-8, 1e12, 1e20, 1e25] {
        let mut w = World::new();
        floor(&mut w);
        let c = w.body(
            vec3(0.0, 0.5, 0.0),
            &[(Vec3::ZERO, vec3(0.5, 0.5, 0.5))],
            density,
        );
        w.bodies[c].linear = vec3(1.0, 0.0, 0.5);
        w.settle(120);
        let b = &w.bodies[c];
        assert!(
            b.linear.length() < 0.01 && b.centre.y > 0.49,
            "{density}: {b:?}"
        );
    }
}

/// What is round rolls on at its speed, on its line, and does not sink, but for the brake on what rolls.
#[test]
fn round_bodies_roll() {
    for radius in [0.5, 0.1, 0.02] {
        for speed in [2.0f32, 5.0, 10.0, 30.0] {
            // No faster than it may turn.
            let speed = speed.min(limit::WHIRL * 0.99 * radius);
            for form in [
                Form::Ball(radius),
                Form::Cylinder(radius * 2.0, radius),
                Form::Capsule(radius * 2.0, radius),
            ] {
                let name = match form {
                    Form::Ball(_) => "ball",
                    Form::Cylinder(..) => "cylinder",
                    _ => "capsule",
                };
                let mut w = World::new();
                w.ground(
                    vec3(0.0, -0.5, 0.0),
                    vec3(500.0, 0.5, 500.0),
                    Quat::IDENTITY,
                );
                w.settings.roll_brake = 0.0;
                let c = w.round(vec3(0.0, radius, 0.0), form);
                let b = &mut w.bodies[c];
                b.rotation = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
                b.linear = vec3(speed, 0.0, 0.0);
                b.angular = vec3(0.0, 0.0, -speed / radius);
                let mut sunk = 0.0f32;
                for _ in 0..300 {
                    w.step();
                    sunk = sunk.max(radius - w.bodies[c].centre.y);
                }
                let end = w.bodies[c].linear;
                println!(
                    "{name} {radius} m at {speed} m/s: {} and {:.4} across, sunk {:.3} mm",
                    end.x,
                    end.z,
                    sunk * 1e3
                );
                assert!((end.x - speed).abs() < speed * 1e-3);
                assert!(end.z.abs() < speed * 1e-3 && sunk < 1e-4);
            }
        }
    }
}

/// A ball that lands spinning leaves rolling, at 2/7 of its rim's speed, wherever in a tick it lands.
#[test]
fn spinning_balls_land_rolling() {
    let (radius, spin) = (0.1, 100.0);
    let rolling = radius * spin * 2.0 / 7.0;
    for ahead in [0.15, 0.2, 0.5] {
        let mut worst = 0.0f32;
        for i in 0..40u8 {
            let mut w = World::new();
            w.ground(
                vec3(0.0, -0.5, 0.0),
                vec3(500.0, 0.5, 500.0),
                Quat::IDENTITY,
            );
            w.friction = 2.0;
            w.ahead = ahead;
            w.settings.roll_brake = 0.0;
            // It lands at about 8 m/s.
            let height = 3.2 + f32::from(i) * 0.004;
            let c = w.round(vec3(0.0, radius + height, 0.0), Form::Ball(radius));
            w.bodies[c].angular = vec3(0.0, 0.0, -spin);
            for _ in 0..75 {
                w.step();
            }
            let b = &w.bodies[c];
            assert!(b.centre.y < radius + 0.01, "it has not landed: {b:?}");
            worst = worst.max((b.linear.x / rolling - 1.0).abs());
        }
        println!("contacts {ahead} m ahead: at most {:.4}% off", worst * 1e2);
        assert!(worst < 1e-3);
    }
}

/// Balls thrown spinning neither gain energy nor go into the floor.
#[test]
fn spinning_balls_bounce_off() {
    let mut rng = Rng::stream(13, StreamId(0));
    for friction in [0.0, 0.5, 2.0] {
        let (mut most, mut sunk) = (0.0f64, 0.0f32);
        for _ in 0..60 {
            let mut w = World::new();
            w.ground(
                vec3(0.0, -0.5, 0.0),
                vec3(500.0, 0.5, 500.0),
                Quat::IDENTITY,
            );
            w.friction = friction;
            // They land at up to 9 cm a tick.
            w.ahead = 0.1;
            let mut b = |a: f32, c: f32| between(&mut rng, a, c);
            let radius = b(0.1, 0.5);
            let c = w.round(vec3(0.0, 1.5, 0.0), Form::Ball(radius));
            w.bodies[c].linear = vec3(b(-5.0, 5.0), -2.0, 0.0);
            w.bodies[c].angular = direction(&mut rng) * 100.0;
            let first = w.energy();
            let mut last = first;
            for _ in 0..240 {
                w.step();
                let now = w.energy();
                most = most.max((now - last) / first);
                last = now;
                sunk = sunk.max(radius - w.bodies[c].centre.y);
            }
        }
        println!(
            "friction {friction}: gained at most {most:.2e} in a tick, sunk {:.2} mm",
            sunk * 1e3
        );
        assert!(most < 1e-3 && sunk < 5e-3);
    }
}
