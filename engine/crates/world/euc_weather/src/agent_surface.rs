//! `env_*`: time and weather inside a headless session's world, as an agent surface (WTHR-08),
//! built with the `tools` feature. `euc_engine_mcp` registers it.
//!
//! A session has no weather until `env_setup` gives it some: the clock, the sky, a weather
//! grid, a wind field that follows it and surface wetness, with a `weather.tick` system in
//! the world's schedule, so the session's own stepping moves them. The other tools then read
//! and change that state. `env_fast_forward` runs the session's ticks until the clock reaches
//! a game time; it is the same stepping as `session_step`, so the two agree to the bit.

use std::sync::Arc;

use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut, MAX_STEP};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Resource, World};
use euc_math::{DVec3, Vec3, WorldPos};
use serde_json::{json, Value};

use crate::{
    install_weather, tick_weather, CelestialSettings, CelestialState, ClimateProfile, FrontKind,
    OverrideId, RegionId, SeasonCalendar, ShelterMap, SurfaceSample, SurfaceWetness, WeatherFront,
    WeatherGrid, WeatherGridDesc, WeatherKind, WeatherOverride, WeatherState, WindField,
    WorldClock, DEFAULT_CELL_M, MAX_REGIONS, MAX_TIME_SCALE, RANK_CINEMATIC, RANK_SIM,
};

/// The invariants of this namespace (module spec, "Invariants to put in every prompt").
pub const ENV_INVARIANTS: [&str; 7] = [
    "The clock advances only by the nominal tick length times time_scale, inside Tick.",
    "WindField::sample is a pure function of position, altitude, game_seconds, seeds and \
     replicated state. Wind is not sent over the network.",
    "Client code cannot change fog or precipitation while env.competitive_lock is set.",
    "Override rank order is cinematic > mission > match > sim.",
    "No render, audio or physics types in euc_weather.",
    "No as_value on the tick. Snapshots use the packed form.",
    "ShelterMask is read from a cell payload. euc_weather does not depend on euc_terrain.",
];

/// The nominal tick length the session's `weather.tick` system advances the clock by. Set by
/// `env_setup` and refreshed by every `env_*` call from the session's tick rate.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WeatherTickDt(f64);

impl Resource for WeatherTickDt {}

/// Time and weather tools over a host's headless sessions.
pub struct EnvSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl EnvSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

fn world_of(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    session.require_mut::<World>("the world", "The host gives every session a world.")
}

fn not_set_up(id: &str) -> ToolError {
    ToolError::not_found(
        format!("weather in session `{id}`"),
        "Call env_setup on the session first.",
    )
}

/// The session's world with weather in it, its tick length refreshed from the session's rate.
fn weather_world(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    let id = session.id().to_string();
    let dt = 1.0 / f64::from(session.tick_rate().max(1));
    let world = world_of(session)?;
    if world.resource::<WeatherTickDt>().is_none() || world.resource::<WorldClock>().is_none() {
        return Err(not_set_up(&id));
    }
    world.insert_resource(WeatherTickDt(dt));
    Ok(world)
}

fn grid_of<'a>(world: &'a World, id: &str) -> Result<&'a WeatherGrid, ToolError> {
    world
        .resource::<WeatherGrid>()
        .ok_or_else(|| not_set_up(id))
}

fn vec3_schema(description: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3,
        "description": description
    })
}

fn position(args: Args<'_>, key: &str) -> Result<WorldPos, ToolError> {
    let pointer = format!("/{key}");
    let Some(Value::Array(parts)) = args.get(key) else {
        return Err(ToolError::invalid(pointer, "expected [x, y, z] in metres"));
    };
    let numbers: Vec<f64> = parts.iter().filter_map(Value::as_f64).collect();
    if numbers.len() != 3 || parts.len() != 3 || numbers.iter().any(|n| !n.is_finite()) {
        return Err(ToolError::invalid(pointer, "expected three finite numbers"));
    }
    Ok(WorldPos(DVec3::new(numbers[0], numbers[1], numbers[2])))
}

fn kind_names() -> Vec<String> {
    WeatherKind::ALL.iter().map(|k| format!("{k:?}")).collect()
}

fn parse_kind(name: &str, pointer: &str) -> Result<WeatherKind, ToolError> {
    WeatherKind::ALL
        .into_iter()
        .find(|kind| format!("{kind:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            ToolError::invalid(
                pointer,
                format!("expected one of {}", kind_names().join(", ")),
            )
        })
}

fn state_schema() -> Value {
    json!({
        "type": "object",
        "description": "A weather state. `kind` and `intensity` give the kind's usual look; \
                        any other field given replaces that look's value.",
        "properties": {
            "kind": { "enum": kind_names() },
            "intensity": { "type": "number", "minimum": 0, "maximum": 1 },
            "cloud_cover": { "type": "number", "minimum": 0, "maximum": 1 },
            "precip_mm_per_h": { "type": "number", "minimum": 0 },
            "fog_density": { "type": "number", "minimum": 0, "maximum": 1 },
            "temperature_c": { "type": "number" },
            "humidity": { "type": "number", "minimum": 0, "maximum": 1 },
            "lightning_per_min": { "type": "number", "minimum": 0 }
        },
        "required": ["kind"],
        "additionalProperties": false
    })
}

/// A weather state from JSON: the kind's look at the intensity over `base`'s temperature and
/// humidity, with any other field given put in its place.
fn parse_state(
    value: &Value,
    pointer: &str,
    base: &WeatherState,
) -> Result<WeatherState, ToolError> {
    let object = value
        .as_object()
        .ok_or_else(|| ToolError::invalid(pointer, "expected an object with a `kind`"))?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::invalid(format!("{pointer}/kind"), "expected a weather kind"))?;
    let kind = parse_kind(kind, &format!("{pointer}/kind"))?;
    let number = |key: &str| -> Result<Option<f32>, ToolError> {
        match object.get(key) {
            None => Ok(None),
            Some(value) => match value.as_f64() {
                Some(n) if n.is_finite() => Ok(Some(n as f32)),
                _ => Err(ToolError::invalid(
                    format!("{pointer}/{key}"),
                    "expected a finite number",
                )),
            },
        }
    };
    let intensity = number("intensity")?.unwrap_or(1.0);
    let mut state = WeatherState::of_kind(kind, intensity, base.temperature_c, base.humidity);
    if let Some(v) = number("cloud_cover")? {
        state.cloud_cover = v;
    }
    if let Some(v) = number("precip_mm_per_h")? {
        state.precip_mm_per_h = v;
    }
    if let Some(v) = number("fog_density")? {
        state.fog_density = v;
    }
    if let Some(v) = number("temperature_c")? {
        state.temperature_c = v;
    }
    if let Some(v) = number("humidity")? {
        state.humidity = v;
    }
    if let Some(v) = number("lightning_per_min")? {
        state.lightning_per_min = v;
    }
    Ok(state.cleaned())
}

fn state_json(state: &WeatherState) -> Value {
    json!({
        "kind": format!("{:?}", state.kind),
        "intensity": state.intensity,
        "cloud_cover": state.cloud_cover,
        "precip_mm_per_h": state.precip_mm_per_h,
        "fog_density": state.fog_density,
        "temperature_c": state.temperature_c,
        "humidity": state.humidity,
        "lightning_per_min": state.lightning_per_min,
    })
}

fn surface_json(surface: &SurfaceSample) -> Value {
    json!({
        "wetness": surface.wetness,
        "puddle": surface.puddle,
        "snow_m": surface.snow_m,
        "mud": surface.mud,
        "exposure": surface.exposure,
    })
}

fn time_json(world: &World) -> Value {
    let clock = world.resource::<WorldClock>().copied().unwrap_or_default();
    let calendar = world
        .resource::<SeasonCalendar>()
        .copied()
        .unwrap_or_default();
    let mut out = json!({
        "game_seconds": clock.seconds(),
        "hour": clock.hour(),
        "day_of_year": clock.day_of_year(),
        "year": clock.year(),
        "season": format!("{:?}", clock.season(&calendar)),
        "time_scale": clock.effective_time_scale(),
        "paused": clock.paused,
    });
    if let Some(sky) = world.resource::<CelestialState>() {
        out["sun"] = json!({
            "azimuth_deg": sky.sun.azimuth_deg,
            "elevation_deg": sky.sun.elevation_deg,
        });
        out["moon"] = json!({
            "azimuth_deg": sky.moon.azimuth_deg,
            "elevation_deg": sky.moon.elevation_deg,
            "phase": sky.moon_phase,
            "illumination": sky.moon_illumination,
        });
    }
    out
}

/// Brings the derived state (sky, grid, wind, wetness) up to the clock without moving it.
fn refresh(world: &mut World) {
    tick_weather(world, 0.0);
}

fn setup(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let id = session.id().to_string();
    let dt = 1.0 / f64::from(session.tick_rate().max(1));
    let world = world_of(session)?;
    if world.resource::<WeatherTickDt>().is_some() {
        return Err(ToolError::failed(format!(
            "session `{id}` already has weather; change it with the other env_* tools"
        )));
    }
    let dimension = |key: &str, default: u64, range: std::ops::RangeInclusive<u64>| {
        let value = args.u64(key).unwrap_or(default);
        if range.contains(&value) {
            Ok(value as u32)
        } else {
            Err(ToolError::invalid(
                format!("/{key}"),
                format!("expected {} to {}", range.start(), range.end()),
            ))
        }
    };
    let width = dimension("width", 8, 1..=1024)?;
    let height = dimension("height", 8, 1..=1024)?;
    let cell_m = dimension("cell_m", u64::from(DEFAULT_CELL_M), 512..=8192)?;
    if u64::from(width) * u64::from(height) > u64::from(MAX_REGIONS) {
        return Err(ToolError::invalid(
            "/width",
            format!("width times height is at most {MAX_REGIONS} regions"),
        ));
    }
    let seed = args.u64("seed").unwrap_or(0);
    let climate = ClimateProfile::temperate();
    let mut clock = WorldClock::default();
    apply_time(&mut clock, args)?;
    let latitude = args
        .f64("latitude_deg")
        .unwrap_or(f64::from(climate.latitude_deg));
    let longitude = args
        .f64("longitude_deg")
        .unwrap_or(f64::from(climate.longitude_deg));
    if !(-90.0..=90.0).contains(&latitude) {
        return Err(ToolError::invalid("/latitude_deg", "expected -90 to 90"));
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Err(ToolError::invalid("/longitude_deg", "expected -180 to 180"));
    }
    let grid = WeatherGrid::new(
        WeatherGridDesc::centred(width, height, cell_m, seed),
        climate,
    )
    .map_err(|err| ToolError::invalid("/width", err.to_string()))?;
    // The session's own weather, whatever the world held before.
    world.insert_resource(clock);
    world.insert_resource(CelestialSettings::new(latitude, longitude));
    world.insert_resource(grid);
    world.insert_resource(WindField::default());
    world.insert_resource(SurfaceWetness::default());
    world.insert_resource(WeatherTickDt(dt));
    install_weather(world, clock);
    world.add_system("weather.tick", |world: &mut World| {
        if let Some(WeatherTickDt(dt)) = world.resource::<WeatherTickDt>().copied() {
            tick_weather(world, dt);
        }
    });
    let mut out = time_json(world);
    out["session"] = json!(id);
    out["regions"] = json!({ "width": width, "height": height, "cell_m": cell_m, "seed": seed });
    Ok(out)
}

/// Applies `game_seconds`, `time_scale` and `paused` from the arguments to a clock.
fn apply_time(clock: &mut WorldClock, args: Args<'_>) -> Result<(), ToolError> {
    if let Some(value) = args.get("game_seconds") {
        match value.as_f64() {
            Some(seconds) if seconds.is_finite() && seconds >= 0.0 => clock.set_seconds(seconds),
            _ => {
                return Err(ToolError::invalid(
                    "/game_seconds",
                    "expected a finite number, 0 or more",
                ))
            }
        }
    }
    if let Some(value) = args.get("time_scale") {
        match value.as_f64() {
            Some(scale) if (0.0..=MAX_TIME_SCALE).contains(&scale) => clock.set_time_scale(scale),
            _ => return Err(ToolError::invalid("/time_scale", "expected 0 to 1440")),
        }
    }
    if let Some(paused) = args.bool("paused") {
        clock.paused = paused;
    }
    Ok(())
}

fn region_arg(args: Args<'_>, grid: &WeatherGrid) -> Result<RegionId, ToolError> {
    let region = args.required_u64("region")?;
    if region >= u64::from(grid.region_count()) {
        return Err(ToolError::invalid(
            "/region",
            format!("the grid has regions 0 to {}", grid.region_count() - 1),
        ));
    }
    Ok(RegionId(region as u32))
}

fn fast_forward(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let id = session.id().to_string();
    let target = match args.get("game_seconds").and_then(Value::as_f64) {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => seconds,
        _ => {
            return Err(ToolError::invalid(
                "/game_seconds",
                "expected the game time to run to: a finite number, 0 or more",
            ))
        }
    };
    let max_ticks = args.u64("max_ticks").unwrap_or(MAX_STEP).min(MAX_STEP);
    let clock = *weather_world(session)?
        .resource::<WorldClock>()
        .ok_or_else(|| not_set_up(&id))?;
    let dt = 1.0 / f64::from(session.tick_rate().max(1));
    let per_tick = dt * clock.effective_time_scale();
    let mut ticks = 0u64;
    if target > clock.seconds() {
        if clock.paused || per_tick <= 0.0 {
            return Err(ToolError::failed(
                "the clock is paused or its time_scale is 0, so ticks do not move it; \
                 call env_time_set first",
            ));
        }
        // Step until the clock reaches the target, a batch at a time: the count is an
        // estimate, and the clock is the judge.
        loop {
            let now = world_of(session)?
                .resource::<WorldClock>()
                .map_or(target, WorldClock::seconds);
            if now >= target || ticks >= max_ticks {
                break;
            }
            let wanted = (((target - now) / per_tick).ceil() as u64).clamp(1, max_ticks - ticks);
            session.step_ticks(wanted);
            ticks += wanted;
        }
    }
    let world = world_of(session)?;
    let now = world
        .resource::<WorldClock>()
        .map_or(0.0, WorldClock::seconds);
    let mut out = time_json(world);
    out["ticks"] = json!(ticks);
    out["reached"] = json!(now >= target);
    Ok(out)
}

impl EnvSurface {
    fn on_weather(
        &self,
        tool: &str,
        args: Args<'_>,
        session: &mut dyn SessionMut,
    ) -> Result<Value, ToolError> {
        let id = session.id().to_string();
        let world = weather_world(session)?;
        match tool {
            "env_time_get" => Ok(time_json(world)),
            "env_time_set" => {
                let mut clock = *world
                    .resource::<WorldClock>()
                    .ok_or_else(|| not_set_up(&id))?;
                apply_time(&mut clock, args)?;
                world.insert_resource(clock);
                refresh(world);
                Ok(time_json(world))
            }
            "env_weather_at" => {
                let pos = position(args, "pos")?;
                let grid = grid_of(world, &id)?;
                let region = grid.region_at(pos);
                let mut out = state_json(&grid.sample(pos));
                out["region"] = json!(region.0);
                out["fronts"] = json!(grid.fronts().count());
                out["overrides"] = json!(grid.overrides().count());
                Ok(out)
            }
            "env_weather_set" => {
                let grid = world
                    .resource_mut::<WeatherGrid>()
                    .ok_or_else(|| not_set_up(&id))?;
                let region = region_arg(args, grid)?;
                let base = grid.region_base(region).unwrap_or_default();
                let state =
                    parse_state(args.get("state").unwrap_or(&Value::Null), "/state", &base)?;
                grid.set_region(region, state);
                refresh(world);
                let shown = grid_of(world, &id)?
                    .region_state(region)
                    .unwrap_or_default();
                Ok(json!({ "ok": true, "region": region.0, "state": state_json(&shown) }))
            }
            "env_front_spawn" => {
                let kind = args.required_str("kind")?;
                let kind = FrontKind::ALL
                    .into_iter()
                    .find(|k| format!("{k:?}").eq_ignore_ascii_case(kind))
                    .ok_or_else(|| {
                        ToolError::invalid(
                            "/kind",
                            "expected Warm, Cold, StormCell, FogBank or Sandstorm",
                        )
                    })?;
                let centre = position(args, "centre")?;
                let now = world
                    .resource::<WorldClock>()
                    .map_or(0.0, WorldClock::seconds);
                // With no velocity given the front rides the prevailing wind.
                let velocity = match args.get("velocity_m_s") {
                    Some(_) => {
                        let v = position(args, "velocity_m_s")?.0;
                        Vec3::new(v.x as f32, 0.0, v.z as f32)
                    }
                    None => world
                        .resource::<WindField>()
                        .map_or(Vec3::ZERO, |wind| wind.front_velocity(now)),
                };
                let radius = args.f64("radius_m").unwrap_or(6_000.0) as f32;
                let mut front = WeatherFront::new(kind, centre, velocity, radius)
                    .with_lifetime(args.f64("lifetime_s").unwrap_or(0.0) as f32);
                let grid = world
                    .resource_mut::<WeatherGrid>()
                    .ok_or_else(|| not_set_up(&id))?;
                if let Some(profile) = args.get("profile") {
                    front = front.with_profile(parse_state(profile, "/profile", &kind.profile())?);
                }
                let front_id = grid
                    .spawn_front(front)
                    .map_err(|err| ToolError::failed(err.to_string()))?;
                let spawned = *grid.front(front_id).expect("just spawned");
                Ok(json!({
                    "front": front_id.0,
                    "kind": format!("{:?}", spawned.kind),
                    "radius_m": spawned.radius_m,
                    "velocity_m_s": [spawned.velocity_m_s.x, 0.0, spawned.velocity_m_s.z],
                    "fronts": grid.fronts().count(),
                }))
            }
            "env_override_push" => {
                let grid = world
                    .resource_mut::<WeatherGrid>()
                    .ok_or_else(|| not_set_up(&id))?;
                let region = match args.get("region") {
                    None | Some(Value::Null) => None,
                    Some(_) => Some(region_arg(args, grid)?),
                };
                let rank = match args.get("rank").map(Value::as_i64) {
                    None => RANK_CINEMATIC,
                    Some(Some(rank))
                        if (i64::from(i16::MIN)..=i64::from(i16::MAX)).contains(&rank) =>
                    {
                        rank as i16
                    }
                    _ => return Err(ToolError::invalid("/rank", "expected a 16-bit integer")),
                };
                let state = parse_state(
                    args.get("state").unwrap_or(&Value::Null),
                    "/state",
                    &WeatherState::default(),
                )?;
                let over = WeatherOverride {
                    rank,
                    region,
                    state,
                    hold: args.bool("hold").unwrap_or(false),
                };
                let override_id = grid.push_override(over);
                refresh(world);
                Ok(json!({ "override_id": override_id.0, "rank": rank }))
            }
            "env_override_pop" => {
                let grid = world
                    .resource_mut::<WeatherGrid>()
                    .ok_or_else(|| not_set_up(&id))?;
                let wanted = OverrideId(args.required_u64("override_id")? as u32);
                if !grid.overrides().any(|(other, _)| other == wanted) {
                    return Err(ToolError::not_found(
                        format!("override `{}`", wanted.0),
                        "It was popped already, or belongs to another session.",
                    ));
                }
                grid.pop_override(wanted);
                refresh(world);
                Ok(json!({ "ok": true, "overrides": grid_of(world, &id)?.overrides().count() }))
            }
            "env_wind_sample" => {
                let pos = position(args, "pos")?;
                let altitude = args.f64("altitude_m").unwrap_or(0.0) as f32;
                let now = world
                    .resource::<WorldClock>()
                    .map_or(0.0, WorldClock::seconds);
                let t = args.f64("t_game_s").unwrap_or(now);
                let wind = world
                    .resource::<WindField>()
                    .ok_or_else(|| not_set_up(&id))?;
                let sample = wind.sample(pos, altitude, t);
                let v = sample.velocity_m_s;
                let (direction, speed) = wind.prevailing(t);
                Ok(json!({
                    "velocity_m_s": [v.x, v.y, v.z],
                    "speed_m_s": v.length(),
                    "gust": sample.gust,
                    "turbulence": sample.turbulence,
                    "t_game_s": t,
                    "prevailing": { "direction": [direction.x, direction.y, direction.z], "speed_m_s": speed },
                }))
            }
            "env_wetness_sample" => {
                let pos = position(args, "pos")?;
                let wetness = world
                    .resource::<SurfaceWetness>()
                    .ok_or_else(|| not_set_up(&id))?;
                let sample = if args.bool("coarse").unwrap_or(false) {
                    wetness.sample_coarse(pos)
                } else if let Some(shelter) = world.resource::<ShelterMap>() {
                    wetness.sample_sheltered(pos, shelter)
                } else {
                    wetness.sample(pos)
                };
                Ok(surface_json(&sample))
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

impl AgentSurface for EnvSurface {
    fn namespace(&self) -> &'static str {
        "env"
    }

    fn summary(&self) -> &'static str {
        "A session's time and weather: the world clock and sky, weather by region, fronts, overrides, wind and surface wetness, and fast-forward to a game time."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session_only = json!({
            "type": "object",
            "properties": { "session": session_arg() },
            "required": ["session"],
            "additionalProperties": false
        });
        let pos = || vec3_schema("A world position [x, y, z] in metres. North is -z, east is +x.");
        let time_fields = || {
            json!({
                "game_seconds": { "type": "number", "minimum": 0, "description": "Game seconds since midnight of day 1 of year 0. A day is 86,400." },
                "time_scale": { "type": "number", "minimum": 0, "maximum": 1440, "description": "Game seconds per second of ticks. 0 freezes the clock." },
                "paused": { "type": "boolean" }
            })
        };
        let mut setup_fields = time_fields();
        for (key, value) in [
            ("session", session_arg()),
            (
                "width",
                json!({ "type": "integer", "minimum": 1, "maximum": 1024, "description": "Regions along x. Default 8." }),
            ),
            (
                "height",
                json!({ "type": "integer", "minimum": 1, "maximum": 1024, "description": "Regions along z. Default 8." }),
            ),
            (
                "cell_m",
                json!({ "type": "integer", "minimum": 512, "maximum": 8192, "description": "A region's edge in metres. Default 2048." }),
            ),
            (
                "seed",
                json!({ "type": "integer", "minimum": 0, "description": "Seed for the weather. Default 0." }),
            ),
            (
                "latitude_deg",
                json!({ "type": "number", "minimum": -90, "maximum": 90 }),
            ),
            (
                "longitude_deg",
                json!({ "type": "number", "minimum": -180, "maximum": 180 }),
            ),
        ] {
            setup_fields[key] = value;
        }
        let mut time_set_fields = time_fields();
        time_set_fields["session"] = session_arg();
        vec![
            ToolDesc::new(
                "env_setup",
                "Give a session weather",
                "Puts time and weather in a session's world: the clock, the sun and moon, a grid of weather regions centred on the origin under the engine's temperate climate, a wind field that follows it and surface wetness, and a system that moves them on every tick the session steps. Call it once per session before the other env_* tools. Returns the starting time.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"day_of_year": {"type": "integer"}, "game_seconds": {"type": "number"}, "hour": {"type": "number"}, "moon": {"type": "object", "properties": {"azimuth_deg": {"type": "number"}, "elevation_deg": {"type": "number"}, "illumination": {"type": "number"}, "phase": {"type": "number"}}}, "paused": {"type": "boolean"}, "regions": {"type": "object", "properties": {"cell_m": {"type": "integer"}, "height": {"type": "integer"}, "seed": {"type": "integer"}, "width": {"type": "integer"}}}, "season": {"type": "string"}, "session": {"type": "string"}, "sun": {"type": "object", "properties": {"azimuth_deg": {"type": "number"}, "elevation_deg": {"type": "number"}}}, "time_scale": {"type": "number"}, "year": {"type": "integer"}}, "required": ["day_of_year", "game_seconds", "hour", "moon", "paused", "regions", "season", "session", "sun", "time_scale", "year"]}))
            .example("An 8 by 8 grid at noon on day 100", json!({ "session": "s1", "game_seconds": 8596800, "seed": 7 }))
            .input(json!({
                "type": "object",
                "properties": setup_fields,
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_time_get",
                "Read the clock",
                "Returns the session's game time: game_seconds, the hour, day of year, year and season derived from it, the time scale, whether it is paused, and where the sun and moon are.",
                Permission::WorldRead,
            )
            .example("The time in s1", json!({ "session": "s1" }))
            .input(session_only.clone()),
            ToolDesc::new(
                "env_time_set",
                "Set the clock",
                "Sets any of the game time, the time scale and pause on the session's clock, and brings the sky, weather, wind and wetness to the new time. A jump of more than a week of game time, or a jump back, starts the weather afresh at the new time rather than replaying it; use env_fast_forward to run time forward tick by tick.",
                Permission::WorldWrite,
            )
            .example("Freeze the clock at 06:30", json!({ "session": "s1", "game_seconds": 23400, "paused": true }))
            .input(json!({
                "type": "object",
                "properties": time_set_fields,
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_weather_at",
                "Read the weather at a point",
                "Returns the weather state at a position: the blend of the four nearest regions after fronts and overrides, with the region the point is in and how many fronts and overrides are live.",
                Permission::WorldRead,
            )
            .example("The weather at the origin", json!({ "session": "s1", "pos": [0, 0, 0] }))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "pos": pos() },
                "required": ["session", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_weather_set",
                "Set a region's weather",
                "Sets one region's weather now. The region holds it for a fresh dwell, then its chain carries on from it; temperature and humidity keep following the climate. To fix weather regardless of the simulation, use env_override_push.",
                Permission::WorldWrite,
            )
            .example("A storm in region 27", json!({ "session": "s1", "region": 27, "state": { "kind": "Storm", "intensity": 0.9 } }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "region": { "type": "integer", "minimum": 0, "description": "z * width + x. env_weather_at gives the region of a position." },
                    "state": state_schema()
                },
                "required": ["session", "region", "state"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_front_spawn",
                "Spawn a weather front",
                "Adds a moving disc of weather. Regions under it blend toward its weather, fully at the centre and not at all at the rim; it builds over ten game minutes, moves at its velocity in game time, and is dropped when it leaves the grid or its lifetime ends. With no velocity it rides the prevailing wind. A grid holds at most 32.",
                Permission::WorldWrite,
            )
            .example("A storm cell crossing from the west", json!({ "session": "s1", "kind": "StormCell", "centre": [-12000, 0, 0], "velocity_m_s": [15, 0, 0], "radius_m": 6000 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "kind": { "enum": ["Warm", "Cold", "StormCell", "FogBank", "Sandstorm"] },
                    "centre": pos(),
                    "velocity_m_s": vec3_schema("Metres a game second, [x, y, z]; y is not used. Default: the prevailing wind times 1.5."),
                    "radius_m": { "type": "number", "minimum": 2000, "maximum": 15000, "description": "Default 6000." },
                    "lifetime_s": { "type": "number", "minimum": 0, "description": "Game seconds it lives. Default 0: until it leaves the grid." },
                    "profile": state_schema()
                },
                "required": ["session", "kind", "centre"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_override_push",
                "Push a weather override",
                "Pushes authored weather over the simulation's, for one region or the whole world. Among overrides covering a region the highest rank shows (sim 0, match 10, mission 20, cinematic 30), the later push of equals. With hold, the region's chain does not run underneath. Returns the id env_override_pop takes.",
                Permission::WorldWrite,
            )
            .example("Fog everywhere, as a mission", json!({ "session": "s1", "rank": 20, "state": { "kind": "Fog", "intensity": 1.0 } }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "rank": { "type": "integer", "minimum": -32768, "maximum": 32767, "description": "Default 30, cinematic." },
                    "region": { "type": ["integer", "null"], "minimum": 0, "description": "Default: the whole world." },
                    "state": state_schema(),
                    "hold": { "type": "boolean", "description": "Stop the chain underneath. Default false." }
                },
                "required": ["session", "state"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_override_pop",
                "Pop a weather override",
                "Takes an override off the stack by id, wherever it is in the stack. The regions it covered show the next override down, or the simulation.",
                Permission::WorldWrite,
            )
            .example("Pop override 0", json!({ "session": "s1", "override_id": 0 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "override_id": { "type": "integer", "minimum": 0 }
                },
                "required": ["session", "override_id"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_wind_sample",
                "Sample the wind",
                "Returns the wind velocity at a position and height above the ground at a game time (now by default), with its gust and turbulence parts and the prevailing wind before the local weather scales it. The same inputs always give the same wind.",
                Permission::WorldRead,
            )
            .example("The wind 10 m up at the origin", json!({ "session": "s1", "pos": [0, 0, 0], "altitude_m": 10 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "pos": pos(),
                    "altitude_m": { "type": "number", "description": "Metres above the ground. Default 0." },
                    "t_game_s": { "type": "number", "description": "Default: the clock's game_seconds." }
                },
                "required": ["session", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_wetness_sample",
                "Sample the ground's wetness",
                "Returns how wet, puddled, snowy and muddy the ground is at a position, and its exposure to the sky. Where the world has a shelter mask over the position, the value is for that spot's exposure and puddle capacity; elsewhere it is the per-region values blended between region centres.",
                Permission::WorldRead,
            )
            .example("The ground at the origin", json!({ "session": "s1", "pos": [0, 0, 0] }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "pos": pos(),
                    "coarse": { "type": "boolean", "description": "Read the per-region values blended between region centres, open sky, without the shelter mask: what server gameplay reads. Default false." }
                },
                "required": ["session", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "env_fast_forward",
                "Run to a game time",
                "Steps the session's fixed ticks until its clock reaches game_seconds, and returns the ticks run and the time reached. Everything in the session's world steps with it, exactly as session_step would: the same number of ticks gives the same state either way. One call runs at most 10,000 ticks; when reached is false, call again. A higher time scale (env_time_set) covers more game time per tick.",
                Permission::SessionManage,
            )
            .example("To 18:00 on the first day", json!({ "session": "s1", "game_seconds": 64800 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "game_seconds": { "type": "number", "minimum": 0, "description": "The game time to run to." },
                    "max_ticks": { "type": "integer", "minimum": 1, "maximum": MAX_STEP, "description": "Stop after this many ticks. Default and most: 10,000." }
                },
                "required": ["session", "game_seconds"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let id = args.required_str("session")?;
        let value = self.sessions.with_session(id, |session| match tool {
            "env_setup" => setup(session, args),
            "env_fast_forward" => fast_forward(session, args),
            _ => self.on_weather(tool, args, session),
        })?;
        Ok(ToolOutput::new(value))
    }
}

// The override ranks are part of the tool text above; keep them in step.
const _: () = assert!(RANK_SIM == 0 && RANK_CINEMATIC == 30);
