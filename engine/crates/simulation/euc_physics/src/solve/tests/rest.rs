//! Stacks stand, heaps and boxes on floors in pieces come to rest, and heavy loads lie on light things.

use super::*;

/// How long a body is slow before it may sleep, in ticks.
const SLEEP: u32 = 30;

fn floor(w: &mut World) {
    w.ground(vec3(0.0, -0.5, 0.0), vec3(50.0, 0.5, 50.0), Quat::IDENTITY);
}

#[test]
fn a_stack_of_twenty_boxes_stands() {
    let mut w = World::new();
    floor(&mut w);
    for i in 0..20 {
        w.cube(vec3(0.0, 0.5 + i as f32, 0.0), vec3(0.5, 0.5, 0.5));
    }
    let from: Vec<Vec3> = w.bodies.iter().map(|b| b.centre).collect();
    let still = w.settle(600);
    let mut most = 0.0f32;
    for (b, from) in w.bodies.iter().zip(&from) {
        most = most.max((b.centre - *from).length());
    }
    let side = w
        .bodies
        .iter()
        .map(|b| b.centre.x.hypot(b.centre.z))
        .fold(0.0, f32::max);
    println!("drifts {:.2} mm, sideways {:.2} mm", most * 1e3, side * 1e3);
    // Down, it is the tower's own weight on its contacts: the backend's solver has 106 mm.
    assert!(side < 0.01 && most < 0.02, "{side} {most}");
    assert!(still[1..].iter().all(|s| *s > SLEEP), "{still:?}");
}

#[test]
fn a_pyramid_stands() {
    let mut w = World::new();
    floor(&mut w);
    let rows = 13;
    for row in 0..rows {
        for i in 0..rows - row {
            let x = (i as f32 - (rows - row - 1) as f32 * 0.5) * 1.05;
            w.cube(vec3(x, 0.5 + row as f32, 0.0), vec3(0.5, 0.5, 0.5));
        }
    }
    let from: Vec<Vec3> = w.bodies.iter().map(|b| b.centre).collect();
    let still = w.settle(600);
    let drift = |(b, from): (&Body, &Vec3)| (b.centre - *from).length();
    let most = w.bodies.iter().zip(&from).map(drift).fold(0.0, f32::max);
    println!("{} boxes, drift {:.2} mm", w.bodies.len() - 1, most * 1e3);
    assert!(most < 0.01, "{most}");
    assert!(still[1..].iter().all(|s| *s > SLEEP), "{still:?}");
}

/// Stacks of four bodies, each two bricks side by side as rubble is. The backend's solver leaves about half of
/// them rocking for good.
#[test]
fn stacks_of_bricks_come_to_rest() {
    let mut rng = Rng::stream(5, StreamId(0));
    let (mut awake, mut fallen) = (0, 0);
    for _ in 0..STACKS {
        let mut w = World::new();
        floor(&mut w);
        let mut y = 0.0;
        for _ in 0..4 {
            let half = vec3(
                between(&mut rng, 0.1, 0.3),
                between(&mut rng, 0.05, 0.15),
                between(&mut rng, 0.1, 0.3),
            );
            let off = between(&mut rng, -0.02, 0.02);
            let two = [
                (vec3(-half.x, 0.0, 0.0), half),
                (vec3(half.x, 0.0, 0.0), half),
            ];
            w.body(vec3(off, y + half.y + 0.001, off), &two, 2000.0);
            y += 2.0 * half.y + 0.001;
        }
        let still = w.settle(600);
        awake += usize::from(still[1..].iter().any(|s| *s < SLEEP));
        fallen += usize::from(w.bodies[4].centre.y < y * 0.7);
    }
    println!("of {STACKS} stacks {awake} still rock, {fallen} fell");
    assert_eq!((awake, fallen), (0, 0));
}

const STACKS: usize = if cfg!(debug_assertions) { 20 } else { 200 };

#[test]
fn a_heavy_box_lies_on_a_light_one() {
    let mut w = World::new();
    floor(&mut w);
    w.body(
        vec3(0.0, 0.5, 0.0),
        &[(Vec3::ZERO, vec3(0.5, 0.5, 0.5))],
        100.0,
    );
    w.body(
        vec3(0.0, 1.5, 0.0),
        &[(Vec3::ZERO, vec3(0.5, 0.5, 0.5))],
        10_000.0,
    );
    let still = w.settle(600);
    let sunk = 1.5 - w.bodies[2].centre.y;
    println!("sinks {:.2} mm", sunk * 1e3);
    assert!(sunk < 0.01, "{sunk}");
    assert!(still[1..].iter().all(|s| *s > SLEEP), "{still:?}");
}

/// Boxes set down on pieces a little higher or lower than each other, in the open, by a wall and in a corner, as in
/// `tests/beside.rs`.
#[test]
fn boxes_come_to_rest_on_a_floor_in_pieces() {
    let mut rng = Rng::stream(7, StreamId(0));
    for step in [0.0, 1e-5, 1e-4, 4e-4] {
        for walls in 0..3 {
            let (mut awake, mut crept, mut sunk) = (0, 0.0f32, 0.0f32);
            for _ in 0..STACKS {
                let mut w = World::new();
                let mut b = |a: f32, c: f32| between(&mut rng, a, c);
                for i in 0..36 {
                    let (x, z) = ((i % 6) as f32 - 2.5, (i / 6) as f32 - 2.5);
                    let y = b(-1.0, 1.0) * step - 0.5;
                    w.ground(vec3(x, y, z), vec3(0.5, 0.5, 0.5), Quat::IDENTITY);
                }
                if walls > 0 {
                    w.ground(vec3(-2.5, 1.0, 0.0), vec3(0.5, 2.0, 3.0), Quat::IDENTITY);
                }
                if walls > 1 {
                    w.ground(vec3(0.0, 1.0, -2.5), vec3(3.0, 2.0, 0.5), Quat::IDENTITY);
                }
                let half = vec3(b(0.2, 0.8), b(0.1, 0.4), b(0.2, 0.8));
                let x = if walls > 0 {
                    -2.0 + half.x + b(0.0, 0.001)
                } else {
                    b(-0.5, 0.5)
                };
                let z = if walls > 1 {
                    -2.0 + half.z + b(0.0, 0.001)
                } else {
                    b(-0.5, 0.5)
                };
                let c = w.cube(vec3(x, half.y + step, z), half);
                if walls == 0 {
                    w.bodies[c].rotation = Quat::from_axis_angle(Vec3::Y, b(0.0, 6.0));
                }
                w.bodies[c].linear = vec3(b(-1.0, 1.0), 0.0, b(-1.0, 1.0));
                w.settle(180);
                let from = w.bodies[c].centre;
                let still = w.settle(240);
                awake += usize::from(still[c] < SLEEP);
                crept = crept.max((w.bodies[c].centre - from).length());
                sunk = sunk.max(half.y - w.bodies[c].centre.y);
            }
            let (crept, sunk) = (crept * 1e3, sunk * 1e3);
            println!("step {step:e} walls {walls}: {awake} awake, crept {crept:.3} mm, sunk {sunk:.3} mm");
            assert_eq!(awake, 0);
            assert!(crept < 1.0 && sunk < 1.5);
        }
    }
}

/// A heap thrown together comes to rest, and never has more energy than it began with.
#[test]
fn heaps_come_to_rest_and_gain_nothing() {
    let mut rng = Rng::stream(9, StreamId(0));
    for heap in 0..4 {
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
        let mut energy = w.energy();
        let first = energy;
        let mut gained = 0.0f64;
        for _ in 0..900 {
            w.step();
            let now = w.energy();
            gained = gained.max(now - energy);
            energy = now;
        }
        let still = w.settle(120);
        let awake = still[1..].iter().filter(|s| **s < SLEEP).count();
        let lowest = w.bodies[1..]
            .iter()
            .map(|b| b.centre.y)
            .fold(f32::MAX, f32::min);
        println!("heap {heap}: {awake} awake, gained at most {:.5} of its energy in a tick, lowest {lowest:.3}", gained / first);
        assert!(gained < first * 1e-3);
        assert!(awake == 0 && lowest > 0.1);
    }
}

/// What is deep in the ground is out of it within ten ticks and brings no speed along. Two that move are parted as softly
/// as ever, in one island and in parts.
#[test]
fn only_the_ground_pushes_out_faster() {
    for cores in [None, Some(JobSystem::new(0))] {
        let mut w = World::new();
        w.cores = cores;
        w.settings.gravity = Vec3::ZERO;
        floor(&mut w);
        let half = vec3(0.5, 0.5, 0.5);
        let sunk = w.cube(vec3(0.0, 0.42, 0.0), half);
        let pair = [0.0, 0.92].map(|y| w.cube(vec3(5.0, 3.0 + y, 0.0), half));
        for _ in 0..10 {
            w.step();
            let speed = w.bodies[sunk].linear.length();
            assert!(speed < 0.05, "it comes out at {speed} m/s");
        }
        let deep = 0.5 - w.bodies[sunk].centre.y;
        let [a, b] = pair.map(|b| w.bodies[b].centre.y);
        println!("{deep} m deep, two {} m", 1.0 - (b - a));
        assert!(deep < 0.03, "{deep} m deep yet");
        assert!(1.0 - (b - a) > 0.05, "two that move are {} m apart", b - a);
    }
}
