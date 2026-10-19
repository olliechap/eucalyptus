//! Standard navigation test levels, generated deterministically: rooms with doorways, a
//! two-storey building with stairs and a ramp, a seeded maze, a medium level for benchmarks,
//! and the cover arena behaviour's bots fight in.

use euc_math::{Rng, StreamId, Vec3};

use crate::{NavGeometry, NavInput};

/// A test level: its bake input and the solid boxes in it, for line-of-sight tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestMap {
    pub input: NavInput,
    /// Axis-aligned solid boxes `(min, max)` in level-local metres: walls, cover, steps.
    pub solids: Vec<(Vec3, Vec3)>,
}

impl TestMap {
    fn floor(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32) {
        self.input.geometry.add_floor(x0, z0, x1, z1, y);
    }

    fn solid(&mut self, min: Vec3, max: Vec3) {
        self.input.geometry.add_box(min, max);
        self.solids.push((min, max));
    }

    /// A wall along x from `x0` to `x1` at `z`, with gaps `(from, to)`.
    fn wall_x(&mut self, x0: f32, x1: f32, z: f32, gaps: &[(f32, f32)], h: f32) {
        let mut at = x0;
        let mut cuts: Vec<(f32, f32)> = gaps.to_vec();
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (g0, g1) in cuts.into_iter().chain([(x1, x1)]) {
            if g0 > at {
                self.solid(Vec3::new(at, 0.0, z - 0.15), Vec3::new(g0, h, z + 0.15));
            }
            at = g1;
        }
    }

    /// A wall along z from `z0` to `z1` at `x`, with gaps.
    fn wall_z(&mut self, z0: f32, z1: f32, x: f32, gaps: &[(f32, f32)], h: f32) {
        let mut at = z0;
        let mut cuts: Vec<(f32, f32)> = gaps.to_vec();
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (g0, g1) in cuts.into_iter().chain([(z1, z1)]) {
            if g0 > at {
                self.solid(Vec3::new(x - 0.15, 0.0, at), Vec3::new(x + 0.15, h, g0));
            }
            at = g1;
        }
    }

    /// Steps of `rise` by `run` going +x from `x0`, `width` wide from `z0`, from the ground
    /// up to `top`.
    fn stairs(&mut self, x0: f32, z0: f32, width: f32, rise: f32, run: f32, top: f32) {
        let base = 0.0;
        let steps = ((top - base) / rise).round() as i32;
        for i in 0..steps {
            let y = base + rise * (i + 1) as f32;
            let x = x0 + run * i as f32;
            self.solid(Vec3::new(x, base, z0), Vec3::new(x + run, y, z0 + width));
        }
    }
}

/// Three rooms in a row, 10 m square, joined by 1.6 m doorways, with a pillar in the middle
/// room.
pub fn rooms() -> TestMap {
    let mut m = TestMap::default();
    m.floor(0.0, 0.0, 30.0, 10.0, 0.0);
    m.wall_x(0.0, 30.0, 0.0, &[], 3.0);
    m.wall_x(0.0, 30.0, 10.0, &[], 3.0);
    m.wall_z(0.0, 10.0, 0.0, &[], 3.0);
    m.wall_z(0.0, 10.0, 30.0, &[], 3.0);
    m.wall_z(0.0, 10.0, 10.0, &[(4.2, 5.8)], 3.0);
    m.wall_z(0.0, 10.0, 20.0, &[(1.0, 2.6)], 3.0);
    m.solid(Vec3::new(14.0, 0.0, 4.0), Vec3::new(16.0, 3.0, 6.0));
    m
}

/// A two-storey building: a 20 x 12 m ground floor, an upper floor at 3 m over its east half,
/// stairs (0.25 m steps) up the north side and a 1:4 ramp up the south side.
pub fn multi_storey() -> TestMap {
    let mut m = TestMap::default();
    m.floor(-6.0, 0.0, 26.0, 12.0, 0.0);
    // The upper floor slab.
    m.solid(Vec3::new(12.0, 2.8, 0.0), Vec3::new(20.0, 3.0, 12.0));
    // Stairs: twelve 0.25 m steps, 0.4 m deep, ending at the slab's west edge.
    m.stairs(7.2, 8.0, 2.5, 0.25, 0.4, 3.0);
    // A ramp, 12 m long, rising 3 m.
    let g = &mut m.input.geometry;
    g.add_quad(
        Vec3::new(0.0, 0.0, 0.5),
        Vec3::new(0.0, 0.0, 3.0),
        Vec3::new(12.0, 3.0, 3.0),
        Vec3::new(12.0, 3.0, 0.5),
    );
    m
}

/// A seeded maze of `n` x `n` cells of 3 m, walls 2.5 m high.
pub fn maze(seed: u64, n: usize) -> TestMap {
    let mut m = TestMap::default();
    let size = 3.0;
    let span = n as f32 * size;
    m.floor(0.0, 0.0, span, span, 0.0);
    // Recursive backtracker over cells; open[i] = (east open, north open).
    let mut open = vec![(false, false); n * n];
    let mut seen = vec![false; n * n];
    let mut rng = Rng::stream(seed, StreamId::from_name("maze"));
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(&c) = stack.last() {
        let (x, z) = (c % n, c / n);
        let mut next = Vec::new();
        if x + 1 < n && !seen[c + 1] {
            next.push(c + 1);
        }
        if x > 0 && !seen[c - 1] {
            next.push(c - 1);
        }
        if z + 1 < n && !seen[c + n] {
            next.push(c + n);
        }
        if z > 0 && !seen[c - n] {
            next.push(c - n);
        }
        if next.is_empty() {
            stack.pop();
            continue;
        }
        let pick = next[rng.range_u32(0..next.len() as u32) as usize];
        if pick == c + 1 {
            open[c].0 = true;
        } else if pick + 1 == c {
            open[pick].0 = true;
        } else if pick == c + n {
            open[c].1 = true;
        } else {
            open[pick].1 = true;
        }
        seen[pick] = true;
        stack.push(pick);
    }
    m.wall_x(0.0, span, 0.0, &[], 2.5);
    m.wall_z(0.0, span, 0.0, &[], 2.5);
    for z in 0..n {
        for x in 0..n {
            let (east, north) = open[z * n + x];
            let (x0, z0) = (x as f32 * size, z as f32 * size);
            if !east {
                m.solid(
                    Vec3::new(x0 + size - 0.15, 0.0, z0 - 0.15),
                    Vec3::new(x0 + size + 0.15, 2.5, z0 + size + 0.15),
                );
            }
            if !north {
                m.solid(
                    Vec3::new(x0 - 0.15, 0.0, z0 + size - 0.15),
                    Vec3::new(x0 + size + 0.15, 2.5, z0 + size + 0.15),
                );
            }
        }
    }
    m
}

/// A medium level for benchmarks, 96 x 96 m: a 12 x 12 maze in one corner, the rooms, the
/// two-storey building, and open ground with scattered crates.
pub fn medium_level(seed: u64) -> TestMap {
    let mut m = maze(seed, 12);
    let mut add = |other: TestMap, dx: f32, dz: f32| {
        let base = m.input.geometry.vertices.len() as u32;
        let g = &other.input.geometry;
        m.input.geometry.vertices.extend(
            g.vertices
                .iter()
                .map(|v| Vec3::new(v.x + dx, v.y, v.z + dz)),
        );
        m.input.geometry.triangles.extend(
            g.triangles
                .iter()
                .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
        );
        m.input.geometry.areas.extend(g.areas.iter().copied());
        m.solids.extend(other.solids.iter().map(|(a, b)| {
            (
                Vec3::new(a.x + dx, a.y, a.z + dz),
                Vec3::new(b.x + dx, b.y, b.z + dz),
            )
        }));
    };
    add(rooms(), 50.0, 5.0);
    add(multi_storey(), 56.0, 30.0);
    let mut open = TestMap::default();
    open.floor(0.0, 50.0, 96.0, 96.0, 0.0);
    open.floor(40.0, 0.0, 96.0, 50.0, 0.0);
    let mut rng = Rng::stream(seed, StreamId::from_name("crates"));
    for _ in 0..40 {
        let x = 2.0 + rng.f32() * 90.0;
        let z = 52.0 + rng.f32() * 40.0;
        let s = 0.8 + rng.f32() * 1.5;
        open.solid(Vec3::new(x, 0.0, z), Vec3::new(x + s, 1.2, z + s));
    }
    add(open, 0.0, 0.0);
    m
}

/// The cover arena: 40 x 24 m with outer walls, two side rooms behind half walls with
/// doorways, and low (1.0 m) and high (1.8 m) cover boxes across the middle. Team A starts
/// in the west, team B in the east.
pub fn arena() -> TestMap {
    let mut m = TestMap::default();
    m.floor(0.0, 0.0, 40.0, 24.0, 0.0);
    m.wall_x(0.0, 40.0, 0.0, &[], 3.0);
    m.wall_x(0.0, 40.0, 24.0, &[], 3.0);
    m.wall_z(0.0, 24.0, 0.0, &[], 3.0);
    m.wall_z(0.0, 24.0, 40.0, &[], 3.0);
    // Side rooms north-west and south-east.
    m.wall_x(0.0, 12.0, 17.0, &[(5.0, 7.0)], 3.0);
    m.wall_x(28.0, 40.0, 7.0, &[(33.0, 35.0)], 3.0);
    // Cover.
    let boxes: [(f32, f32, f32, f32, f32); 10] = [
        (10.0, 5.0, 11.2, 7.0, 1.0),
        (10.0, 11.0, 11.2, 13.0, 1.8),
        (15.0, 8.0, 16.2, 10.0, 1.0),
        (15.0, 15.0, 16.2, 17.0, 1.8),
        (19.4, 3.0, 20.6, 5.0, 1.8),
        (19.4, 11.0, 20.6, 13.0, 1.0),
        (19.4, 19.0, 20.6, 21.0, 1.8),
        (23.8, 7.0, 25.0, 9.0, 1.8),
        (23.8, 14.0, 25.0, 16.0, 1.0),
        (28.8, 11.0, 30.0, 13.0, 1.8),
    ];
    for (x0, z0, x1, z1, h) in boxes {
        m.solid(Vec3::new(x0, 0.0, z0), Vec3::new(x1, h, z1));
    }
    m
}

/// Geometry from boxes only, for quick checks.
pub fn boxes(floor: (f32, f32, f32, f32), solids: &[(Vec3, Vec3)]) -> NavGeometry {
    let mut g = NavGeometry::default();
    g.add_floor(floor.0, floor.1, floor.2, floor.3, 0.0);
    for (a, b) in solids {
        g.add_box(*a, *b);
    }
    g
}
