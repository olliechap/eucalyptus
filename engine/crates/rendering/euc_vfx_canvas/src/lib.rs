//! CPU particles for the 2D canvas: sparks, debris, dust and smoke that a 2D game spawns and
//! steps on its own tick, in metres, and pushes to a [`CanvasFrame`] as pixel-snapped quads.
//!
//! This is not the GPU particle system in `euc_vfx`, nor its CPU simulation target, and it never
//! depends on `euc_vfx`, so a 2D build links it without the 3D stack. Every random value comes
//! from the system's seed and the particle's spawn number, so a run repeats on one machine and
//! build. It is not bit-identical across platforms (it uses the platform's `exp`, and `sin` and
//! `cos` outside `euc_math::det`'s strict mode), and it is cosmetic: no simulation reads it.

#![forbid(unsafe_code)]

mod sim;

use euc_math::HashRng;
use euc_reflect::Reflect;
use euc_renderer::{CanvasBlend, CanvasFrame, CanvasQuad, CanvasTexture};
use serde::{Deserialize, Serialize};

use sim::Particle;

/// How one kind of particle moves and looks over its life, as data: a game keeps it in a RON
/// file or an asset and the studio can edit it, so it holds no GPU handle (the texture comes
/// with [`CanvasParticleKind`]). Distances are metres in 2D world space (x right, y down), times
/// seconds, angles radians from +x toward +y (clockwise on screen).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CanvasParticleDesc {
    /// Frames over life, in order, as x, y, width and height in texels; one entry for a still
    /// sprite. A frame draws one texel to a canvas pixel.
    pub frames: Vec<[u32; 4]>,
    /// Life, min and max.
    pub life: [f32; 2],
    /// Launch speed, min and max, metres a second.
    pub speed: [f32; 2],
    /// Launch direction and the spread either side of it.
    pub angle: f32,
    pub spread: f32,
    /// Acceleration in metres a second squared, y down.
    pub gravity: [f32; 2],
    /// Fraction of speed lost per second, as `exp(-drag * dt)`.
    pub drag: f32,
    /// Spin, min and max, radians per second.
    pub spin: [f32; 2],
    /// Tint over life: evenly spaced keys in linear RGBA, interpolated.
    pub tint: Vec<[f32; 4]>,
    pub blend: CanvasBlend,
}

/// A kind ready to draw: its description and the canvas texture its frames are in.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasParticleKind {
    pub desc: CanvasParticleDesc,
    pub texture: CanvasTexture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticleKindId(pub u32);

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

    /// Spawns `count` at `at`, in metres; `angle` overrides the kind's direction (an emitter's
    /// facing). A kind this system did not hand out spawns nothing.
    pub fn burst(&mut self, kind: ParticleKindId, at: [f32; 2], count: u32, angle: Option<f32>) {
        let Some(k) = self.kinds.get(kind.0 as usize) else {
            return;
        };
        // Spawns past the free space are dropped in one step, so a huge count costs nothing.
        let room = self.capacity.saturating_sub(self.live.len());
        let spawn = (count as usize).min(room);
        for _ in 0..spawn {
            let n = self.spawned;
            self.spawned += 1;
            self.live
                .push(sim::spawn(self.rng, n, kind.0, &k.desc, at, angle));
        }
        let dropped = u64::from(count) - spawn as u64;
        self.spawned += dropped;
        self.dropped += dropped;
    }

    /// Moves, ages and retires particles by `dt`.
    pub fn step(&mut self, dt: f32) {
        let kinds = &self.kinds;
        for p in &mut self.live {
            sim::advance(p, &kinds[p.kind as usize].desc, dt);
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

    /// Pushes one quad per particle, oldest first, centred on its position: `origin` is the
    /// world point, in metres, at the canvas's top-left (the camera). Positions snap in world
    /// space, `floor(position * ppm) - floor(origin * ppm)`, as the top-down camera and sprites
    /// do, so particles move with the tiles when the camera slides by part of a pixel. Nothing is
    /// drawn for a `pixels_per_metre` that is not finite and positive, an origin that is not
    /// finite, or a particle whose
    /// position is not finite.
    pub fn push_quads(&self, frame: &mut CanvasFrame, origin: [f32; 2], pixels_per_metre: f32) {
        if !(pixels_per_metre.is_finite() && pixels_per_metre > 0.0)
            || !(origin[0].is_finite() && origin[1].is_finite())
        {
            return;
        }
        let origin_px = origin.map(|o| (o * pixels_per_metre).floor());
        for p in &self.live {
            if !(p.position[0].is_finite() && p.position[1].is_finite()) {
                continue;
            }
            let k = &self.kinds[p.kind as usize];
            let desc = &k.desc;
            if desc.frames.is_empty() {
                continue;
            }
            let t = if p.life > 0.0 {
                (p.age / p.life).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let last = desc.frames.len() - 1;
            let src = desc.frames[((t * desc.frames.len() as f32) as usize).min(last)];
            let pixel = |axis: usize| {
                let centre = (p.position[axis] * pixels_per_metre).floor() - origin_px[axis];
                (centre - (src[axis + 2] / 2) as f32) as i32
            };
            let quad = CanvasQuad::new(k.texture, src, [pixel(0), pixel(1)])
                .tinted(tint_at(&desc.tint, t))
                .rotated(p.rotation)
                .blended(desc.blend);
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

/// A steady source: `rate` particles a second at `at` (metres), carrying the fraction between steps.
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

    /// Spawns this step's whole particles into `particles` and keeps the fraction. A rate or step
    /// that is not finite and positive spawns nothing.
    pub fn step(&mut self, particles: &mut CanvasParticles, dt: f32) {
        // A NaN or infinite step or rate would leave the carry stuck for good.
        let add = self.rate * dt;
        if !(add.is_finite() && add > 0.0) {
            return;
        }
        self.carry += add;
        let count = self.carry.floor();
        self.carry -= count;
        particles.burst(self.kind, self.at, count as u32, self.angle);
    }
}

#[cfg(test)]
mod tests;
