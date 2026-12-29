//! The sky, height fog, and wind read from time-weather's [`WindField`].
//! [`EnvironmentFeature`] draws the analytic sky and ray-integrated height fog on the GPU; the
//! functions in [`sky`] are its CPU references. With
//! [`EnvironmentHandle::set_atmosphere`] it draws the physically based atmosphere instead: the
//! Hillaire sky from LUTs, aerial perspective, the sun and moon discs and the stars, with
//! [`atmosphere`] and [`stars`] as the CPU references. With [`EnvironmentHandle::draw_water`]
//! it draws the sea, the lakes, the pools and the rivers `euc_env_water` answers for (ENV-07,
//! ENV-38, ENV-08).

#![forbid(unsafe_code)]

pub mod atmosphere;
mod atmosphere_gpu;
mod capture;
pub mod clouds;
mod clouds_gpu;
mod feature;
pub mod fog;
mod fog_gpu;
mod fog_share;
pub mod noise_set;
mod ocean;
mod ocean_detail;
mod ocean_foam;
mod ocean_gpu;
mod rain_map;
mod river;
mod river_gpu;
mod sea_mask;
pub mod settings;
pub mod sky;
pub mod stars;
mod water;
mod water_gpu;
mod wetness;
mod wetness_gpu;
mod wind;
mod wind_gpu;

pub use atmosphere::{
    aerial_perspective, aerial_slice_km, air_in_front, atmosphere_radiance, atmosphere_scattering,
    atmosphere_sky_light, atmosphere_sky_light_shadowed, ground_distance_km, ground_light,
    moon_illuminance_lux, refracted_elevation_deg, sky_luminance, sky_view_dir, sky_view_texel,
    sky_view_uv, transmittance_r_mu, transmittance_to_top, transmittance_uv, AtmosphereLight,
    AtmosphereLuts, AtmosphereParams, AtmosphereSky, GroundLight, SkyBody, SkyInputs, SkyViewFrame,
    AERIAL_VOLUME_SIZE, MULTI_SCATTER_LUT_SIZE, SKY_VIEW_LUT_SIZE, TRANSMITTANCE_LUT_SIZE,
};
pub use atmosphere_gpu::LUT_FORMAT;
pub use capture::{
    capture_sky, cube_face_direction, cube_mip_roughness, cube_mip_size, cube_texel_direction,
    prefilter_sky, sky_capture_direction, sky_cube_texel, SkySh, SKY_CAPTURE_DIRECTIONS,
    SKY_CUBEMAP_MIPS, SKY_CUBEMAP_SIZE, SKY_PREFILTER_SAMPLES,
};
pub use clouds::{
    cloud_density_point, cloud_history_at, cloud_jitter, cloud_light_energy, cloud_nearest,
    cloud_reach_matches, cloud_sky_at, cloud_sky_coord, cloud_sky_direction, cloud_sky_radiance,
    cloud_snap, cloud_texel_coord, cloud_update_texel, cloud_update_texel_in, layer_span,
    CloudCover, CloudCoverage, CloudKind, CloudLayer, CloudLighting, CloudSample, CloudShadowFrame,
    CloudTwin, Clouds, CLOUD_DENSITY_SPAN_M, CLOUD_FLAT_BLOCK, CLOUD_FLAT_LIGHT_COS,
    CLOUD_REACH_RATIO, CLOUD_SKY_SIZE, CLOUD_SNAP_TEXELS, CLOUD_UPDATE_BLOCK, CLOUD_UPDATE_FRAMES,
    MAX_CLOUD_LAYERS,
};
pub use clouds_gpu::CLOUD_FORMAT;
pub use feature::{
    AtmosphereOutputs, CloudNoiseSource, CloudOutputs, EnvironmentFeature, EnvironmentHandle,
    FogOutputs, ATMOSPHERE_PASS, CLOUDS_APPLY_PASS, CLOUDS_FLAT_PASS, CLOUDS_PASS,
    CLOUD_DENSITY_PASS, CLOUD_SHADOW_PASS, CLOUD_SKY_PASS, FOG_APPLY_PASS, FOG_INJECT_PASS,
    FOG_INTEGRATE_PASS, FOG_LIGHT_PASS, SKY_CAPTURE_PASS, SKY_CUBEMAP_PASS, SKY_FOG_PASS,
    STARS_PASS,
};
pub use fog::{
    add_smoke, fog_jitter, henyey_greenstein, integrate_column, lit_point, medium_at,
    medium_at_with, smoke_medium, temporal_blend, FogMedia, FogPoint, FogShape, FogVolume,
    FroxelGrid, Medium, FOG_EXTINCTION_AT_FULL, FOG_HISTORY_WEIGHT, FOG_JITTER_FRAMES,
    FOG_REJECT_FLOOR, FOG_REJECT_RATIO, FOG_TILE_PX, MAX_FOG_VOLUMES,
};
pub use fog_gpu::{fog_inject_stage, FOG_FORMAT, FOG_INJECT_STAGE};
pub use noise_set::{
    CloudNoiseError, CloudNoiseSet, CloudNoiseVolume, CLOUD_NOISE_GENERATOR_VERSION,
    CLOUD_NOISE_MAGIC, CLOUD_NOISE_VERSION,
};
pub use ocean::OceanLook;
pub use ocean_gpu::OCEAN_PASS;
pub use rain_map::{RAIN_MAP_PASS, RAIN_MAP_VIEW};
pub use sea_mask::SEA_MASK_PASS;
pub use settings::{CloudMode, EnvDebugView, EnvSettings, WaterQuality};
pub use sky::{
    composite, fog_amount_ray, fog_inscatter, fog_optical_depth, sky_ambient, sky_light_sh,
    sky_radiance, sky_radiance_scaled, sky_scale, AnalyticSky, DistanceFog, FogReference,
    FogSettings, SkyBrightness, SkyGradient, SkyScale, Sun, DEFAULT_NITS_PER_LUX,
    SUN_DISC_MAX_NITS,
};
pub use stars::{
    star_basis, star_color, star_direction, star_illuminance_lux, Star, StarCatalogue, StarError,
};
pub use water::{Ripples, WaterLook};
pub use water_gpu::{OCEAN_COPY_PASS, WATER_PASS};
pub use wetness::{follow_wetness, WetnessParams};
pub use wetness_gpu::{SURFACE_COPY_PASS, SURFACE_WEATHER_PASS, WETNESS_DEBUG_PASS};
pub use wind::WindTexture;
pub use wind_gpu::WIND_PASS;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::{WindField, WindQuery, WindSample};

/// The sky colour at the zenith for a sun at `sun_elevation` (the sine of its elevation).
pub fn sky_rgb(sun_elevation: f32) -> [f32; 3] {
    let t = sun_elevation.clamp(-1.0, 1.0) * 0.5 + 0.5;
    [0.15 + 0.55 * t, 0.2 + 0.5 * t, 0.35 + 0.5 * t]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightFog {
    pub density: f32,
    pub height: f32,
}

pub fn fog_amount(fog: HeightFog, eye_y: f32, distance: f32) -> f32 {
    let height = (eye_y - fog.height).abs();
    let density = fog.density.max(0.0) * (1.0 / (1.0 + height));
    1.0 - (-density * distance.max(0.0)).exp()
}

/// Wind velocity in m/s for an environment effect at `pos`, `altitude_m` above the ground.
///
/// A thin read of [`WindField::sample`], so effects and gameplay see the same wind.
pub fn wind_at(field: &WindField, pos: WorldPos, altitude_m: f32, t_game_s: f64) -> Vec3 {
    field.sample(pos, altitude_m, t_game_s).velocity_m_s
}

/// How the environment feature samples the world's wind each frame
/// ([`EnvironmentHandle::follow_world_wind`]): a volume of `size` texels over `extent_m`,
/// centred on the main view, its bottom at `ground_y_m`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldWind {
    pub size: [u32; 3],
    pub extent_m: Vec3,
    /// World height of the volume's bottom: texel heights above it are the altitude the
    /// field is sampled at.
    pub ground_y_m: f64,
}

impl Default for WorldWind {
    /// The specified volume ([`WindVolume::SIZE`] over [`WindVolume::EXTENT_M`]) on the
    /// plane `y = 0`.
    fn default() -> Self {
        Self {
            size: WindVolume::SIZE,
            extent_m: WindVolume::EXTENT_M,
            ground_y_m: 0.0,
        }
    }
}

/// CPU reference for the global wind volume: the wind field on a grid around the camera.
///
/// Each texel holds `[x, y, z, gust]`, the layout of [`WindTexture`] on the GPU. The `env_wind()`
/// shader function comes later.
#[derive(Clone, Debug)]
pub struct WindVolume {
    size: [u32; 3],
    extent_m: Vec3,
    min_corner: WorldPos,
    ground_y: f64,
    texels: Vec<[f32; 4]>,
    queries: Vec<WindQuery>,
    samples: Vec<WindSample>,
}

impl WindVolume {
    /// The specified size: 128 × 16 × 128 texels.
    pub const SIZE: [u32; 3] = [128, 16, 128];
    /// The specified extent: 1 km across. The height is a stub choice.
    pub const EXTENT_M: Vec3 = Vec3::new(1000.0, 256.0, 1000.0);

    /// An empty volume of `size` texels covering `extent_m` metres. Zero sizes become one.
    pub fn new(size: [u32; 3], extent_m: Vec3) -> Self {
        let size = size.map(|s| s.max(1));
        let count = size.iter().map(|&s| s as usize).product();
        Self {
            size,
            extent_m,
            min_corner: WorldPos::ORIGIN,
            ground_y: 0.0,
            texels: vec![[0.0; 4]; count],
            queries: Vec::with_capacity(count),
            samples: vec![WindSample::default(); count],
        }
    }

    /// Resamples the field around `camera`. The grid's bottom sits on `ground_y`, and texel
    /// heights above it are the altitude passed to the field.
    pub fn rebuild(&mut self, field: &WindField, camera: WorldPos, ground_y: f64, t_game_s: f64) {
        let cell = self.cell_m();
        self.ground_y = ground_y;
        self.min_corner = WorldPos(DVec3::new(
            camera.0.x - f64::from(self.extent_m.x) * 0.5,
            ground_y,
            camera.0.z - f64::from(self.extent_m.z) * 0.5,
        ));
        self.queries.clear();
        for z in 0..self.size[2] {
            for y in 0..self.size[1] {
                for x in 0..self.size[0] {
                    let local = Vec3::new(
                        (x as f32 + 0.5) * cell.x,
                        (y as f32 + 0.5) * cell.y,
                        (z as f32 + 0.5) * cell.z,
                    );
                    self.queries.push(WindQuery {
                        pos: self.min_corner.offset(local),
                        altitude_m: local.y,
                        t_game_s,
                    });
                }
            }
        }
        field.sample_batch(&self.queries, &mut self.samples);
        for (texel, sample) in self.texels.iter_mut().zip(&self.samples) {
            let v = sample.velocity_m_s;
            *texel = [v.x, v.y, v.z, sample.gust];
        }
    }

    pub fn size(&self) -> [u32; 3] {
        self.size
    }

    /// What the volume covers, in metres.
    pub fn extent_m(&self) -> Vec3 {
        self.extent_m
    }

    /// Size of one texel in metres.
    pub fn cell_m(&self) -> Vec3 {
        Vec3::new(
            self.extent_m.x / self.size[0] as f32,
            self.extent_m.y / self.size[1] as f32,
            self.extent_m.z / self.size[2] as f32,
        )
    }

    /// World position of the grid's minimum corner after the last rebuild.
    pub fn min_corner(&self) -> WorldPos {
        self.min_corner
    }

    /// All texels, x fastest, then y, then z.
    pub fn texels(&self) -> &[[f32; 4]] {
        &self.texels
    }

    /// One texel, or `None` outside the grid.
    pub fn texel(&self, x: u32, y: u32, z: u32) -> Option<[f32; 4]> {
        if x >= self.size[0] || y >= self.size[1] || z >= self.size[2] {
            return None;
        }
        let index =
            (z as usize * self.size[1] as usize + y as usize) * self.size[0] as usize + x as usize;
        self.texels.get(index).copied()
    }

    /// Wind from the nearest texel to `pos`, clamped to the grid.
    pub fn lookup(&self, pos: WorldPos) -> Vec3 {
        let local = pos.relative_to(self.min_corner);
        let cell = self.cell_m();
        let index = |v: f32, c: f32, n: u32| -> u32 {
            let i = (v / c).floor();
            if i.is_nan() || i < 0.0 {
                0
            } else {
                (i as u32).min(n - 1)
            }
        };
        let texel = self
            .texel(
                index(local.x, cell.x, self.size[0]),
                index(local.y, cell.y, self.size[1]),
                index(local.z, cell.z, self.size[2]),
            )
            .unwrap_or([0.0; 4]);
        Vec3::new(texel[0], texel[1], texel[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_and_fog() {
        let day = sky_rgb(1.0);
        let night = sky_rgb(-1.0);
        assert!(day[2] > night[2]);
        let fog = fog_amount(
            HeightFog {
                density: 0.5,
                height: 0.0,
            },
            0.0,
            2.0,
        );
        assert!(fog > 0.0 && fog < 1.0);
    }

    #[test]
    fn wind_comes_from_the_wind_field_and_picks_up_with_height() {
        let field = WindField::default();
        let pos = WorldPos(DVec3::new(20.0, 0.0, -5.0));
        let low = wind_at(&field, pos, 2.0, 10.0);
        let high = wind_at(&field, pos, 60.0, 10.0);
        assert_eq!(low, field.sample(pos, 2.0, 10.0).velocity_m_s);
        assert!(high.length() > low.length());
        assert_eq!(wind_at(&WindField::calm(), pos, 60.0, 10.0), Vec3::ZERO);
    }

    #[test]
    fn wind_volume_matches_field_samples() {
        let field = WindField::default();
        let mut volume = WindVolume::new([8, 4, 8], Vec3::new(80.0, 40.0, 80.0));
        let camera = WorldPos(DVec3::new(100.0, 12.0, 50.0));
        volume.rebuild(&field, camera, 2.0, 3.5);
        assert_eq!(volume.texels().len(), 8 * 4 * 8);
        let corner = volume.min_corner();
        assert_eq!(corner.0.y, 2.0);
        // Texel (1, 2, 3) centre, with 10 m cells.
        let pos = corner.offset(Vec3::new(15.0, 25.0, 35.0));
        let expect = field.sample(pos, 25.0, 3.5);
        let texel = volume.texel(1, 2, 3).unwrap();
        assert_eq!(texel[0], expect.velocity_m_s.x);
        assert_eq!(texel[3], expect.gust);
        assert_eq!(volume.lookup(pos), expect.velocity_m_s);
        assert!(volume.texel(8, 0, 0).is_none());
        let top = volume.lookup(corner.offset(Vec3::new(40.0, 39.0, 40.0)));
        let bottom = volume.lookup(corner.offset(Vec3::new(40.0, 1.0, 40.0)));
        assert!(top.length() > bottom.length());
    }
}
