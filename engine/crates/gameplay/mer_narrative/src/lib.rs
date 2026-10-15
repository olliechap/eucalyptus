//! A timed camera beat. Shots, dialogue, and characters are not authored here.

#![forbid(unsafe_code)]

use mer_math::Vec3;

#[derive(Clone, Debug)]
pub struct CameraBeat {
    pub name: String,
    pub hold_secs: f32,
    pub look_at: Vec3,
}

#[derive(Clone, Debug)]
pub struct BeatPlayer {
    pub beat: CameraBeat,
    pub elapsed: f32,
}

impl BeatPlayer {
    pub fn start(beat: CameraBeat) -> Self {
        Self { beat, elapsed: 0.0 }
    }

    /// Returns true while the beat is still holding.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.elapsed += dt.max(0.0);
        self.elapsed < self.beat.hold_secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_holds_then_ends() {
        let mut player = BeatPlayer::start(CameraBeat {
            name: "look".into(),
            hold_secs: 1.0,
            look_at: Vec3::new(0.0, 2.0, 0.0),
        });
        assert!(player.tick(0.4));
        assert!(!player.tick(0.7));
        assert_eq!(player.beat.look_at.y, 2.0);
    }
}
