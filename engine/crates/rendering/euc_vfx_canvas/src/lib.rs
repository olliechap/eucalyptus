//! CPU particles for the 2D canvas: sparks, casings, dust and smoke that a 2D game spawns and
//! steps on its own tick and pushes to a [`CanvasFrame`] as pixel-snapped quads.
//!
//! This is not the GPU particle system in `euc_vfx`, nor its CPU simulation target, and it never
//! depends on `euc_vfx`, so a 2D build links it without the 3D stack. Every random value comes
//! from the system's seed and the particle's spawn number, so a run repeats on one machine and
//! build. It is not bit-identical across platforms (it uses the platform's `exp`, `sin` and
//! `cos`), and it is cosmetic: no simulation reads it.

#![forbid(unsafe_code)]

use euc_math::{HashRng, StreamId};
use euc_renderer::{CanvasBlend, CanvasFrame, CanvasQuad, CanvasTexture};

/// What one kind of particle looks like and how it moves. Distances are canvas pixels, times
/// seconds, angles radians from +x toward +y (clockwise on screen).
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasParticleKind {
    pub texture: CanvasTexture,
    /// Frames over life, in order, as x, y, width and height in texels; one entry for a still
    /// sprite.
    pub frames: Vec<[u32; 4]>,
    /// Life, min and max.
    pub life: [f32; 2],
    /// Launch speed, min and max.
    pub speed: [f32; 2],
    /// Launch direction and the spread either side of it.
    pub angle: f32,
    pub spread: f32,
    /// Acceleration, y down.
    pub gravity: [f32; 2],
    /// Fraction of speed lost per second, as `exp(-drag * dt)`.
    pub drag: f32,
    /// Spin, min and max, radians per second.
    pub spin: [f32; 2],
    /// Tint over life: evenly spaced keys in linear RGBA, interpolated.
    pub tint: Vec<[f32; 4]>,
    pub blend: CanvasBlend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticleKindId(pub u32);

const LIFE: StreamId = StreamId::from_name("vfx_canvas.life");
const SPEED: StreamId = StreamId::from_name("vfx_canvas.speed");
const ANGLE: StreamId = StreamId::from_name("vfx_canvas.angle");
const SPIN: StreamId = StreamId::from_name("vfx_canvas.spin");

#[derive(Clone, Copy, Debug, PartialEq)]
struct Particle {
    kind: u32,
    position: [f32; 2],
    velocity: [f32; 2],
    rotation: f32,
    spin: f32,
    age: f32,
    life: f32,
}

/// Every live particle of a game's canvas, with a fixed capacity.
pub struct CanvasParticles {
    rng: HashRng,
    kinds: Vec<CanvasParticleKind>,
    live: Vec<Particle>,
    capacity: usize,
    /// Spawns asked for since creation, dropped ones included: the next spawn's number.
    spawned: u64,
    dropped: u64,
}

impl CanvasParticles {
    pub fn new(seed: u64, capacity: usize) -> Self {
        Self {
            rng: HashRng::new(seed),
            kinds: Vec::new(),
            live: Vec::with_capacity(capacity),
            capacity,
            spawned: 0,
            dropped: 0,
        }
    }

    pub fn add_kind(&mut self, kind: CanvasParticleKind) -> ParticleKindId {
        self.kinds.push(kind);
        ParticleKindId(self.kinds.len() as u32 - 1)
    }

    /// Spawns `count` at `at`; `angle` overrides the kind's direction (an emitter's facing).
    /// A kind this system did not hand out spawns nothing.
    pub fn burst(&mut self, kind: ParticleKindId, at: [f32; 2], count: u32, angle: Option<f32>) {
        let Some(k) = self.kinds.get(kind.0 as usize) else {
            return;
        };
        for _ in 0..count {
            let n = self.spawned;
            self.spawned += 1;
            if self.live.len() >= self.capacity {
                self.dropped += 1;
                continue;
            }
            let draw = |range: [f32; 2], purpose| {
                range[0] + (range[1] - range[0]) * self.rng.f32(n, 0, purpose)
            };
            let speed = draw(k.speed, SPEED);
            let heading =
                angle.unwrap_or(k.angle) + k.spread * (2.0 * self.rng.f32(n, 0, ANGLE) - 1.0);
            let (sin, cos) = heading.sin_cos();
            let particle = Particle {
                kind: kind.0,
                position: at,
                velocity: [speed * cos, speed * sin],
                rotation: 0.0,
                spin: draw(k.spin, SPIN),
                age: 0.0,
                life: draw(k.life, LIFE),
            };
            self.live.push(particle);
        }
    }

    /// Moves, ages and retires particles by `dt`.
    pub fn step(&mut self, dt: f32) {
        let kinds = &self.kinds;
        for p in &mut self.live {
            let k = &kinds[p.kind as usize];
            let keep = (-k.drag * dt).exp();
            p.velocity[0] = (p.velocity[0] + k.gravity[0] * dt) * keep;
            p.velocity[1] = (p.velocity[1] + k.gravity[1] * dt) * keep;
            p.position[0] += p.velocity[0] * dt;
            p.position[1] += p.velocity[1] * dt;
            p.rotation += p.spin * dt;
            p.age += dt;
        }
        self.live.retain(|p| p.age < p.life);
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Particles not spawned because the capacity was full, since creation.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Pushes one quad per particle, oldest first, at `position - offset` rounded to whole
    /// pixels (the frame's camera offset).
    pub fn push_quads(&self, frame: &mut CanvasFrame, offset: [f32; 2]) {
        for p in &self.live {
            let k = &self.kinds[p.kind as usize];
            if k.frames.is_empty() {
                continue;
            }
            let t = if p.life > 0.0 {
                (p.age / p.life).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let last = k.frames.len() - 1;
            let src = k.frames[((t * k.frames.len() as f32) as usize).min(last)];
            let dst = [
                (p.position[0] - offset[0] - src[2] as f32 * 0.5).round() as i32,
                (p.position[1] - offset[1] - src[3] as f32 * 0.5).round() as i32,
            ];
            let quad = CanvasQuad::new(k.texture, src, dst)
                .tinted(tint_at(&k.tint, t))
                .rotated(p.rotation)
                .blended(k.blend);
            frame.push(quad);
        }
    }
}

/// The tint `t` of the way through life, from evenly spaced keys; white with none.
fn tint_at(keys: &[[f32; 4]], t: f32) -> [f32; 4] {
    match keys {
        [] => [1.0; 4],
        [only] => *only,
        _ => {
            let x = t * (keys.len() - 1) as f32;
            let i = (x as usize).min(keys.len() - 2);
            let f = x - i as f32;
            let (a, b) = (keys[i], keys[i + 1]);
            [0, 1, 2, 3].map(|c| a[c] + (b[c] - a[c]) * f)
        }
    }
}

/// A steady source: `rate` particles a second at `at`, carrying the fraction between steps.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasEmitter {
    pub kind: ParticleKindId,
    pub rate: f32,
    pub at: [f32; 2],
    pub angle: Option<f32>,
    carry: f32,
}

impl CanvasEmitter {
    pub fn new(kind: ParticleKindId, rate: f32, at: [f32; 2]) -> Self {
        Self {
            kind,
            rate,
            at,
            angle: None,
            carry: 0.0,
        }
    }

    /// Spawns this step's whole particles into `particles` and keeps the fraction.
    pub fn step(&mut self, particles: &mut CanvasParticles, dt: f32) {
        self.carry += self.rate.max(0.0) * dt;
        let count = self.carry.floor();
        self.carry -= count;
        particles.burst(self.kind, self.at, count as u32, self.angle);
    }
}

#[cfg(test)]
mod tests;
