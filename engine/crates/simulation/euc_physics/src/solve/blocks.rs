//! Contacts while a tick is solved, four manifolds at a time.
//!
//! **Colours.** Manifolds are put in blocks of which no two share a body that moves, so that solving four at once
//! gives what one after another would. Each takes the first colour that neither of its bodies has yet, those with a fixed
//! body from colours of their own that come after the others, so that the ground has the last word. A colour goes by what
//! is in a manifold's own island and nothing else, and no lane of a block looks at another. So an island gives the same
//! bits whichever others are solved with it.

use euc_math::Vec3;

use super::contact::{Manifold, Round};
use super::motion::{Body, Motion, Speed};
use super::wide::{each_lane, Mask, Turn, F, LANES, V};
use super::Soft;

/// The speeds of the two bodies of each lane.
type Two = [[V; 2]; 2];

/// A push on two bodies, forward on the second and back on the first: the turning that comes with it about each centre, and what
/// each body makes of that.
#[derive(Clone, Copy, Default)]
struct Lever {
    arms: [V; 2],
    turns: [V; 2],
}

/// The direction of a push, and what each body makes of that.
#[derive(Clone, Copy, Default)]
struct Line {
    along: V,
    moves: [V; 2],
}

/// One contact point of each lane.
#[derive(Clone, Copy, Default)]
struct Normal {
    lever: Lever,
    /// 0 in a lane that has no such point, which so pushes nothing.
    mass: F,
    /// 1 where there is one, and 0 where not.
    is_here: F,
    impulse: F,
    /// How far apart the surfaces are now.
    gap: F,
    /// How fast the bodies met here this substep.
    met: F,
    /// What it pushed as the substep began, and in the whole of one that began without.
    began: F,
    last: F,
    most: F,
    total: F,
    /// How fast they met in that one.
    speed: F,
    /// How far from the middle it presses, for the twist.
    reach: F,
    /// From each body's centre to its point under the surface, as the tick began.
    arms: [V; 2],
    round: Rounds,
    /// The gap less what the arms make of it, so that it can be worked out from where they are.
    apart: F,
}

/// What is round about each body at a point.
#[derive(Clone, Copy, Default)]
struct Rounds {
    radius: [F; 2],
    axis: [V; 2],
}

impl Rounds {
    const NONE: Rounds = Rounds {
        radius: [F::ZERO; 2],
        axis: [V::ZERO; 2],
    };
}

impl Normal {
    const NONE: Normal = Normal {
        lever: Lever::NONE,
        mass: F::ZERO,
        is_here: F::ZERO,
        impulse: F::ZERO,
        gap: F::ZERO,
        met: F::ZERO,
        began: F::ZERO,
        last: F::ZERO,
        most: F::ZERO,
        total: F::ZERO,
        speed: F::ZERO,
        reach: F::ZERO,
        arms: [V::ZERO; 2],
        round: Rounds::NONE,
        apart: F::ZERO,
    };
}

/// Four manifolds that share no body that moves.
#[derive(Clone)]
struct Block {
    /// Which they are.
    manifolds: [u32; LANES],
    lanes: usize,
    /// Where each lane's bodies are read from, and written to: the spare one, for a body that nothing moves.
    from: [[u32; LANES]; 2],
    to: [[u32; LANES]; 2],
    /// The most points of any lane.
    count: usize,
    is_round: bool,
    /// Whether each lane's first body is fixed and at rest, as the ground is, for which there is less to do. What does is told
    /// so by `STILL`.
    is_still: bool,
    normal: Line,
    friction: F,
    points: [Normal; 4],
    /// Friction along two directions across the normal, at the middle.
    across: [Line; 2],
    slides: [Lever; 2],
    /// The inverse of how easily the bodies slide along those: its two ends and its middle.
    drag_mass: [F; 3],
    /// A mass no greater than either way's.
    loose: F,
    drag: [F; 2],
    about: Lever,
    twist_mass: F,
    twist: F,
    /// The middle of the patch, from each centre as the tick began.
    middle: [V; 2],
    round: Rounds,
    /// The line that a round body lies along, as the tick began, or zero for none, and whether that is the second body.
    line: V,
    is_second: Mask,
    /// Each body's inverse mass.
    light: [V; 2],
    restitution: F,
    roll: F,
    /// Twice the energy that the points took in this substep, if they bounce.
    owed: F,
}

/// Two unit directions square to the unit `n` and each other, the same for the same `n`.
fn across(n: V) -> [V; 2] {
    let is_x = F::all(0.57).above(n.x.abs());
    let one = |is: Mask| is.keep(F::ONE);
    let axis = V {
        x: one(is_x),
        y: F::ONE - one(is_x),
        z: F::ZERO,
    };
    let a = n.cross(axis).unit();
    [a, n.cross(a)]
}

/// From where two bodies touch along `n`, to the point of each that turns with it. `axes` is how those of what is round lie now.
#[inline(always)]
fn under(n: V, radius: &[F; 2], axes: [V; 2]) -> [V; 2] {
    let out = |i: usize| (n - axes[i] * axes[i].dot(n)).unit() * radius[i];
    [-out(0), out(1)]
}

#[inline(always)]
fn plus([a, b]: [V; 2], [c, d]: [V; 2]) -> [V; 2] {
    [a + c, b + d]
}

#[inline(always)]
fn minus([a, b]: [V; 2], [c, d]: [V; 2]) -> [V; 2] {
    [a - c, b - d]
}

/// How the bodies of a block turn: their inverse inertia, by columns.
type Inertia = [[V; 3]; 2];

impl Lever {
    const NONE: Lever = Lever {
        arms: [V::ZERO; 2],
        turns: [V::ZERO; 2],
    };

    #[inline(always)]
    fn new<const STILL: bool>(inertia: &Inertia, arms: [V; 2]) -> Lever {
        let turn = |i: usize| {
            let [x, y, z] = inertia[i];
            x * arms[i].x + y * arms[i].y + z * arms[i].z
        };
        Lever {
            arms,
            turns: [if STILL { V::ZERO } else { turn(0) }, turn(1)],
        }
    }

    #[inline(always)]
    fn along<const STILL: bool>(inertia: &Inertia, arms: [V; 2], along: V) -> Lever {
        Lever::new::<STILL>(inertia, arms.map(|arm| arm.cross(along)))
    }

    /// How fast the bodies turn apart along it.
    #[inline(always)]
    fn speed<const STILL: bool>(&self, [a, b]: &Two) -> F {
        let second = b[1].dot(self.arms[1]);
        match STILL {
            true => second,
            false => second - a[1].dot(self.arms[0]),
        }
    }

    #[inline(always)]
    fn give<const STILL: bool>(&self, [a, b]: &mut Two, impulse: F) {
        if !STILL {
            a[1] -= self.turns[0] * impulse;
        }
        b[1] += self.turns[1] * impulse;
    }

    /// How fast an impulse of 1 along `other` makes them turn along this.
    #[inline(always)]
    fn from<const STILL: bool>(&self, other: &Lever) -> F {
        let second = self.arms[1].dot(other.turns[1]);
        match STILL {
            true => second,
            false => self.arms[0].dot(other.turns[0]) + second,
        }
    }

    fn pick(is: Mask, yes: &Lever, no: &Lever) -> Lever {
        let two = |yes: [V; 2], no: [V; 2]| [0, 1].map(|i| is.pick_v(yes[i], no[i]));
        Lever {
            arms: two(yes.arms, no.arms),
            turns: two(yes.turns, no.turns),
        }
    }
}

impl Line {
    const NONE: Line = Line {
        along: V::ZERO,
        moves: [V::ZERO; 2],
    };

    fn new(along: V, light: &[V; 2]) -> Line {
        Line {
            along,
            moves: light.map(|l| l.each(along)),
        }
    }

    #[inline(always)]
    fn speed<const STILL: bool>(&self, [a, b]: &Two) -> F {
        match STILL {
            true => b[0].dot(self.along),
            false => (b[0] - a[0]).dot(self.along),
        }
    }

    #[inline(always)]
    fn give<const STILL: bool>(&self, [a, b]: &mut Two, impulse: F) {
        if !STILL {
            a[0] -= self.moves[0] * impulse;
        }
        b[0] += self.moves[1] * impulse;
    }

    fn from(&self, other: &Line) -> F {
        (other.moves[0] + other.moves[1]).dot(self.along)
    }
}

/// The length of `v`, which may be too long to square.
#[inline(always)]
fn length(v: [F; 2]) -> F {
    let most = v[0].abs().max(v[1].abs());
    let by = most.inverse();
    let [x, y] = v.map(|v| v * by);
    most * (x * x + y * y).sqrt()
}

/// How much what bodies rock on brakes them. See [`super::Settings`].
#[derive(Clone, Copy)]
pub(super) struct Brake {
    rock: F,
    /// The unit direction of gravity.
    down: V,
}

impl Brake {
    pub fn new(settings: &super::Settings) -> Brake {
        Brake {
            rock: F::all(settings.rock_brake),
            down: V::of([settings.gravity.normalize_or_zero(); LANES]),
        }
    }
}

/// How the overlaps of a pass are held: how fast they are pushed out at the most, and by what spring.
#[derive(Clone, Copy)]
struct Hold {
    rate: F,
    /// How much faster for each metre past [`DEEP`].
    deep: F,
    most: F,
    mass: F,
    give: F,
    /// Whether what bounces is stopped here only if it met as it moved, for it is to bounce once it is there and not before.
    waits: Mask,
}

impl Block {
    const BLANK: Block = Block {
        manifolds: [0; LANES],
        lanes: 0,
        from: [[0; LANES]; 2],
        to: [[0; LANES]; 2],
        count: 0,
        is_round: false,
        is_still: false,
        normal: Line::NONE,
        friction: F::ZERO,
        points: [Normal::NONE; 4],
        across: [Line::NONE; 2],
        slides: [Lever::NONE; 2],
        drag_mass: [F::ZERO; 3],
        loose: F::ZERO,
        drag: [F::ZERO; 2],
        about: Lever::NONE,
        twist_mass: F::ZERO,
        twist: F::ZERO,
        middle: [V::ZERO; 2],
        round: Rounds::NONE,
        line: V::ZERO,
        is_second: Mask::NONE,
        light: [V::ZERO; 2],
        restitution: F::ZERO,
        roll: F::ZERO,
        owed: F::ZERO,
    };

    /// Which bodies a blank one has and how many points.
    fn name(&mut self, rows: &[Order], manifolds: &[Manifold], bodies: &[Body]) {
        let spare = bodies.len() as u32;
        (self.from, self.to) = ([[spare; LANES]; 2], [[spare; LANES]; 2]);
        self.lanes = rows.len();
        self.is_still = rows.iter().all(|row| {
            let first = &bodies[manifolds[row.manifold as usize].bodies[0] as usize];
            first.is_fixed() && first.linear == Vec3::ZERO && first.angular == Vec3::ZERO
        });
        for (lane, row) in rows.iter().enumerate() {
            let m = &manifolds[row.manifold as usize];
            self.manifolds[lane] = row.manifold;
            self.count = self.count.max(m.count);
            for (side, b) in m.bodies.iter().enumerate() {
                self.from[side][lane] = *b;
                if !bodies[*b as usize].is_fixed() {
                    self.to[side][lane] = *b;
                }
            }
        }
    }

    /// Takes in its manifolds.
    #[inline(always)]
    fn fill(&mut self, manifolds: &[Manifold], bodies: &[Body], motions: &[Motion]) {
        let mut second = [false; LANES];
        let mut drag = V::ZERO;
        let mut half = [[F::ZERO; 2]; 4];
        let mut half_middle = [F::ZERO; 2];
        for lane in 0..self.lanes {
            let m = &manifolds[self.manifolds[lane] as usize];
            let centres = m.bodies.map(|b| bodies[b as usize].centre);
            for (side, b) in m.bodies.iter().enumerate() {
                self.light[side].set(lane, motions[*b as usize].inverse_mass);
            }
            self.normal.along.set(lane, m.normal);
            (self.friction.0[lane], self.restitution.0[lane]) = (m.friction, m.restitution);
            self.roll.0[lane] = m.roll;
            self.twist.0[lane] = m.twist;
            drag.set(lane, m.drag);

            // The middle of where it was pressed, or of its nearest points when it was not.
            let points = &m.points[..m.count];
            let pressed: f32 = points.iter().map(|p| p.impulse).sum();
            let nearest = points.iter().map(|p| p.gap).fold(f32::INFINITY, f32::min);
            let (mut middle, mut gap, mut whole) = (Vec3::ZERO, 0.0, 0.0);
            for p in points {
                let share = match pressed > 0.0 {
                    true => p.impulse,
                    false => f32::from(u8::from(p.gap <= nearest + NEAR)),
                };
                middle += (p.place - points[0].place) * share;
                gap += p.gap * share;
                whole += share;
            }
            let by = super::inverse(whole);
            let middle = points[0].place + middle * by;
            let half_of = |r: &Round, gap: f32| if r.radius > 0.0 { gap * 0.5 } else { 0.0 };
            for (k, (p, to)) in points.iter().zip(&mut self.points).enumerate() {
                (to.impulse.0[lane], to.began.0[lane]) = (p.impulse, p.impulse);
                (to.gap.0[lane], to.is_here.0[lane]) = (p.gap, 1.0);
                to.reach.0[lane] = (p.place - middle).length();
                for side in 0..2 {
                    to.arms[side].set(lane, p.place - centres[side]);
                    half[k][side].0[lane] = half_of(&p.round[side], p.gap);
                }
                self.is_round |= to.round.set(lane, &p.round);
            }
            let round = &points[0].round;
            self.round.set(lane, round);
            for side in 0..2 {
                self.middle[side].set(lane, middle - centres[side]);
                half_middle[side].0[lane] = half_of(&round[side], gap * by);
            }
            if let Some(side) = round.iter().position(|r| r.radius > 0.0) {
                second[lane] = side == 1;
                self.line.set(lane, line(m, side));
            }
        }
        self.is_second = Mask::of(second);
        let n = self.normal.along;
        let light = self.light;
        self.normal = Line::new(n, &light);
        self.across = across(n).map(|t| Line::new(t, &light));
        self.drag = self.across.map(|t| drag.dot(t.along));
        // From halfway between the surfaces to the points that turn with the bodies.
        let deep = |round: &Rounds, half: [F; 2]| {
            let [a, b] = under(n, &round.radius, round.axis);
            ([a - n * half[0], b + n * half[1]], [a, b])
        };
        let mut cores = [[V::ZERO; 2]; 4];
        for (k, p) in self.points[..self.count].iter_mut().enumerate() {
            let (to, core) = deep(&p.round, half[k]);
            p.arms = plus(p.arms, to);
            p.apart = p.gap - (p.arms[1] - p.arms[0]).dot(n) + (core[1] - core[0]).dot(n);
            cores[k] = core;
        }
        let (to, core) = deep(&self.round, half_middle);
        self.middle = plus(self.middle, to);

        let inertia = self.inertia(motions);
        let middle = minus(self.middle, core);
        self.push_by::<false>(Mask::ALL, &inertia, middle, self.line, |k, p| {
            minus(p.arms, cores[k])
        });
        let two = self.speeds::<false>(|b| {
            bodies.get(b).map_or(Speed::NONE, |b| Speed {
                linear: b.linear,
                angular: b.angular,
            })
        });
        for p in &mut self.points[..self.count] {
            p.speed = self.normal.speed::<false>(&two) + p.lever.speed::<false>(&two);
        }
    }

    fn inertia(&self, motions: &[Motion]) -> Inertia {
        self.from.map(|from| {
            let of = each_lane(&from, |b| &motions[b as usize].inverse_inertia.0);
            [0, 1, 2].map(|column| V::of(each_lane(&of, |i| i[column])))
        })
    }

    /// Works out what the pushes of the lanes in `is` do to the bodies. `arms` gives each point's, from the centres, `middle` those of
    /// friction, and `line` is what a round body lies along.
    #[inline(always)]
    fn push_by<const STILL: bool>(
        &mut self,
        is: Mask,
        inertia: &Inertia,
        middle: [V; 2],
        line: V,
        arms: impl Fn(usize, &Normal) -> [V; 2],
    ) {
        let n = self.normal.along;
        let straight = self.normal.from(&self.normal);
        for (k, p) in self.points[..self.count].iter_mut().enumerate() {
            let lever = Lever::along::<STILL>(inertia, arms(k, p), n);
            let mass = (straight + lever.from::<STILL>(&lever)).inverse() * p.is_here;
            p.mass = is.pick(mass, p.mass);
            p.lever = Lever::pick(is, &lever, &p.lever);
        }
        let slides = self
            .across
            .map(|t| Lever::along::<STILL>(inertia, middle, t.along));
        let k = [(0, 0), (0, 1), (1, 1)].map(|(i, j)| {
            self.across[i].from(&self.across[j]) + slides[i].from::<STILL>(&slides[j])
        });
        // In shares of the whole, for the products of very heavy bodies' would be lost.
        let loose = (k[0] + k[2]).inverse();
        let [p, q, r] = k.map(|k| k * loose);
        let det = p * r - q * q;
        let by = det.inverse();
        // Else they slide one way only, as bodies held to a plane do, and that way has all of it.
        let is_wide = det.above(F::all(LOST));
        let mass = [(r * by, p), (-q * by, q), (p * by, r)];
        for (to, (yes, no)) in self.drag_mass.iter_mut().zip(mass) {
            *to = is.pick(is_wide.pick(yes, no) * loose, *to);
        }
        self.loose = is.pick(loose, self.loose);
        for (to, slide) in self.slides.iter_mut().zip(&slides) {
            *to = Lever::pick(is, slide, to);
        }
        // What a patch's twist is about: the normal, or for a round body that lies along a line, what of the normal is
        // square to that line. Else the twist takes some of the spin that it rolls with, and it steers.
        let about = Lever::new::<STILL>(inertia, [(n - line * line.dot(n)).unit(); 2]);
        self.twist_mass = is.pick(about.from::<STILL>(&about).inverse(), self.twist_mass);
        self.about = Lever::pick(is, &about, &self.about);
    }

    #[inline(always)]
    fn speeds<const STILL: bool>(&self, of: impl Fn(usize) -> Speed) -> Two {
        let two = |side: usize| {
            let of = each_lane(&self.from[side], |b| of(b as usize));
            [
                V::of(each_lane(&of, |s| s.linear)),
                V::of(each_lane(&of, |s| s.angular)),
            ]
        };
        [if STILL { [V::ZERO; 2] } else { two(0) }, two(1)]
    }

    #[inline(always)]
    fn take<const STILL: bool>(&self, speeds: &[Speed]) -> Two {
        self.speeds::<STILL>(|b| speeds[b])
    }

    #[inline(always)]
    fn put<const STILL: bool>(&self, speeds: &mut [Speed], two: &Two) {
        for (to, [linear, angular]) in self.to.iter().zip(two).skip(usize::from(STILL)) {
            for (lane, b) in to.iter().enumerate() {
                speeds[*b as usize] = Speed {
                    linear: linear.lane(lane),
                    angular: angular.lane(lane),
                };
            }
        }
    }

    fn warm_start<const STILL: bool>(
        &self,
        speeds: &mut [Speed],
        motions: &[Motion],
        brake: &Brake,
    ) {
        let mut two = self.take::<STILL>(speeds);
        self.brake::<STILL>(&mut two, motions, brake);
        for p in &self.points[..self.count] {
            self.normal.give::<STILL>(&mut two, p.impulse);
            p.lever.give::<STILL>(&mut two, p.impulse);
        }
        for i in 0..2 {
            self.across[i].give::<STILL>(&mut two, self.drag[i]);
            self.slides[i].give::<STILL>(&mut two, self.drag[i]);
        }
        self.about.give::<STILL>(&mut two, self.twist);
        self.put::<STILL>(speeds, &two);
    }

    /// Slows what rolls on the other, or rocks on an edge of it, by how hard they pressed last.
    #[inline(always)]
    fn brake<const STILL: bool>(&self, two: &mut Two, motions: &[Motion], brake: &Brake) {
        let n = self.normal.along;
        let turn = if STILL {
            two[1][1]
        } else {
            two[1][1] - two[0][1]
        };
        let tilt = turn - n * turn.dot(n);
        let square = tilt.dot(tilt);
        // What is under it is not braked, and that is nearly all that lies in a heap.
        let least = if self.is_round { STEADY } else { FROM };
        let does = square.above(F::all(least * least));
        if does.any() {
            let speed = square.sqrt();
            let tilt = tilt * speed.inverse();
            self.brake_tilt::<STILL>(two, motions, brake, does, tilt, speed);
        }
    }

    /// `tilt` is the unit direction that they turn about, and `speed` how fast.
    #[inline(never)]
    fn brake_tilt<const STILL: bool>(
        &self,
        two: &mut Two,
        motions: &[Motion],
        brake: &Brake,
        does: Mask,
        tilt: V,
        speed: F,
    ) {
        let n = self.normal.along;
        let mut pressed = F::ZERO;
        let mut arms = [V::ZERO; 2];
        let mut points = F::ZERO;
        for p in &self.points[..self.count] {
            pressed += p.impulse;
            points += p.impulse.above(F::ZERO).keep(F::ONE);
            for (all, arm) in arms.iter_mut().zip(p.arms) {
                *all += arm * p.impulse;
            }
        }
        // How hard they are pushed back from the way that each turns, as while its centre goes up. What falls is left alone, or it would
        // hang in the air before it tips over. What is fixed has no say.
        let back = |i: usize| {
            let moves = self.light[i].dot(self.light[i]).above(F::ZERO);
            let push = -tilt.dot(arms[i].cross(n));
            moves.pick(push.max(F::ZERO), F::all(f32::INFINITY))
        };
        let radius = (self.round.radius[0].inverse() + self.round.radius[1].inverse()).inverse();
        // What stands on a face, or leans on three corners, does not tip, and to brake it would only disturb what holds it. Nor does what
        // is pushed from the side, as a car by another.
        let stands = n.dot(brake.down).abs().above(F::all(UPRIGHT));
        let tips = stands & !points.above(F::all(2.0));
        let slower = (F::all(QUICK) * speed.inverse()).min(F::ONE);
        let rocks = tips.keep(back(0).min(back(1)) * brake.rock * slower);
        let most = radius
            .above(F::ZERO)
            .pick(pressed * radius * self.roll, rocks);
        let from = radius.above(F::ZERO).pick(F::ZERO, F::all(FROM));
        let most = most
            * ((speed - from) * F::all(1.0 / SLOW))
                .max(F::ZERO)
                .min(F::ONE);
        let inertia = self.inertia(motions);
        let lever = Lever::new::<STILL>(&inertia, [tilt; 2]);
        let whole = lever.from::<STILL>(&lever).inverse() * speed;
        lever.give::<STILL>(two, -does.keep(most.min(whole)));
    }

    /// Works out the gaps again from where the bodies are.
    fn look<const STILL: bool>(&mut self, motions: &[Motion]) {
        let n = self.normal.along;
        let of = [0, 1].map(|side| each_lane(&self.from[side], |b| &motions[b as usize]));
        let [a, b] = of.map(|m| V::of(each_lane(&m, |m| m.moved)));
        let turns = of.map(|m| Turn::of(each_lane(&m, |m| m.turn)));
        let apart = (b - a).dot(n);
        // The normal as each body sees it, for the arms turn with their bodies.
        let sees = |t: Turn| t.back().turned(n);
        let seen = [if STILL { n } else { sees(turns[0]) }, sees(turns[1])];
        let is_turned: [bool; LANES] = std::array::from_fn(|i| of.iter().any(|m| m[i].is_turned));
        let is_turned = Mask::of(is_turned);
        if is_turned.any() {
            let inertia = self.inertia(motions);
            let is_round = self.is_round;
            let arms = |arms: &[V; 2], round: &Rounds| {
                let first = if STILL {
                    arms[0]
                } else {
                    turns[0].turned(arms[0])
                };
                let now = [first, turns[1].turned(arms[1])];
                if !is_round {
                    return now;
                }
                let axes = [0, 1].map(|i| turns[i].turned(round.axis[i]));
                minus(now, under(n, &round.radius, axes))
            };
            let middle = arms(&self.middle, &self.round);
            let line = Turn::pick(self.is_second, turns[1], turns[0]).turned(self.line);
            self.push_by::<STILL>(is_turned, &inertia, middle, line, |_, p| {
                arms(&p.arms, &p.round)
            });
        }
        for p in &mut self.points[..self.count] {
            p.gap = p.apart + apart + p.arms[1].dot(seen[1]) - p.arms[0].dot(seen[0]);
            if self.is_round {
                // The way out to the surface changes only as an axis tips.
                let [a, b] = under_seen(seen, &p.round);
                p.gap -= a + b;
            }
        }
    }

    /// The push of each point: where they are apart, what stops the bodies when the gap is closed, and else by `hold`.
    #[inline(always)]
    fn press<const STILL: bool>(
        &mut self,
        two: &mut Two,
        per_second: F,
        hold: &Hold,
        mut is_on: Mask,
    ) {
        // A hard knock is shared out among the points before friction sees it, or the first of them would spin the
        // body and send it off sideways.
        let bounces = self.restitution.above(F::ZERO);
        let is_bouncy = bounces.any();
        let waits = bounces & hold.waits;
        for _ in 0..SWEEPS {
            let mut is_hard = F::ZERO;
            for p in &mut self.points[..self.count] {
                let is_open = p.gap.above(F::ZERO);
                let deep = hold.deep * (p.gap + F::all(DEEP)).min(F::ZERO);
                let want = is_open.pick(
                    waits.pick(F::ZERO, p.gap * per_second),
                    (hold.rate * p.gap + deep).max(-hold.most),
                );
                let mass = p.mass * is_open.pick(F::ONE, hold.mass);
                let was = p.impulse;
                let give = is_open.pick(F::ZERO, hold.give) * was;
                let speed = self.normal.speed::<STILL>(two) + p.lever.speed::<STILL>(two);
                p.met = is_on.pick(p.met.min(speed), p.met);
                let now = (was - mass * (speed + want) - give).max(F::ZERO);
                let is_far = waits & is_open & !was.above(F::ZERO);
                p.impulse = (is_on & !is_far).pick(now, was);
                p.most = p.most.max(p.impulse);
                let more = p.impulse - was;
                self.normal.give::<STILL>(two, more);
                p.lever.give::<STILL>(two, more);
                if is_bouncy {
                    let is_new = !p.began.above(F::ZERO);
                    let took = more
                        * (speed + self.normal.speed::<STILL>(two) + p.lever.speed::<STILL>(two));
                    self.owed -= is_new.keep(took);
                }
                is_hard = is_hard.max(more.abs() - p.mass * F::all(HARD));
            }
            is_on = is_on & is_hard.above(F::ZERO);
            if !is_on.any() {
                break;
            }
        }
    }

    /// Friction in the lanes that are on, by how hard the points press as yet. Gives the most
    /// that it may be, and the lanes that slide.
    #[inline(always)]
    fn rub<const STILL: bool>(&mut self, two: &mut Two, is_on: Mask) -> (F, Mask) {
        let (mut pressed, mut turning) = (F::ZERO, F::ZERO);
        for p in &self.points[..self.count] {
            pressed += p.impulse;
            turning += p.impulse * p.reach;
        }
        let slip = self.friction * pressed;
        let most = slip;
        let [u, v] =
            [0, 1].map(|i| self.across[i].speed::<STILL>(two) + self.slides[i].speed::<STILL>(two));
        let [p, q, r] = self.drag_mass;
        let was = self.drag;
        let stuck = [was[0] - (p * u + q * v), was[1] - (q * u + r * v)];
        // Else it slides, against the way it goes: whatever the arms make easier to move.
        let slid = [was[0] - self.loose * u, was[1] - self.loose * v];
        let size = length(slid);
        let by = size.above(most).pick(most * size.inverse(), F::ONE);
        let is_sliding = length(stuck).above(most);
        for i in 0..2 {
            let drag = is_sliding.pick(slid[i] * by, stuck[i]);
            self.drag[i] = is_on.pick(drag, was[i]);
            let more = self.drag[i] - was[i];
            self.across[i].give::<STILL>(two, more);
            self.slides[i].give::<STILL>(two, more);
        }
        let most = self.friction * turning;
        let was = self.twist;
        let twist = was - self.twist_mass * self.about.speed::<STILL>(two);
        self.twist = is_on.pick(twist.max(-most).min(most), was);
        self.about.give::<STILL>(two, self.twist - was);
        (slip, is_sliding)
    }

    #[inline(always)]
    fn push_out<const STILL: bool>(&mut self, speeds: &mut [Speed], rate: F, hold: &Hold) {
        let mut two = self.take::<STILL>(speeds);
        self.press::<STILL>(&mut two, rate, hold, Mask::ALL);
        self.rub::<STILL>(&mut two, Mask::ALL);
        self.put::<STILL>(speeds, &two);
    }

    #[cold]
    #[inline(never)]
    fn hold_again<const STILL: bool>(&mut self, two: &mut Two, rate: F, hold: &Hold, is_on: Mask) {
        self.rub::<STILL>(two, is_on);
        self.press::<STILL>(two, rate, hold, is_on);
    }

    #[inline(always)]
    fn hold<const STILL: bool>(&mut self, speeds: &mut [Speed], rate: F, hold: &Hold) {
        let mut two = self.take::<STILL>(speeds);
        let (was, is_sliding) = self.rub::<STILL>(&mut two, Mask::ALL);
        self.press::<STILL>(&mut two, rate, hold, Mask::ALL);
        // Friction went by a push that has changed since: what was stopped only now rubbed too little, and what was
        // being pushed out too much.
        let little = self.points[0].mass * F::all(LITTLE);
        let mut now = little;
        for p in &self.points[..self.count] {
            now += self.friction * p.impulse;
        }
        let [u, v] = self.drag;
        let is_too_much = (u * u + v * v).above(now * now);
        let is_too_little = is_sliding & now.above(was + little + little);
        let is_wrong = !(!is_too_much & !is_too_little);
        if is_wrong.any() {
            self.hold_again::<STILL>(&mut two, rate, hold, is_wrong);
        }
        self.put::<STILL>(speeds, &two);
    }

    /// Ends a substep. See [`Blocks::tally`].
    fn tally(&mut self, knock: f32, began: &[Speed], brought: &[Speed]) {
        let knock = F::all(-knock);
        let points = &mut self.points[..self.count];
        let is_met = points
            .iter()
            .fold(F::ZERO, |most, p| most.max(knock - p.met));
        let brought = is_met.above(F::ZERO).any().then(|| {
            let [a, b] = self.take::<false>(began);
            let [c, d] = self.take::<false>(brought);
            [minus(c, a), minus(d, b)]
        });
        for p in &mut self.points[..self.count] {
            p.total += p.impulse;
            let is_new = !p.began.above(F::ZERO);
            p.last = is_new.keep(p.impulse);
            if let Some(brought) = &brought {
                let own = (self.normal.speed::<false>(brought) + p.lever.speed::<false>(brought))
                    .min(F::ZERO);
                let is_knock = knock.above(p.met) & knock.above(p.met - own);
                p.impulse = is_knock.pick(p.impulse.min(p.began), p.impulse);
            }
            p.began = p.impulse;
            p.speed = is_new.keep(p.met);
            p.met = F::ZERO;
        }
    }

    /// Gives what met faster than `least` this substep back its share of the push that stopped it. All points of a patch
    /// share alike, and get that share of the energy that they took and no more: how hard each was pushed is not
    /// settled to the last and the bodies turned meanwhile, so the same push again could give more.
    /// What was pressed already as the substep began does not bounce, or a stack would jump at every push on it.
    fn bounce(&mut self, speeds: &mut [Speed], least: f32) {
        let may = self.restitution.above(F::ZERO);
        if !may.any() {
            return;
        }
        let points = self.points[..self.count].iter();
        let fastest = points.fold(F::ZERO, |most, p| most.max(-p.speed));
        let does = fastest.at_least(F::all(least)) & may;
        if does.any() {
            self.give_back(speeds, does);
        }
        self.owed = F::ZERO;
    }

    fn give_back(&mut self, speeds: &mut [Speed], does: Mask) {
        let was = self.take::<false>(speeds);
        let mut two = was;
        for p in &self.points[..self.count] {
            self.normal.give::<false>(&mut two, p.last);
            p.lever.give::<false>(&mut two, p.last);
        }
        let speed = |two: &Two| {
            let points = self.points[..self.count].iter();
            points.fold(F::ZERO, |all, p| {
                all + p.last * (self.normal.speed::<false>(two) + p.lever.speed::<false>(two))
            })
        };
        // A share `s` of the whole push gives `s * now + s * s * ease / 2`.
        let now = speed(&was);
        let ease = speed(&two) - now;
        let most = self.restitution * self.restitution * self.owed.max(F::ZERO);
        let root = (now * now + ease * most).max(F::ZERO).sqrt();
        let share = (root - now).max(F::ZERO) * ease.inverse();
        let mut two = was;
        for p in &mut self.points[..self.count] {
            let push = does.keep(share * p.last);
            p.total += push;
            self.normal.give::<false>(&mut two, push);
            p.lever.give::<false>(&mut two, push);
        }
        self.put::<false>(speeds, &two);
    }

    fn store(&self, manifolds: &mut [Manifold]) {
        let [a, b] = [0, 1].map(|i| self.across[i].along * self.drag[i]);
        let drag = a + b;
        for lane in 0..self.lanes {
            let m = &mut manifolds[self.manifolds[lane] as usize];
            for (to, p) in m.points[..m.count].iter_mut().zip(&self.points) {
                (to.impulse, to.total) = (p.impulse.0[lane], p.total.0[lane]);
            }
            m.drag = drag.lane(lane);
            m.twist = self.twist.0[lane];
        }
    }
}

/// How far out along the normal the surface of each body is from what is under it, by the normals `seen` by the bodies.
#[inline(always)]
fn under_seen(seen: [V; 2], round: &Rounds) -> [F; 2] {
    let out = |i: usize| {
        let (n, axis) = (seen[i], round.axis[i]);
        (n - axis * axis.dot(n)).unit().dot(n) * round.radius[i]
    };
    [out(0), out(1)]
}

impl Rounds {
    /// Whether either is round.
    fn set(&mut self, lane: usize, round: &[Round; 2]) -> bool {
        for (side, r) in round.iter().enumerate() {
            self.radius[side].0[lane] = r.radius;
            self.axis[side].set(lane, r.axis);
        }
        round.iter().any(|r| r.radius > 0.0)
    }
}

/// The unit direction along which the body at `side`, which is round, lies: its axis, or a capsule's from one end to the other. Zero for
/// one that touches at a point.
fn line(m: &Manifold, side: usize) -> Vec3 {
    let axis = m.points[0].round[side].axis;
    if axis != Vec3::ZERO {
        return axis;
    }
    let out = m.normal * if side == 0 { -0.5 } else { 0.5 };
    let mut line = Vec3::ZERO;
    for p in &m.points[1..m.count] {
        // From where one is on the body to where the other is.
        let to = p.place - m.points[0].place + out * (p.gap - m.points[0].gap);
        if to.dot(to) > line.dot(line) {
            line = to;
        }
    }
    line.normalize_or_zero()
}

/// A manifold's place in the order that they are solved in: by colour, those with as many points together.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Order {
    colour: u32,
    fewer: u32,
    manifold: u32,
}

/// All the contacts that are solved together.
#[derive(Default)]
pub(super) struct Blocks {
    blocks: Vec<Block>,
    order: Vec<Order>,
    /// The colours that each body has, a bit each: of those with another that moves, and of those with one that does not.
    used: Vec<[u64; 2]>,
    /// The first of the blocks of those with one that does not.
    ground: usize,
}

impl Blocks {
    /// Takes in `manifolds`. The motions have a spare one at their end.
    pub fn begin(&mut self, manifolds: &[Manifold], bodies: &[Body], motions: &[Motion]) {
        self.order.clear();
        self.used.clear();
        self.used.resize(bodies.len(), [0; 2]);
        for (i, m) in manifolds.iter().enumerate() {
            let is_fixed = m.bodies.map(|b| bodies[b as usize].is_fixed());
            if m.count == 0 || is_fixed == [true; 2] {
                continue;
            }
            let with_fixed = usize::from(is_fixed.contains(&true));
            let moving = || (0..2).filter(|i| !is_fixed[*i]);
            let used = moving().fold(0, |used, i| {
                used | self.used[m.bodies[i] as usize][with_fixed]
            });
            let colour = used.trailing_ones().min(FULL);
            for i in moving() {
                self.used[m.bodies[i] as usize][with_fixed] |= 1 << colour;
            }
            self.order.push(Order {
                colour: with_fixed as u32 * (FULL + 1) + colour,
                fewer: (4 - m.count) as u32,
                manifold: i as u32,
            });
        }
        self.order.sort_unstable();
        self.blocks.clear();
        self.ground = 0;
        for rows in self.order.chunk_by(|a, b| a.colour == b.colour) {
            // Those of the last colour may share a body.
            let lanes = if rows[0].colour % (FULL + 1) == FULL {
                1
            } else {
                LANES
            };
            for rows in rows.chunks(lanes) {
                // Written where it stays, for it is large.
                self.blocks.push(Block::BLANK);
                if let Some(block) = self.blocks.last_mut() {
                    block.name(rows, manifolds, bodies);
                    block.fill(manifolds, bodies, motions);
                }
            }
            if rows[0].colour <= FULL {
                self.ground = self.blocks.len();
            }
        }
    }

    /// Gives the bodies last substep's pushes again, once what rolls or rocks is braked by them.
    pub fn warm_start(&self, speeds: &mut [Speed], motions: &[Motion], brake: &Brake) {
        for block in &self.blocks {
            match block.is_still {
                true => block.warm_start::<true>(speeds, motions, brake),
                false => block.warm_start::<false>(speeds, motions, brake),
            }
        }
    }

    /// The pass before the bodies move. Overlaps are pushed out by `soft`, no faster than `most`, and open gaps
    /// close within the substep at the soonest; `rate` is substeps a second. Friction goes last, so that a push
    /// at a tilt does not carry a body sideways.
    pub fn push_out(&mut self, speeds: &mut [Speed], soft: Soft, most: f32, rate: f32) {
        let hold = Hold {
            rate: F::all(soft.rate),
            deep: F::ZERO,
            most: F::all(most),
            mass: F::all(soft.mass),
            give: F::all(soft.give),
            waits: !Mask::ALL,
        };
        let ground = Hold {
            deep: F::all(DEEP_RATE),
            ..hold
        };
        for (i, block) in self.blocks.iter_mut().enumerate() {
            let hold = if i < self.ground { &hold } else { &ground };
            match block.is_still {
                true => block.push_out::<true>(speeds, F::all(rate), hold),
                false => block.push_out::<false>(speeds, F::all(rate), hold),
            }
        }
    }

    /// A pass after the bodies moved, which only stops them. The points have the last word.
    pub fn hold(&mut self, speeds: &mut [Speed], rate: f32) {
        let hold = Hold {
            rate: F::ZERO,
            deep: F::ZERO,
            most: F::ZERO,
            mass: F::ONE,
            give: F::ZERO,
            waits: Mask::ALL,
        };
        for block in &mut self.blocks {
            match block.is_still {
                true => block.hold::<true>(speeds, F::all(rate), &hold),
                false => block.hold::<false>(speeds, F::all(rate), &hold),
            }
        }
    }

    /// Works out the gaps again from where the bodies are.
    pub fn look(&mut self, motions: &[Motion]) {
        for block in &mut self.blocks {
            match block.is_still {
                true => block.look::<true>(motions),
                false => block.look::<false>(motions),
            }
        }
    }

    /// Ends a substep: adds what the points pushed in it to the tick's. The push that stopped a point which met
    /// faster than `knock` is not expected again, or the next substep would begin by throwing the bodies apart.
    ///
    /// What forces and lasting contacts brought as the substep began is no part of a knock, however hard they press.
    pub fn tally(&mut self, knock: f32, began: &[Speed], brought: &[Speed]) {
        for block in &mut self.blocks {
            block.tally(knock, began, brought);
        }
    }

    /// Gives what met faster than `least` this substep its share of the energy back.
    pub fn bounce(&mut self, speeds: &mut [Speed], least: f32) {
        for block in &mut self.blocks {
            block.bounce(speeds, least);
        }
    }

    pub fn store(&self, manifolds: &mut [Manifold]) {
        self.blocks.iter().for_each(|b| b.store(manifolds));
    }
}

/// How slowly bodies tilt against each other, in radians a second, that are not braked for it, and are braked by less.
const STEADY: f32 = 1e-3;

const SLOW: f32 = 0.05;
/// The same for what rocks, for it leans on others too as a rule, and to brake what trembles there would keep it trembling.
const FROM: f32 = 0.05;
/// The least cosine between what a body stands on and level ground.
const UPRIGHT: f32 = 0.7;
/// What rocks faster than this, in radians a second, is braked by less again: it falls over, or tumbles.
const QUICK: f32 = 1.0;

/// The colour of all that found none free, which are solved one at a time.
const FULL: u32 = 63;

/// How much farther than the nearest point another may be, in metres, and still say where a patch that was
/// not pressed yet has its middle.
const NEAR: f32 = 1e-3;

/// Overlaps with the ground deeper than this, in metres, are pushed out faster, by [`DEEP_RATE`] a second of what is past it. What rests is
/// not so deep, but for under thousands of times its own weight. The spring that lets a stack lie still would leave a corner that a blow drove 6 cm into the ground there for half a second.
const DEEP: f32 = 0.02;
const DEEP_RATE: f32 = 10.0;

/// How often one pass goes over the points of a patch at most, and the change of speed, in metres per second, under
/// which once is enough.
const SWEEPS: usize = 4;
const HARD: f32 = 1.0;

/// How far off friction may be left in a substep, as a change of speed in metres per second.
const LITTLE: f32 = 0.02;

/// A determinant, in shares, that rounding may have made of nothing.
const LOST: f32 = 1e-5;
