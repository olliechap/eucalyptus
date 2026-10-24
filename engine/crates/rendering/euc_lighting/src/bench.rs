//! The lighting benchmark scene and its budget measurement (LGT-02).
//!
//! [`LightingBench`] renders a city-block scene through the lighting feature and sums the
//! feature's GPU pass timings per frame, the "total lighting GPU" the module's budget rows name.
//! [`measurable`] says whether this machine can give a budget-worthy number at all: a software
//! rasteriser (lavapipe) or an adapter without timestamps cannot, so the benchmarks record
//! nothing there rather than a timing that would pass or fail a budget for the wrong reason.

use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

use crate::{LightDesc, LightingFeature, LightingHandle, LightingSettings, SkyLight};

/// Frames rendered before measuring, so caches, history and timers settle.
pub const WARMUP_FRAMES: u32 = 8;

/// Why a benchmark records nothing on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unmeasurable {
    /// No adapter could be opened.
    NoAdapter(String),
    /// A CPU rasteriser: its timings say nothing about a GPU budget.
    Software(String),
    /// The adapter has no timestamp queries.
    NoTimestamps(String),
}

impl std::fmt::Display for Unmeasurable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAdapter(why) => write!(f, "no GPU adapter ({why})"),
            Self::Software(name) => write!(f, "{name} is a software rasteriser"),
            Self::NoTimestamps(name) => write!(f, "{name} has no timestamp queries"),
        }
    }
}

/// Whether `device` gives lighting timings a budget can be judged by.
pub fn measurable(device: &Device) -> Result<(), Unmeasurable> {
    let info = device.info();
    if info.is_software() {
        return Err(Unmeasurable::Software(info.name.clone()));
    }
    if device.caps().timestamp_period_ns <= 0.0 {
        return Err(Unmeasurable::NoTimestamps(info.name.clone()));
    }
    Ok(())
}

/// Opens the best adapter for a benchmark, or says why this machine cannot measure.
pub fn bench_device() -> Result<Device, Unmeasurable> {
    let device = Device::headless().map_err(|err| Unmeasurable::NoAdapter(err.to_string()))?;
    measurable(&device)?;
    Ok(device)
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer with the lighting feature over a city block: a ground plane, a grid of
/// buildings of varied heights, a sun, and `lamps` street lights along the streets.
/// [`LightingBench::city_night_wet`] is the same block at night after rain.
pub struct LightingBench {
    renderer: Renderer,
    lighting: LightingHandle,
    view: View,
}

impl LightingBench {
    /// The scene at `width` by `height` with `settings`, lit by the sun at `sun_lux` (0 for
    /// night) and `lamps` point lights.
    pub fn city(
        device: &Device,
        settings: LightingSettings,
        width: u32,
        height: u32,
        sun_lux: f32,
        lamps: u32,
    ) -> Result<Self, String> {
        Self::block(device, settings, width, height, sun_lux, lamps, false)
    }

    /// The city block at night: no sun, a dark sky, wet ground (base 0.04, roughness 0.12),
    /// `lamps` shadow-casting street lights.
    pub fn city_night_wet(
        device: &Device,
        settings: LightingSettings,
        width: u32,
        height: u32,
        lamps: u32,
    ) -> Result<Self, String> {
        Self::block(device, settings, width, height, 0.0, lamps, true)
    }

    fn block(
        device: &Device,
        settings: LightingSettings,
        width: u32,
        height: u32,
        sun_lux: f32,
        lamps: u32,
        wet: bool,
    ) -> Result<Self, String> {
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let mut renderer = Renderer::new(device, RendererDesc::default()).map_err(|e| err(&e))?;
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        renderer
            .add_feature(Box::new(feature))
            .map_err(|e| err(&e))?;
        lighting.set_settings(settings);
        let scene = renderer.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(device, &MeshData::cube(0.5))
            .map_err(|e| err(&e))?;
        let cube = scene.meshes_mut().single(mesh).map_err(|e| err(&e))?;
        let ground = scene.add_material(if wet {
            MaterialParams {
                base_color: [0.04, 0.04, 0.04, 1.0],
                roughness: 0.12,
                ..MaterialParams::default()
            }
        } else {
            MaterialParams {
                base_color: [0.3, 0.3, 0.32, 1.0],
                roughness: 0.9,
                ..MaterialParams::default()
            }
        });
        let walls = scene.add_material(MaterialParams {
            base_color: [0.6, 0.55, 0.5, 1.0],
            roughness: 0.7,
            ..MaterialParams::default()
        });
        let mut ground_desc = InstanceDesc::new(cube, at(0.0, -0.5, 0.0));
        ground_desc.scale = Vec3::new(400.0, 1.0, 400.0);
        ground_desc.material = ground;
        scene.spawn(ground_desc).map_err(|e| err(&e))?;
        // Ten by ten blocks 20 m apart with 8 m streets; heights from a fixed pattern.
        for gx in -5..5i32 {
            for gz in -5..5i32 {
                let floors = 3 + ((gx * 7 + gz * 13).rem_euclid(9)) as u32;
                let tall = floors as f32 * 3.5;
                let centre = at(
                    f64::from(gx) * 20.0 + 10.0,
                    f64::from(tall) * 0.5,
                    f64::from(gz) * 20.0 + 10.0,
                );
                let mut desc = InstanceDesc::new(cube, centre);
                desc.scale = Vec3::new(12.0, tall, 12.0);
                desc.material = walls;
                scene.spawn(desc).map_err(|e| err(&e))?;
            }
        }
        if sun_lux > 0.0 {
            lighting.set_light(
                1,
                LightDesc::directional(Vec3::new(-0.4, -1.0, 0.3).normalize_or_zero(), sun_lux),
            );
        }
        for i in 0..lamps {
            let (row, col) = (i / 20, i % 20);
            let x = f64::from(col) * 10.0 - 96.0;
            let z = f64::from(row % 10) * 20.0 - 96.0;
            lighting.set_light(
                100 + u64::from(i),
                LightDesc::point(at(x, 5.0, z), 3_000.0, 18.0).with_shadows(wet),
            );
        }
        if wet {
            lighting.set_sky(SkyLight {
                intensity_scale: 1.0,
                upper_hemisphere_color: [0.005, 0.006, 0.01],
                lower_hemisphere_color: [0.001; 3],
            });
        }
        let view = View::perspective(ViewId(0), at(-60.0, 25.0, -60.0), 1.0, width, height)
            .looking_at(at(20.0, 0.0, 20.0));
        Ok(Self {
            renderer,
            lighting,
            view,
        })
    }

    /// Renders one frame and returns the lighting passes' GPU milliseconds the timer has read
    /// back, summed; `None` while the timer has nothing yet.
    pub fn frame_ms(&mut self, device: &Device) -> Result<Option<f64>, String> {
        self.renderer
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .map_err(|e| e.to_string())?;
        let passes = self.lighting.pass_timings(device);
        Ok((!passes.is_empty()).then(|| passes.iter().map(|(_, ms)| ms).sum()))
    }

    /// Like [`LightingBench::measure`], but each frame's per-pass GPU milliseconds.
    pub fn measure_passes(
        &mut self,
        device: &Device,
        samples: usize,
    ) -> Result<Vec<Vec<(String, f64)>>, String> {
        for _ in 0..WARMUP_FRAMES {
            self.frame_ms(device)?;
        }
        let mut out = Vec::with_capacity(samples);
        for _ in 0..samples * 2 {
            if out.len() == samples {
                break;
            }
            self.frame_ms(device)?;
            let passes = self.lighting.pass_timings(device);
            if !passes.is_empty() {
                out.push(passes);
            }
        }
        Ok(out)
    }

    /// [`WARMUP_FRAMES`] frames, then `samples` measured frames: each frame's total lighting
    /// GPU milliseconds. A frame whose timer read nothing is skipped, up to twice the samples.
    pub fn measure(&mut self, device: &Device, samples: usize) -> Result<Vec<f64>, String> {
        for _ in 0..WARMUP_FRAMES {
            self.frame_ms(device)?;
        }
        let mut out = Vec::with_capacity(samples);
        for _ in 0..samples * 2 {
            if out.len() == samples {
                break;
            }
            if let Some(ms) = self.frame_ms(device)? {
                out.push(ms);
            }
        }
        Ok(out)
    }
}
