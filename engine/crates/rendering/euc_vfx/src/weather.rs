//! Weather particles (VFX-12): rain, snow and dust around the camera, as thick as the weather
//! says and blown by the wind.
//!
//! This crate has no edge to time-weather or to the environment renderer: the weather arrives as
//! plain data. A game fills a [`WeatherDrive`] from its weather state each frame (rain and snow
//! rates, the dust in the air, the wind at the camera), hands the environment's wind volume to
//! [`crate::Vfx::set_wind`] when it has one, and calls [`WeatherVfx::update`].
//!
//! Three things in the runtime make an effect a weather effect, and any effect may use them:
//! - the `Wind` module pulls each particle's velocity toward the wind where it is
//!   ([`wind_response`]); with `Gravity` that gives a terminal velocity ([`terminal_velocity`]);
//! - the `WrapVolume` module keeps particles in a box about the effect ([`wrap_volume`]), so an
//!   effect that follows the camera keeps its density however fast the camera moves;
//! - [`crate::Vfx::set_spawn_scale`] turns a running effect's spawn rate up and down.
//!
//! [`WeatherVfx`] is the small controller over them: one camera-following effect a layer,
//! started when its intensity rises above zero, scaled by it, and left to finish when it falls
//! back to zero. The engine ships three neutral examples; a game's rain is game content.

use euc_math::{Quat, Vec3, WorldPos};
use euc_rhi::Texture;

use crate::attach::SpawnVfx;
use crate::feature::Vfx;
use crate::world::{StopMode, VfxInstanceId, VfxSeed, VfxSystemId, VfxWorld};
use crate::VfxError;

/// A neutral example of rain (`weather.rain.example`, `.mvfx` version 2): streaks in a 24 m box.
pub const EXAMPLE_RAIN_EFFECT: &str = include_str!("../assets/weather_rain.mvfx");
/// A neutral example of snow (`weather.snow.example`): flakes in a 20 m box.
pub const EXAMPLE_SNOW_EFFECT: &str = include_str!("../assets/weather_snow.mvfx");
/// A neutral example of blown dust (`weather.dust.example`): faint puffs in a 32 m box.
pub const EXAMPLE_DUST_EFFECT: &str = include_str!("../assets/weather_dust.mvfx");
/// A neutral example of the splashes rain makes (`weather.splash.example`), over 24 m.
pub const EXAMPLE_SPLASH_EFFECT: &str = include_str!("../assets/weather_splash.mvfx");

/// The rain rate a rain effect runs at as authored, in millimetres an hour: a downpour.
pub const RAIN_FULL_MM_PER_H: f32 = 50.0;
/// The snowfall, as water, a snow effect runs at as authored: heavy snow.
pub const SNOW_FULL_MM_PER_H: f32 = 10.0;
/// The wind speed at which the air carries all the dust the weather offers, in m/s.
pub const DUST_FULL_WIND_M_S: f32 = 10.0;
/// The fastest wind the runtime takes, in m/s; faster is scaled down to it.
pub const MAX_WIND_M_S: f32 = 100.0;

/// The environment's wind volume, as [`crate::Vfx::set_wind`] takes it: a 3D `Rgba32Float`
/// texture of `[x, y, z, gust]` in m/s a texel, x fastest (the environment renderer's
/// `WindTexture`), covering `extent_m` from `min_corner`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindVolumeRef {
    pub texture: Texture,
    /// World position of the texture's minimum corner.
    pub min_corner: WorldPos,
    /// What the texture covers, in metres.
    pub extent_m: Vec3,
}

/// The wind particles with a `Wind` module follow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VfxWind {
    /// The wind in m/s where no volume is set: the wind at the camera.
    pub velocity_m_s: Vec3,
    /// The wind volume, when the environment has one. It is read in place of the one velocity,
    /// blended between texels and held at its edges.
    pub volume: Option<WindVolumeRef>,
}

impl VfxWind {
    /// One wind everywhere.
    pub fn uniform(velocity_m_s: Vec3) -> Self {
        Self {
            velocity_m_s,
            volume: None,
        }
    }

    /// The wind with a velocity that is a number and no faster than [`MAX_WIND_M_S`], and a
    /// volume only when its extent is one.
    pub fn cleaned(&self) -> Self {
        Self {
            velocity_m_s: clean_wind(self.velocity_m_s),
            volume: self.volume.filter(|v| {
                let e = v.extent_m;
                [e.x, e.y, e.z].iter().all(|a| a.is_finite() && *a > 0.0)
            }),
        }
    }
}

fn clean_wind(v: Vec3) -> Vec3 {
    if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
        return Vec3::ZERO;
    }
    let speed = v.length();
    if speed > MAX_WIND_M_S {
        v * (MAX_WIND_M_S / speed)
    } else {
        v
    }
}

/// A particle's velocity after `dt` seconds of the `Wind` module: the difference to the wind
/// falls to `exp(-response_per_s * dt)` of what it was. The CPU reference of the kernels' code.
pub fn wind_response(velocity: Vec3, wind: Vec3, response_per_s: f32, dt: f32) -> Vec3 {
    velocity + (wind - velocity) * (1.0 - (-response_per_s * dt).exp())
}

/// `position` brought into the box of `half_extents` about `centre`, as the `WrapVolume`
/// module does it: on each axis the offset is taken modulo the box's width, so a particle that
/// leaves one face comes in at the other.
pub fn wrap_volume(position: Vec3, centre: Vec3, half_extents: Vec3) -> Vec3 {
    let wrap = |x: f32, c: f32, h: f32| {
        let d = x - c;
        c + d - 2.0 * h * ((d + h) / (2.0 * h)).floor()
    };
    Vec3::new(
        wrap(position.x, centre.x, half_extents.x),
        wrap(position.y, centre.y, half_extents.y),
        wrap(position.z, centre.z, half_extents.z),
    )
}

/// The velocity a particle under `gravity` and the `Wind` module settles at in a steady
/// `wind`, for the 60 Hz step the runtime takes: about `wind + gravity / response_per_s`.
///
/// Each step adds `gravity * dt` and then closes a share `a = 1 - exp(-response_per_s * dt)`
/// of the gap to the wind, so the gap settles where `gap = (gap + gravity * dt) * (1 - a)`.
pub fn terminal_velocity(gravity: Vec3, wind: Vec3, response_per_s: f32) -> Vec3 {
    let dt = 1.0 / euc_vfx_graph::STEP_HZ as f32;
    let keep = (-response_per_s * dt).exp();
    if keep >= 1.0 {
        // No response: nothing stops the fall.
        return wind + gravity * f32::INFINITY;
    }
    wind + gravity * (dt * keep / (1.0 - keep))
}

/// What weather particles need to know for a frame. Plain numbers: a game fills it from its
/// weather state (time-weather's `WeatherState::precip_mm_per_h` as rain or, in snow, as
/// snow; `fog_density` in a sandstorm as dust; `WindField::sample` at the camera).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherDrive {
    /// Rain in millimetres an hour.
    pub rain_mm_per_h: f32,
    /// Snow as its water equivalent, in millimetres an hour.
    pub snow_mm_per_h: f32,
    /// Dust the weather offers to the wind, `0..=1`.
    pub dust: f32,
    /// The wind at the camera in m/s.
    pub wind_m_s: Vec3,
}

/// One kind of weather particle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WeatherLayer {
    Rain,
    Snow,
    Dust,
    /// Where rain meets a surface (VFX-23): as much as the rain. Shows only where the
    /// environment draws its rain occlusion map.
    Splash,
}

impl WeatherLayer {
    pub const ALL: [WeatherLayer; 4] = [
        WeatherLayer::Rain,
        WeatherLayer::Snow,
        WeatherLayer::Dust,
        WeatherLayer::Splash,
    ];

    fn index(self) -> usize {
        match self {
            WeatherLayer::Rain => 0,
            WeatherLayer::Snow => 1,
            WeatherLayer::Dust => 2,
            WeatherLayer::Splash => 3,
        }
    }
}

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// How much of a layer's authored spawn rate the weather calls for, `0..=1`.
///
/// Rain and snow: the square root of the rate over the full rate ([`RAIN_FULL_MM_PER_H`],
/// [`SNOW_FULL_MM_PER_H`]). The number of drops in the air grows more slowly than the water
/// they carry, because heavier rain is larger drops: 5 mm/h is already a third of a downpour's
/// streaks. Dust: its level times the wind's speed over [`DUST_FULL_WIND_M_S`], since still air
/// carries none.
pub fn weather_intensity(layer: WeatherLayer, drive: &WeatherDrive) -> f32 {
    match layer {
        WeatherLayer::Rain | WeatherLayer::Splash => {
            unit(drive.rain_mm_per_h / RAIN_FULL_MM_PER_H).sqrt()
        }
        WeatherLayer::Snow => unit(drive.snow_mm_per_h / SNOW_FULL_MM_PER_H).sqrt(),
        WeatherLayer::Dust => {
            unit(drive.dust) * unit(clean_wind(drive.wind_m_s).length() / DUST_FULL_WIND_M_S)
        }
    }
}

/// The loaded effect each layer runs; `None` leaves the layer out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeatherEffects {
    pub rain: Option<VfxSystemId>,
    pub snow: Option<VfxSystemId>,
    pub dust: Option<VfxSystemId>,
    pub splash: Option<VfxSystemId>,
}

impl WeatherEffects {
    fn of(&self, layer: WeatherLayer) -> Option<VfxSystemId> {
        match layer {
            WeatherLayer::Rain => self.rain,
            WeatherLayer::Snow => self.snow,
            WeatherLayer::Dust => self.dust,
            WeatherLayer::Splash => self.splash,
        }
    }

    /// Loads the four example effects into `vfx`.
    pub fn examples(vfx: &Vfx) -> Result<Self, VfxError> {
        let load = |text: &str| -> Result<VfxSystemId, VfxError> {
            let graph = euc_vfx_graph::load_mvfx(text, &euc_vfx_graph::ModuleRegistry::builtin())
                .map_err(|e| VfxError::Graph(Box::new(e)))?;
            vfx.load_graph(&graph)
        };
        Ok(Self {
            rain: Some(load(EXAMPLE_RAIN_EFFECT)?),
            snow: Some(load(EXAMPLE_SNOW_EFFECT)?),
            dust: Some(load(EXAMPLE_DUST_EFFECT)?),
            splash: Some(load(EXAMPLE_SPLASH_EFFECT)?),
        })
    }
}

/// The weather effects around one camera: each layer's effect follows the camera, spawns at
/// the share of its authored rate the weather calls for, and is left to finish when that is
/// zero. Cosmetic: the seed is the caller's, and nothing here feeds gameplay.
#[derive(Clone, Debug)]
pub struct WeatherVfx {
    effects: WeatherEffects,
    seed: VfxSeed,
    running: [Option<VfxInstanceId>; 4],
    intensity: [f32; 4],
    /// Counts starts, so a layer that stops and starts again gets a new seed.
    starts: u64,
}

impl WeatherVfx {
    pub fn new(effects: WeatherEffects, seed: VfxSeed) -> Self {
        Self {
            effects,
            seed,
            running: [None; 4],
            intensity: [0.0; 4],
            starts: 0,
        }
    }

    /// The effect a layer is running, if it is.
    pub fn instance(&self, layer: WeatherLayer) -> Option<VfxInstanceId> {
        self.running[layer.index()]
    }

    /// The intensity each layer had at the last update.
    pub fn intensity(&self, layer: WeatherLayer) -> f32 {
        self.intensity[layer.index()]
    }

    /// Moves the weather to `camera` and sets every layer for `drive`, and gives the runtime
    /// the wind (keeping a wind volume set with [`Vfx::set_wind`]). Call it once a frame.
    pub fn update(
        &mut self,
        vfx: &Vfx,
        camera: WorldPos,
        drive: &WeatherDrive,
    ) -> Result<(), VfxError> {
        let mut wind = vfx.wind();
        wind.velocity_m_s = drive.wind_m_s;
        vfx.set_wind(wind)?;
        vfx.with_world(|world| self.update_world(world, camera, drive))
    }

    /// [`Self::update`] on the CPU world, without the wind.
    pub fn update_world(
        &mut self,
        world: &mut VfxWorld,
        camera: WorldPos,
        drive: &WeatherDrive,
    ) -> Result<(), VfxError> {
        for layer in WeatherLayer::ALL {
            let k = layer.index();
            let intensity = weather_intensity(layer, drive);
            self.intensity[k] = intensity;
            // An effect the world ended (culled over budget, or stopped by someone else) is
            // forgotten, and started again while the weather still calls for it.
            if let Some(id) = self.running[k]
                && !world.is_running(id)
            {
                self.running[k] = None;
            }
            let Some(system) = self.effects.of(layer) else {
                continue;
            };
            match (self.running[k], intensity > 0.0) {
                (Some(id), true) => {
                    world.set_transform(id, camera, Quat::IDENTITY);
                    world.set_spawn_scale(id, intensity)?;
                }
                (Some(id), false) => {
                    // Its last particles fall out; the box no longer follows the camera.
                    world.stop(id, StopMode::StopSpawning);
                    self.running[k] = None;
                }
                (None, true) => {
                    self.starts += 1;
                    let seed = VfxSeed(
                        self.seed
                            .0
                            .wrapping_add(self.starts.wrapping_mul(0x9e37_79b9_7f4a_7c15))
                            ^ k as u64,
                    );
                    let id = world.spawn(SpawnVfx::new(system, camera, seed))?;
                    world.set_spawn_scale(id, intensity)?;
                    self.running[k] = Some(id);
                }
                (None, false) => {}
            }
        }
        Ok(())
    }

    /// Stops every layer; particles in the air finish.
    pub fn stop(&mut self, vfx: &Vfx) {
        vfx.with_world(|world| self.stop_world(world));
    }

    /// [`Self::stop`] on the CPU world.
    pub fn stop_world(&mut self, world: &mut VfxWorld) {
        for slot in &mut self.running {
            if let Some(id) = slot.take() {
                world.stop(id, StopMode::StopSpawning);
            }
        }
        self.intensity = [0.0; 4];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{VfxSettings, VfxState};
    use euc_math::DVec3;

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).length() <= eps
    }

    #[test]
    fn the_wind_pulls_velocity_toward_itself() {
        let wind = Vec3::new(6.0, 0.0, -2.0);
        // After one time constant the gap is 1/e of what it was.
        let v = wind_response(Vec3::ZERO, wind, 2.0, 0.5);
        assert!(close(v, wind * (1.0 - (-1.0f32).exp()), 1e-5));
        // Many small steps arrive where one large one does: the response is exact over a step.
        let mut stepped = Vec3::new(0.0, -9.0, 0.0);
        for _ in 0..60 {
            stepped = wind_response(stepped, wind, 1.5, 1.0 / 60.0);
        }
        let once = wind_response(Vec3::new(0.0, -9.0, 0.0), wind, 1.5, 1.0);
        assert!(close(stepped, once, 1e-4), "{stepped:?} {once:?}");
        // No response leaves the particle alone; a very fast one makes it the wind.
        assert_eq!(wind_response(Vec3::X, wind, 0.0, 1.0), Vec3::X);
        assert!(close(wind_response(Vec3::X, wind, 1000.0, 1.0), wind, 1e-5));
    }

    #[test]
    fn terminal_velocity_is_where_the_steps_settle() {
        let gravity = Vec3::new(0.0, -9.81, 0.0);
        let wind = Vec3::new(4.0, 0.0, 1.0);
        for response in [1.2f32, 9.0, 60.0] {
            let mut v = Vec3::ZERO;
            for _ in 0..3_000 {
                v = wind_response(v + gravity / 60.0, wind, response, 1.0 / 60.0);
            }
            let want = terminal_velocity(gravity, wind, response);
            assert!(close(v, want, 1e-3), "response {response}: {v:?} {want:?}");
            // Near the continuous answer, wind + g / k, and a little slower for the fixed step.
            let continuous = wind + gravity / response;
            assert!(
                (want.y - continuous.y).abs() < 0.09,
                "{want:?} {continuous:?}"
            );
            assert!(close(
                Vec3::new(want.x, 0.0, want.z),
                Vec3::new(wind.x, 0.0, wind.z),
                1e-5
            ));
        }
        // Rain falls at about eight metres a second, snow at about one.
        let rain = terminal_velocity(gravity, Vec3::ZERO, 1.2);
        let snow = terminal_velocity(gravity, Vec3::ZERO, 9.0);
        assert!(rain.y < -7.5 && rain.y > -8.5, "{rain:?}");
        assert!(snow.y < -0.9 && snow.y > -1.2, "{snow:?}");
    }

    #[test]
    fn wrapping_brings_a_particle_back_in_on_the_far_side() {
        let centre = Vec3::new(100.0, 5.0, -40.0);
        let half = Vec3::new(12.0, 8.0, 12.0);
        // Inside is left alone.
        let inside = centre + Vec3::new(3.0, -7.9, 11.0);
        assert!(close(wrap_volume(inside, centre, half), inside, 1e-4));
        // A drop that fell a metre out of the bottom comes in a metre under the top.
        let below = centre + Vec3::new(0.0, -9.0, 0.0);
        assert!(close(
            wrap_volume(below, centre, half),
            centre + Vec3::new(0.0, 7.0, 0.0),
            1e-4
        ));
        // Far away on every axis it still lands inside, on the same lattice.
        let far = centre + Vec3::new(250.0, -30.0, 61.0);
        let back = wrap_volume(far, centre, half);
        let local = back - centre;
        assert!(local.x.abs() <= 12.0 && local.y.abs() <= 8.0 && local.z.abs() <= 12.0);
        let gone = far - back;
        for t in [gone.x / 24.0, gone.y / 16.0, gone.z / 24.0] {
            assert!((t - t.round()).abs() < 1e-4, "{gone:?}");
        }
        // The box moving is the same as the particle moving the other way.
        let moved = wrap_volume(inside, centre + Vec3::new(30.0, 0.0, 0.0), half);
        assert!((moved.x - (centre.x + 30.0)).abs() <= 12.0);
    }

    #[test]
    fn intensity_follows_the_rates_and_the_wind() {
        let drive = |rain, snow, dust, wind: f32| WeatherDrive {
            rain_mm_per_h: rain,
            snow_mm_per_h: snow,
            dust,
            wind_m_s: Vec3::new(wind, 0.0, 0.0),
        };
        let calm = drive(0.0, 0.0, 0.0, 0.0);
        for layer in WeatherLayer::ALL {
            assert_eq!(weather_intensity(layer, &calm), 0.0);
        }
        assert_eq!(
            weather_intensity(WeatherLayer::Rain, &drive(50.0, 0.0, 0.0, 0.0)),
            1.0
        );
        assert_eq!(
            weather_intensity(WeatherLayer::Rain, &drive(500.0, 0.0, 0.0, 0.0)),
            1.0
        );
        let light = weather_intensity(WeatherLayer::Rain, &drive(2.0, 0.0, 0.0, 0.0));
        let steady = weather_intensity(WeatherLayer::Rain, &drive(8.0, 0.0, 0.0, 0.0));
        assert!((light - 0.2).abs() < 1e-6 && (steady - 0.4).abs() < 1e-6);
        assert_eq!(
            weather_intensity(WeatherLayer::Snow, &drive(0.0, 2.5, 0.0, 0.0)),
            0.5
        );
        // Dust needs both dust and wind.
        assert_eq!(
            weather_intensity(WeatherLayer::Dust, &drive(0.0, 0.0, 1.0, 0.0)),
            0.0
        );
        assert_eq!(
            weather_intensity(WeatherLayer::Dust, &drive(0.0, 0.0, 0.0, 20.0)),
            0.0
        );
        assert_eq!(
            weather_intensity(WeatherLayer::Dust, &drive(0.0, 0.0, 0.8, 5.0)),
            0.4
        );
        assert_eq!(
            weather_intensity(WeatherLayer::Dust, &drive(0.0, 0.0, 1.0, 40.0)),
            1.0
        );
        // Broken numbers are no weather.
        let broken = drive(f32::NAN, -3.0, f32::INFINITY, f32::NAN);
        for layer in WeatherLayer::ALL {
            assert_eq!(weather_intensity(layer, &broken), 0.0);
        }
        assert_eq!(
            VfxWind::uniform(Vec3::new(f32::NAN, 0.0, 0.0))
                .cleaned()
                .velocity_m_s,
            Vec3::ZERO
        );
        let gale = VfxWind::uniform(Vec3::new(300.0, 0.0, 400.0)).cleaned();
        assert!((gale.velocity_m_s.length() - MAX_WIND_M_S).abs() < 1e-3);
    }

    fn world_with_examples() -> (VfxWorld, WeatherEffects) {
        let mut world = VfxWorld::new(VfxSettings::default());
        let mut load = |text: &str| {
            let graph = euc_vfx_graph::load_mvfx(text, &euc_vfx_graph::ModuleRegistry::builtin())
                .expect("example");
            world.load_graph(&graph).expect("load")
        };
        let effects = WeatherEffects {
            rain: Some(load(EXAMPLE_RAIN_EFFECT)),
            snow: Some(load(EXAMPLE_SNOW_EFFECT)),
            dust: Some(load(EXAMPLE_DUST_EFFECT)),
            splash: Some(load(EXAMPLE_SPLASH_EFFECT)),
        };
        (world, effects)
    }

    fn spawned(world: &mut VfxWorld, steps: u32) -> u64 {
        (0..steps)
            .map(|_| {
                world
                    .plan_step()
                    .iter()
                    .map(|j| u64::from(j.spawn))
                    .sum::<u64>()
            })
            .sum()
    }

    #[test]
    fn the_controller_starts_scales_moves_and_stops_each_layer() {
        let (mut world, effects) = world_with_examples();
        let mut weather = WeatherVfx::new(effects, VfxSeed(7));
        let camera = WorldPos(DVec3::new(10.0, 2.0, -5.0));
        // Clear weather runs nothing.
        weather
            .update_world(&mut world, camera, &WeatherDrive::default())
            .unwrap();
        assert!(WeatherLayer::ALL
            .iter()
            .all(|l| weather.instance(*l).is_none()));
        assert_eq!(spawned(&mut world, 60), 0);

        // A downpour: the rain and as many splashes, each at its authored 4 000 a second.
        let downpour = WeatherDrive {
            rain_mm_per_h: 50.0,
            ..WeatherDrive::default()
        };
        weather.update_world(&mut world, camera, &downpour).unwrap();
        let rain = weather.instance(WeatherLayer::Rain).expect("rain");
        let splash = weather.instance(WeatherLayer::Splash).expect("splashes");
        assert!(weather.instance(WeatherLayer::Snow).is_none());
        assert_eq!(world.spawn_scale(rain), Some(1.0));
        assert_eq!(world.spawn_scale(splash), Some(1.0));
        assert_eq!(spawned(&mut world, 60), 2 * 4_000);

        // Steady rain at 8 mm/h is two fifths of that, from the same effect.
        let steady = WeatherDrive {
            rain_mm_per_h: 8.0,
            ..WeatherDrive::default()
        };
        let moved = WorldPos(DVec3::new(400.0, 2.0, -5.0));
        weather.update_world(&mut world, moved, &steady).unwrap();
        assert_eq!(weather.instance(WeatherLayer::Rain), Some(rain));
        assert_eq!(world.spawn_scale(splash), Some(0.4));
        assert_eq!(spawned(&mut world, 60), 2 * 1_600);
        assert_eq!(weather.intensity(WeatherLayer::Rain), 0.4);

        // Snow in a wind with dust about: three layers.
        let storm = WeatherDrive {
            rain_mm_per_h: 0.0,
            snow_mm_per_h: 10.0,
            dust: 1.0,
            wind_m_s: Vec3::new(5.0, 0.0, 0.0),
        };
        weather.update_world(&mut world, moved, &storm).unwrap();
        assert!(weather.instance(WeatherLayer::Rain).is_none());
        let snow = weather.instance(WeatherLayer::Snow).expect("snow");
        let dust = weather.instance(WeatherLayer::Dust).expect("dust");
        assert_eq!(world.spawn_scale(dust), Some(0.5));
        // The rain no longer spawns; it runs on until its drops have fallen.
        assert_eq!(world.instance(rain).unwrap().state, VfxState::Running);
        assert_eq!(spawned(&mut world, 60), 1_000 + 75);
        for _ in 0..120 {
            world.plan_step();
        }
        assert_eq!(world.instance(rain).unwrap().state, VfxState::Finished);

        // A layer the world ended is started again while the weather calls for it.
        world.stop(snow, StopMode::Immediate);
        weather.update_world(&mut world, moved, &storm).unwrap();
        let again = weather.instance(WeatherLayer::Snow).expect("snow again");
        assert_ne!(again, snow);

        weather.stop_world(&mut world);
        assert!(WeatherLayer::ALL
            .iter()
            .all(|l| weather.instance(*l).is_none()));
        assert_eq!(spawned(&mut world, 60), 0);
        // A layer with no effect is skipped.
        let mut none = WeatherVfx::new(WeatherEffects::default(), VfxSeed(1));
        none.update_world(&mut world, camera, &downpour).unwrap();
        assert!(none.instance(WeatherLayer::Rain).is_none());
        assert_eq!(none.intensity(WeatherLayer::Rain), 1.0);
    }

    #[test]
    fn spawn_scale_is_clamped_and_checked() {
        let (mut world, effects) = world_with_examples();
        let id = world
            .spawn(SpawnVfx::new(
                effects.rain.unwrap(),
                WorldPos::ORIGIN,
                VfxSeed(1),
            ))
            .unwrap();
        assert_eq!(world.spawn_scale(id), Some(1.0));
        world.set_spawn_scale(id, -2.0).unwrap();
        assert_eq!(world.spawn_scale(id), Some(0.0));
        world.set_spawn_scale(id, 1e9).unwrap();
        assert_eq!(world.spawn_scale(id), Some(crate::MAX_SPAWN_SCALE));
        assert!(matches!(
            world.set_spawn_scale(id, f32::NAN),
            Err(VfxError::BadSpawnScale)
        ));
        world.stop(id, StopMode::Immediate);
        assert!(matches!(
            world.set_spawn_scale(id, 1.0),
            Err(VfxError::UnknownInstance(_))
        ));
    }

    #[test]
    fn the_examples_are_weather_effects_that_wrap() {
        for text in [
            EXAMPLE_RAIN_EFFECT,
            EXAMPLE_SNOW_EFFECT,
            EXAMPLE_DUST_EFFECT,
        ] {
            let system = euc_vfx_graph::system_from_mvfx(text).expect("example");
            assert_eq!(system.category, crate::VfxCategory::Weather);
            let names: Vec<&str> = system.emitters[0]
                .modules
                .iter()
                .map(|m| m.name())
                .collect();
            assert!(
                names.contains(&"Wind") && names.contains(&"WrapVolume"),
                "{names:?}"
            );
            // Its bounds are its box, not how far a particle could fall in its life.
            let compiled = system.compile().expect("compile");
            let (min, max) = compiled.emitters[0].local_bounds();
            assert!(max[1] < 12.0 && min[1] > -12.0, "{min:?} {max:?}");
            // And it has a fused kernel.
            let graph = euc_vfx_graph::load_mvfx(text, &euc_vfx_graph::ModuleRegistry::builtin())
                .expect("graph");
            let kernel =
                euc_vfx_graph::compile_kernel(&graph, &euc_vfx_graph::ModuleRegistry::builtin())
                    .expect("kernel");
            assert!(kernel.wgsl.contains("vfx_wind(*x)") && kernel.wgsl.contains("floor("));
        }
    }
}
