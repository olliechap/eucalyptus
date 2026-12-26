//! An island that is cut in parts stands. That the cores which solve it change nothing is in `tests/step.rs`.

use super::*;

const HALF: Vec3 = Vec3 {
    x: 0.25,
    y: 0.2,
    z: 0.25,
};
const HIGH: usize = 10;

/// A block of 1,100 bricks, each on four of those below it where it can be, so that all are one island. The ground is in two pieces.
fn block() -> World {
    let mut w = World::new();
    w.cores = Some(JobSystem::new(3));
    for x in [-10.0, 10.0] {
        w.ground(vec3(x, -0.5, 0.0), vec3(10.0, 0.5, 20.0), Quat::IDENTITY);
    }
    for i in 0..HIGH * 110 {
        let (row, x, z) = (i / 110, i / 10 % 11, i % 10);
        let off = 0.125 * (row % 2) as f32;
        let place = vec3(
            0.52 * x as f32 - 2.6 + off,
            HALF.y * (1 + 2 * row) as f32,
            0.52 * z as f32 - 2.3 + off,
        );
        w.cube(place, HALF);
    }
    w
}

#[test]
fn a_big_block_stands_in_parts() {
    let mut w = block();
    let began = w.bodies.clone();
    let still = w.settle(70);
    for (b, body) in w.bodies.iter().enumerate().skip(2) {
        let moved = (body.centre - began[b].centre).length();
        assert!(still[b] > 30 && moved < 0.02, "{b}: {} {moved}", still[b]);
    }
}
