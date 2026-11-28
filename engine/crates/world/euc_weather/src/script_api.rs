//! Weather's script API (SCRIPT-22): the world's wind and clock as `#[script_api(call)]`
//! functions a graph, a tool or (later) a WASM module calls with the ECS [`World`] lent as host
//! context. The wind functions are the reflected form of the `world.wind` graph node and give
//! the same bits: they read the [`WindField`] resource (none reads as calm air) at the
//! [`WorldClock`] resource's game time.
//!
//! Paths are pinned, so moving these functions never breaks a saved graph. Positions are world
//! metres in `f32`, like the node's `Vec3` pin; a large-world position has no graph pin yet,
//! which is one reason the wind functions are `Experimental`.

use euc_ecs::World;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::{fn_info, script_api, ScriptApiError, TypeRegistry};

use crate::{EnvError, Season, WindField, WindSample, WorldClock};

/// Adds weather's script API to `registry`: the wind and time functions and the script types
/// [`WorldClock`] and [`Season`].
pub fn register_script_api(registry: &mut TypeRegistry) -> Result<(), ScriptApiError> {
    registry.register_script_type::<WorldClock>()?;
    registry.register_script_type::<Season>()?;
    for info in [
        fn_info!(wind::velocity),
        fn_info!(wind::speed),
        fn_info!(wind::gust),
        fn_info!(time::seconds),
        fn_info!(time::hour),
        fn_info!(time::day_of_year),
        fn_info!(time::year),
    ] {
        registry.register_fn(info)?;
    }
    Ok(())
}

fn clock(world: &World) -> Result<&WorldClock, EnvError> {
    world
        .resource::<WorldClock>()
        .ok_or(EnvError::MissingResource("WorldClock"))
}

/// The wind at `position`, `altitude_m` above the ground, now. Calm (all zero) without a
/// `WindField`; the clock is read only when there is a field to sample.
fn sample(world: &World, position: Vec3, altitude_m: f32) -> Result<WindSample, EnvError> {
    let Some(wind) = world.resource::<WindField>() else {
        return Ok(WindSample::default());
    };
    let t = clock(world)?.seconds();
    let pos = WorldPos(DVec3::new(
        f64::from(position.x),
        f64::from(position.y),
        f64::from(position.z),
    ));
    Ok(wind.sample(pos, altitude_m, t))
}

/// The world's wind, as the `world.wind` graph node samples it.
pub mod wind {
    use super::*;

    /// Wind velocity in m/s, world axes, at `position` (world metres) `altitude_m` above the
    /// ground, at the world clock's game time. Zero without a wind field.
    #[script_api(
        call,
        path = "euc_weather::wind::velocity",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn velocity(
        #[script_api(context)] world: &World,
        position: Vec3,
        altitude_m: f32,
    ) -> Result<Vec3, EnvError> {
        Ok(sample(world, position, altitude_m)?.velocity_m_s)
    }

    /// Wind speed in m/s (the length of [`velocity`]) at `position` `altitude_m` above the
    /// ground, now. Zero without a wind field.
    #[script_api(
        call,
        path = "euc_weather::wind::speed",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn speed(
        #[script_api(context)] world: &World,
        position: Vec3,
        altitude_m: f32,
    ) -> Result<f32, EnvError> {
        Ok(sample(world, position, altitude_m)?.velocity_m_s.length())
    }

    /// Gust offset at `position` `altitude_m` above the ground, now, as a fraction of the mean
    /// speed: positive in a gust, negative in a lull. Zero without a wind field.
    #[script_api(
        call,
        path = "euc_weather::wind::gust",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn gust(
        #[script_api(context)] world: &World,
        position: Vec3,
        altitude_m: f32,
    ) -> Result<f32, EnvError> {
        Ok(sample(world, position, altitude_m)?.gust)
    }
}

/// The world clock's readers.
pub mod time {
    use super::*;

    /// Game seconds since the epoch (midnight at the start of day 1 of year 0): the world clock's
    /// one stored value.
    #[script_api(
        call,
        path = "euc_weather::time::seconds",
        attr(pure),
        attr(capability = "ecs-read"),
        stability = "stable",
        since = "0.1"
    )]
    pub fn seconds(#[script_api(context)] world: &World) -> Result<f64, EnvError> {
        Ok(clock(world)?.seconds())
    }

    /// The hour of the game day, in `[0, 24)`.
    #[script_api(
        call,
        path = "euc_weather::time::hour",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn hour(#[script_api(context)] world: &World) -> Result<f32, EnvError> {
        Ok(clock(world)?.hour())
    }

    /// The day of the game year, `1..=365`.
    #[script_api(
        call,
        path = "euc_weather::time::day_of_year",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn day_of_year(#[script_api(context)] world: &World) -> Result<u16, EnvError> {
        Ok(clock(world)?.day_of_year())
    }

    /// Whole game years since the epoch, from 0.
    #[script_api(
        call,
        path = "euc_weather::time::year",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn year(#[script_api(context)] world: &World) -> Result<u32, EnvError> {
        Ok(clock(world)?.year())
    }
}
