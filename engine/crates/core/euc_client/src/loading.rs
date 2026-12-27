//! What a client that is opening tells the game (KERN-59), and building a renderer's pipelines
//! together.

use euc_rhi::{Device, PipelineBatch};

use crate::client::lost_reason;

/// What a client that is opening waits for ([`LoadProgress`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStage {
    /// The first launch of an installed game: its materials' pipelines, from the package.
    WarmUp,
    /// The renderer's own pipelines, on every launch.
    Renderer,
    /// The game's own start, of a game made in steps ([`crate::run_in_steps`]).
    Game,
}

/// What one step of making a game gave ([`crate::run_in_steps`]).
#[derive(Clone, Debug, PartialEq)]
pub enum MakeStep<G> {
    /// The game is made.
    Done(G),
    /// There is more to do: `fraction` of the game's own start is behind it, from 0 to 1, and
    /// `line` says what comes next, such as "Growing the forest". It is drawn over the loading
    /// bar in [`crate::ClientDesc::loading_font`]; an empty one draws nothing.
    NotYet { fraction: f32, line: String },
}

/// How far a client that is opening has got, for [`crate::ClientDesc::loading`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadProgress {
    pub stage: LoadStage,
    /// Pipelines of this stage that are done, and how many it has; for the game's own start,
    /// hundredths of it, of 100.
    pub done: u32,
    pub total: u32,
    /// The whole start, from 0 to 1. It never goes down.
    pub fraction: f32,
}

/// How much of the loading bar opening the client takes when the game is made in steps.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const OPENING_SHARE: f32 = 0.5;

// A page opens its client in one go.
#[cfg(not(target_arch = "wasm32"))]
impl LoadProgress {
    /// Progress in `stage`, which is the second half of the start when a warm-up walk was the
    /// first.
    pub(crate) fn new(stage: LoadStage, (done, total): (u32, u32), walked: bool) -> Self {
        let part = if total == 0 {
            1.0
        } else {
            done as f32 / total as f32
        };
        let fraction = match (stage, walked) {
            (LoadStage::WarmUp, _) => part * 0.5,
            (LoadStage::Renderer, true) => 0.5 + part * 0.5,
            (LoadStage::Renderer, false) => part,
            // The client's opening was the first half.
            (LoadStage::Game, _) => OPENING_SHARE + part * (1.0 - OPENING_SHARE),
        };
        Self {
            stage,
            done,
            total,
            fraction,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl LoadProgress {
    /// Progress in the game's own start.
    pub(crate) fn game(fraction: f32) -> Self {
        // A fraction that is not a number reads as none.
        let part = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        let mut now = Self::new(LoadStage::Game, ((part * 100.0) as u32, 100), false);
        now.fraction = OPENING_SHARE + part * (1.0 - OPENING_SHARE);
        now
    }
}

/// Called on the window's thread as a client opens ([`crate::ClientDesc::loading`]).
pub type LoadingHook = Box<dyn FnMut(&LoadProgress)>;

/// Runs `build`, which makes a renderer on `device`, with its pipelines compiled on several
/// threads, and waits for them. When something fails it runs `build` once more without the
/// batch, so the error, or a feature's own way around it, is what it would have been.
pub(crate) fn built_together<T>(
    device: &Device,
    mut build: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let (built, batch) = device.pipeline_cache().batch(&mut build);
    settle(device, built, batch, build)
}

/// The rest of [`built_together`], once `batch` is done.
pub(crate) fn settle<T>(
    device: &Device,
    built: Result<T, String>,
    batch: PipelineBatch,
    mut build: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    // Always finished, so none of its pipelines is left waiting for a thread that is gone.
    let compiled = batch.finish();
    if device.is_lost() {
        return Err(lost_reason(device));
    }
    match (built, compiled) {
        (Ok(built), Ok(())) => Ok(built),
        (built, _) => {
            drop(built);
            build()
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// KERN-59: the bar never goes back, whether or not a warm-up walk came first.
    #[test]
    fn the_whole_start_counts_from_zero_to_one() {
        let at = |stage, at, walked| LoadProgress::new(stage, at, walked).fraction;
        assert_eq!(at(LoadStage::WarmUp, (0, 10), true), 0.0);
        assert_eq!(at(LoadStage::WarmUp, (10, 10), true), 0.5);
        assert_eq!(at(LoadStage::Renderer, (0, 100), true), 0.5);
        assert_eq!(at(LoadStage::Renderer, (100, 100), true), 1.0);
        assert_eq!(at(LoadStage::Renderer, (25, 100), false), 0.25);
        assert_eq!(at(LoadStage::Renderer, (0, 0), false), 1.0);
        let game = |fraction| LoadProgress::game(fraction).fraction;
        assert_eq!([0.0, 0.5, 1.0, 7.0].map(game), [0.5, 0.75, 1.0, 1.0]);
        assert_eq!([-1.0, f32::NAN].map(game), [0.5, 0.5]);
        assert_eq!(LoadProgress::game(0.42).done, 42);
    }
}
