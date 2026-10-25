//! Sub-UV flipbooks: which frames of an atlas a particle shows, and where they are.
//!
//! [`Flipbook::frame_at`] is the reference for the sprite stage's `vfx_flipbook_frame` in
//! `euc_vfx`: the two compute the same terms in the same order, in f32, from the particle's
//! seeded age and random value, so every client shows the same frames at any frame rate.

use serde::{Deserialize, Serialize};

/// How a flipbook advances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlipbookMode {
    /// `cycles` plays per lifetime.
    #[default]
    OverLife,
    /// `fps` frames per second of age.
    Rate,
}

/// What a flipbook does after its last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlipbookEnd {
    /// Stays on the last frame.
    #[default]
    Hold,
    /// Starts again from frame 0.
    Loop,
}

/// A checked flipbook: the material's texture is a grid of `columns` × `rows` frames, row-major
/// from the top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flipbook {
    pub columns: u32,
    pub rows: u32,
    /// Frames used, from frame 0; 0 means columns × rows.
    pub frames: u32,
    pub mode: FlipbookMode,
    /// OverLife: plays per lifetime.
    pub cycles: f32,
    /// Rate: frames per second. 0 holds the start frame.
    pub fps: f32,
    pub end: FlipbookEnd,
    /// Start at frame floor(random · frames), from the particle's seeded random value.
    pub random_start: bool,
    /// Blend toward the next frame; off, the blend is 0.
    pub blend: bool,
}

/// The two frames a particle shows and how far it has blended from `a` toward `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlipbookFrame {
    pub a: u32,
    pub b: u32,
    pub blend: f32,
}

impl Flipbook {
    /// `frames`, or `columns × rows` when it is 0.
    pub fn frame_count(&self) -> u32 {
        if self.frames == 0 {
            self.columns * self.rows
        } else {
            self.frames
        }
    }

    /// The frames a particle of `age` and `life` (seconds) with seeded `random` in [0, 1) shows.
    pub fn frame_at(&self, age: f32, life: f32, random: f32) -> FlipbookFrame {
        let n = (self.frame_count() as f32).max(1.0);
        let start = if self.random_start {
            (random * n).floor()
        } else {
            0.0
        };
        let mut p = match self.mode {
            FlipbookMode::OverLife => (age / life.max(1e-6)).clamp(0.0, 1.0) * self.cycles * n,
            FlipbookMode::Rate => age.max(0.0) * self.fps,
        } + start;
        let (a, b) = match self.end {
            FlipbookEnd::Loop => {
                p -= n * (p / n).floor();
                if p >= n {
                    p = 0.0;
                }
                let a = p.floor().min(n - 1.0);
                let b = if a + 1.0 >= n { 0.0 } else { a + 1.0 };
                (a, b)
            }
            FlipbookEnd::Hold => {
                p = p.min(n - 1.0);
                let a = p.floor();
                (a, (a + 1.0).min(n - 1.0))
            }
        };
        FlipbookFrame {
            a: a as u32,
            b: b as u32,
            blend: if self.blend { p - p.floor() } else { 0.0 },
        }
    }

    /// Frame `frame`'s UV rectangle: `(u0, v0, du, dv)`, with du = 1/columns and dv = 1/rows.
    pub fn frame_rect(&self, frame: u32) -> [f32; 4] {
        let cols = self.columns.max(1);
        let du = 1.0 / cols as f32;
        let dv = 1.0 / self.rows.max(1) as f32;
        [
            (frame % cols) as f32 * du,
            (frame / cols) as f32 * dv,
            du,
            dv,
        ]
    }

    /// The flags float of the parameter block: `Rate` 1, `Loop` 2, `random_start` 4, `blend` 8.
    pub(crate) fn flags(&self) -> f32 {
        let mut flags = 0u32;
        if self.mode == FlipbookMode::Rate {
            flags |= 1;
        }
        if self.end == FlipbookEnd::Loop {
            flags |= 2;
        }
        if self.random_start {
            flags |= 4;
        }
        if self.blend {
            flags |= 8;
        }
        flags as f32
    }

    /// The rate float of the parameter block: `cycles` (OverLife) or `fps` (Rate).
    pub(crate) fn rate(&self) -> f32 {
        match self.mode {
            FlipbookMode::OverLife => self.cycles,
            FlipbookMode::Rate => self.fps,
        }
    }
}
