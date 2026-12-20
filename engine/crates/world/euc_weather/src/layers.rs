//! Night and season signals for world partition's data layers (WTHR-15).
//!
//! Weather does not switch layers. It writes the world's [`LayerContext`] each tick: the hour,
//! the season id and the [`NIGHT_FLAG`] flag, and world partition evaluates its layers'
//! conditions against it (night is `Flag("env.night")`, winter `Seasons(in_season: (false,
//! false, false, true))` in RON). Weather owns the `env.` flag prefix only and never calls
//! `set_layer_state`, which would override a layer's condition.
//!
//! The night flag and the season id go through a latch, [`LayerSignals`]: it takes the pure
//! values at the clock's time and [`LAYER_DEADBAND_S`] earlier and moves only when they agree.
//! A clock running forward switches two game minutes after an edge, a backward correction
//! smaller than the deadband cannot flicker, and a set or a jump past the deadband switches at
//! once.

use euc_ecs::{Resource, World};
use euc_world::LayerContext;

use crate::clock::{Season, SeasonCalendar, WorldClock, SECONDS_PER_DAY};
use crate::EnvError;

/// The flag weather sets in the world's [`LayerContext`] while it is night.
pub const NIGHT_FLAG: &str = "env.night";
/// How long, in game seconds, the night flag and the season id must agree with the clock
/// before they move: a forward clock switches this long after an edge.
pub const LAYER_DEADBAND_S: f64 = 120.0;
/// The setting the hour night starts at comes from.
pub const NIGHT_ON_HOUR_SETTING: &str = "env.night_on_hour";
/// The setting the hour night ends at comes from.
pub const NIGHT_OFF_HOUR_SETTING: &str = "env.night_off_hour";

/// The hours of night, for the night data layers. A resource; [`crate::install_weather`]
/// inserts the defaults, 19:00 to 06:30.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightHours {
    /// `env.night_on_hour`: night starts at this hour of the day, `0..=24`.
    pub on_hour: f32,
    /// `env.night_off_hour`: night ends at this hour, `0..=24`. Before `on_hour` it wraps
    /// midnight; equal to it means there is no night.
    pub off_hour: f32,
}

impl Default for NightHours {
    fn default() -> Self {
        Self {
            on_hour: 19.0,
            off_hour: 6.5,
        }
    }
}

impl Resource for NightHours {}

impl NightHours {
    /// The game's resolved `env.night_on_hour` and `env.night_off_hour`. A key the game does
    /// not set keeps its default; a value that is not a number in `0..=24` is
    /// [`EnvError::BadSetting`].
    pub fn from_settings(values: &euc_reflect::settings::Resolved) -> Result<Self, EnvError> {
        let mut hours = Self::default();
        for (key, slot) in [
            (NIGHT_ON_HOUR_SETTING, &mut hours.on_hour),
            (NIGHT_OFF_HOUR_SETTING, &mut hours.off_hour),
        ] {
            match values.get(key) {
                None => {}
                Some(value) => match value.as_f64() {
                    Some(hour) if (0.0..=24.0).contains(&hour) => *slot = hour as f32,
                    _ => {
                        return Err(EnvError::BadSetting {
                            key,
                            value: value.to_json().to_string(),
                        })
                    }
                },
            }
        }
        Ok(hours)
    }

    /// Whether `hour` (`[0, 24)`; other values wrap, a non-finite one reads as 0) is night:
    /// from `on_hour` up to, not including, `off_hour`, wrapping midnight. Equal hours are no
    /// night.
    pub fn is_night(&self, hour: f32) -> bool {
        let hour = if hour.is_finite() { hour } else { 0.0 };
        self.night_at_second_of_day(f64::from(hour) * 3600.0)
    }

    /// The rule on seconds of the day, so an edge lands exactly on its game second.
    fn night_at_second_of_day(&self, second: f64) -> bool {
        let wrap = |s: f64| s.rem_euclid(SECONDS_PER_DAY);
        let (second, on, off) = (
            wrap(second),
            wrap(f64::from(self.on_hour) * 3600.0),
            wrap(f64::from(self.off_hour) * 3600.0),
        );
        if on == off {
            false
        } else if on < off {
            on <= second && second < off
        } else {
            second >= on || second < off
        }
    }

    /// Night at game time `seconds`.
    fn night_at(&self, seconds: f64) -> bool {
        self.night_at_second_of_day(WorldClock::new(seconds, 0.0).seconds_of_day())
    }
}

/// The latched night flag and season the data layers see. A resource the plugin keeps; see
/// the module docs for the rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerSignals {
    pub night: bool,
    pub season: Season,
}

impl Resource for LayerSignals {}

impl LayerSignals {
    /// The pure values at `c`'s time, unlatched: what the first tick takes.
    pub fn new(c: &WorldClock, cal: &SeasonCalendar, h: &NightHours) -> Self {
        Self::pure_at(c.seconds(), cal, h)
    }

    fn pure_at(seconds: f64, cal: &SeasonCalendar, h: &NightHours) -> Self {
        let day_of_year = WorldClock::new(seconds, 0.0).day_of_year();
        Self {
            night: h.night_at(seconds),
            season: cal.season_of(day_of_year),
        }
    }

    /// Moves each signal to its pure value at `c`'s time where that agrees with the pure value
    /// [`LAYER_DEADBAND_S`] earlier, and leaves it where they differ. Returns whether a signal
    /// changed.
    pub fn update(&mut self, c: &WorldClock, cal: &SeasonCalendar, h: &NightHours) -> bool {
        let t = c.seconds();
        let now = Self::pure_at(t, cal, h);
        let before = Self::pure_at((t - LAYER_DEADBAND_S).max(0.0), cal, h);
        let mut changed = false;
        if now.night == before.night && self.night != now.night {
            self.night = now.night;
            changed = true;
        }
        if now.season == before.season && self.season != now.season {
            self.season = now.season;
            changed = true;
        }
        changed
    }
}

/// Moves the world's [`LayerSignals`] to `clock` (taking the pure value where there are none
/// yet) and writes them into its [`LayerContext`], inserting one where it is absent. Only the
/// hour, the season and [`NIGHT_FLAG`] are written; other flags are kept.
pub(crate) fn write_layer_context(world: &mut World, clock: &WorldClock) {
    let calendar = world
        .resource::<SeasonCalendar>()
        .copied()
        .unwrap_or_default();
    let hours = world.resource::<NightHours>().copied().unwrap_or_default();
    let signals = match world.resource_mut::<LayerSignals>() {
        Some(signals) => {
            signals.update(clock, &calendar, &hours);
            *signals
        }
        None => {
            let signals = LayerSignals::new(clock, &calendar, &hours);
            world.insert_resource(signals);
            signals
        }
    };
    let hour = clock.hour();
    let season = signals.season.index() as u8;
    match world.resource_mut::<LayerContext>() {
        Some(context) => fill(context, hour, season, signals.night),
        None => {
            let mut context = LayerContext::default();
            fill(&mut context, hour, season, signals.night);
            world.insert_resource(context);
        }
    }
}

fn fill(context: &mut LayerContext, hour: f32, season: u8, night: bool) {
    context.hour = hour;
    context.season = season;
    // Only on a change, so a steady tick does not allocate.
    if night != context.flags.contains(NIGHT_FLAG) {
        if night {
            context.flags.insert(NIGHT_FLAG.to_string());
        } else {
            context.flags.remove(NIGHT_FLAG);
        }
    }
}
