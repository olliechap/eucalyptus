//! Game mode, movement modes, checkpoints, and a saved blob.
//! Stakes, pots, and night rules are game content and do not live here.

#![forbid(unsafe_code)]

use mer_math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovementMode {
    Walk,
    Jump,
    Vault,
    Climb,
    Ladder,
    Slide,
}

#[derive(Clone, Debug)]
pub struct Pawn {
    pub mode: MovementMode,
    pub position: Vec2,
    pub velocity: Vec2,
}

impl Pawn {
    pub fn step(&mut self, dt: f32) {
        let scale = match self.mode {
            MovementMode::Walk | MovementMode::Jump => 1.0,
            MovementMode::Vault | MovementMode::Climb | MovementMode::Ladder => 0.6,
            MovementMode::Slide => 1.4,
        };
        self.position = self.position + self.velocity * dt.max(0.0) * scale;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
    pub id: u32,
    pub position: Vec2,
}

#[derive(Clone, Debug, Default)]
pub struct SaveBlob {
    bytes: Vec<u8>,
}

impl SaveBlob {
    pub fn write(&mut self, bytes: &[u8]) {
        self.bytes = bytes.to_vec();
    }

    pub fn read(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Clone, Debug)]
pub struct GameMode {
    pub name: String,
    pub pawn: Pawn,
    pub checkpoint: Option<Checkpoint>,
    pub save: SaveBlob,
}

impl GameMode {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pawn: Pawn {
                mode: MovementMode::Walk,
                position: Vec2::ZERO,
                velocity: Vec2::ZERO,
            },
            checkpoint: None,
            save: SaveBlob::default(),
        }
    }

    pub fn reach_checkpoint(&mut self, checkpoint: Checkpoint) {
        self.checkpoint = Some(checkpoint);
        self.pawn.position = checkpoint.position;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_steps_and_saves_a_blob() {
        let mut mode = GameMode::new("session");
        mode.pawn.mode = MovementMode::Slide;
        mode.pawn.velocity = Vec2::new(1.0, 0.0);
        mode.pawn.step(1.0);
        assert!((mode.pawn.position.x - 1.4).abs() < 1e-4);
        mode.reach_checkpoint(Checkpoint {
            id: 3,
            position: Vec2::new(2.0, 0.0),
        });
        assert_eq!(mode.pawn.position.x, 2.0);
        mode.save.write(&[1, 2, 3]);
        assert_eq!(mode.save.read(), &[1, 2, 3]);
    }
}
