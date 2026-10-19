//! Pokered: an engine reimplementation of the Game Boy RPG from the pret/pokered disassembly.
//!
//! The engine and this code are ours; the content is not. The game reads a data pack the
//! player makes from their own pokered clone with `pokered-import` ([`import`]), in the
//! engine's formats ([`pack`]), and keeps outside this repository.
//!
//! The vertical slice: Red's house, Pallet Town, Oak's lab (pick a starter), Route 1 with wild
//! battles, trainers who fight when talked to, and every other map to walk around with its
//! signs and people; battles, creatures, the party screen and the Pokédex by the first
//! generation's rules. See `README.md`.
//!
//! The design notes are in `docs/`, all Open. The answers it was made with are in `game.ron`.

#![forbid(unsafe_code)]

pub mod battle;
pub mod bot;
pub mod client;
pub mod data;
pub mod dex;
pub mod evolution;
pub mod fight;
pub mod gfx;
pub mod import;
pub mod input;
pub mod learn;
pub mod menus;
pub mod mon;
pub mod moves;
pub mod overworld;
pub mod pack;
pub mod party;
pub mod script;
pub mod session;
pub mod sound;
pub mod story;
pub mod trainer;
pub mod voxel;

use std::sync::atomic::{AtomicU32, Ordering};

use euc_narrative::dialogue::TextBoxParams;

/// Fixed ticks per second, as the Game Boy's frames.
pub const TICK_HZ: f32 = 60.0;

/// Ticks a character takes at the text speed the options picked (see [`set_text_speed`]).
static TEXT_TICKS: AtomicU32 = AtomicU32::new(2);

/// Sets how fast text boxes reveal text: ticks a character (1 fast, 2 medium, 4 slow).
pub fn set_text_speed(ticks_per_char: u32) {
    TEXT_TICKS.store(ticks_per_char.clamp(1, 8), Ordering::Relaxed);
}

/// How text boxes reveal text: two rows, a character every few ticks as the options' text
/// speed says (two at medium), one while A or B is held.
pub fn text_box_params() -> TextBoxParams {
    TextBoxParams {
        rows: 2,
        ticks_per_char: TEXT_TICKS.load(Ordering::Relaxed),
        fast_ticks_per_char: 1,
        scroll_ticks: 4,
    }
}

/// Plugin entry. `build` registers the name; the game runs in its window through
/// [`client::run`].
pub struct PokeredPlugin;

impl euc_kernel::EnginePlugin for PokeredPlugin {
    fn name(&self) -> &'static str {
        "pokered"
    }

    fn build(&self, _app: &mut euc_kernel::App) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_kernel::{App, AppDesc};

    #[test]
    fn plugin_loads() {
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&PokeredPlugin).unwrap();
        assert_eq!(app.plugins(), &["pokered"]);
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick().0, 1);
    }
}
