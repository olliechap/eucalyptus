//! The XPBD step. A particle is four floats (the last is unused), and constraints come in blocks
//! of [`LANES`] that share no particle, so every loop is plain arithmetic a compiler turns into
//! vector code: no `unsafe`, no instruction set named, and the same result either way.

use euc_math::{Quat, Vec3, WorldPos};

use super::collide::{self, Placed};
use super::contact::SelfContact;
use super::{ClothCollider, ClothDesc};

/// Constraints and collisions are worked this many at a time.
pub(super) const LANES: usize = 8;
/// Long-range attachments per particle.
pub(super) const TETHERS: usize = 2;

/// Air density, kg/m³.
const AIR: f32 = 1.2;
/// The part of the drag that acts along the cloth instead of through it.
const SKIN_DRAG: f32 = 0.05;

pub(super) type Lanes = [f32; LANES];

/// A vector with a fourth, unused component.
pub(super) type P4 = [f32; 4];

pub(super) fn p4(v: Vec3) -> P4 {
    [v.x, v.y, v.z, 0.0]
}

pub(super) fn vec(p: P4) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

#[inline(always)]
fn add(a: P4, b: P4) -> P4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline(always)]
fn sub(a: P4, b: P4) -> P4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline(always)]
fn scale(a: P4, s: f32) -> P4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `(|d| - rest) / |d|` of each lane. A length is 0 only for an empty lane or particles pressed
/// together, and then the error has no direction and the result does nothing.
#[inline(always)]
fn errors(d: &[P4; LANES], rest: &Lanes) -> Lanes {
    let mut out = [0.0; LANES];
    for i in 0..LANES {
        let len = (d[i][0] * d[i][0] + d[i][1] * d[i][1] + d[i][2] * d[i][2]).sqrt();
        out[i] = (len - rest[i]) / (len + 1e-12);
    }
    out
}

/// Eight distance constraints that share no particle.
#[derive(Clone, Debug)]
pub(super) struct LinkBlock {
    pub a: [u16; LANES],
    pub b: [u16; LANES],
    pub rest: Lanes,
    pub wa: Lanes,
    pub wb: Lanes,
    /// The share of the error each end takes at the current substep length.
    ka: Lanes,
    kb: Lanes,
}

impl LinkBlock {
    pub fn empty(spare: u16) -> LinkBlock {
        LinkBlock {
            a: [spare; LANES],
            b: [spare; LANES],
            rest: [0.0; LANES],
            wa: [0.0; LANES],
            wb: [0.0; LANES],
            ka: [0.0; LANES],
            kb: [0.0; LANES],
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Links {
    pub blocks: Vec<LinkBlock>,
    pub compliance: f32,
}

impl Links {
    /// XPBD with one iteration: the multiplier starts at 0, so the correction is
    /// `C / (wa + wb + compliance / h²)` split by inverse mass.
    fn tune(&mut self, h: f32) {
        let soft = self.compliance / (h * h);
        for b in &mut self.blocks {
            for i in 0..LANES {
                let sum = b.wa[i] + b.wb[i];
                if sum > 0.0 {
                    b.ka[i] = b.wa[i] / (sum + soft);
                    b.kb[i] = b.wb[i] / (sum + soft);
                }
            }
        }
    }

    fn project(&self, p: &mut [P4]) {
        for block in &self.blocks {
            let mut d = [[0.0; 4]; LANES];
            for i in 0..LANES {
                d[i] = sub(p[block.b[i] as usize], p[block.a[i] as usize]);
            }
            let s = errors(&d, &block.rest);
            for i in 0..LANES {
                let (a, b) = (block.a[i] as usize, block.b[i] as usize);
                p[a] = add(p[a], scale(d[i], s[i] * block.ka[i]));
                p[b] = sub(p[b], scale(d[i], s[i] * block.kb[i]));
            }
        }
    }
}

/// Eight folds that share no particle. A fold is two triangles on an edge: in the flat rest shape
/// the edge crosses the line between the two far corners at one point, and `k` weighs the four
/// particles so that their sum is how far that point of the edge has come off that line. The sum
/// is linear in the particles, so it resists folding from flat, which the distance between the
/// far corners does not.
#[derive(Clone, Debug)]
pub(super) struct FoldBlock {
    pub at: [[u16; 4]; LANES],
    pub k: [[f32; 4]; LANES],
    pub w: [[f32; 4]; LANES],
    /// How far it is off in the rest shape: 0 for a flat sheet.
    pub rest: Lanes,
    /// Whether every `rest` is 0, which needs no lengths.
    pub flat: bool,
    /// The share of the error each corner takes at the current substep length.
    share: [[f32; 4]; LANES],
}

impl FoldBlock {
    pub fn empty(spare: u16) -> FoldBlock {
        FoldBlock {
            at: [[spare; 4]; LANES],
            k: [[0.0; 4]; LANES],
            w: [[0.0; 4]; LANES],
            rest: [0.0; LANES],
            flat: true,
            share: [[0.0; 4]; LANES],
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Folds {
    pub blocks: Vec<FoldBlock>,
    pub compliance: f32,
}

impl Folds {
    fn tune(&mut self, h: f32) {
        let soft = self.compliance / (h * h);
        for b in &mut self.blocks {
            for i in 0..LANES {
                let sum: f32 = (0..4).map(|c| b.w[i][c] * b.k[i][c] * b.k[i][c]).sum();
                if sum > 0.0 {
                    for c in 0..4 {
                        b.share[i][c] = b.w[i][c] * b.k[i][c] / (sum + soft);
                    }
                }
            }
        }
    }

    fn project(&self, p: &mut [P4]) {
        for block in &self.blocks {
            if block.flat {
                for i in 0..LANES {
                    let q = block.at[i].map(usize::from);
                    let at = q.map(|q| p[q]);
                    move_fold(p, q, at, fold_error(at, block.k[i]), block.share[i]);
                }
                continue;
            }
            let mut u = [[0.0; 4]; LANES];
            for ((u, at), k) in u.iter_mut().zip(&block.at).zip(&block.k) {
                *u = fold_error(at.map(|q| p[q as usize]), *k);
            }
            let s = errors(&u, &block.rest);
            for i in 0..LANES {
                let q = block.at[i].map(usize::from);
                move_fold(p, q, q.map(|q| p[q]), scale(u[i], s[i]), block.share[i]);
            }
        }
    }
}

#[inline(always)]
fn fold_error([a, b, c, d]: [P4; 4], k: [f32; 4]) -> P4 {
    add(
        add(scale(a, k[0]), scale(b, k[1])),
        add(scale(c, k[2]), scale(d, k[3])),
    )
}

#[inline(always)]
fn move_fold(p: &mut [P4], q: [usize; 4], at: [P4; 4], by: P4, share: [f32; 4]) {
    p[q[0]] = sub(at[0], scale(by, share[0]));
    p[q[1]] = sub(at[1], scale(by, share[1]));
    p[q[2]] = sub(at[2], scale(by, share[2]));
    p[q[3]] = sub(at[3], scale(by, share[3]));
}

/// `particle` stays within `length` of `anchor`; only the particle moves.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tether {
    pub particle: u16,
    pub anchor: u16,
    pub length: f32,
}

#[derive(Clone, Debug)]
struct Anchor {
    particle: u16,
    from: Vec3,
    to: Vec3,
}

#[derive(Clone, Debug)]
pub(super) struct Solver {
    /// Positions relative to the cloth's origin, at the start of the substep, and velocities.
    p: Vec<P4>,
    prev: Vec<P4>,
    v: Vec<P4>,
    normal: Vec<P4>,
    /// 1 for a particle that moves, 0 for an attached or spare one.
    free: Vec<f32>,
    /// Drag per m/s of air through the particle's area, per second.
    drag: Vec<f32>,
    stretch: Links,
    bend: Folds,
    tethers: Vec<Tether>,
    anchors: Vec<Anchor>,
    triangles: Vec<[u16; 3]>,
    itself: Option<SelfContact>,
    /// Particles that are the cloth's; the rest fill the last block.
    count: usize,
    tuned_h: f32,
    gravity: Vec3,
    damping: f32,
    thickness: f32,
    friction: f32,
}

impl Solver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        desc: &ClothDesc,
        stretch: Links,
        bend: Folds,
        tethers: Vec<Tether>,
        anchors: Vec<u16>,
        triangles: Vec<[u16; 3]>,
        itself: Option<SelfContact>,
        inv_mass: Vec<f32>,
        area: Vec<f32>,
    ) -> Solver {
        let len = inv_mass.len();
        let count = area.iter().take_while(|a| **a > 0.0).count();
        Solver {
            p: vec![[0.0; 4]; len],
            prev: vec![[0.0; 4]; len],
            v: vec![[0.0; 4]; len],
            normal: vec![[0.0; 4]; len],
            free: inv_mass
                .iter()
                .map(|w| if *w > 0.0 { 1.0 } else { 0.0 })
                .collect(),
            drag: inv_mass
                .iter()
                .zip(&area)
                .map(|(w, a)| 0.5 * AIR * desc.air_drag * a * w)
                .collect(),
            stretch,
            bend,
            tethers,
            anchors: anchors
                .into_iter()
                .map(|particle| Anchor {
                    particle,
                    from: Vec3::ZERO,
                    to: Vec3::ZERO,
                })
                .collect(),
            triangles,
            itself,
            count,
            tuned_h: 0.0,
            gravity: desc.gravity,
            damping: desc.damping,
            thickness: desc.thickness,
            friction: desc.friction,
        }
    }

    #[cfg(test)]
    pub fn blocks(&self) -> (&[LinkBlock], &[FoldBlock]) {
        (&self.stretch.blocks, &self.bend.blocks)
    }

    /// The massless particle that empty lanes point at.
    #[cfg(test)]
    pub fn spare(&self) -> u16 {
        (self.p.len() - 1) as u16
    }

    pub fn position(&self, i: usize) -> Vec3 {
        vec(self.p[i])
    }

    /// Puts particle `i` at `p`, still.
    pub fn place(&mut self, i: usize, p: Vec3) {
        self.p[i] = p4(p);
        self.v[i] = [0.0; 4];
    }

    /// Anchor `i` is at `to` already.
    pub fn jump_anchor(&mut self, i: usize, to: Vec3) {
        let a = &mut self.anchors[i];
        (a.from, a.to) = (to, to);
        self.p[a.particle as usize] = p4(to);
    }

    /// Anchor `i` reaches `to` at the end of the next step.
    pub fn aim_anchor(&mut self, i: usize, to: Vec3) {
        self.anchors[i].to = to;
    }

    pub fn shift(&mut self, by: Vec3) {
        for i in 0..self.count {
            self.p[i] = add(self.p[i], p4(by));
        }
        for a in &mut self.anchors {
            a.from += by;
            a.to += by;
        }
    }

    /// Turns the cloth about `from` and makes `from` the origin.
    pub fn carry(&mut self, from: Vec3, turn: Quat) {
        for i in 0..self.count {
            self.p[i] = p4(turn.rotate(vec(self.p[i]) - from));
            self.v[i] = p4(turn.rotate(vec(self.v[i])));
        }
    }

    pub fn step(
        &mut self,
        dt: f32,
        substeps: u32,
        wind: Vec3,
        colliders: &[ClothCollider],
        origin: WorldPos,
    ) {
        let h = dt / substeps as f32;
        if h.to_bits() != self.tuned_h.to_bits() {
            self.stretch.tune(h);
            self.bend.tune(h);
            self.tuned_h = h;
        }
        self.blow(dt, wind);
        if let Some(itself) = &mut self.itself {
            itself.find_pairs(&self.p, &self.v, dt);
        }
        for s in 1..=substeps {
            self.predict(h);
            let t = s as f32 / substeps as f32;
            for a in &self.anchors {
                self.p[a.particle as usize] = p4(a.from + (a.to - a.from) * t);
            }
            self.stretch.project(&mut self.p);
            self.bend.project(&mut self.p);
            self.pull_tethers();
            if let Some(itself) = &self.itself {
                itself.push_apart(&mut self.p, &mut self.prev, self.friction);
            }
            self.collide(h, dt * (1.0 - t), colliders, origin);
            self.find_velocities(h);
        }
        for a in &mut self.anchors {
            a.from = a.to;
        }
    }

    /// Air drag, once a tick: each particle's area pushes on the air through it along the cloth's
    /// normal, and a little along the cloth. Solved implicitly for the particle alone, so no wind
    /// can make it overshoot the air's own speed.
    fn blow(&mut self, dt: f32, wind: Vec3) {
        if self.drag.iter().all(|d| *d == 0.0) {
            return;
        }
        self.normal.fill([0.0; 4]);
        for t in &self.triangles {
            let [a, b, c] = t.map(usize::from);
            let pa = self.p[a];
            let (e, f) = (sub(self.p[b], pa), sub(self.p[c], pa));
            let n = [
                e[1] * f[2] - e[2] * f[1],
                e[2] * f[0] - e[0] * f[2],
                e[0] * f[1] - e[1] * f[0],
                0.0,
            ];
            for i in [a, b, c] {
                self.normal[i] = add(self.normal[i], n);
            }
        }
        for ((v, n), drag) in self.v.iter_mut().zip(&self.normal).zip(&self.drag) {
            if *drag == 0.0 {
                continue;
            }
            let (now, n) = (vec(*v), vec(*n));
            let n = n * (1.0 / (n.length() + 1e-20));
            let air = wind - now;
            let through = air.dot(n);
            let along = air - n * through;
            let kn = drag * through.abs() * dt;
            let kt = drag * SKIN_DRAG * along.length() * dt;
            *v = p4(now + n * (through * (kn / (1.0 + kn))) + along * (kt / (1.0 + kt)));
        }
    }

    fn predict(&mut self, h: f32) {
        let keep = 1.0 / (1.0 + self.damping * h);
        let g = p4(self.gravity * h);
        self.prev.copy_from_slice(&self.p);
        for ((p, v), free) in self.p.iter_mut().zip(&self.v).zip(&self.free) {
            *p = add(*p, scale(add(*v, g), keep * h * free));
        }
    }

    fn find_velocities(&mut self, h: f32) {
        let rate = 1.0 / h;
        for ((p, prev), v) in self.p.iter().zip(&self.prev).zip(&mut self.v) {
            *v = scale(sub(*p, *prev), rate);
        }
    }

    fn pull_tethers(&mut self) {
        for t in &self.tethers {
            let (i, a) = (t.particle as usize, self.p[t.anchor as usize]);
            let d = sub(self.p[i], a);
            let sq = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if sq > t.length * t.length {
                self.p[i] = add(a, scale(d, t.length / sq.sqrt()));
            }
        }
    }

    /// `before_end` is how long until the tick's end, when the colliders are at their poses.
    fn collide(&mut self, h: f32, before_end: f32, colliders: &[ClothCollider], origin: WorldPos) {
        if colliders.is_empty() {
            return;
        }
        let (min, max) = collide::bounds(&self.p);
        for c in colliders {
            let at = c.position.relative_to(origin) - c.velocity * before_end;
            let placed = Placed::new(c, at, self.thickness);
            if !placed.may_touch(min, max) {
                continue;
            }
            placed.push_out(
                &mut self.p,
                &mut self.prev,
                &self.free,
                self.friction,
                c.velocity * h,
            );
        }
    }
}
