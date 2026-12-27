//! How fast a body may become: the same for all that move, loose or on joints. What the caller moves (a kinematic body) goes as
//! fast as it is told.
//!
//! A loose body is slowed in each substep before it is moved (`spin.rs`), and one on a joint by [`super::ties::Ties::calm`]. What is too fast
//! as a tick begins is slowed first, and [`slow`] keeps what joints hold together at one speed.

use euc_math::Vec3;

use super::joint::Joint;
use super::motion::Body;

/// In metres and in radians per second.
pub(crate) const FASTEST: f32 = 400.0;
pub(crate) const WHIRL: f32 = 1000.0;

/// What is left of `v` where no more than `most` is allowed, as a share: 1 for what is within it, and for what is no number.
fn share(v: Vec3, most: f32) -> f32 {
    let size = v.length();
    if size > most {
        most / size
    } else {
        1.0
    }
}

fn is_over(body: &Body) -> bool {
    let is_fast = body.linear.dot(body.linear) > FASTEST * FASTEST;
    (is_fast || body.angular.dot(body.angular) > WHIRL * WHIRL) && !body.is_fixed()
}

/// Slows those of `bodies` that begin a tick over the limit. Bodies that `joints` tie together all keep the same share of their
/// speed and of their turning, or the joints would be torn. `shares` is working memory.
pub(super) fn slow(bodies: &mut [Body], joints: &[Joint], shares: &mut Vec<f32>) {
    if !bodies.iter().any(is_over) {
        return;
    }
    shares.clear();
    shares.resize(bodies.len(), 1.0);
    for ends in joints.iter().map(|j| j.bodies) {
        for b in ends.map(|b| b as usize) {
            let body = &bodies[b];
            if is_over(body) {
                shares[b] = share(body.linear, FASTEST).min(share(body.angular, WHIRL));
            }
        }
    }
    // The least goes from joint to joint until all have it. What is fixed passes nothing on.
    let mut is_done = false;
    while !is_done {
        is_done = true;
        for [a, b] in joints.iter().map(|j| j.bodies.map(|b| b as usize)) {
            if bodies[a].is_fixed() || bodies[b].is_fixed() || shares[a] == shares[b] {
                continue;
            }
            let least = shares[a].min(shares[b]);
            (shares[a], shares[b]) = (least, least);
            is_done = false;
        }
    }
    for (body, kept) in bodies.iter_mut().zip(shares) {
        body.linear *= *kept;
        body.angular *= *kept;
        // Those that are on no joint, straight on and turning by themselves.
        if is_over(body) {
            body.linear *= share(body.linear, FASTEST);
            body.angular *= share(body.angular, WHIRL);
        }
    }
}
