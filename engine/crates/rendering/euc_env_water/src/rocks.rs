//! Rocks in a river (ENV-41): the current that goes round them and slackens behind them.
//!
//! The current round a rock is the closed form of a flow past a cylinder, let go of between two
//! and four radii so that it ends. It is `f64` in IEEE basic operations and `sqrt`, in the order
//! written here, so it has the same bits everywhere.

use std::sync::Arc;

use crate::body::RiverSection;
use crate::WaterError;

/// Most rocks a river may have.
pub const MAX_RIVER_ROCKS: usize = 64;
/// Most rocks that may reach any one place on a river.
pub const MAX_ROCKS_IN_REACH: usize = 8;
/// Least radius of a rock, in metres.
pub const MIN_ROCK_RADIUS_M: f32 = 0.2;
/// Greatest radius of a rock, in metres.
pub const MAX_ROCK_RADIUS_M: f32 = 20.0;
/// Radii from a rock's centre to where the current no longer turns for it.
pub const ROCK_REACH: f64 = 4.0;
/// Radii from a rock's centre to the end of the slack behind it.
pub const ROCK_SLACK: f64 = 6.0;

/// Radii to where the current starts to be let go of.
const HELD: f64 = 2.0;
/// Most of the current the slack would take right at the rock. It grows over the first radius
/// while it wears off with the way behind, so it takes 0.42 at most.
const SLACK_SHARE: f64 = 0.6;
/// Added round a section when asking which rocks reach it, far over any rounding.
const REACH_PAD_M: f64 = 0.01;

/// A rock, a pier or a stump in a river, upright and round, for the current to go round.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RiverRock {
    /// Its centre on the ground, in world metres.
    pub x: f64,
    pub z: f64,
    /// At the waterline. A cluster closer together than this is one rock.
    pub radius_m: f32,
}

/// A rock and the way the river runs where it stands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlacedRock {
    pub rock: RiverRock,
    /// Unit, on the ground: the way its slack lies.
    pub downstream: [f64; 2],
}

/// A river's rocks, and which reach each section.
#[derive(Clone, Debug)]
pub(crate) struct Rocks {
    placed: Arc<[PlacedRock]>,
    /// The rocks that reach section `i` are `near[starts[i]..starts[i + 1]]`, in the list's order.
    starts: Vec<u32>,
    near: Vec<u8>,
}

fn smooth(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Rocks {
    /// `None` for no rocks.
    pub fn new(rocks: &[RiverRock], samples: &[RiverSection]) -> Result<Option<Rocks>, WaterError> {
        if rocks.is_empty() {
            return Ok(None);
        }
        if rocks.len() > MAX_RIVER_ROCKS {
            return Err(WaterError::BadRocks("a river has more than 64 rocks"));
        }
        for rock in rocks {
            if !(rock.x.is_finite() && rock.z.is_finite()) {
                return Err(WaterError::BadRocks("a rock's place is not finite"));
            }
            if !(MIN_ROCK_RADIUS_M..=MAX_ROCK_RADIUS_M).contains(&rock.radius_m) {
                return Err(WaterError::BadRocks(
                    "a rock's radius is outside 0.2 to 20 m",
                ));
            }
        }
        let placed: Arc<[PlacedRock]> = (rocks.iter())
            .map(|rock| PlacedRock {
                rock: *rock,
                downstream: downstream(rock, samples),
            })
            .collect();
        let mut starts = vec![0];
        let mut near = Vec::new();
        for section in 0..samples.len() - 1 {
            let reach = Section::new(samples, section);
            let from = near.len();
            near.extend((0..placed.len() as u8).filter(|r| reach.meets(&placed[usize::from(*r)])));
            if near.len() - from > MAX_ROCKS_IN_REACH {
                return Err(WaterError::BadRocks(
                    "more than 8 rocks reach one place on a river",
                ));
            }
            starts.push(near.len() as u32);
        }
        Ok(Some(Rocks {
            placed,
            starts,
            near,
        }))
    }

    pub fn placed(&self) -> Arc<[PlacedRock]> {
        self.placed.clone()
    }

    /// The current at `p` on `section`, over the ground, where the river alone runs at `u`. `None`
    /// where no rock changes it.
    pub fn round(&self, p: [f64; 2], section: usize, u: [f64; 2]) -> Option<[f64; 2]> {
        let near = self.starts[section] as usize..self.starts[section + 1] as usize;
        let mut v = u;
        let mut slack = 1.0;
        let mut changed = false;
        for &r in &self.near[near] {
            let placed = &self.placed[usize::from(r)];
            let a = f64::from(placed.rock.radius_m);
            let off = [p[0] - placed.rock.x, p[1] - placed.rock.z];
            let r2 = off[0] * off[0] + off[1] * off[1];
            if r2 < a * a {
                return Some([0.0, 0.0]);
            }
            let reach = ROCK_REACH * a;
            if r2 < reach * reach {
                let held = 1.0 - smooth(HELD * a, reach, r2.sqrt());
                // (a^2 / r^2) (2 (u . h) h - u), `h` the unit way from the rock.
                let share = held * a * a / r2;
                let out = 2.0 * (u[0] * off[0] + u[1] * off[1]) / r2;
                v[0] -= share * (out * off[0] - u[0]);
                v[1] -= share * (out * off[1] - u[1]);
                changed = true;
            }
            let [tx, tz] = placed.downstream;
            let along = (off[0] * tx + off[1] * tz) / a;
            let across = (off[0] * tz - off[1] * tx) / a;
            let side = 1.0 - across * across;
            if along > 0.0 && along < ROCK_SLACK && side > 0.0 {
                let left = 1.0 - along / ROCK_SLACK;
                let still = smooth(0.0, 1.0, along) * left * left * side * side;
                slack *= 1.0 - SLACK_SHARE * still;
                changed = true;
            }
        }
        changed.then(|| [v[0] * slack, v[1] * slack])
    }
}

/// The way the river runs at the point of its centre line nearest a rock.
fn downstream(rock: &RiverRock, samples: &[RiverSection]) -> [f64; 2] {
    let mut best = (f64::INFINITY, [1.0, 0.0]);
    for pair in samples.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let (ex, ez) = (b.x - a.x, b.z - a.z);
        let len2 = ex * ex + ez * ez;
        let u = (((rock.x - a.x) * ex + (rock.z - a.z) * ez) / len2).clamp(0.0, 1.0);
        let (px, pz) = (a.x + ex * u - rock.x, a.z + ez * u - rock.z);
        let far = px * px + pz * pz;
        if far < best.0 {
            let speed = a.speed_mps + (b.speed_mps - a.speed_mps) * u as f32;
            let run = len2.sqrt() * if speed < 0.0 { -1.0 } else { 1.0 };
            best = (far, [ex / run, ez / run]);
        }
    }
    best.1
}

/// The ground one section answers for, as a rectangle along it.
struct Section {
    from: [f64; 2],
    along: [f64; 2],
    /// Along and across the section, low then high.
    low: [f64; 2],
    high: [f64; 2],
}

impl Section {
    fn new(samples: &[RiverSection], i: usize) -> Section {
        let way = |k: usize| {
            let (a, b) = (&samples[k], &samples[k + 1]);
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let run = (ex * ex + ez * ez).sqrt();
            ([ex / run, ez / run], run)
        };
        let (along, run) = way(i);
        let half = samples[i].half_width_m.max(samples[i + 1].half_width_m);
        // Outside a bend the section answers for the wedge up to the next one's square.
        let wedge = |other: Option<usize>| {
            other.map_or(0.0, |k| {
                let (next, _) = way(k);
                let turned = along[0] * next[0] + along[1] * next[1];
                let sine = (along[0] * next[1] - along[1] * next[0]).abs();
                half * if turned > 0.0 { sine } else { 1.0 }
            })
        };
        let before = wedge(i.checked_sub(1));
        let after = wedge(Some(i + 1).filter(|k| k + 1 < samples.len()));
        Section {
            from: [samples[i].x, samples[i].z],
            along,
            low: [-before - REACH_PAD_M, -half - REACH_PAD_M],
            high: [run + after + REACH_PAD_M, half + REACH_PAD_M],
        }
    }

    fn place(&self, x: f64, z: f64) -> [f64; 2] {
        let (dx, dz) = (x - self.from[0], z - self.from[1]);
        let [tx, tz] = self.along;
        [dx * tx + dz * tz, dx * tz - dz * tx]
    }

    /// Whether the rock may change the current anywhere on it: true may be a near miss.
    fn meets(&self, placed: &PlacedRock) -> bool {
        let a = f64::from(placed.rock.radius_m);
        let (x, z) = (placed.rock.x, placed.rock.z);
        let at = self.place(x, z);
        let gap = [0, 1].map(|k| (self.low[k] - at[k]).max(at[k] - self.high[k]).max(0.0));
        let reach = ROCK_REACH * a;
        if gap[0] * gap[0] + gap[1] * gap[1] < reach * reach {
            return true;
        }
        // The slack's rectangle, by its bounds along the section.
        let [tx, tz] = placed.downstream;
        let corners = [
            (0.0, 1.0),
            (0.0, -1.0),
            (ROCK_SLACK, 1.0),
            (ROCK_SLACK, -1.0),
        ]
        .map(|(s, c)| self.place(x + a * (s * tx + c * tz), z + a * (s * tz - c * tx)));
        (0..2).all(|k| {
            let low = corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
            let high = corners
                .iter()
                .map(|c| c[k])
                .fold(f64::NEG_INFINITY, f64::max);
            low <= self.high[k] && high >= self.low[k]
        })
    }
}

#[cfg(test)]
mod tests {
    use euc_math::{DVec3, WorldPos};

    use super::*;
    use crate::{RiverPoint, WaterBody, WaterBodyId, WaterQuery, WaterShape, WaterWorld};

    /// A river with bends and rocks has these bits on every machine, a browser's too.
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_family = "wasm"), test)]
    fn the_same_bits_everywhere() {
        let points = [(0.0, 0.0), (40.0, 9.0), (85.0, -6.0), (130.0, 4.0)];
        let points = points.map(|(x, z)| RiverPoint {
            pos: WorldPos(DVec3::new(x, 8.0 - 0.03 * x, z)),
            width_m: 14.0,
            depth_m: 1.6,
            speed_mps: 1.7,
        });
        let mut world = WaterWorld::new(60).unwrap();
        let shape = WaterShape::River {
            points: points.to_vec(),
        };
        world.insert(WaterBodyId(1), WaterBody::new(shape)).unwrap();
        let rock = |x, z, radius_m| RiverRock { x, z, radius_m };
        let rocks = [
            rock(20.0, 5.0, 1.0),
            rock(44.0, 6.5, 0.6),
            rock(47.0, 10.0, 1.4),
            rock(90.0, -6.0, 2.5),
        ];
        world.set_rocks(WaterBodyId(1), &rocks).unwrap();
        // FNV-1a over the flow's bits.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut wet = 0;
        for i in 0..4_096u32 {
            let (u, v) = (f64::from(i % 128) + 0.37, f64::from(i / 128) * 0.7 - 10.1);
            let Some(s) = world.sample(WorldPos(DVec3::new(u, 0.0, v)), 7) else {
                continue;
            };
            wet += 1;
            for lane in [s.flow_mps.x, s.flow_mps.y, s.flow_mps.z] {
                hash = (hash ^ u64::from(lane.to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        assert!(wet > 2_000, "{wet}");
        assert_eq!(hash, 0x1f82_9f35_05e2_28f4, "{hash:#018x}");
    }
}
