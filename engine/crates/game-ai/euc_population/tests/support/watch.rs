//! What the traffic tests see of the cars: their bodies on the ground, and whether two touch. It
//! knows only the places of the fronts, not the lanes.
// Each test program uses some of it.
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};

use euc_nav::LaneGraph;

use super::{AgentId, TrafficFlow};

pub const CAR_M: f32 = 4.5;
const CAR_WIDTH_M: f64 = 1.8;

pub type P = (f64, f64);

/// What the tests see of the cars: where each front has been, and so where its body lies.
#[derive(Default)]
pub struct Watch {
    pub trails: BTreeMap<AgentId, VecDeque<P>>,
    /// Of cars that are not [`CAR_M`] long.
    pub lengths: BTreeMap<AgentId, f64>,
    /// Bodies are this much wider than [`CAR_WIDTH_M`].
    pub wider_m: f64,
    /// Ticks each car has stood without a break.
    pub stood: BTreeMap<AgentId, u32>,
    pub longest_stand: u32,
}

/// A box on the ground: its middle, the way it points and its half length.
#[derive(Clone, Copy)]
pub struct Slab {
    mid: P,
    dir: P,
    half: f64,
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn overlap(a: &Slab, b: &Slab, width_m: f64) -> bool {
    let d = (b.mid.0 - a.mid.0, b.mid.1 - a.mid.1);
    let w = width_m * 0.5;
    let reach = |s: &Slab, axis: P| {
        s.half * dot(s.dir, axis).abs() + w * dot((-s.dir.1, s.dir.0), axis).abs()
    };
    [a.dir, (-a.dir.1, a.dir.0), b.dir, (-b.dir.1, b.dir.0)]
        .iter()
        .all(|axis| dot(d, *axis).abs() < reach(a, *axis) + reach(b, *axis) - 0.01)
}

impl Watch {
    pub fn see(&mut self, g: &LaneGraph, flow: &TrafficFlow) {
        for id in flow.ids() {
            let pose = flow.pose(g, id).unwrap();
            let p = (pose.pos.0.x, pose.pos.0.z);
            let trail = self.trails.entry(id).or_insert_with(|| {
                // Where it was put it lies straight back along its lane.
                let f = (f64::from(pose.forward.x), f64::from(pose.forward.z));
                VecDeque::from([p, (p.0 - f.0 * 30.0, p.1 - f.1 * 30.0)])
            });
            let far = |a: P, b: P| dot((a.0 - b.0, a.1 - b.1), (a.0 - b.0, a.1 - b.1)) > 0.25;
            if trail.len() > 1 && !far(trail[1], p) {
                trail[0] = p;
            } else {
                trail.push_front(p);
            }
            trail.truncate(80);
            let stood = self.stood.entry(id).or_default();
            *stood = if pose.speed_mps < 0.1 { *stood + 1 } else { 0 };
            self.longest_stand = self.longest_stand.max(*stood);
        }
    }

    pub fn length(&self, id: AgentId) -> f64 {
        *self.lengths.get(&id).unwrap_or(&f64::from(CAR_M))
    }

    /// The body, from the front back along the way the front came.
    fn body(&self, id: AgentId) -> Vec<Slab> {
        let mut left = self.length(id);
        let mut out: Vec<Slab> = Vec::new();
        let trail = &self.trails[&id];
        let mut from = trail[0];
        let mut run = 0.0;
        for (i, p) in trail.iter().enumerate().skip(1) {
            let d = (from.0 - p.0, from.1 - p.1);
            run = dot(d, d).sqrt();
            // Slabs of about a metre follow a bend closely.
            if run >= left.min(1.0) || i + 1 == trail.len() {
                let half = run.min(left) * 0.5;
                let dir = (d.0 / run, d.1 / run);
                let mid = (from.0 - dir.0 * half, from.1 - dir.1 * half);
                out.push(Slab { mid, dir, half });
                left -= half * 2.0;
                from = (from.0 - dir.0 * half * 2.0, from.1 - dir.1 * half * 2.0);
                if left < 0.01 {
                    break;
                }
            }
        }
        // The last straight piece may be longer than a metre.
        if left > 0.01 && run > 0.0 {
            let last = *out.last().unwrap();
            let half = left * 0.5;
            let back = last.half + half;
            let mid = (
                last.mid.0 - last.dir.0 * back,
                last.mid.1 - last.dir.1 * back,
            );
            out.push(Slab { mid, half, ..last });
        }
        out
    }

    /// The first car that overlaps a box on the ground that does not move: its middle, the way it
    /// points and its half length. It is as wide as the cars.
    pub fn touches(&self, flow: &TrafficFlow, mid: P, dir: P, half: f64) -> Option<AgentId> {
        let fixed = Slab { mid, dir, half };
        flow.ids().find(|id| {
            let front = self.trails[id][0];
            (front.0 - mid.0).hypot(front.1 - mid.1) < half + self.length(*id) + CAR_WIDTH_M
                && (self.body(*id).iter()).any(|p| overlap(p, &fixed, CAR_WIDTH_M + self.wider_m))
        })
    }

    /// The first pair of cars that overlap.
    pub fn touching(&self, flow: &TrafficFlow) -> Option<(AgentId, AgentId)> {
        let mut near: Vec<(f64, AgentId)> =
            flow.ids().map(|id| (self.trails[&id][0].0, id)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, (x, a)) in near.iter().enumerate() {
            let pa = self.trails[a][0];
            let mut body = None;
            for (_, b) in near[i + 1..].iter().take_while(|(bx, _)| bx - x < 30.0) {
                let pb = self.trails[b][0];
                let d = (pa.0 - pb.0, pa.1 - pb.1);
                // Bodies further apart than their two lengths and a width cannot meet.
                let reach = self.length(*a) + self.length(*b) + CAR_WIDTH_M + self.wider_m;
                if dot(d, d) > reach * reach {
                    continue;
                }
                let one = body.get_or_insert_with(|| self.body(*a));
                let other = self.body(*b);
                if one.iter().any(|p| {
                    other
                        .iter()
                        .any(|q| overlap(p, q, CAR_WIDTH_M + self.wider_m))
                }) {
                    return Some((*a, *b));
                }
            }
        }
        None
    }
}
