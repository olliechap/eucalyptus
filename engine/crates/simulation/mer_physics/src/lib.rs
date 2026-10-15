//! Planar bodies, a capsule-style character, and scene queries.
//! Fixed-step integration is deterministic for the same inputs. No game rules live here.

#![forbid(unsafe_code)]

use mer_math::Vec2;

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub position: Vec2,
    pub velocity: Vec2,
    pub radius: f32,
    pub inverse_mass: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Character {
    pub position: Vec2,
    pub velocity: Vec2,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub body: usize,
    pub distance: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub bodies: Vec<Body>,
    pub characters: Vec<Character>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn step(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        for body in &mut self.bodies {
            body.position = body.position + body.velocity * dt;
        }
        let count = self.bodies.len();
        for i in 0..count {
            for j in (i + 1)..count {
                separate(&mut self.bodies, i, j);
            }
        }
        for character in &mut self.characters {
            character.position = character.position + character.velocity * dt;
        }
    }

    pub fn raycast(&self, origin: Vec2, direction: Vec2, max_distance: f32) -> Option<RayHit> {
        let direction = direction.normalize_or_zero();
        if direction.length() <= f32::EPSILON || max_distance <= 0.0 {
            return None;
        }
        let mut best: Option<RayHit> = None;
        for (index, body) in self.bodies.iter().enumerate() {
            let offset = origin - body.position;
            let b = offset.dot(direction);
            let c = offset.dot(offset) - body.radius * body.radius;
            let disc = b * b - c;
            if disc < 0.0 {
                continue;
            }
            let t = -b - disc.sqrt();
            if t < 0.0 || t > max_distance {
                continue;
            }
            if best.is_none_or(|hit| t < hit.distance) {
                best = Some(RayHit {
                    body: index,
                    distance: t,
                });
            }
        }
        best
    }

    pub fn overlap(&self, center: Vec2, radius: f32) -> Vec<usize> {
        self.bodies
            .iter()
            .enumerate()
            .filter_map(|(index, body)| {
                let reach = radius + body.radius;
                ((center - body.position).length() <= reach).then_some(index)
            })
            .collect()
    }

    pub fn move_character(&mut self, index: usize, wish: Vec2, dt: f32) {
        let Some(character) = self.characters.get_mut(index) else {
            return;
        };
        character.velocity = wish;
        character.position = character.position + wish * dt.max(0.0);
        let position = character.position;
        let radius = character.radius;
        for body in &self.bodies {
            let delta = position - body.position;
            let reach = radius + body.radius;
            let len = delta.length();
            if len < reach && len > f32::EPSILON {
                let push = delta.normalize_or_zero() * (reach - len);
                if let Some(character) = self.characters.get_mut(index) {
                    character.position = character.position + push;
                }
            }
        }
    }
}

fn separate(bodies: &mut [Body], i: usize, j: usize) {
    let delta = bodies[j].position - bodies[i].position;
    let reach = bodies[i].radius + bodies[j].radius;
    let len = delta.length();
    if len >= reach || len <= f32::EPSILON {
        return;
    }
    let push = delta.normalize_or_zero() * (reach - len);
    let inv = bodies[i].inverse_mass + bodies[j].inverse_mass;
    if inv <= f32::EPSILON {
        return;
    }
    let left = bodies[i].inverse_mass / inv;
    let right = bodies[j].inverse_mass / inv;
    bodies[i].position = bodies[i].position - push * left;
    bodies[j].position = bodies[j].position + push * right;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrate_query_and_separate() {
        let mut scene = Scene::new();
        scene.bodies.push(Body {
            position: Vec2::new(0.0, 0.0),
            velocity: Vec2::new(1.0, 0.0),
            radius: 0.5,
            inverse_mass: 1.0,
        });
        scene.bodies.push(Body {
            position: Vec2::new(0.4, 0.0),
            velocity: Vec2::ZERO,
            radius: 0.5,
            inverse_mass: 1.0,
        });
        scene.step(0.0);
        assert!(scene.bodies[0].position.x < 0.0);
        scene.step(1.0);
        let hit = scene
            .raycast(Vec2::new(-2.0, 0.0), Vec2::new(1.0, 0.0), 10.0)
            .unwrap();
        assert_eq!(hit.body, 0);
        assert!(
            !scene.overlap(Vec2::new(20.0, 0.0), 0.1).is_empty()
                || scene.overlap(scene.bodies[0].position, 0.1).contains(&0)
        );
        scene.characters.push(Character {
            position: Vec2::ZERO,
            velocity: Vec2::ZERO,
            radius: 0.2,
        });
        scene.move_character(0, Vec2::new(0.0, 1.0), 0.5);
        assert!((scene.characters[0].position.y - 0.5).abs() < 1e-4);
    }
}
