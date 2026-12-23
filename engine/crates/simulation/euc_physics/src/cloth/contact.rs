//! Cloth against itself: no two particles come nearer than a distance that leaves no gap in the
//! mesh wide enough for a third to pass through.

use euc_math::Vec3;

use super::solve::{p4, vec, P4};

/// Pairs a particle has room for before the list grows.
const ROOM: usize = 24;

/// Two particles of the cloth that may touch this tick.
#[derive(Clone, Copy, Debug)]
struct Pair {
    a: u16,
    b: u16,
    /// How near they may come: [`SelfContact::distance`], or their rest distance if less.
    apart: f32,
}

#[derive(Clone, Debug)]
pub(super) struct SelfContact {
    distance: f32,
    rest: Vec<Vec3>,
    weight: Vec<f32>,
    pairs: Vec<Pair>,
    /// The particles of bucket `i` are `members[starts[i]..starts[i + 1]]`, in order.
    starts: Vec<u32>,
    members: Vec<u16>,
    cells: Vec<[i32; 3]>,
}

impl SelfContact {
    pub fn new(distance: f32, rest: Vec<Vec3>, weight: Vec<f32>) -> SelfContact {
        let n = rest.len();
        SelfContact {
            distance,
            weight,
            pairs: Vec::with_capacity(n * ROOM),
            starts: vec![0; (2 * n).next_power_of_two() + 1],
            members: vec![0; n],
            cells: vec![[0; 3]; n],
            rest,
        }
    }

    #[inline(always)]
    fn bucket(&self, [x, y, z]: [i32; 3]) -> usize {
        let h = (x as u32).wrapping_mul(0x9E37_79B1)
            ^ (y as u32).wrapping_mul(0x85EB_CA77)
            ^ (z as u32).wrapping_mul(0xC2B2_AE3D);
        (h ^ (h >> 15)) as usize & (self.starts.len() - 2)
    }

    /// Lists the pairs that may touch within `dt`, once a tick.
    pub fn find_pairs(&mut self, p: &[P4], v: &[P4], dt: f32) {
        let n = self.rest.len();
        let mean = v[..n].iter().fold(Vec3::ZERO, |s, v| s + vec(*v)) * (1.0 / n as f32);
        let fastest = v[..n]
            .iter()
            .fold(0.0f32, |m, v| m.max((vec(*v) - mean).length()));
        // Twice the distance covers everything but a whip crack, and bounds the work.
        let reach = self.distance + (2.0 * fastest * dt).min(self.distance);
        let size = 1.0 / reach;
        for (cell, p) in self.cells.iter_mut().zip(p) {
            *cell = [p[0], p[1], p[2]].map(|x| (x * size).floor() as i32);
        }
        // A counting sort into buckets.
        self.starts.fill(0);
        for i in 0..n {
            let b = self.bucket(self.cells[i]);
            self.starts[b] += 1;
        }
        let mut sum = 0;
        for s in &mut self.starts {
            sum += *s;
            *s = sum;
        }
        for i in (0..n).rev() {
            let b = self.bucket(self.cells[i]);
            self.starts[b] -= 1;
            self.members[self.starts[b] as usize] = i as u16;
        }
        self.pairs.clear();
        for i in 0..n {
            let [x, y, z] = self.cells[i];
            for k in 0..27 {
                let cell = [x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1];
                let b = self.bucket(cell);
                for at in self.starts[b]..self.starts[b + 1] {
                    let j = self.members[at as usize] as usize;
                    if j <= i || self.cells[j] != cell || self.weight[i] + self.weight[j] == 0.0 {
                        continue;
                    }
                    let d = vec(p[j]) - vec(p[i]);
                    if d.dot(d) >= reach * reach {
                        continue;
                    }
                    let apart = (self.rest[j] - self.rest[i]).length().min(self.distance);
                    self.pairs.push(Pair {
                        a: i as u16,
                        b: j as u16,
                        apart,
                    });
                }
            }
        }
    }

    /// Moves touching pairs apart. As with a collider, `prev` moves too: they stop closing and
    /// friction slows their slide, but being pushed apart gives them no speed.
    pub fn push_apart(&self, p: &mut [P4], prev: &mut [P4], friction: f32) {
        for pair in &self.pairs {
            let (a, b) = (pair.a as usize, pair.b as usize);
            let (pa, pb) = (vec(p[a]), vec(p[b]));
            let d = pb - pa;
            let sq = d.dot(d);
            if sq >= pair.apart * pair.apart || sq < 1e-12 {
                continue;
            }
            let len = sq.sqrt();
            let n = d * (1.0 / len);
            let push = pair.apart - len;
            let (wa, wb) = (self.weight[a], self.weight[b]);
            let (sa, sb) = (wa / (wa + wb), wb / (wa + wb));
            let (va, vb) = (pa - vec(prev[a]), pb - vec(prev[b]));
            let rel = vb - va;
            let closing = rel.dot(n);
            let slide = rel - n * closing;
            let slid = slide.length();
            let undone = if slid > friction * push {
                friction * push / slid
            } else {
                1.0
            };
            let slow = slide * undone;
            let stop = n * closing.min(0.0) + slow;
            let (to_a, to_b) = (
                pa - n * (push * sa) + slow * sa,
                pb + n * (push * sb) - slow * sb,
            );
            p[a] = p4(to_a);
            p[b] = p4(to_b);
            prev[a] = p4(to_a - (va + stop * sa));
            prev[b] = p4(to_b - (vb - stop * sb));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    /// Two particles 2 cm apart that must stay 10 cm apart, `a` three times as heavy.
    fn meet(va: Vec3, vb: Vec3, friction: f32) -> [Vec3; 4] {
        let rest = vec![Vec3::ZERO, X];
        let mut touch = SelfContact::new(0.1, rest, vec![1.0, 3.0]);
        let at = [Vec3::ZERO, X * 0.02];
        let mut p = at.map(p4);
        let mut prev = [p4(at[0] - va), p4(at[1] - vb)];
        touch.find_pairs(&p, &[[0.0; 4]; 2], 0.01);
        touch.push_apart(&mut p, &mut prev, friction);
        let [a, b] = p.map(vec);
        [a, b, a - vec(prev[0]), b - vec(prev[1])]
    }

    #[test]
    fn a_push_apart_adds_no_speed_and_keeps_momentum() {
        let (va, vb) = (X * 0.01 + Y * 0.002, X * -0.03);
        for friction in [0.0, 0.01, 10.0] {
            let [a, b, wa, wb] = meet(va, vb, friction);
            assert!((b - a).dot(X) > 0.0999, "{friction}: {a:?} {b:?}");
            // Masses 3 and 1.
            let lost = (wa * 3.0 + wb) - (va * 3.0 + vb);
            assert!(lost.length() < 1e-7, "{friction}: {lost:?}");
            let energy = |a: Vec3, b: Vec3| 3.0 * a.dot(a) + b.dot(b);
            assert!(energy(wa, wb) <= energy(va, vb), "{friction}");
            let rel = wb - wa;
            assert!(
                rel.dot(X).abs() < 1e-7,
                "{friction}: still closing at {rel:?}"
            );
            let slide = rel.dot(Y).abs();
            match friction {
                0.0 => assert!((slide - 0.002).abs() < 1e-7),
                0.01 => assert!((slide - 0.0012).abs() < 1e-7, "{slide}"),
                _ => assert!(slide < 1e-7),
            }
        }
    }

    #[test]
    fn parting_particles_keep_their_speed() {
        let (va, vb) = (X * -0.01, X * 0.02);
        let [.., wa, wb] = meet(va, vb, 0.0);
        assert!((wa - va).length() < 1e-7 && (wb - vb).length() < 1e-7);
    }

    /// Every pair within reach is listed once, whatever buckets its cells share.
    #[test]
    fn the_buckets_find_what_a_search_of_every_pair_finds() {
        let p: Vec<P4> = (0..300u32)
            .map(|i| {
                let at = |k: u32| (i.wrapping_mul(k) >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                [at(2_654_435_761), at(1_597_334_677), at(3_812_015_801), 0.0]
            })
            .collect();
        let rest = p.iter().map(|p| vec(*p) * 10.0).collect();
        let mut touch = SelfContact::new(0.12, rest, vec![1.0; 300]);
        touch.find_pairs(&p, &vec![[0.0; 4]; 300], 0.01);
        let mut found: Vec<_> = touch.pairs.iter().map(|q| (q.a, q.b)).collect();
        found.sort_unstable();
        let mut all = Vec::new();
        for i in 0..300u16 {
            for j in i + 1..300 {
                let d = vec(p[j as usize]) - vec(p[i as usize]);
                if d.dot(d) < 0.12 * 0.12 {
                    all.push((i, j));
                }
            }
        }
        assert!(all.len() > 100, "{}", all.len());
        assert_eq!(found, all);
    }
}
