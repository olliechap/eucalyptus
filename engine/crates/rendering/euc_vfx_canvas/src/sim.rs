//! Spawning and stepping, in metres: `euc_math` and the description's motion fields only, so the
//! stepping can move to a crate without the renderer if a game needs it on a server (the
//! description's `blend` then splits off).

use euc_math::{det, HashRng, StreamId};

use crate::CanvasParticleDesc;

const LIFE: StreamId = StreamId::from_name("vfx_canvas.life");
const SPEED: StreamId = StreamId::from_name("vfx_canvas.speed");
const ANGLE: StreamId = StreamId::from_name("vfx_canvas.angle");
const SPIN: StreamId = StreamId::from_name("vfx_canvas.spin");

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Particle {
    pub kind: u32,
    /// Metres, x right and y down.
    pub position: [f32; 2],
    pub velocity: [f32; 2],
    pub rotation: f32,
    pub spin: f32,
    pub age: f32,
    pub life: f32,
}

/// Spawn number `n` of `desc` at `at`: every random value from `(n, purpose)`.
pub(crate) fn spawn(
    rng: HashRng,
    n: u64,
    kind: u32,
    desc: &CanvasParticleDesc,
    at: [f32; 2],
    angle: Option<f32>,
) -> Particle {
    let draw = |range: [f32; 2], purpose| range[0] + (range[1] - range[0]) * rng.f32(n, 0, purpose);
    let speed = draw(desc.speed, SPEED);
    let heading = angle.unwrap_or(desc.angle) + desc.spread * (2.0 * rng.f32(n, 0, ANGLE) - 1.0);
    // `det` so a game in strict mode gets the same headings on every platform.
    let (sin, cos) = (det::sin(heading), det::cos(heading));
    Particle {
        kind,
        position: at,
        velocity: [speed * cos, speed * sin],
        rotation: 0.0,
        spin: draw(desc.spin, SPIN),
        age: 0.0,
        life: draw(desc.life, LIFE),
    }
}

/// Semi-implicit Euler: gravity, then drag, then position.
pub(crate) fn advance(p: &mut Particle, desc: &CanvasParticleDesc, dt: f32) {
    let keep = (-desc.drag * dt).exp();
    p.velocity[0] = (p.velocity[0] + desc.gravity[0] * dt) * keep;
    p.velocity[1] = (p.velocity[1] + desc.gravity[1] * dt) * keep;
    p.position[0] += p.velocity[0] * dt;
    p.position[1] += p.velocity[1] * dt;
    p.rotation += p.spin * dt;
    p.age += dt;
}
