//! CPU 2D particles. A GPU dispatch is still to do. This crate does not author glints.

#![forbid(unsafe_code)]

use mer_math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub position: Vec2,
    pub velocity: Vec2,
    pub life: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Particles {
    pub items: Vec<Particle>,
}

impl Particles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&mut self, particle: Particle) {
        self.items.push(particle);
    }

    pub fn step(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        for particle in &mut self.items {
            particle.position = particle.position + particle.velocity * dt;
            particle.life -= dt;
        }
        self.items.retain(|particle| particle.life > 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_move_and_expire() {
        let mut particles = Particles::new();
        particles.emit(Particle {
            position: Vec2::ZERO,
            velocity: Vec2::new(1.0, 0.0),
            life: 0.5,
        });
        particles.step(0.25);
        assert!((particles.items[0].position.x - 0.25).abs() < 1e-5);
        particles.step(0.3);
        assert!(particles.items.is_empty());
    }
}
