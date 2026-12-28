//! What the game pushes, made a force where the ground holds the body against it (PHYS-10b).
//!
//! A game pushes by adding to a body's velocity before the tick, as a car's wheels push the road and the car. All at
//! once that is a knock. A stack that is knocked anew every tick gives way, a sheet under a wheel sinks, for no contact
//! may expect a knock again, and a car that rests on its wheels and one corner rocks for good. So a push that leaves
//! its body where it is works over the whole tick instead.
//!
//! On a body that joints hold, whether or not the ground does, the part of a push that has gone on for about a second is a
//! force. What hangs gives way to a knock before the joints turn it back, and a plank of a bridge under a car's wheel would
//! jump by millimetres each tick. What changes from tick to tick stays a knock: a spring that a game makes of its pushes
//! would act late as a force, and gain energy without end.
//!
//! A blow against a body that may move and bounces is left alone, since a force does not bounce.

use euc_math::Vec3;

use super::contact::Manifold;
use super::joint::Joint;
use super::motion::{Body, Motion, Speed};
use super::{each, inverse, Settings};

/// What the game has added to a body's velocity since the last tick.
#[derive(Clone, Copy, Default)]
pub(crate) struct Kick {
    pub linear: Vec3,
    pub angular: Vec3,
    /// Whether it is far more than it was the tick before.
    pub is_blow: bool,
    /// What the game has added to its velocity and its turning in a tick on average over about a second.
    pub lasting: [Vec3; 2],
}

/// A body that was kicked.
#[derive(Clone, Copy)]
struct Kicked {
    centre: Vec3,
    motion: Motion,
    /// How it goes, first with nothing in its way and then with all that holds it.
    speed: Speed,
    /// The fastest of its centre and the points it is pressed at, squared: at first, and what is left of it.
    given: f32,
    left: f32,
    is_pressed: bool,
    is_blow: bool,
    /// Whether joints hold it.
    is_drawn: bool,
    /// Whether the blow drives it against what may move and bounces.
    is_struck: bool,
}

/// What one point does to one body: how hard it pushes along the normal, and across it.
#[derive(Clone, Copy, Default)]
struct Hold {
    along: f32,
    across: Vec3,
}

/// Working memory.
#[derive(Default)]
pub(crate) struct Rests {
    kicked: Vec<Kicked>,
    /// For each body, which of `kicked` it is.
    of: Vec<u32>,
    /// For each manifold, for each of its bodies.
    holds: Vec<[[Hold; 4]; 2]>,
}

/// How often it goes over the points, each time with all that is around a body standing still.
const SWEEPS: usize = 12;
/// A body is held if it is left with less than this share of the speed that it was given, squared.
const LEFT: f32 = 0.01;
const NONE: u32 = u32::MAX;

/// Takes the kicks that what touched the bodies last tick holds them against out of their velocities, and has them push
/// for the whole of the tick, and so the lasting part of those of bodies on `joints`. Any other that moves its body is left as it is.
/// There is a kick for each body.
pub(crate) fn spread(
    bodies: &mut [Body],
    kicks: &[Kick],
    manifolds: &[Manifold],
    joints: &[Joint],
    settings: &Settings,
    dt: f32,
    s: &mut Rests,
) {
    s.kicked.clear();
    s.of.clear();
    for (b, k) in bodies.iter().zip(kicks) {
        if b.is_fixed() || (k.linear == Vec3::ZERO && k.angular == Vec3::ZERO) {
            s.of.push(NONE);
            continue;
        }
        s.of.push(s.kicked.len() as u32);
        let motion = Motion::new(b);
        let mut speed = Speed {
            linear: k.linear,
            angular: k.angular,
        };
        motion.push(&mut speed, b, settings.gravity, dt);
        s.kicked.push(Kicked {
            centre: b.centre,
            motion,
            speed,
            given: speed.linear.dot(speed.linear),
            left: 0.0,
            is_pressed: false,
            is_blow: k.is_blow,
            is_drawn: false,
            is_struck: false,
        });
    }
    if s.kicked.is_empty() {
        return;
    }
    for b in joints.iter().flat_map(|j| j.bodies) {
        if let Some(k) = s.kicked.get_mut(s.of[b as usize] as usize) {
            k.is_drawn = true;
        }
    }
    s.each(manifolds, |k, m, _, _| {
        for p in m.points[..m.count].iter().filter(|p| p.impulse > 0.0) {
            k.is_pressed = true;
            k.given = k.given.max(k.fast(p.place));
        }
    });
    s.each(manifolds, |k, m, out, _| {
        if m.restitution == 0.0 || m.bodies.iter().any(|b| bodies[*b as usize].is_fixed()) {
            return;
        }
        for p in m.points[..m.count]
            .iter()
            .filter(|p| p.impulse > 0.0 || p.gap <= 0.0)
        {
            k.is_struck |= k.is_blow && k.at(p.place).dot(out) < -settings.bounce_speed;
        }
    });
    s.holds.clear();
    s.holds.resize(manifolds.len(), Default::default());
    for _ in 0..SWEEPS {
        s.each(manifolds, Kicked::press);
    }
    for k in &mut s.kicked {
        k.left = k.speed.linear.dot(k.speed.linear);
    }
    s.each(manifolds, |k, m, _, _| {
        for p in m.points[..m.count].iter().filter(|p| p.impulse > 0.0) {
            k.left = k.left.max(k.fast(p.place));
        }
    });
    for ((b, kick), of) in bodies.iter_mut().zip(kicks).zip(&s.of) {
        let Some(k) = s.kicked.get(*of as usize) else {
            continue;
        };
        let is_held = k.is_pressed && !k.is_struck && k.left <= k.given * LEFT;
        let taken = match (is_held, k.is_drawn) {
            (true, _) => Some([kick.linear, kick.angular]),
            // All of what lasts, also when the push is less than that now, or the other way: a share of what comes would be more
            // or less of a force from tick to tick, and drive a spring that carries a weight.
            (false, true) => Some(kick.lasting),
            (false, false) => None,
        };
        if let Some([linear, angular]) = taken {
            b.linear -= linear;
            b.angular -= angular;
            (b.push, b.spin) = (linear * (1.0 / dt), angular * (1.0 / dt));
        }
    }
}

impl Rests {
    /// Each kicked body with each of its manifolds, the way out of the other body, and what holds it there.
    fn each(
        &mut self,
        manifolds: &[Manifold],
        mut then: impl FnMut(&mut Kicked, &Manifold, Vec3, &mut [Hold; 4]),
    ) {
        let mut none = [Hold::default(); 4];
        for (i, m) in manifolds.iter().enumerate() {
            for (side, out) in [(0, m.normal * -1.0), (1, m.normal)] {
                let of = self.of[m.bodies[side] as usize] as usize;
                if let Some(k) = self.kicked.get_mut(of) {
                    let holds = self.holds.get_mut(i).map_or(&mut none, |h| &mut h[side]);
                    then(k, m, out, holds);
                }
            }
        }
    }
}

impl Kicked {
    fn at(&self, place: Vec3) -> Vec3 {
        self.speed.linear + self.speed.angular.cross(place - self.centre)
    }

    fn fast(&self, place: Vec3) -> f32 {
        let v = self.at(place);
        v.dot(v)
    }

    /// The inverse of how easily a push along `way` at `place` moves that place.
    fn mass(&self, place: Vec3, way: Vec3) -> f32 {
        let lever = (place - self.centre).cross(way);
        let light = each(way, self.motion.inverse_mass).dot(way);
        inverse(light + self.motion.inverse_inertia.times(lever).dot(lever))
    }

    fn give(&mut self, place: Vec3, push: Vec3) {
        self.speed.linear += each(push, self.motion.inverse_mass);
        let lever = (place - self.centre).cross(push);
        self.speed.angular += self.motion.inverse_inertia.times(lever);
    }

    /// Has the points of a manifold hold it, where it touches. `out` is the way out of what it touches.
    fn press(&mut self, m: &Manifold, out: Vec3, holds: &mut [Hold; 4]) {
        let points = m.points[..m.count].iter().zip(holds);
        for (p, hold) in points.filter(|(p, _)| p.impulse > 0.0 || p.gap <= 0.0) {
            let was = *hold;
            let v = self.at(p.place).dot(out);
            hold.along = (was.along - v * self.mass(p.place, out)).max(0.0);
            self.give(p.place, out * (hold.along - was.along));

            let v = self.at(p.place);
            let slides = v - out * v.dot(out);
            let speed = slides.dot(slides).sqrt();
            if speed > 0.0 {
                let mass = self.mass(p.place, slides * (1.0 / speed));
                hold.across = was.across - slides * mass;
            }
            let (size, most) = (hold.across.dot(hold.across).sqrt(), m.friction * hold.along);
            if size > most {
                hold.across *= most / size;
            }
            self.give(p.place, hold.across - was.across);
        }
    }
}
