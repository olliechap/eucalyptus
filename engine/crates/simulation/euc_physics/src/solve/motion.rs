//! What moves: a body as the caller has it, and as it is while a tick is solved.

use euc_math::{Quat, Vec3};

use super::{each, turned};

/// A rigid body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Body {
    /// The centre of mass, from the region's origin.
    pub centre: Vec3,
    /// Which way its principal axes lie.
    pub rotation: Quat,
    /// The velocity of the centre of mass.
    pub linear: Vec3,
    pub angular: Vec3,
    /// 1 over its mass, along each of the region's axes: 0 where it may not move. All 0 for a body that
    /// nothing pushes, which goes on at its velocity.
    pub inverse_mass: Vec3,
    /// 1 over its inertia about each of its principal axes, 0 where it may not turn.
    pub inverse_inertia: Vec3,
    /// 1 for each of the region's axes it may turn about and 0 for the others.
    pub turns: Vec3,
    /// What pushes and turns it besides gravity and contacts, in newtons and newton metres.
    pub force: Vec3,
    pub torque: Vec3,
    /// What speeds it up besides all of these, in metres and radians per second squared.
    pub push: Vec3,
    pub spin: Vec3,
    pub gravity_scale: f32,
    /// How fast it slows by itself, as a share of its speed a second.
    pub linear_damping: f32,
    pub angular_damping: f32,
}

impl Default for Body {
    fn default() -> Body {
        Body {
            centre: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            linear: Vec3::ZERO,
            angular: Vec3::ZERO,
            inverse_mass: Vec3::ZERO,
            inverse_inertia: Vec3::ZERO,
            turns: Vec3::ONE,
            force: Vec3::ZERO,
            torque: Vec3::ZERO,
            push: Vec3::ZERO,
            spin: Vec3::ZERO,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
        }
    }
}

impl Body {
    /// Whether no contact moves it.
    pub fn is_fixed(&self) -> bool {
        self.inverse_mass == Vec3::ZERO && self.inverse_inertia == Vec3::ZERO
    }
}

/// A symmetric matrix, by its columns.
#[derive(Clone, Copy, Default)]
pub(super) struct Sym([Vec3; 3]);

impl Sym {
    /// `diagonal` in the frame `rotation`, seen from outside, with only the axes of `free`.
    fn new(rotation: Quat, diagonal: Vec3, free: Vec3) -> Sym {
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| turned(rotation, a));
        let column = |part: fn(Vec3) -> f32| {
            let c = axes[0] * (diagonal.x * part(axes[0]))
                + axes[1] * (diagonal.y * part(axes[1]))
                + axes[2] * (diagonal.z * part(axes[2]));
            each(c, free) * part(free)
        };
        Sym([column(|v| v.x), column(|v| v.y), column(|v| v.z)])
    }

    pub fn trace(&self) -> f32 {
        self.0[0].x + self.0[1].y + self.0[2].z
    }

    pub fn times(&self, v: Vec3) -> Vec3 {
        self.0[0] * v.x + self.0[1] * v.y + self.0[2] * v.z
    }
}

/// How fast a body moves during a tick: all that a contact reads and writes.
#[derive(Clone, Copy)]
pub(super) struct Speed {
    pub linear: Vec3,
    pub angular: Vec3,
}

/// Where a body goes during a tick.
#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub inverse_mass: Vec3,
    pub inverse_inertia: Sym,
    /// How far it has gone and turned since the tick began.
    pub moved: Vec3,
    pub turn: Quat,
    /// How it had turned when its inertia was last worked out, and whether that was in this substep.
    seen: Quat,
    pub is_turned: bool,
    centre: Vec3,
    rotation: Quat,
}

impl Motion {
    pub fn new(body: &Body) -> Motion {
        Motion {
            inverse_mass: body.inverse_mass,
            inverse_inertia: Sym::new(body.rotation, body.inverse_inertia, body.turns),
            moved: Vec3::ZERO,
            turn: Quat::IDENTITY,
            seen: Quat::IDENTITY,
            is_turned: false,
            centre: body.centre,
            rotation: body.rotation,
        }
    }

    /// Takes in what pushes `body` other than contacts, for `h` seconds.
    pub fn push(&self, speed: &mut Speed, body: &Body, gravity: Vec3, h: f32) {
        if body.is_fixed() {
            return;
        }
        let free = Vec3::new(
            f32::from(u8::from(body.inverse_mass.x > 0.0)),
            f32::from(u8::from(body.inverse_mass.y > 0.0)),
            f32::from(u8::from(body.inverse_mass.z > 0.0)),
        );
        speed.linear +=
            (each(gravity * body.gravity_scale, free) + each(body.force, body.inverse_mass)) * h;
        speed.linear += body.push * h;
        speed.angular += (self.inverse_inertia.times(body.torque) + body.spin) * h;
        speed.linear *= 1.0 / (1.0 + h * body.linear_damping);
        speed.angular *= 1.0 / (1.0 + h * body.angular_damping);
    }

    /// Goes on at its velocity for `h` seconds, and turns as a free body does, whose momentum stays while its
    /// axes do not.
    ///
    /// By the implicit midpoint rule on Euler's equations. That keeps the energy, and as the body turns by the same
    /// middle velocity the momentum too, however fast it spins.
    pub fn go(&mut self, speed: &mut Speed, body: &Body, h: f32) {
        self.is_turned = false;
        self.moved += speed.linear * h;
        if speed.angular == Vec3::ZERO {
            return;
        }
        let start = self.rotation.inverse().rotate(speed.angular);
        let mid = middle(body, start, h);
        let half = match mid {
            Some(mid) => turned(self.rotation, mid),
            None => speed.angular,
        } * (h * 0.5);
        let turn = Quat {
            x: half.x,
            y: half.y,
            z: half.z,
            w: 1.0,
        };
        self.turn = unit(turn * self.turn);
        self.rotation = unit(turn * self.rotation);
        if let Some(mid) = mid {
            speed.angular = turned(self.rotation, end(body, start, mid));
        }
        if self.turn.dot(self.seen).abs() < TURNED {
            self.seen = self.turn;
            self.is_turned = true;
            self.inverse_inertia = Sym::new(self.rotation, body.inverse_inertia, body.turns);
        }
    }

    pub fn store(&self, speed: &Speed, body: &mut Body) {
        body.centre = self.centre + self.moved;
        body.rotation = self.rotation;
        body.linear = speed.linear;
        body.angular = speed.angular;
    }
}

fn unit(q: Quat) -> Quat {
    let k = 1.0 / q.dot(q).sqrt();
    Quat {
        x: q.x * k,
        y: q.y * k,
        z: q.z * k,
        w: q.w * k,
    }
}

/// The angular velocity of a free body halfway through `h` seconds, from what it is at their `start`, both in the
/// body's own frame. `None` for one that keeps it: as easily turned about every axis, or held about some.
fn middle(body: &Body, start: Vec3, h: f32) -> Option<Vec3> {
    let i = body.inverse_inertia;
    let is_held = i.x <= 0.0 || i.y <= 0.0 || i.z <= 0.0 || body.turns != Vec3::ONE;
    if is_held || (i.x == i.y && i.y == i.z) {
        return None;
    }
    let inertia = Vec3::new(1.0 / i.x, 1.0 / i.y, 1.0 / i.z);
    let half = Vec3::new(
        (inertia.y - inertia.z) * i.x,
        (inertia.z - inertia.x) * i.y,
        (inertia.x - inertia.y) * i.z,
    ) * (h * 0.5);
    let mut mid = start;
    for _ in 0..NEWTON {
        // What is off in `mid = start + half * (mid.y mid.z, mid.z mid.x, mid.x mid.y)`, and how that changes.
        let twos = Vec3::new(mid.y * mid.z, mid.z * mid.x, mid.x * mid.y);
        let off = mid - start - each(half, twos);
        let rows = [
            Vec3::new(1.0, -half.x * mid.z, -half.x * mid.y),
            Vec3::new(-half.y * mid.z, 1.0, -half.y * mid.x),
            Vec3::new(-half.z * mid.y, -half.z * mid.x, 1.0),
        ];
        let [yz, zx, xy] = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| rows[a].cross(rows[b]));
        let det = rows[0].dot(yz);
        if det.abs() < 1e-6 {
            break;
        }
        mid -= (yz * off.x + zx * off.y + xy * off.z) * (1.0 / det);
    }
    Some(if mid.dot(mid).is_finite() { mid } else { start })
}

/// The angular velocity after a step through `mid`, with the energy it had at the `start`: Newton's steps do not find the
/// middle of a body that turns by many radians at once.
fn end(body: &Body, start: Vec3, mid: Vec3) -> Vec3 {
    let i = body.inverse_inertia;
    let energy = |v: Vec3| v.x * v.x / i.x + v.y * v.y / i.y + v.z * v.z / i.z;
    let end = mid * 2.0 - start;
    let scale = (energy(start) / energy(end)).sqrt();
    if scale.is_finite() && scale > 0.0 {
        end * scale
    } else {
        start
    }
}

/// The cosine of half the angle, 0.02 radians, by which a body turns before its inertia is worked out again.
const TURNED: f32 = 0.99995;

/// How many of Newton's steps [`middle`] takes. Two are enough for 50 radians a second.
const NEWTON: u32 = 3;
