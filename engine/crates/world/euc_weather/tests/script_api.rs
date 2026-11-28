//! Weather's script API (SCRIPT-22): the wind and time functions, called through the registry
//! with the world lent as context, as a graph host or a tool calls them.

use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::{CallFrame, ContextSlot, Reflect, Stability, TypeRegistry, Value};
use euc_weather::{register_script_api, WindField, WindProfile, WorldClock};

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    register_script_api(&mut registry).unwrap();
    registry
}

fn call(registry: &TypeRegistry, world: &World, path: &str, args: &mut [Value]) -> Value {
    try_call(registry, world, path, args).unwrap()
}

fn try_call(
    registry: &TypeRegistry,
    world: &World,
    path: &str,
    args: &mut [Value],
) -> Result<Value, String> {
    let info = registry.function(path).unwrap();
    let mut slots = [ContextSlot::shared(world)];
    info.call(&mut CallFrame::new(args).with_context(&mut slots))
        .map_err(|e| e.to_string())
}

fn windy_world(seconds: f64) -> World {
    let mut world = World::new(WorldDesc::default());
    let profile = WindProfile {
        gust_strength: 0.4,
        turbulence_strength: 0.2,
        seed: 7,
        ..WindProfile::default()
    };
    world.insert_resource(WindField::new(profile).unwrap());
    world.insert_resource(WorldClock::new(seconds, 1.0));
    world
}

#[test]
fn registers_the_wind_and_time_functions() {
    let registry = registry();
    let paths: Vec<String> = registry.functions().map(|f| f.path()).collect();
    assert_eq!(
        paths,
        [
            "euc_weather::time::day_of_year",
            "euc_weather::time::hour",
            "euc_weather::time::seconds",
            "euc_weather::time::year",
            "euc_weather::wind::gust",
            "euc_weather::wind::speed",
            "euc_weather::wind::velocity",
        ]
    );
    assert!(registry.functions().all(|f| f.is_callable()));
    let stable: Vec<String> = registry
        .functions()
        .filter(|f| f.stability() == Stability::Stable)
        .map(|f| f.path())
        .collect();
    assert_eq!(stable, ["euc_weather::time::seconds"]);
    let types: Vec<&str> = registry.script_types().map(|t| t.path()).collect();
    assert_eq!(types.len(), 2);
    assert!(types.iter().any(|t| t.ends_with("::WorldClock")));
    assert!(types.iter().any(|t| t.ends_with("::Season")));
    // Registering twice is harmless.
    let mut again = registry;
    register_script_api(&mut again).unwrap();
}

#[test]
fn wind_functions_match_wind_field_samples() {
    let registry = registry();
    for (i, seconds) in [0.0, 3.25, 611.5, 86_400.0 * 3.0 + 17.0]
        .into_iter()
        .enumerate()
    {
        let world = windy_world(seconds);
        let field = world.resource::<WindField>().unwrap();
        for altitude in [0.0f32, 1.0, 12.5, 80.0] {
            let p = Vec3::new(12.0 + i as f32 * 40.0, 30.0, -7.0 - altitude);
            let expect = field.sample(
                WorldPos(DVec3::new(f64::from(p.x), f64::from(p.y), f64::from(p.z))),
                altitude,
                seconds,
            );
            let mut args = [p.as_value(), altitude.as_value()];
            let velocity = call(&registry, &world, "euc_weather::wind::velocity", &mut args);
            assert_eq!(velocity, expect.velocity_m_s.as_value());
            let mut args = [p.as_value(), altitude.as_value()];
            let speed = call(&registry, &world, "euc_weather::wind::speed", &mut args);
            assert_eq!(speed, expect.velocity_m_s.length().as_value());
            let mut args = [p.as_value(), altitude.as_value()];
            let gust = call(&registry, &world, "euc_weather::wind::gust", &mut args);
            assert_eq!(gust, expect.gust.as_value());
        }
    }
}

#[test]
fn no_wind_field_reads_as_calm_air() {
    let registry = registry();
    // No field and no clock: calm, and the clock is not needed.
    let world = World::new(WorldDesc::default());
    let mut args = [Vec3::new(1.0, 2.0, 3.0).as_value(), 5.0f32.as_value()];
    let velocity = call(&registry, &world, "euc_weather::wind::velocity", &mut args);
    assert_eq!(velocity, Vec3::ZERO.as_value());
    let mut args = [Vec3::new(1.0, 2.0, 3.0).as_value(), 5.0f32.as_value()];
    let speed = call(&registry, &world, "euc_weather::wind::speed", &mut args);
    assert_eq!(speed, 0.0f32.as_value());
}

#[test]
fn time_functions_read_the_world_clock() {
    let registry = registry();
    let mut world = World::new(WorldDesc::default());
    let clock = WorldClock::at(3, 100, 18.5);
    world.insert_resource(clock);
    let seconds = call(&registry, &world, "euc_weather::time::seconds", &mut []);
    assert_eq!(seconds, clock.seconds().as_value());
    let hour = call(&registry, &world, "euc_weather::time::hour", &mut []);
    assert_eq!(hour, 18.5f32.as_value());
    let day = call(&registry, &world, "euc_weather::time::day_of_year", &mut []);
    assert_eq!(day, 100u16.as_value());
    let year = call(&registry, &world, "euc_weather::time::year", &mut []);
    assert_eq!(year, 3u32.as_value());
}

#[test]
fn no_world_clock_is_an_error() {
    let registry = registry();
    let world = World::new(WorldDesc::default());
    let err = try_call(&registry, &world, "euc_weather::time::seconds", &mut []).unwrap_err();
    assert!(
        err.contains("the world has no WorldClock resource"),
        "{err}"
    );
    // A wind field without a clock cannot say when to sample.
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(WindField::default());
    let mut args = [Vec3::ZERO.as_value(), 0.0f32.as_value()];
    let err = try_call(&registry, &world, "euc_weather::wind::gust", &mut args).unwrap_err();
    assert!(err.contains("WorldClock"), "{err}");
}
