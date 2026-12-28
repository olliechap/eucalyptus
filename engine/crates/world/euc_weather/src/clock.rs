//! The world clock and calendar (WTHR-01).
//!
//! [`WorldClock`] stores one number, `game_seconds` since the world epoch: midnight at the start
//! of day 1 of year 0. Hour, day, day of year, year and season are derived from it on demand, so
//! there is one source of truth. A year is 365 days of 86,400 seconds; there are no leap years.
//!
//! The clock moves only through [`WorldClock::advance`], which the [`WeatherPlugin`]
//! (crate::WeatherPlugin) calls once a fixed tick. It never reads wall time.

use euc_ecs::Resource;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::EnvError;

/// Game seconds in a day.
pub const SECONDS_PER_DAY: f64 = 86_400.0;
/// Days in a year. There are no leap years.
pub const DAYS_PER_YEAR: u16 = 365;
/// Game seconds in a year.
pub const SECONDS_PER_YEAR: f64 = SECONDS_PER_DAY * DAYS_PER_YEAR as f64;
/// The largest time scale, the top of the `env.time_scale` range: a game day a real minute.
pub const MAX_TIME_SCALE: f64 = 1440.0;
/// The default time scale, `env.time_scale`'s default: a real second is two game minutes.
pub const DEFAULT_TIME_SCALE: f64 = 120.0;
/// The setting a game's time scale comes from.
pub const TIME_SCALE_SETTING: &str = "env.time_scale";
/// The setting of how many times a second a server sends its clock and the next regions.
pub const SNAPSHOT_HZ_SETTING: &str = "env.snapshot_hz";
/// The default of `env.snapshot_hz`.
pub const DEFAULT_SNAPSHOT_HZ: u32 = 1;

/// In-game time. `game_seconds` is the only stored clock; calendar values are derived.
///
/// The fields are public so a snapshot, a save or a test can write them; [`Self::advance`] and
/// the derived readers treat a negative or non-finite `game_seconds` as 0 and clamp
/// `time_scale` to `0..=`[`MAX_TIME_SCALE`] (NaN reads as 0), so a bad write cannot produce a
/// calendar value out of range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[euc_reflect::script_api(resource)]
pub struct WorldClock {
    /// Game seconds since the epoch, midnight at the start of day 1 of year 0. Never negative.
    pub game_seconds: f64,
    /// Game seconds per second of tick time. 0 freezes the clock; 1 runs it 1:1.
    pub time_scale: f64,
    /// A paused clock ignores [`Self::advance`]; `time_scale` is kept for the resume.
    pub paused: bool,
}

impl Resource for WorldClock {}

impl Default for WorldClock {
    fn default() -> Self {
        Self {
            game_seconds: 0.0,
            time_scale: DEFAULT_TIME_SCALE,
            paused: false,
        }
    }
}

impl WorldClock {
    /// A running clock at `game_seconds` with `time_scale`, both cleaned as
    /// [`Self::set_seconds`] and [`Self::set_time_scale`] clean them.
    pub fn new(game_seconds: f64, time_scale: f64) -> Self {
        let mut clock = Self {
            game_seconds: 0.0,
            time_scale: 0.0,
            paused: false,
        };
        clock.set_seconds(game_seconds);
        clock.set_time_scale(time_scale);
        clock
    }

    /// A clock at `hour` (0 to 24) of `day_of_year` (1 to 365) in `year`, at the default scale.
    /// Out-of-range days and hours are clamped.
    pub fn at(year: u32, day_of_year: u16, hour: f32) -> Self {
        let day = f64::from(day_of_year.clamp(1, DAYS_PER_YEAR) - 1);
        let hour = if hour.is_finite() {
            f64::from(hour).clamp(0.0, 24.0)
        } else {
            0.0
        };
        Self::new(
            f64::from(year) * SECONDS_PER_YEAR + day * SECONDS_PER_DAY + hour * 3600.0,
            DEFAULT_TIME_SCALE,
        )
    }

    /// Moves the clock by one fixed tick of `tick_dt` seconds: `tick_dt * time_scale` game
    /// seconds. Does nothing while paused, or for a `tick_dt` that is not finite and positive.
    ///
    /// `tick_dt` is the nominal tick length, `1 / tick_rate`, not the kernel's
    /// `TickClock::tick_dt`, which carries a client's clock-sync nudge: tick `n` is the same
    /// game time on every machine.
    pub fn advance(&mut self, tick_dt: f64) {
        if self.paused || !tick_dt.is_finite() || tick_dt <= 0.0 {
            return;
        }
        self.game_seconds = self.seconds() + tick_dt * self.effective_time_scale();
    }

    /// `time_scale` as [`Self::advance`] uses it: clamped to `0..=`[`MAX_TIME_SCALE`], NaN as 0.
    pub fn effective_time_scale(&self) -> f64 {
        clean_scale(self.time_scale)
    }

    /// `game_seconds` as the readers use it: 0 when negative or not finite.
    pub fn seconds(&self) -> f64 {
        if self.game_seconds.is_finite() {
            self.game_seconds.max(0.0)
        } else {
            0.0
        }
    }

    /// Authoritative set. Negative values clamp to 0; a non-finite value is ignored. Networked
    /// modes accept this only on the server.
    pub fn set_seconds(&mut self, game_seconds: f64) {
        if game_seconds.is_finite() {
            self.game_seconds = game_seconds.max(0.0);
        }
    }

    /// Sets the time scale, clamped to `0..=`[`MAX_TIME_SCALE`]; NaN sets 0.
    pub fn set_time_scale(&mut self, time_scale: f64) {
        self.time_scale = clean_scale(time_scale);
    }

    /// Game seconds since the last midnight, in `[0, 86400)`.
    pub fn seconds_of_day(&self) -> f64 {
        let s = self.seconds() % SECONDS_PER_DAY;
        // `%` of a non-negative finite value is already in range; this guards the type's edge.
        if s < SECONDS_PER_DAY {
            s
        } else {
            0.0
        }
    }

    /// The hour of the day, in `[0, 24)`.
    pub fn hour(&self) -> f32 {
        let hour = (self.seconds_of_day() / 3600.0) as f32;
        // The last f64 instants of a day round up to 24.0 in f32.
        if hour < 24.0 {
            hour
        } else {
            f32::from_bits(24.0f32.to_bits() - 1)
        }
    }

    /// Whole days since the epoch, from 0.
    pub fn day(&self) -> u64 {
        (self.seconds() / SECONDS_PER_DAY) as u64
    }

    /// The day of the year, `1..=365`.
    pub fn day_of_year(&self) -> u16 {
        (self.day() % u64::from(DAYS_PER_YEAR)) as u16 + 1
    }

    /// Whole years since the epoch, from 0. Saturates at `u32::MAX`.
    pub fn year(&self) -> u32 {
        u32::try_from(self.day() / u64::from(DAYS_PER_YEAR)).unwrap_or(u32::MAX)
    }

    /// The season on this day by the world's calendar.
    pub fn season(&self, calendar: &SeasonCalendar) -> Season {
        calendar.season_of(self.day_of_year())
    }

    /// The clock a game starts with: the default clock at the game's resolved
    /// `env.time_scale`. A missing key keeps the default; a value that is not a number in
    /// `0..=1440` is an error.
    pub fn from_settings(values: &euc_reflect::settings::Resolved) -> Result<Self, EnvError> {
        let mut clock = Self::default();
        if let Some(scale) = time_scale_setting(values)? {
            clock.time_scale = scale;
        }
        Ok(clock)
    }
}

/// The game's resolved `env.time_scale`, if it has one.
pub(crate) fn time_scale_setting(
    values: &euc_reflect::settings::Resolved,
) -> Result<Option<f64>, EnvError> {
    match values.get(TIME_SCALE_SETTING) {
        None => Ok(None),
        Some(value) => match value.as_f64() {
            Some(scale) if (0.0..=MAX_TIME_SCALE).contains(&scale) => Ok(Some(scale)),
            _ => Err(EnvError::BadSetting {
                key: TIME_SCALE_SETTING,
                value: value.to_json().to_string(),
            }),
        },
    }
}

/// The game's resolved `env.snapshot_hz`, or its default: what a server gives
/// `euc_gameplay_net`'s `NetWeatherPlugin::install`.
pub fn snapshot_hz(values: &euc_reflect::settings::Resolved) -> Result<u32, EnvError> {
    use euc_reflect::settings::SettingValue;
    match values.get(SNAPSHOT_HZ_SETTING) {
        None => Ok(DEFAULT_SNAPSHOT_HZ),
        Some(SettingValue::Int(hz)) if (1..=10).contains(hz) => Ok(*hz as u32),
        Some(value) => Err(EnvError::BadSetting {
            key: SNAPSHOT_HZ_SETTING,
            value: value.to_json().to_string(),
        }),
    }
}

fn clean_scale(scale: f64) -> f64 {
    if scale.is_nan() {
        0.0
    } else {
        scale.clamp(0.0, MAX_TIME_SCALE)
    }
}

/// A season of the year.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
#[euc_reflect::script_api]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// The four seasons in calendar order.
    pub const ALL: [Season; 4] = [
        Season::Spring,
        Season::Summer,
        Season::Autumn,
        Season::Winter,
    ];

    /// 0 for spring to 3 for winter: the index into per-season tables.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The day of the year each season starts on, for one world. A season runs from its start day
/// to the day before the next season's start, wrapping over the new year.
///
/// The default is the northern hemisphere's astronomical seasons. Part of the world's settings
/// (module spec, "Season calendar"). Data-layer ids are not here: a world's layer table names
/// the seasons a layer is on in, and the weather tells it the season (WTHR-15).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
pub struct SeasonCalendar {
    pub spring_start_day: u16,
    pub summer_start_day: u16,
    pub autumn_start_day: u16,
    pub winter_start_day: u16,
    /// How many days at the end of each season blend into the next (WTHR-15): over them
    /// [`SeasonState::blend`] ramps from 0 to 1. 0 steps at the season's start. Never longer
    /// than the shortest season.
    #[serde(default = "default_blend_days")]
    pub blend_days: u16,
}

/// [`SeasonCalendar::blend_days`]'s default: two weeks.
const DEFAULT_BLEND_DAYS: u16 = 14;

fn default_blend_days() -> u16 {
    DEFAULT_BLEND_DAYS
}

/// Where the clock is in the season calendar (WTHR-15): a pure function of the clock and the
/// calendar, [`SeasonCalendar::state_at`]. A resource the plugin keeps in step with the clock,
/// beside [`crate::CelestialState`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeasonState {
    /// The season the day falls in.
    pub season: Season,
    /// The season after it.
    pub next: Season,
    /// How far through `season` the clock is, on the fractional day, in `[0, 1)`.
    pub progress: f32,
    /// 0 until the season's last [`SeasonCalendar::blend_days`], then rising to 1 at the next
    /// season's start, on the fractional day. What blends `season`'s values toward `next`'s.
    pub blend: f32,
}

impl Resource for SeasonState {}

impl Default for SeasonState {
    fn default() -> Self {
        SeasonCalendar::default().state_at(&WorldClock::default())
    }
}

impl Resource for SeasonCalendar {}

impl Default for SeasonCalendar {
    fn default() -> Self {
        Self::northern()
    }
}

impl SeasonCalendar {
    /// Northern hemisphere: spring from day 80 (21 March), summer 172, autumn 266, winter 355.
    pub const fn northern() -> Self {
        Self {
            spring_start_day: 80,
            summer_start_day: 172,
            autumn_start_day: 266,
            winter_start_day: 355,
            blend_days: DEFAULT_BLEND_DAYS,
        }
    }

    /// Southern hemisphere: the northern calendar half a year out, so spring starts on day 266.
    pub const fn southern() -> Self {
        Self {
            spring_start_day: 266,
            summer_start_day: 355,
            autumn_start_day: 80,
            winter_start_day: 172,
            blend_days: DEFAULT_BLEND_DAYS,
        }
    }

    /// A checked calendar: every start day is in `1..=365`, no two are the same, and the
    /// seasons come in order around the year (spring, summer, autumn, winter, from whichever
    /// starts first). It blends over the default 14 days, or steps where the shortest season
    /// is shorter.
    pub fn new(spring: u16, summer: u16, autumn: u16, winter: u16) -> Result<Self, EnvError> {
        let mut calendar = Self {
            spring_start_day: spring,
            summer_start_day: summer,
            autumn_start_day: autumn,
            winter_start_day: winter,
            blend_days: 0,
        };
        calendar.validate()?;
        calendar.blend_days = DEFAULT_BLEND_DAYS.min(calendar.shortest_season_days());
        calendar.validate()?;
        Ok(calendar)
    }

    /// Checks the rules [`Self::new`] lists.
    pub fn validate(&self) -> Result<(), EnvError> {
        let starts = self.starts();
        if starts
            .iter()
            .any(|(day, _)| !(1..=DAYS_PER_YEAR).contains(day))
        {
            return Err(EnvError::BadCalendar(
                "season start days must be in 1..=365".into(),
            ));
        }
        // Walking the seasons in order from spring, the start day must rise, with exactly one
        // wrap over the new year (or none when spring starts the year).
        let wraps = (0..4)
            .filter(|&i| starts[(i + 1) % 4].0 <= starts[i].0)
            .count();
        if wraps != 1 {
            return Err(EnvError::BadCalendar(
                "season start days must be distinct and in season order around the year".into(),
            ));
        }
        if self.blend_days > self.shortest_season_days() {
            return Err(EnvError::BadCalendar(format!(
                "blend_days {} is longer than the shortest season, {} days",
                self.blend_days,
                self.shortest_season_days()
            )));
        }
        Ok(())
    }

    /// The days of `season`, from its start to the next season's start.
    fn season_days(&self, season: Season) -> u16 {
        let year = DAYS_PER_YEAR;
        let start = self.start_day(season).clamp(1, year);
        let next = self
            .start_day(Season::ALL[(season.index() + 1) % 4])
            .clamp(1, year);
        (next + year - start) % year
    }

    fn shortest_season_days(&self) -> u16 {
        Season::ALL
            .into_iter()
            .map(|season| self.season_days(season))
            .min()
            .unwrap_or(0)
    }

    /// Where `clock` is in the calendar: its season and the next, how far through the season
    /// it is and how far the season has blended into the next, both on the fractional day. A
    /// pure function of `game_seconds`, so a snapshot's clock rebuilds it.
    ///
    /// `blend` is 0 until the season's last [`Self::blend_days`] and rises linearly to 1 at
    /// the next season's start, where the next season's state starts at 0: a value lerped by
    /// it has no jump at a season's start. With `blend_days` 0 it is always 0.
    pub fn state_at(&self, clock: &WorldClock) -> SeasonState {
        let day_of_year = clock.day_of_year();
        let season = self.season_of(day_of_year);
        let next = Season::ALL[(season.index() + 1) % 4];
        let year = DAYS_PER_YEAR;
        let length = f64::from(self.season_days(season));
        let whole_days = (day_of_year + year - self.start_day(season).clamp(1, year)) % year;
        let into = f64::from(whole_days) + clock.seconds_of_day() / SECONDS_PER_DAY;
        let (progress, blend) = if length > 0.0 {
            let progress = ((into / length) as f32).min(1.0 - f32::EPSILON);
            let blend_days = f64::from(self.blend_days).min(length);
            let blend = if blend_days > 0.0 {
                ((into - (length - blend_days)) / blend_days).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            (progress.max(0.0), blend)
        } else {
            (0.0, 0.0)
        };
        SeasonState {
            season,
            next,
            progress,
            blend,
        }
    }

    fn starts(&self) -> [(u16, Season); 4] {
        [
            (self.spring_start_day, Season::Spring),
            (self.summer_start_day, Season::Summer),
            (self.autumn_start_day, Season::Autumn),
            (self.winter_start_day, Season::Winter),
        ]
    }

    /// The first day of `season`.
    pub fn start_day(&self, season: Season) -> u16 {
        self.starts()[season.index()].0
    }

    /// The season `day_of_year` (1 to 365) falls in: the season with the latest start on or
    /// before the day, or, before the year's first start, the season with the latest start of
    /// all.
    pub fn season_of(&self, day_of_year: u16) -> Season {
        let starts = self.starts();
        let mut on_or_before: Option<(u16, Season)> = None;
        let mut latest = starts[0];
        for (day, season) in starts {
            if day > latest.0 {
                latest = (day, season);
            }
            if day <= day_of_year && on_or_before.is_none_or(|(best, _)| day > best) {
                on_or_before = Some((day, season));
            }
        }
        on_or_before.unwrap_or(latest).1
    }

    /// How far through `season`'s days `day_of_year` is, in `[0, 1)`; 0 on its first day.
    /// Meaningful when the day is in that season.
    pub fn season_progress(&self, day_of_year: u16) -> f32 {
        let season = self.season_of(day_of_year);
        let start = self.start_day(season);
        let next = self.start_day(Season::ALL[(season.index() + 1) % 4]);
        let year = DAYS_PER_YEAR;
        let length = (next + year - start) % year;
        let into = (day_of_year.clamp(1, year) + year - start) % year;
        if length == 0 {
            0.0
        } else {
            (f32::from(into) / f32::from(length)).min(1.0 - f32::EPSILON)
        }
    }
}
