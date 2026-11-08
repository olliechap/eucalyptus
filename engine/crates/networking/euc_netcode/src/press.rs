//! The view time at the trigger press (NETC-18).
//!
//! A shot's view time is the server tick the client drew when the player pressed, not when the
//! tick's frame was built: with the screen redrawn several times a tick, the frame on screen at
//! the press can be most of a tick older than the one at the build. The game stamps each press as
//! its input pump handles it with [`PressViews::record`], which keeps the render tick of the frame
//! on screen (set at each `Extract` by `PredictionClient::interpolate`). When the tick's frame has
//! a press of a button in `NetcodeConfig::view_press_buttons` (a rising edge, or the button down
//! where the last frame had it up), the first recorded press of such a button gives the frame's
//! view lag, and remote entities are posed at that render tick for the tick's prediction, so the
//! client's drawn trace and the server's rewound view are one moment. Otherwise the frame keeps
//! the view drawn when it was built. A frame with a masked press and no recorded one is counted
//! (`unstamped_presses`).
//!
//! The frame carries one view time, so two masked buttons pressed in one frame (two weapon slots)
//! share the first press's view: each slot's shot is traced, and claimed, at that one view.

/// Presses a [`PressViews`] keeps between two frames; more are dropped and counted.
pub const PRESS_VIEWS: usize = 8;

/// Counts since the client plugin was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PressStats {
    /// Presses recorded.
    pub recorded: u64,
    /// Frames whose view time was a recorded press's.
    pub used: u64,
    /// Frames with a press of a masked button and no recorded press: they keep the per-frame
    /// view. A game whose pump never calls [`PressViews::record`] counts every shot here.
    pub unstamped_presses: u64,
    /// Presses refused: the ring was full, or nothing had been drawn yet.
    pub dropped: u64,
}

/// The client's presses since the last frame was built, each with the render tick on screen when
/// the game handled it: a world resource the netcode client plugin inserts. A fixed ring: never
/// allocates.
#[derive(Clone, Debug, Default)]
pub struct PressViews {
    presses: [(u8, f64); PRESS_VIEWS],
    len: usize,
    /// The render tick of the frame on screen: the last `Extract`'s.
    drawn: Option<f64>,
    stats: PressStats,
    warned: bool,
}

impl euc_ecs::Resource for PressViews {}

impl PressViews {
    /// Stamps a press of `button` with the render tick on screen. Call it from the input pump as
    /// each press is handled, before the tick's frame is built. `false` when it was dropped (the
    /// ring is full, or nothing has been drawn).
    pub fn record(&mut self, button: u8) -> bool {
        match self.drawn {
            Some(tick) if self.len < PRESS_VIEWS => {
                self.presses[self.len] = (button, tick);
                self.len += 1;
                self.stats.recorded += 1;
                true
            }
            _ => {
                self.stats.dropped += 1;
                false
            }
        }
    }

    /// The render tick of the frame on screen, which a press now would take.
    pub fn drawn_tick(&self) -> Option<f64> {
        self.drawn
    }

    pub fn stats(&self) -> PressStats {
        self.stats
    }

    pub(crate) fn set_drawn(&mut self, tick: f64) {
        self.drawn = Some(tick);
    }

    /// The view of the first recorded press of a button in `pressed` (a bit mask), for the frame
    /// being built; every recorded press goes with it. A masked press with none recorded is
    /// counted.
    pub(crate) fn take(&mut self, pressed: u64) -> Option<f64> {
        let found = self.presses[..self.len]
            .iter()
            .find(|(b, _)| *b < 64 && pressed & (1u64 << b) != 0)
            .map(|p| p.1);
        self.len = 0;
        if pressed != 0 {
            match found {
                Some(_) => self.stats.used += 1,
                None => {
                    self.stats.unstamped_presses += 1;
                    if !self.warned {
                        self.warned = true;
                        tracing::debug!(
                            "netcode: a fire press had no recorded press view; the game's input \
                             pump should call PressViews::record"
                        );
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_press_of_a_masked_button_wins_and_the_rest_go() {
        let mut p = PressViews::default();
        assert!(!p.record(0), "nothing drawn yet");
        p.set_drawn(100.25);
        assert!(p.record(3));
        p.set_drawn(100.5);
        assert!(p.record(0));
        assert!(p.record(0));
        // Button 0 is masked, 3 is not.
        assert_eq!(p.take(1), Some(100.5));
        assert_eq!(p.take(1), None, "taken with the frame");
        assert_eq!(p.stats().unstamped_presses, 1);
        assert!(p.record(3));
        assert_eq!(p.take(0), None, "no masked press: nothing counted");
        assert_eq!(p.stats().unstamped_presses, 1);
        for _ in 0..PRESS_VIEWS {
            assert!(p.record(1));
        }
        assert!(!p.record(1));
        assert_eq!(p.stats().dropped, 2);
        assert_eq!(p.take(0b10), Some(100.5));
        assert_eq!(p.stats().used, 2);
    }
}
