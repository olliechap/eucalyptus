//! The lighting benchmark scene and its budget measurement (LGT-02).
//!
//! [`LightingBench`] renders a city-block scene through the lighting feature and sums the
//! feature's GPU pass timings per frame, the "total lighting GPU" the module's budget rows name.
//! [`measurable`] says whether this machine can give a budget-worthy number at all: a software
//! rasteriser (lavapipe) or an adapter without timestamps cannot, so the benchmarks record
//! nothing there rather than a timing that would pass or fail a budget for the wrong reason.
//!
//! LGT-31's capture rows: [`LightingBench::add_runtime_capture`] renders a 128² run-time capture
//! every frame and [`LightingBench::add_relit_capture`] relights a baked one every frame, and
//! [`LightingBench::measure_captures`] reads each frame's face render, prefilter, encode and
//! relight times back ([`CaptureTimes`]).

use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

use std::sync::Arc;

use crate::captures::{CaptureTerms, FIXED_TERMS};
use crate::{
    CaptureBox, CaptureDesc, CaptureId, CaptureLight, CaptureRefresh, EmissiveMeshLight,
    EmitterMesh, LightDesc, LightingFeature, LightingHandle, LightingSettings, ReflectionCapture,
    SkyLight, RUNTIME_CAPTURE_VIEW,
};

/// The face size of the capture benches' captures.
pub const BENCH_CAPTURE_FACE: u32 = 128;
/// Sun keys of the relit bench capture: seven terms with the static and two sky terms.
pub const BENCH_SUN_KEYS: usize = 4;

/// One frame's run-time capture and relight GPU times, in milliseconds (LGT-31). A field is
/// `None` when that work did not run in the frame or its timer read nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptureTimes {
    /// One capture face: every renderer pass of its capture view but the pass that writes it
    /// into the staging cube, averaged over the frame's faces.
    pub face: Option<f64>,
    /// The staging cube's box pyramid and the GGX prefilter of one capture.
    pub prefilter: Option<f64>,
    /// The BC6H encode of one capture, every mip (the mean of the frame's encodes).
    pub encode: Option<f64>,
    /// The relight's sum of one capture's terms (its encode is in `encode`).
    pub relight: Option<f64>,
}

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

fn at_vec(v: Vec3) -> WorldPos {
    at(f64::from(v.x), f64::from(v.y), f64::from(v.z))
}

/// A renderer with the lighting feature over a city block: a ground plane, a grid of
/// buildings of varied heights, a sun, and `lamps` street lights along the streets.
/// [`LightingBench::city_night_wet`] is the same block at night after rain.
pub struct LightingBench {
    renderer: Renderer,
    lighting: LightingHandle,
    view: View,
    /// Frames since [`Self::add_relit_capture`], which turns the sun each frame.
    relit_sun: Option<u32>,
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
            relit_sun: None,
        })
    }

    /// Adds the night city's area lights (LGT-05) to the block's buildings, one per building
    /// face in turn: `floodlights` one-sided 2 × 1 m rectangles of 1000 nits 6 m up, shadowed
    /// (they compete for `r.shadow.max_local_lights`), and `signs` glowing 3 × 0.8 × 0.1 m boxes
    /// of (20, 6, 2) nits 4 m up, each an emissive-mesh light of six parts.
    pub fn add_signs_and_floodlights(
        &mut self,
        device: &Device,
        floodlights: u32,
        signs: u32,
    ) -> Result<(), String> {
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let scene = self.renderer.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(device, &MeshData::cube(0.5))
            .map_err(|e| err(&e))?;
        let cube = scene.meshes_mut().single(mesh).map_err(|e| err(&e))?;
        let glow = scene.add_material(MaterialParams {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive: [20.0, 6.0, 2.0],
            roughness: 0.5,
            ..MaterialParams::default()
        });
        let emitter = self
            .lighting
            .add_emitter(&EmitterMesh::from_mesh(&MeshData::cube(0.5)))
            .map_err(|e| err(&e))?;
        // Building k of the street pattern, and the outward normal of its face k mod 4.
        let face = |k: u32| {
            let (gx, gz) = ((k % 10) as i32 - 5, ((k / 10) % 10) as i32 - 5);
            let centre = Vec3::new(gx as f32 * 20.0 + 10.0, 0.0, gz as f32 * 20.0 + 10.0);
            let out = [Vec3::X, Vec3::Z, Vec3::X * -1.0, Vec3::Z * -1.0][(k % 4) as usize];
            (centre + out * 6.0, out)
        };
        for i in 0..floodlights {
            let (wall, out) = face(i);
            let normal = (out + Vec3::new(0.0, -0.3, 0.0)).normalize_or_zero();
            let light = LightDesc::rect(
                at_vec(wall + out * 0.05 + Vec3::new(0.0, 6.0, 0.0)),
                normal,
                Vec3::Y.cross(out),
                2.0,
                1.0,
                1_000.0,
                20.0,
            )
            .with_shadows(true);
            self.lighting.set_light(10_000 + u64::from(i), light);
        }
        for i in 0..signs {
            // Under the floodlight of the same face, if it has one.
            let (wall, out) = face(i);
            let mut desc =
                InstanceDesc::new(cube, at_vec(wall + out * 0.1 + Vec3::new(0.0, 4.0, 0.0)));
            desc.scale = if out.x != 0.0 {
                Vec3::new(0.1, 0.8, 3.0)
            } else {
                Vec3::new(3.0, 0.8, 0.1)
            };
            desc.material = glow;
            let id = self.renderer.scene_mut().spawn(desc).map_err(|e| err(&e))?;
            self.lighting.set_emissive_mesh(
                20_000 + u64::from(i),
                EmissiveMeshLight::new(emitter, id, 15.0),
            );
        }
        Ok(())
    }

    /// Places a run-time capture of [`BENCH_CAPTURE_FACE`] in the street the camera looks down,
    /// rendered again every frame, all six faces a frame (LGT-24's work at its most).
    pub fn add_runtime_capture(&mut self) -> Result<(), String> {
        let mut settings = self.lighting.settings();
        settings.capture_faces_per_frame = 6;
        self.lighting.set_settings(settings);
        self.lighting
            .set_runtime_capture(
                CaptureId(1),
                Some((Self::capture_desc(), CaptureRefresh::Always)),
            )
            .map_err(|e| e.to_string())
    }

    /// Places a baked capture with light terms ([`BENCH_SUN_KEYS`] sun keys) where
    /// [`Self::add_runtime_capture`] would, and turns the sun 3° each frame from then on, so
    /// it is relit every frame (LGT-31). Its texels are made up, flat BC6H blocks of varied
    /// colours, so the pool stays BC6H and the relight encodes: neither cost depends on them.
    pub fn add_relit_capture(&mut self) -> Result<(), String> {
        let desc = Self::capture_desc();
        let term = |k: usize| {
            let size = desc.face_size;
            let levels = (0..desc.mips())
                .map(|m| {
                    let across = ((size >> m).max(4) / 4) as usize;
                    (0..6 * across * across)
                        .flat_map(|b| {
                            let v = (b % 97) as u64;
                            flat_bc6h([300 + 3 * v, 320 + 10 * k as u64, 340 + v])
                        })
                        .collect()
                })
                .collect();
            ReflectionCapture::from_bc6h(desc, levels)
        };
        let terms = (0..FIXED_TERMS + BENCH_SUN_KEYS)
            .map(term)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let sun_keys = (0..BENCH_SUN_KEYS)
            .map(|k| {
                let e = (15.0 + 20.0 * k as f32).to_radians();
                Vec3::new(e.cos() * 0.6, e.sin(), e.cos() * 0.8)
            })
            .collect();
        let capture = terms[0]
            .clone()
            .with_terms(CaptureTerms {
                bake_light: CaptureLight::default(),
                sun_keys,
                terms,
            })
            .map_err(|e| e.to_string())?;
        self.relit_sun = Some(0);
        self.lighting
            .set_reflection_capture(CaptureId(2), Some(Arc::new(capture)))
            .map_err(|e| e.to_string())
    }
}

/// A BC6H mode 11 block of one colour: both endpoints `e` (10 bits a channel), every index 0.
fn flat_bc6h(e: [u64; 3]) -> [u8; 16] {
    let mut bits: u128 = 0b00011;
    for (i, v) in e.iter().chain(&e).enumerate() {
        bits |= u128::from(*v & 0x3ff) << (5 + 10 * i);
    }
    bits.to_le_bytes()
}

impl LightingBench {
    fn capture_desc() -> CaptureDesc {
        CaptureDesc::new(
            at(-4.0, 3.0, -4.0),
            CaptureBox::axis_aligned(at(-4.0, 6.0, -4.0), Vec3::new(30.0, 7.0, 30.0)),
        )
        .with_face_size(BENCH_CAPTURE_FACE)
        .with_blend(1.0)
    }

    /// [`WARMUP_FRAMES`] frames, then `samples` measured frames of capture work, with every
    /// renderer pass timed: each frame's [`CaptureTimes`]. A frame whose timers read nothing
    /// is skipped, up to twice the samples.
    pub fn measure_captures(
        &mut self,
        device: &Device,
        samples: usize,
    ) -> Result<Vec<CaptureTimes>, String> {
        self.renderer.set_pass_timing(true);
        for _ in 0..WARMUP_FRAMES {
            self.frame_ms(device)?;
        }
        let mut out = Vec::with_capacity(samples);
        for _ in 0..samples * 2 {
            if out.len() == samples {
                break;
            }
            self.frame_ms(device)?;
            let lighting = self.lighting.pass_timings(device);
            // A pass's time, averaged when it ran more than once (the encode runs after the
            // run-time capture's prefilter and after the relight).
            let named = |name: &str| -> Option<f64> {
                let v: Vec<f64> = lighting
                    .iter()
                    .filter(|(n, _)| n == name)
                    .map(|(_, ms)| *ms)
                    .collect();
                (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
            };
            let prefilter = match (
                named("lighting.capture_downsample"),
                named("lighting.capture_prefilter"),
            ) {
                (Some(a), Some(b)) => Some(a + b),
                _ => None,
            };
            let faces: Vec<f64> = match self.renderer.wait_pass_timings() {
                Some((_, passes)) => (0..6)
                    .filter_map(|f| {
                        let prefix = format!("view{}/", RUNTIME_CAPTURE_VIEW.0 + f);
                        let v: Vec<f64> = passes
                            .iter()
                            .filter(|(n, _)| {
                                n.starts_with(&prefix) && !n.ends_with("/lighting.capture_face")
                            })
                            .map(|(_, ms)| *ms)
                            .collect();
                        (!v.is_empty()).then(|| v.iter().sum())
                    })
                    .collect(),
                None => Vec::new(),
            };
            let times = CaptureTimes {
                face: (!faces.is_empty()).then(|| faces.iter().sum::<f64>() / faces.len() as f64),
                prefilter,
                encode: named("lighting.capture_encode"),
                relight: named("lighting.capture_relight"),
            };
            if times != CaptureTimes::default() {
                out.push(times);
            }
        }
        Ok(out)
    }

    /// Renders one frame and returns the lighting passes' GPU milliseconds the timer has read
    /// back, summed; `None` while the timer has nothing yet.
    pub fn frame_ms(&mut self, device: &Device) -> Result<Option<f64>, String> {
        if let Some(step) = self.relit_sun.as_mut() {
            // The relit capture's sun turns 3° a frame, past `r.gi.capture_relight_deg`.
            *step += 1;
            let e = (20.0 + 3.0 * (*step % 20) as f32).to_radians();
            let travel = Vec3::new(-e.cos() * 0.6, -e.sin(), -e.cos() * 0.8);
            self.lighting
                .set_light(1, LightDesc::directional(travel, 100_000.0));
        }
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
