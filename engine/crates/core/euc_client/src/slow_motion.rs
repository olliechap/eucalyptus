//! What slows down with the game (KERN-52): the interface and its sounds, each by choice.

use euc_audio::AudioEngine;

/// What follows the game's speed ([`Client::time_flow`](crate::Client::time_flow)) besides the
/// world. By default nothing does: a menu over a stopped game still moves, and music plays on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlowsWithGame {
    /// The interface: [`Client::ui_dt`](crate::Client::ui_dt) gives game time, so its
    /// transitions slow down and freeze too.
    pub ui: bool,
    /// The sound buses that play slower and lower with the game, by name, each with the buses
    /// under it: usually `sfx` and `ambience`, and not `music`, `ui` or `voice`. They follow the
    /// slow motion and not a freeze, so the hit that froze the game is heard whole. At speed 0
    /// they are silent, and go on from where they were. A name the engine has no bus for is
    /// skipped.
    pub sound_buses: Vec<String>,
}

/// The buses slowed by [`follow`], so a bus taken off the list gets its speed back.
#[derive(Debug, Default)]
pub(crate) struct SlowedBuses {
    slowed: Vec<String>,
}

impl SlowedBuses {
    /// Sets each listed bus to `speed`, and buses no longer listed back to normal.
    pub(crate) fn follow(&mut self, engine: &mut AudioEngine, buses: &[String], speed: f64) {
        let mut set = |name: &str, speed: f32| {
            if let Some(bus) = engine.bus_named(name) {
                let _ = engine.set_bus_speed(bus, speed);
            }
        };
        if self.slowed != buses {
            for name in self.slowed.iter().filter(|name| !buses.contains(name)) {
                set(name, 1.0);
            }
            self.slowed = buses.to_vec();
        }
        for name in buses {
            set(name, speed as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_audio::AudioConfig;

    use super::*;

    #[test]
    fn only_the_listed_buses_slow_and_one_taken_off_recovers() {
        let mut engine = AudioEngine::new(AudioConfig::default()).unwrap();
        let mut slowed = SlowedBuses::default();
        let speed = |engine: &AudioEngine, name: &str| {
            let bus = engine.bus_named(name).unwrap();
            engine.buses()[bus.0 as usize].speed
        };
        let both = ["sfx".to_string(), "no such bus".into(), "ambience".into()];
        slowed.follow(&mut engine, &both, 0.5);
        assert_eq!(speed(&engine, "sfx"), 0.5);
        assert_eq!(speed(&engine, "ambience"), 0.5);
        assert_eq!(speed(&engine, "music"), 1.0);
        slowed.follow(&mut engine, &both[..1], 0.4);
        assert_eq!(speed(&engine, "sfx"), 0.4);
        assert_eq!(speed(&engine, "ambience"), 1.0);
    }
}
