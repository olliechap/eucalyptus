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
pub(super) struct Sym(pub [Vec3; 3]);

impl Sym {
    /// `diagonal` in the frame `rotation`, seen from outside, with only the axes of `free`.
    fn new(rotation: Quat, diagonal: Vec3, free: Vec3) -> Sym {
        // Not with `map`, which is not always built into the caller: this is worked out for every body.
        let axes = [
            turned(rotation, Vec3::X),
            turned(rotation, Vec3::Y),
            turned(rotation, Vec3::Z),
        ];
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

/// A pass that changes no speed in its island by more, in metres a second and twice as many radians, is the last of its substep.
/// Those after it would be worth something too, for small steps add up: at five times this, what lies on limits or under a
/// heavy load trembles where it would sleep (`what_carries_a_load_on_joints_sleeps`).
const EVEN: f32 = 1e-4;

/// How fast a body moves during a tick: all that a contact reads and writes.
#[derive(Clone, Copy)]
pub(super) struct Speed {
    pub linear: Vec3,
    pub angular: Vec3,
}

impl Speed {
    pub const NONE: Speed = Speed {
        linear: Vec3::ZERO,
        angular: Vec3::ZERO,
    };

    /// Whether it is another by more than a pass over a joint's island is worth.
    pub fn differs(&self, other: &Speed) -> bool {
        self.is_off(other, EVEN)
    }

    /// Whether it is another by more than `most` metres per second, or twice that in radians per second.
    pub fn is_off(&self, other: &Speed, most: f32) -> bool {
        let is_far = |a: Vec3, b: Vec3, most: f32| (a - b).dot(a - b) > most * most;
        is_far(self.linear, other.linear, most) || is_far(self.angular, other.angular, 2.0 * most)
    }
}

impl From<&Body> for Speed {
    fn from(b: &Body) -> Speed {
        Speed {
            linear: b.linear,
            angular: b.angular,
        }
    }
}

/// Where a body goes during a tick.
#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub inverse_mass: Vec3,
    pub inverse_inertia: Sym,
    /// How far it has gone and turned since the tick began.
    pub moved: Vec3,
    pub turn: Quat,
    /// Whether its inertia was worked out anew in this substep.
    pub is_turned: bool,
}

impl Motion {
    pub fn new(body: &Body) -> Motion {
        Motion {
            inverse_mass: body.inverse_mass,
            inverse_inertia: Sym::new(body.rotation, body.inverse_inertia, body.turns),
            moved: Vec3::ZERO,
            turn: Quat::IDENTITY,
            is_turned: false,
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
}
