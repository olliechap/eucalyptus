//! The kernel plugin: the world clock moves once a fixed tick (WTHR-01), and the sky, the
//! season (WTHR-15), the data layers' signals (WTHR-15) and the weather follow it.

use std::sync::{Arc, Mutex};

use euc_ecs::World;
use euc_kernel::{App, EnginePlugin, FramePhase};

use crate::celestial::{celestial, CelestialSettings, CelestialState};
use crate::clipmap::{WetnessClipmap, CLIPMAP_LEVELS, CLIPMAP_SIDE};
use crate::clock::{time_scale_setting, SeasonCalendar, SeasonState, WorldClock};
use crate::grid::WeatherGrid;
use crate::layers::{write_layer_context, NightHours};
use crate::shelter::ShelterMap;
use crate::wetness::{SurfaceWetness, WetnessDrivers, WetnessSettings};
use crate::EnvError;
use crate::WindField;

/// The plugin's name in the app.
pub const WEATHER_PLUGIN: &str = "weather";

/// The order of the weather callback in `FramePhase::Tick`: after physics has recorded the
/// previous poses (-100) and before netcode (-10) and the world's own schedule, so every
/// system of a tick reads that tick's game time.
pub const WEATHER_TICK_ORDER: i32 = -50;

/// One fixed tick of time and weather on `world`: the clock moves by `nominal_tick_dt` seconds
/// of tick time (`1 / tick_rate`) and the sky follows it. This is what the plugin calls; a world stepped without a
/// kernel app (a headless ECS run, a test) calls it once a tick before its schedule.
///
/// It also keeps the [`SeasonState`] resource at the clock's time and writes the world's
/// [`euc_world::LayerContext`] (inserted if absent): the hour, the latched season id and the
/// [`crate::NIGHT_FLAG`] flag, for world partition's layer conditions (WTHR-15).
pub fn tick_weather(world: &mut World, nominal_tick_dt: f64) {
    let Some(clock) = world.resource_mut::<WorldClock>() else {
        return;
    };
    clock.advance(nominal_tick_dt);
    let clock = *clock;
    refresh_sky(world, &clock);
    refresh_season(world, &clock);
    write_layer_context(world, &clock);
    update_grid(world, &clock, nominal_tick_dt);
}

/// Sets [`SeasonState`] to `clock`'s place in the world's calendar.
fn refresh_season(world: &mut World, clock: &WorldClock) {
    let calendar = world
        .resource::<SeasonCalendar>()
        .copied()
        .unwrap_or_default();
    let state = calendar.state_at(clock);
    match world.resource_mut::<SeasonState>() {
        Some(season) => *season = state,
        None => world.insert_resource(state),
    }
}

/// Moves the [`WeatherGrid`], where the world has one, to `clock`'s time. `tick_dt` is the
/// tick's nominal length, 0 when the clock did not tick: it sets the slice of exposure classes
/// and clipmap rows refreshed.
fn update_grid(world: &mut World, clock: &WorldClock, tick_dt: f64) {
    let calendar = world
        .resource::<SeasonCalendar>()
        .copied()
        .unwrap_or_default();
    let Some(grid) = world.resource_mut::<WeatherGrid>() else {
        return;
    };
    grid.update(clock, &calendar);
    // A wind field in the same world follows the grid. It is taken out for the pass so the
    // grid can be read while the field is written.
    if let Some(mut wind) = world.remove_resource::<WindField>() {
        if let Some(grid) = world
            .resource::<WeatherGrid>()
            .filter(|_| wind.auto_follow())
        {
            wind.follow(grid);
        }
        world.insert_resource(wind);
    }
    // Surface wetness integrates the grid's weather, dried by the sun and the wind.
    if let Some(mut wetness) = world.remove_resource::<SurfaceWetness>() {
        let drivers = wetness_drivers(world, clock);
        let settings = world
            .resource::<WetnessSettings>()
            .copied()
            .unwrap_or_default();
        if let Some(grid) = world.resource::<WeatherGrid>() {
            wetness.update(grid, drivers);
            // WTHR-09: a slice of regions' exposure classes, round-robin at the wetness rate.
            let regions = wetness.class_slice(grid.region_count(), settings.refresh_hz, tick_dt);
            wetness.update_classes(grid, drivers, regions);
        }
        // A client's clipmap, where the renderer put one, refreshes at the same rate.
        if let Some(mut clipmap) = world.remove_resource::<WetnessClipmap>() {
            let rows = if tick_dt.is_finite() && tick_dt > 0.0 {
                (f64::from(CLIPMAP_SIDE * CLIPMAP_LEVELS as u32)
                    * f64::from(settings.refresh_hz)
                    * tick_dt)
                    .ceil() as u32
            } else {
                0
            };
            clipmap.refresh(&wetness, world.resource::<ShelterMap>(), rows);
            world.insert_resource(clipmap);
        }
        world.insert_resource(wetness);
    }
}

/// What dries the ground in `world` at `clock`'s time: its sun and its wind, or the defaults.
pub fn wetness_drivers(world: &World, clock: &WorldClock) -> WetnessDrivers {
    let fallback = WetnessDrivers::default();
    WetnessDrivers {
        sun_elevation_deg: world
            .resource::<CelestialState>()
            .map_or(fallback.sun_elevation_deg, |sky| sky.sun.elevation_deg),
        wind_speed_m_s: world
            .resource::<WindField>()
            .filter(|wind| wind.follows_weather())
            .map_or(fallback.wind_speed_m_s, |wind| {
                wind.prevailing(clock.seconds()).1
            }),
    }
}

/// Sets [`CelestialState`] to the sky of `clock`, where the world has a place under the sky.
fn refresh_sky(world: &mut World, clock: &WorldClock) {
    let Some(settings) = world.resource::<CelestialSettings>().copied() else {
        return;
    };
    let sky = celestial(clock, &settings);
    match world.resource_mut::<CelestialState>() {
        Some(state) => *state = sky,
        None => world.insert_resource(sky),
    }
}

/// Puts time and weather's resources in `world` where they are absent, and registers the
/// reflected ones, so the clock is readable by path. A resource already there is left as it is.
pub fn install_weather(world: &mut World, clock: WorldClock) {
    if world.resource::<WorldClock>().is_none() {
        world.insert_resource(clock);
    }
    if world.resource::<SeasonCalendar>().is_none() {
        world.insert_resource(SeasonCalendar::default());
    }
    if world.resource::<CelestialSettings>().is_none() {
        world.insert_resource(CelestialSettings::default());
    }
    if world.resource::<WetnessSettings>().is_none() {
        world.insert_resource(WetnessSettings::default());
    }
    if world.resource::<NightHours>().is_none() {
        world.insert_resource(NightHours::default());
    }
    if let Some(clock) = world.resource::<WorldClock>().copied() {
        refresh_sky(world, &clock);
        refresh_season(world, &clock);
        update_grid(world, &clock, 0.0);
    }
    world.register_reflect_resource::<WorldClock>();
    world.register_reflect_resource::<SeasonCalendar>();
    world.register_reflect_resource::<CelestialSettings>();
    world.register_reflect_resource::<CelestialState>();
}

/// Time and weather under the kernel's frame loop. Servers and clients both install it.
pub struct WeatherPlugin {
    world: Arc<Mutex<World>>,
    clock: WorldClock,
    wetness: WetnessSettings,
    night: NightHours,
}

impl WeatherPlugin {
    /// The plugin with the default clock (midnight of day 1, year 0, at `env.time_scale`'s
    /// default). A [`WorldClock`] already in the world wins over it.
    pub fn new(world: Arc<Mutex<World>>) -> Self {
        Self {
            world,
            clock: WorldClock::default(),
            wetness: WetnessSettings::default(),
            night: NightHours::default(),
        }
    }

    /// The plugin for a game's resolved settings: the clock it inserts runs at the game's
    /// `env.time_scale`, and the [`WetnessSettings`] it inserts are the game's
    /// `env.wetness_hz` and `env.server_precise_wetness`, and the [`NightHours`] it inserts
    /// are the game's `env.night_on_hour` and `env.night_off_hour`. Settings already in the
    /// world win.
    pub fn from_settings(
        world: Arc<Mutex<World>>,
        values: &euc_reflect::settings::Resolved,
    ) -> Result<Self, EnvError> {
        let mut plugin = Self::new(world);
        if let Some(scale) = time_scale_setting(values)? {
            plugin.clock.time_scale = scale;
        }
        plugin.wetness = WetnessSettings::from_settings(values)?;
        plugin.night = NightHours::from_settings(values)?;
        Ok(plugin)
    }

    /// The clock the plugin inserts when the world has none.
    pub fn with_clock(mut self, clock: WorldClock) -> Self {
        self.clock = clock;
        self
    }
}

impl EnginePlugin for WeatherPlugin {
    fn name(&self) -> &'static str {
        WEATHER_PLUGIN
    }

    fn build(&self, app: &mut App) {
        if let Ok(mut world) = self.world.lock() {
            if world.resource::<WetnessSettings>().is_none() {
                world.insert_resource(self.wetness);
            }
            if world.resource::<NightHours>().is_none() {
                world.insert_resource(self.night);
            }
            install_weather(&mut world, self.clock);
        }
        let world = Arc::clone(&self.world);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            WEATHER_TICK_ORDER,
            "weather.tick",
            move |ctx| {
                // The nominal tick, not `ctx.clock.tick_dt()`: that carries a client's
                // clock-sync nudge, and tick `n` must be the same game time on every machine.
                let dt = 1.0 / f64::from(ctx.clock.tick_rate());
                // A poisoned lock means a panic elsewhere this tick; skip it.
                if let Ok(mut world) = world.lock() {
                    tick_weather(&mut world, dt);
                }
            },
        );
    }
}
