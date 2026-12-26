//! Friction, bounces and speed.

use super::*;

/// A box on a slope of `angle` that faces `heading`, `ticks` later: how fast it slides down, how far it slid,
/// and how fast it goes across.
fn on_slope(angle: f32, heading: f32, ticks: u32) -> [f32; 3] {
    let mut w = World::new();
    let axis = Quat::from_axis_angle(Vec3::Y, heading).rotate(Vec3::X);
    let tilt = Quat::from_axis_angle(axis, angle);
    let up = tilt.rotate(Vec3::Y);
    let down = axis.cross(up).normalize_or_zero();
    let down = if down.y > 0.0 { -down } else { down };
    w.ground(up * -0.5, vec3(100.0, 0.5, 100.0), tilt);
    let c = w.cube(up * 0.25, vec3(0.5, 0.25, 0.4));
    w.bodies[c].rotation = tilt;
    let from = w.bodies[c].centre;
    for _ in 0..ticks {
        w.step();
    }
    let b = &w.bodies[c];
    [
        b.linear.dot(down),
        (b.centre - from).length(),
        b.linear.dot(axis).abs(),
    ]
}

#[test]
fn a_box_holds_below_the_friction_angle_and_slides_above_it() {
    // Friction of 0.5 holds to 26.565 degrees.
    for i in 0..12 {
        let heading = i as f32 * 0.55;
        for degrees in [5.0f32, 15.0, 25.0, 26.3] {
            let [speed, went, across] = on_slope(degrees.to_radians(), heading, 300);
            assert!(
                went < 1e-3,
                "{degrees} {heading}: {went} m, {speed} m/s, {across}"
            );
        }
        for degrees in [27.0f32, 30.0, 40.0] {
            let angle = degrees.to_radians();
            let [speed, _, across] = on_slope(angle, heading, 120);
            let theory = 9.81 * (angle.sin() - 0.5 * angle.cos()) * 2.0;
            println!("{degrees} {heading:.2}: {speed} m/s, {theory} by theory, {across} across");
            assert!((speed - theory).abs() < theory * 0.02 + 0.01);
            assert!(across < 0.01);
        }
    }
}

/// A box that slides and spins on level ground stops as far on as theory says, and stops spinning.
#[test]
fn a_box_slides_to_a_stop() {
    let mut w = World::new();
    w.ground(vec3(0.0, -0.5, 0.0), vec3(50.0, 0.5, 50.0), Quat::IDENTITY);
    let c = w.cube(vec3(0.0, 0.1, 0.0), vec3(0.5, 0.1, 0.5));
    w.bodies[c].linear = vec3(5.0, 0.0, 0.0);
    w.settle(240);
    let (went, theory) = (w.bodies[c].centre.x, 25.0 / (2.0 * 0.5 * 9.81));
    println!("slid {went}, {theory} by theory");
    assert!((went - theory).abs() < theory * 0.03);
    w.bodies[c].angular = vec3(0.0, 10.0, 0.0);
    w.settle(240);
    assert!(
        w.bodies[c].angular.length() < 1e-3,
        "{:?}",
        w.bodies[c].angular
    );
}

#[test]
fn a_box_bounces_as_high_as_it_should() {
    for restitution in [0.0, 0.5, 1.0] {
        let mut w = World::new();
        w.restitution = restitution;
        w.ground(vec3(0.0, -0.5, 0.0), vec3(50.0, 0.5, 50.0), Quat::IDENTITY);
        let c = w.cube(vec3(0.0, 5.25, 0.0), vec3(0.25, 0.25, 0.25));
        let mut top = 0.0f32;
        let mut met = false;
        for _ in 0..180 {
            w.step();
            met |= w.bodies[c].centre.y < 0.3;
            if met {
                top = top.max(w.bodies[c].centre.y - 0.25);
            }
        }
        let theory = 5.0 * restitution * restitution;
        println!("restitution {restitution}: {top} m, {theory} by theory");
        assert!((top - theory).abs() < 5.0 * 0.02, "{top}");
    }
}

/// What is found ahead of a fast body is no wall before the body is there.
#[test]
fn a_gap_ahead_slows_nothing() {
    let mut w = World::new();
    w.ahead = 1.0;
    w.settings.gravity = Vec3::ZERO;
    w.ground(vec3(10.0, 0.0, 0.0), vec3(0.5, 5.0, 5.0), Quat::IDENTITY);
    let c = w.cube(vec3(0.0, 0.0, 0.0), vec3(0.5, 0.5, 0.5));
    w.bodies[c].linear = vec3(30.0, 0.0, 0.0);
    for _ in 0..60 {
        w.step();
        let b = &w.bodies[c];
        assert!(b.centre.x < 9.001, "{}", b.centre.x);
        if b.centre.x < 8.4 {
            assert!(
                (b.linear.x - 30.0).abs() < 1e-3,
                "at {} it goes {}",
                b.centre.x,
                b.linear.x
            );
        }
    }
    // It stops there, and is not sent off to the side.
    let b = &w.bodies[c];
    assert!(b.centre.x > 8.99 && b.linear.length() < 0.01, "{b:?}");
}
