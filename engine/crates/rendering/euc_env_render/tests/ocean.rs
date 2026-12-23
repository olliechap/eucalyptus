//! GPU tests of the drawn sea (ENV-07) on whatever adapter is present (lavapipe in CI): the
//! depth against `WaterQuery`, the water's light against Beer-Lambert and Fresnel, what the sea
//! hides, and what must not change without one. The surface function alone is held against
//! `WaterQuery` by the unit tests in `src/ocean_gpu.rs`. Each test returns early without an
//! adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test ocean golden` and review the PNGs.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_env_render::{
    composite, AnalyticSky, AtmosphereLuts, AtmosphereSky, EnvironmentFeature, EnvironmentHandle,
    FogSettings, HeightFog, OceanLook, SkyBrightness, SkyGradient, SkyInputs, Sun, OCEAN_COPY_PASS,
    OCEAN_PASS,
};
use euc_env_water::{
    GerstnerWave, OceanSettings, OceanSurface, OceanWaves, OceanWind, WaterBody, WaterBodyId,
    WaterQuery, WaterShape, WaterWorld, MAX_WAVES,
};
use euc_geometry::CullingFeature;
use euc_lighting::{LightDesc, LightingFeature, LightingHandle};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::{DVec3, Quat, Vec2, Vec3, Vec4, WorldPos};
use euc_renderer::deferred::gbuffer_uses;
use euc_renderer::forward_light::twin::env_brdf;
use euc_renderer::{
    BuildContext, FrameInput, FrameReport, GeometryId, InsertionPoint, InstanceDesc, InstanceId,
    MaterialId, MaterialParams, MeshData, PassKind, Projection, RenderFeature, RenderGraph,
    Renderer, RendererDesc, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, SCENE_HDR,
    VIEW_KEEP_FRAMES,
};
use euc_rhi::{Device, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_vfx::{SpawnVfx, VfxFeature, VfxSeed, VfxSystem};

const SIZE: u32 = 128;
const BLESS_ENV: &str = "EUC_ENV_BLESS";
/// Water's reflectance facing it, as the shader has it.
const WATER_F0: f32 = 0.0204;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- the frame, read back -----

const CAPTURED: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
    SCENE_HDR,
];

/// A view, a target, and the size it was copied at.
type Copies = BTreeMap<(ViewId, &'static str), Texture>;

/// Copies every view's G-buffer and lit image out after the environment's passes.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Copies>>);

impl RenderFeature for Capture {
    fn name(&self) -> &'static str {
        "test.capture"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::PostOpaque, UseKind::Read);
        uses.push(ResourceUse::new(
            InsertionPoint::PostOpaque,
            SCENE_HDR,
            UseKind::Read,
        ));
        uses
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let mut targets = Vec::new();
        for name in CAPTURED {
            let Some(desc) = graph.texture(name).and_then(|t| graph.texture_desc(t)) else {
                continue;
            };
            let size = [desc.width, desc.height];
            let mut copies = self.0.lock().unwrap();
            let texture = *copies.entry((view.id, name)).or_insert_with(|| {
                ctx.device
                    .create_texture(&TextureDesc::d2(
                        format!("test.capture.{name}"),
                        size[0],
                        size[1],
                        desc.format,
                        TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                    ))
                    .expect("capture texture")
            });
            targets.push((name, texture, size));
        }
        graph.add_pass(
            "test.capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                pass.side_effect();
                let copies: Vec<_> = targets
                    .into_iter()
                    .map(|(name, dst, size)| {
                        let src = pass
                            .texture(name)
                            .map(|t| pass.read_texture(t, TextureRead::Copy));
                        (src, dst, size)
                    })
                    .collect();
                Box::new(move |ctx| {
                    for (src, dst, [w, h]) in copies {
                        if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    }
                })
            },
        );
    }
}

/// One view's frame.
struct Frame {
    /// Every target's bytes, in [`CAPTURED`]'s order.
    bytes: Vec<Vec<u8>>,
    motion: Vec<[f32; 4]>,
    depth: Vec<f32>,
    hdr: Vec<[f32; 4]>,
}

// ----- the renderer -----

struct Rig {
    r: Renderer,
    env: EnvironmentHandle,
    lighting: LightingHandle,
    capture: Capture,
    cube: GeometryId,
}

impl Rig {
    /// The environment and lighting, with no fog, no light and a black sky.
    fn new() -> Option<Self> {
        Self::with(Vec::new())
    }

    fn with(extra: Vec<Box<dyn RenderFeature>>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        Some(Self::around(&device, Vec::new(), extra))
    }

    /// With features added before lighting and the environment, and after them.
    fn around(
        device: &Device,
        before: Vec<Box<dyn RenderFeature>>,
        after: Vec<Box<dyn RenderFeature>>,
    ) -> Self {
        let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
        for feature in before {
            r.add_feature(feature).expect("feature");
        }
        let lighting = LightingFeature::new();
        let lights = lighting.handle();
        let env = EnvironmentFeature::new().with_lighting(lights.clone());
        let handle = env.handle();
        r.add_feature(Box::new(lighting)).expect("lighting");
        r.add_feature(Box::new(env)).expect("environment");
        for feature in after {
            r.add_feature(feature).expect("feature");
        }
        let capture = Capture::default();
        r.add_feature(Box::new(capture.clone())).expect("capture");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        handle.set_fog(FogSettings {
            enabled: false,
            ..FogSettings::default()
        });
        let mut rig = Self {
            r,
            env: handle,
            lighting: lights,
            capture,
            cube,
        };
        rig.even_sky([0.0; 3]);
        rig
    }

    /// A sky of one radiance, in nits, in every direction above the horizon.
    fn even_sky(&mut self, nits: [f32; 3]) {
        let shape = if nits == [0.0; 3] { 0.0 } else { 1.0 };
        self.env.set_sky(AnalyticSky {
            brightness: SkyBrightness::Hemispheres {
                upper: nits,
                lower: nits,
            },
            ambient: Some(SkyBrightness::Hemispheres {
                upper: nits,
                lower: nits,
            }),
            sun_disc: false,
            gradient: Some(SkyGradient {
                zenith: [shape; 3],
                horizon: [shape; 3],
                horizon_sun: [shape; 3],
                glow: 0.0,
                ..SkyGradient::default()
            }),
            ..AnalyticSky::default()
        });
    }

    fn material(&mut self, params: MaterialParams) -> MaterialId {
        self.r.scene_mut().add_material(params)
    }

    /// Matt black that gives off `nits`.
    fn glowing(&mut self, nits: [f32; 3]) -> MaterialId {
        self.material(MaterialParams {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive: nits,
            ..MaterialParams::default()
        })
    }

    fn add_box(&mut self, centre: WorldPos, size: Vec3, material: MaterialId) -> InstanceId {
        self.add_turned_box(centre, size, Quat::IDENTITY, material)
    }

    fn add_turned_box(
        &mut self,
        centre: WorldPos,
        size: Vec3,
        rotation: Quat,
        material: MaterialId,
    ) -> InstanceId {
        let mut desc = InstanceDesc::new(self.cube, centre);
        desc.scale = size;
        desc.rotation = rotation;
        desc.material = material;
        self.r.scene_mut().spawn(desc).expect("instance")
    }

    fn frame(&mut self, views: &[View]) -> FrameReport {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame")
            .clone()
    }

    /// Three frames of `view`; the last is read.
    fn settle(&mut self, view: &View) -> Frame {
        for _ in 0..3 {
            self.frame(std::slice::from_ref(view));
        }
        self.no_errors();
        self.read(view.id)
    }

    fn read(&self, view: ViewId) -> Frame {
        let copies = self.capture.0.lock().unwrap();
        let data: Vec<_> = CAPTURED
            .iter()
            .map(|name| {
                let texture = copies[&(view, *name)];
                self.r.device().read_texture(texture, 0, 0).expect("read")
            })
            .collect();
        let floats = |i: usize| data[i].to_f32().expect("texels");
        Frame {
            motion: floats(2),
            depth: data[4]
                .bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
            hdr: floats(5),
            bytes: data.into_iter().map(|d| d.bytes).collect(),
        }
    }

    fn no_errors(&self) {
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }
}

/// The ocean passes that ran in `view`.
fn ocean_passes(report: &FrameReport, view: ViewId) -> usize {
    [OCEAN_COPY_PASS, OCEAN_PASS]
        .iter()
        .filter(|p| report.passes.contains(&format!("view{}/{p}", view.0)))
        .count()
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// Straight down on `(x, z)`.
fn down_from(x: f64, y: f64, z: f64) -> View {
    let mut view = camera(at(x, y, z), at(x, y, z - 1.0));
    view.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    view
}

/// From the eye to what pixel `i` of `view` drew, in metres; `None` for the sky.
fn seen_at(view: &View, frame: &Frame, i: usize) -> Option<[f64; 3]> {
    let depth = frame.depth[i];
    if depth <= 0.0 {
        return None;
    }
    let (x, y) = (i as u32 % view.width, i as u32 / view.width);
    let inv = view.view_proj(view.position).inverse().expect("invertible");
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let h = inv.mul_vec4(Vec4::new(ndc_x, ndc_y, depth, 1.0));
    Some([h.x / h.w, h.y / h.w, h.z / h.w].map(f64::from))
}

/// Unit direction through the centre of pixel `i`.
fn pixel_dir(view: &View, i: usize) -> Vec3 {
    let (x, y) = (i as u32 % view.width, i as u32 / view.width);
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    view.rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
        .normalize_or_zero()
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn centre(view: &View) -> usize {
    ((view.height / 2) * view.width + view.width / 2) as usize
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = values.fold((0.0f64, 0u32), |(s, n), v| (s + f64::from(v), n + 1));
    assert!(n > 0, "nothing to average");
    (sum / f64::from(n)) as f32
}

// ----- the water -----

/// A sea fully developed by `speed_mps` of wind toward `(0.8, 0.6)`.
fn wind_sea(level_m: f64, speed_mps: f32) -> OceanSettings {
    OceanSettings::wind_sea(
        level_m,
        5,
        OceanWind {
            direction: Vec2::new(0.8, 0.6),
            speed_mps,
        },
    )
}

fn water(settings: OceanSettings) -> WaterWorld {
    let mut world = WaterWorld::new(60).unwrap();
    world.set_ocean(settings, 0, 0).unwrap();
    world
        .insert(WaterBodyId(1), WaterBody::new(WaterShape::Ocean))
        .unwrap();
    world
}

fn surface(settings: OceanSettings, tick: u64) -> OceanSurface {
    water(settings).ocean_surface(tick, 0.0).unwrap()
}

/// Flat water at `level_m`.
fn calm(level_m: f64) -> Option<OceanSurface> {
    Some(surface(OceanSettings::calm(level_m), 0))
}

const TICK: u64 = 4_321;

/// How far the drawn heights are from `world`'s, ascending, over the pixels within 60 m.
fn height_errors(view: &View, frame: &Frame, world: &WaterWorld) -> Vec<f64> {
    let eye = view.position.0;
    let mut errors: Vec<f64> = (0..frame.depth.len())
        .filter_map(|i| seen_at(view, frame, i))
        .filter(|p| length(*p) <= 60.0)
        .map(|p| {
            let place = at(eye.x + p[0], eye.y + p[1], eye.z + p[2]);
            let want = world.sample(place, TICK).unwrap().surface_height_m;
            (place.0.y - want).abs()
        })
        .collect();
    errors.sort_by(f64::total_cmp);
    errors
}

#[test]
fn the_drawn_sea_is_the_queried_sea() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let world = water(wind_sea(2.0, 10.0));
    rig.env.set_ocean(world.ocean_surface(TICK, 0.0));
    let eye = at(31.7, 22.0, -12.2);
    for (name, target) in [
        ("ahead and down", at(61.7, 2.0, -42.2)),
        ("level", at(31.7, 20.0, 30.0)),
        ("straight down", at(31.8, 0.0, -12.2)),
    ] {
        let view = camera(eye, target);
        let errors = height_errors(&view, &rig.settle(&view), &world);
        let (p99, max) = (errors[errors.len() * 99 / 100], errors[errors.len() - 1]);
        println!(
            "{name}: {} pixels, height off by p50 {:.4}, p99 {p99:.4}, at most {max:.4} m",
            errors.len(),
            errors[errors.len() / 2]
        );
        assert!(errors.len() > 1_000, "{name}: {}", errors.len());
        assert!(p99 <= 0.15 && max <= 0.25, "{name}: p99 {p99}, max {max}");
    }
}

#[test]
fn the_sea_at_90_km_is_the_sea_at_the_origin() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(-0.3, -0.6, 0.7).normalize_or_zero(), 80_000.0),
    );
    rig.even_sky([3_000.0, 4_000.0, 6_000.0]);
    let near = surface(wind_sea(2.0, 10.0), TICK);
    let offset = [90_000.0, -64_000.0];
    // The same water there: each phase less what the way out adds.
    let mut far = near.clone();
    for wave in &mut far.now.waves {
        let along =
            f64::from(wave.direction.x) * offset[0] + f64::from(wave.direction.y) * offset[1];
        let turns = along / f64::from(wave.wavelength_m);
        let phase = f64::from(wave.phase_rad) - turns.fract() * std::f64::consts::TAU;
        wave.phase_rad = phase as f32;
    }
    let (eye, target) = ([3.25, 22.0, -7.5], [30.0, 4.0, -40.0]);
    let mut shot = |sea: &OceanSurface, offset: [f64; 2]| {
        let place = |p: [f64; 3]| at(p[0] + offset[0], p[1], p[2] + offset[1]);
        rig.env.set_ocean(Some(sea.clone()));
        let view = camera(place(eye), place(target));
        let frame = rig.settle(&view);
        (view, frame)
    };
    let (view, here) = shot(&near, [0.0; 2]);
    let (far_view, there) = shot(&far, offset);
    let result = flip(
        &tonemap(&view, &here.hdr, 0.18 / 3_000.0),
        &tonemap(&far_view, &there.hdr, 0.18 / 3_000.0),
        DEFAULT_PPD,
        &[],
    )
    .expect("flip");
    let mut worst = 0.0f64;
    let mut checked = 0;
    for i in 0..here.depth.len() {
        let (Some(a), Some(b)) = (seen_at(&view, &here, i), seen_at(&far_view, &there, i)) else {
            assert_eq!(here.depth[i] > 0.0, there.depth[i] > 0.0);
            continue;
        };
        if length(a) <= 60.0 {
            worst = worst.max((a[1] - b[1]).abs());
            checked += 1;
        }
    }
    println!(
        "90 km out: FLIP mean {}, heights within {worst:.2e} m over {checked} pixels",
        result.mean
    );
    assert!(checked > 1_000);
    assert!(result.mean <= 0.01, "{}", result.mean);
    assert!(worst <= 1e-3, "{worst}");
}

#[test]
fn no_ocean_draws_the_same_bits() {
    let scene = |touch: &dyn Fn(&mut Rig)| {
        let mut rig = Rig::new()?;
        rig.even_sky([2_000.0, 3_000.0, 5_000.0]);
        rig.lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(-0.3, -0.6, 0.7).normalize_or_zero(), 80_000.0),
        );
        let grey = rig.material(MaterialParams::default());
        rig.add_box(at(0.0, -3.0, -10.0), Vec3::new(30.0, 1.0, 30.0), grey);
        rig.add_box(at(1.0, 0.0, -8.0), Vec3::new(2.0, 6.0, 2.0), grey);
        let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, -8.0));
        touch(&mut rig);
        // One frame each, so every case is read at the same frame's noise.
        let report = rig.frame(std::slice::from_ref(&view));
        let drawn = ocean_passes(&report, view.id);
        if drawn > 0 {
            assert_eq!(drawn, 2);
            rig.env.set_ocean(None);
        }
        // Histories forget what was drawn before.
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(&[]);
        }
        let frame = rig.settle(&view);
        let report = rig.frame(std::slice::from_ref(&view));
        assert!(!report.passes.iter().any(|p| p.contains("env.ocean")));
        Some((drawn, frame.bytes))
    };
    let Some(never) = scene(&|_| {}) else {
        return;
    };
    assert_eq!(never.0, 0);
    let set_to_none = scene(&|rig| {
        rig.env.set_ocean_look(OceanLook {
            roughness: 0.5,
            ..OceanLook::default()
        });
        rig.env.set_ocean(None);
    });
    assert!(set_to_none == Some(never.clone()), "set to none");
    // One that cannot be drawn is no sea.
    let broken = scene(&|rig| {
        let mut sea = surface(wind_sea(0.0, 10.0), 0);
        sea.now.waves[2].amplitude_m = f32::NAN;
        rig.env.set_ocean(Some(sea));
    });
    assert!(broken == Some(never.clone()), "not finite");
    let (drawn, after) = scene(&|rig| rig.env.set_ocean(calm(0.0))).expect("a device");
    assert_eq!(drawn, 2);
    assert!(after == never.1, "taken away");
}

#[test]
fn flat_water_follows_beer_lambert() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let look = OceanLook::default();
    let bed = rig.glowing([900.0, 1_000.0, 1_100.0]);
    rig.add_box(at(0.0, -1.0, 0.0), Vec3::new(60.0, 2.0, 60.0), bed);
    let view = down_from(0.0, 30.0, 0.0);
    let i = centre(&view);
    let dry = rig.settle(&view).hdr[i];
    let fresnel = env_brdf([WATER_F0; 3], look.roughness, 1.0)[0];
    for depth_m in [1.0f32, 5.0, 20.0] {
        rig.env.set_ocean(calm(f64::from(depth_m)));
        let frame = rig.settle(&view);
        let eye_to = seen_at(&view, &frame, i).expect("the sea");
        assert!((eye_to[1] + 30.0 - f64::from(depth_m)).abs() < 1e-3);
        let through = [0, 1, 2].map(|c| {
            let sigma = look.absorption_per_m[c] + look.scattering_per_m[c];
            let want = (1.0 - fresnel) * (-sigma * depth_m).exp();
            let got = frame.hdr[i][c] / dry[c];
            let off = got / want - 1.0;
            assert!(off.abs() <= 0.02, "{depth_m} m, channel {c}: {got}, {want}");
            off
        });
        println!("{depth_m} m of water: transmitted light off by {through:?}");
    }
}

/// The exact reflectance of a dielectric of index `n` at the cosine `c`, unpolarised.
fn dielectric(n: f32, c: f32) -> f32 {
    let t = (1.0 - (1.0 - c * c) / (n * n)).sqrt();
    let (s, p) = ((c - n * t) / (c + n * t), (n * c - t) / (n * c + t));
    0.5 * (s * s + p * p)
}

#[test]
fn grazing_water_reflects_and_steep_water_does_not() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([1_000.0; 3]);
    let up = camera(at(0.0, 10.0, 0.0), at(0.0, 20.0, -5.0));
    let sky = rig.settle(&up).hdr[centre(&up)][1];
    // Nothing comes back out of this water, so what is seen is reflected.
    let look = OceanLook {
        absorption_per_m: [1e4; 3],
        scattering_per_m: [0.0; 3],
        ..OceanLook::default()
    };
    rig.env.set_ocean_look(look);
    rig.env.set_ocean(calm(0.0));
    let grazing = camera(
        at(0.0, 10.0, 0.0),
        at(0.0, 0.0, -10.0 * f64::from(85.0f32.to_radians().tan())),
    );
    for (angle, view) in [(0.0f32, down_from(0.0, 10.0, 0.0)), (85.0, grazing)] {
        let i = centre(&view);
        let cos = -pixel_dir(&view, i).y;
        assert!((cos.acos().to_degrees() - angle).abs() < 0.5);
        let got = rig.settle(&view).hdr[i][1] / sky;
        let twin = env_brdf([WATER_F0; 3], look.roughness, cos)[1];
        let exact = dielectric(1.333, cos);
        println!("{angle} degrees: reflects {got:.4}, the fit {twin:.4}, exactly {exact:.4}");
        assert!((got - twin).abs() <= 0.002, "{got} against {twin}");
        assert!((got - exact).abs() <= 0.02, "{got} against {exact}");
    }
}

#[test]
fn the_sea_hides_and_is_hidden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let red = rig.glowing([5_000.0, 0.0, 0.0]);
    let green = rig.glowing([0.0, 5_000.0, 0.0]);
    let view = camera(at(0.0, 6.0, 10.0), at(0.0, 0.0, 0.0));
    let pixel_of = |p: Vec3| {
        let m = view.view_proj(view.position);
        let q = p - Vec3::new(0.0, 6.0, 10.0);
        let h = m.mul_vec4(Vec4::new(q.x, q.y, q.z, 1.0));
        let x = ((h.x / h.w * 0.5 + 0.5) * SIZE as f32) as u32;
        let y = ((0.5 - h.y / h.w * 0.5) * SIZE as f32) as u32;
        (y * SIZE + x) as usize
    };
    rig.add_box(at(-2.0, 1.5, 0.0), Vec3::new(1.0, 1.0, 1.0), red);
    rig.add_box(at(2.0, -1.5, 0.0), Vec3::new(1.5, 1.0, 1.5), green);
    let dry = rig.settle(&view);
    rig.env.set_ocean(calm(0.0));
    let wet = rig.settle(&view);
    // Above the surface: untouched.
    let above = pixel_of(Vec3::new(-2.0, 1.5, 0.5));
    assert_eq!(wet.hdr[above], dry.hdr[above]);
    assert_eq!(wet.depth[above], dry.depth[above]);
    // Below it: nearer the eye than it was, and dimmed by what is in between. It is seen where
    // the water bends it to, so look for it around.
    let below = pixel_of(Vec3::new(2.0, -1.0, 0.0));
    let brightest = |f: &Frame| (0..f.hdr.len()).map(|i| f.hdr[i][1]).fold(0.0f32, f32::max);
    let (was, is) = (brightest(&dry), brightest(&wet));
    assert!(is > 0.7 * was && is < 0.99 * was, "{was} then {is}");
    assert!(wet.depth[below] > dry.depth[below]);
    let p = seen_at(&view, &wet, below).expect("the sea");
    assert!((p[1] + 6.0).abs() < 1e-3, "the depth is the sea's: {p:?}");

    // The motion is the surface's, not the bed's: the eye steps aside between two frames.
    let mut stepped = view.clone();
    stepped.position = at(0.25, 6.0, 10.0);
    rig.frame(std::slice::from_ref(&stepped));
    let moved = rig.read(stepped.id);
    for i in [below, centre(&view), pixel_of(Vec3::new(0.0, 0.0, 5.0))] {
        let p = seen_at(&stepped, &moved, i).expect("the sea");
        let project = |v: &View, eye_x: f64| {
            let m = v.view_proj(v.position);
            let q = [p[0] + 0.25 - eye_x, p[1], p[2]].map(|c| c as f32);
            let h = m.mul_vec4(Vec4::new(q[0], q[1], q[2], 1.0));
            [0.5 + 0.5 * h.x / h.w, 0.5 - 0.5 * h.y / h.w]
        };
        let (now, then) = (project(&stepped, 0.25), project(&view, 0.0));
        let got = moved.motion[i];
        for c in 0..2 {
            let want = now[c] - then[c];
            assert!((got[c] - want).abs() < 2e-4, "{i}: {got:?}, {want}");
        }
        assert!(got[0].abs() > 1e-3);
    }

    // A crest hides the trough behind it: every ray stops at the first water it meets.
    let swell = water(OceanSettings {
        waves: OceanWaves::Waves(vec![GerstnerWave {
            direction: Vec2::new(0.0, 1.0),
            wavelength_m: 24.0,
            amplitude_m: 1.5,
            chop_m: 0.6,
            phase_rad: 0.3,
        }]),
        ..OceanSettings::calm(0.0)
    });
    rig.env.set_ocean(swell.ocean_surface(0, 0.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 1.0, -30.0));
    let frame = rig.settle(&view);
    let (mut checked, mut hidden) = (0, 0);
    for y in 0..SIZE {
        let i = (y * SIZE + SIZE / 2) as usize;
        let d = pixel_dir(&view, i);
        let over = |t: f64| {
            let p = view.position.offset(d * t as f32);
            p.0.y - swell.sample(p, 0).unwrap().surface_height_m
        };
        // Where the ray goes under, and whether it would come out again behind.
        let mut crossings = Vec::new();
        for step in 0..3_000 {
            let t = 0.02 * f64::from(step);
            if (over(t) > 0.0) != (over(t + 0.02) > 0.0) {
                crossings.push(t + 0.01);
            }
        }
        let Some(first) = crossings.first() else {
            continue;
        };
        let drawn = length(seen_at(&view, &frame, i).expect("water"));
        checked += 1;
        // The ray clears a crest or not by less than a cell's height: skip those.
        let near_miss = (1..(first * 50.0) as u32).any(|s| {
            let t = 0.02 * f64::from(s);
            t < first - 1.0 && over(t) < 0.1
        });
        if near_miss {
            continue;
        }
        hidden += u32::from(crossings.len() > 1);
        assert!(
            (drawn - first).abs() < 0.05 * first + 0.3,
            "row {y}: drawn at {drawn} m, first water at {first} m"
        );
    }
    println!("{checked} rays, {hidden} of them with water behind the first");
    assert!(checked > 30 && hidden >= 3, "{checked}, {hidden}");
}

#[test]
fn fog_covers_the_sea() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let sun = Sun {
        to_sun: Vec3::new(0.4, 0.6, 0.3).normalize_or_zero(),
        illuminance_lux: 80_000.0,
        ..Sun::default()
    };
    rig.lighting
        .set_light(1, LightDesc::directional(sun.to_sun * -1.0, 80_000.0));
    let sky = AnalyticSky {
        brightness: SkyBrightness::Hemispheres {
            upper: [3_000.0, 4_000.0, 6_000.0],
            lower: [1_000.0; 3],
        },
        sun_disc: false,
        ..AnalyticSky::default()
    };
    rig.env.set_sky(sky);
    rig.env.set_ocean(calm(0.0));
    let eye_y = 40.0f32;
    // A narrow view, so its middle pixels are all about 2 km out.
    let eye = at(0.0, f64::from(eye_y), 0.0);
    let view =
        View::perspective(ViewId(0), eye, 0.02, SIZE, SIZE).looking_at(at(0.0, 0.0, -2_000.0));
    let i = centre(&view);
    let clear = rig.settle(&view);
    let lit_sun = rig.lighting.sun().expect("lighting publishes the sun");
    let sun = Sun {
        color: lit_sun.color,
        ..sun
    };
    let distance = length(seen_at(&view, &clear, i).expect("the sea")) as f32;
    assert!((distance - 2_000.0).abs() < 20.0, "{distance}");
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.02,
            height: 0.0,
        },
        ..FogSettings::default()
    };
    rig.env.set_fog(fog);
    let foggy = rig.settle(&view);
    assert_eq!(clear.depth, foggy.depth);
    let lit = [0, 1, 2].map(|c| clear.hdr[i][c]);
    let dir = pixel_dir(&view, i);
    let want = composite(&sky, &sun, &fog, eye_y, dir, Some((lit, distance)));
    println!(
        "at {distance} m: {lit:?} clear, {:?} in fog, {want:?} by the CPU",
        foggy.hdr[i]
    );
    for c in 0..3 {
        let (got, want) = (foggy.hdr[i][c] - lit[c], want[c] - lit[c]);
        assert!(want.abs() > 0.05 * lit[c], "the fog shows");
        assert!((got / want - 1.0).abs() <= 0.02, "{c}: {got} for {want}");
    }
}

#[test]
fn an_eye_under_water_draws_without_a_hole_or_a_nan() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.even_sky([3_000.0, 4_000.0, 6_000.0]);
    rig.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(-0.3, -0.8, 0.5).normalize_or_zero(), 80_000.0),
    );
    let world = water(wind_sea(0.0, 10.0));
    rig.env.set_ocean(world.ocean_surface(TICK, 0.0));
    let surface = world
        .sample(at(5.0, 0.0, 5.0), TICK)
        .unwrap()
        .surface_height_m;
    // Deep, a hand under, in the surface and a hand over it.
    for under in [20.0, 3.0, 0.1, 0.0, -0.1] {
        let eye = at(5.0, surface - under, 5.0);
        for rise in [1.0, 0.3, 0.0, -0.5] {
            let view = camera(eye, at(5.0, eye.0.y + rise, 4.0));
            let frame = rig.settle(&view);
            for (i, p) in frame.hdr.iter().enumerate() {
                assert!(
                    p[..3].iter().all(|c| c.is_finite() && *c >= 0.0),
                    "{under} m under, pixel {i}: {p:?}"
                );
            }
            if under < 3.0 {
                continue;
            }
            // From well under every trough, each ray upward meets the surface.
            let mut seen = 0;
            for i in 0..frame.depth.len() {
                if pixel_dir(&view, i).y > 0.02 {
                    seen += 1;
                    assert!(frame.depth[i] > 0.0, "{under} m under: a hole at {i}");
                    assert!(luma(frame.hdr[i]) > 0.0, "{under} m under: black at {i}");
                }
            }
            assert!(seen > 0 || rise < 0.0);
        }
    }
}

#[test]
fn an_orthographic_view_draws_no_sea() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let grey = rig.glowing([500.0; 3]);
    rig.add_box(at(0.0, -2.0, 0.0), Vec3::new(8.0, 1.0, 8.0), grey);
    let mut view = down_from(0.0, 50.0, 0.0);
    view.projection = Projection::Orthographic {
        height: 20.0,
        near: 0.1,
        far: 200.0,
    };
    let dry = rig.settle(&view);
    rig.env.set_ocean(calm(0.0));
    let report = rig.frame(std::slice::from_ref(&view));
    assert_eq!(ocean_passes(&report, view.id), 0);
    assert!(rig.settle(&view).bytes == dry.bytes);
}

#[test]
fn forgotten_views_free_the_sea() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let view = camera(at(0.0, 5.0, 4.0), at(0.0, 0.0, 0.0));
    let mut second = view.clone();
    second.id = ViewId(7);
    let both = [view.clone(), second];
    let one = std::slice::from_ref(&view);
    let settle = |rig: &mut Rig| {
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(one);
        }
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    // The first frames make the captures' textures and what every view's sea shares, which stay.
    rig.env.set_ocean(calm(0.0));
    rig.frame(&both);
    let alone = settle(&mut rig);
    for _ in 0..2 {
        rig.frame(&both);
        assert!(rig.r.device().labelled_bytes("env.ocean_view7") > 0);
        assert_eq!(settle(&mut rig), alone, "back to the one view's counts");
        assert_eq!(rig.r.device().labelled_bytes("env.ocean_view7"), 0);
    }
    assert!(rig.r.device().labelled_bytes("env.ocean_view0") > 0);
    // Without a sea no view keeps its part.
    rig.env.set_ocean(None);
    let off = settle(&mut rig);
    assert_eq!(rig.r.device().labelled_bytes("env.ocean_view0"), 0);
    assert_eq!(off.1, alone.1 - 1);
    rig.env.set_ocean(calm(0.0));
    assert_eq!(settle(&mut rig), alone);
    let device = rig.r.device().clone();
    rig.no_errors();
    drop(rig);
    assert_eq!(device.labelled_bytes("env.ocean"), 0);
}

/// The sea's depth is in the G-buffer that builds the next frame's occlusion pyramid, so what
/// lies under it is culled against the surface first; culling's second pass, on by default,
/// brings it back. (With `geo.two_pass_occlusion` off the bed stays culled.)
#[test]
fn the_bed_is_not_culled_by_the_sea_over_it() {
    let Some(mut rig) = Rig::with(vec![Box::new(CullingFeature::default())]) else {
        return;
    };
    let green = rig.glowing([0.0, 5_000.0, 0.0]);
    rig.add_box(at(0.0, -6.0, 0.0), Vec3::new(1.5, 1.0, 1.5), green);
    rig.env.set_ocean(calm(0.0));
    let view = down_from(0.0, 6.0, 0.0);
    for frame in 0..8 {
        rig.frame(std::slice::from_ref(&view));
        let drawn = rig.read(view.id);
        let bed = drawn.hdr.iter().filter(|p| p[1] > 1_000.0).count();
        assert!(bed > 100, "frame {frame}: {bed} pixels of the bed");
    }
    rig.no_errors();
}

// ----- how much water a pixel looks through (ENV-36) -----

/// A basin whose floor and sides all glow alike: each is a slab under the plane at
/// `level + along . (x, z)`, given as `(level, along)`, and the bed at a point is the highest.
struct Basin(Vec<(f64, [f64; 2])>);

impl Basin {
    /// A square pond `size_m` across, `depth_m` deep, with sides that fall one metre in `run`.
    /// The sides rise on past the shore, over the horizon.
    fn pond(size_m: f64, run: f64, depth_m: f64) -> Self {
        let side = |x: f64, z: f64| (-0.5 * size_m / run, [x / run, z / run]);
        let floor = (-depth_m, [0.0; 2]);
        let sides = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
        Self(
            std::iter::once(floor)
                .chain(sides.map(|(x, z)| side(x, z)))
                .collect(),
        )
    }

    fn build(&self, rig: &mut Rig, material: MaterialId) {
        const THICK: f64 = 20.0;
        const WIDE: f32 = 1_500.0;
        for &(level, [x, z]) in &self.0 {
            let up = Vec3::new(-x as f32, 1.0, -z as f32).normalize_or_zero();
            let axis = Vec3::Y.cross(up);
            let turn = Quat::from_axis_angle(
                if axis.length() > 0.0 {
                    axis.normalize_or_zero()
                } else {
                    Vec3::X
                },
                up.y.clamp(-1.0, 1.0).acos(),
            );
            let top = at(0.0, level, 0.0);
            let centre = top.offset(up * (-0.5 * THICK as f32));
            rig.add_turned_box(centre, Vec3::new(WIDE, THICK as f32, WIDE), turn, material);
        }
    }

    /// The bed's height.
    fn bed(&self, x: f64, z: f64) -> f64 {
        let over = self.0.iter().map(|(h, a)| h + a[0] * x + a[1] * z);
        over.fold(f64::NEG_INFINITY, f64::max)
    }

    /// Metres from the point `p` in the water along the unit direction `t` to the bed.
    fn reach(&self, p: [f64; 3], t: [f64; 3]) -> f64 {
        let to = self.0.iter().filter_map(|(h, a)| {
            let over = p[1] - (h + a[0] * p[0] + a[1] * p[2]);
            let closing = a[0] * t[0] + a[1] * t[2] - t[1];
            (closing > 0.0).then_some(over / closing)
        });
        to.fold(f64::INFINITY, f64::min)
    }
}

/// The unit direction of a look `d` bent into flat water.
fn bent_down(d: Vec3) -> [f64; 3] {
    let n = 1.333;
    let (x, z) = (f64::from(d.x) / n, f64::from(d.z) / n);
    [x, -(1.0 - x * x - z * z).sqrt(), z]
}

/// Water that only absorbs, each channel at its own rate, so a colour tells the way through it.
const RULER_PER_M: [f32; 3] = [0.0, 0.03, 0.5];

fn ruler() -> OceanLook {
    OceanLook {
        absorption_per_m: RULER_PER_M,
        scattering_per_m: [0.0; 3],
        ..OceanLook::default()
    }
}

/// The metres of water a white light was seen through by [`ruler`].
fn ruled(c: [f32; 4]) -> f64 {
    let by = |i: usize| -f64::from((c[i] / c[0]).ln()) / f64::from(RULER_PER_M[i]);
    if by(2) < 8.0 {
        by(2)
    } else {
        by(1)
    }
}

/// Holds the way through the water at every pixel of `view` within 10% of the exact one, over at
/// least 10 cm of water and `near_far` metres from the eye.
fn assert_paths(name: &str, basin: &Basin, view: &View, near_far: [f64; 2]) {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let glow = rig.glowing([1_000.0; 3]);
    basin.build(&mut rig, glow);
    rig.env.set_ocean_look(ruler());
    rig.env.set_ocean(calm(0.0));
    let frame = rig.settle(view);
    let eye = view.position.0;
    let (mut checked, mut wrong, mut worst) = (0, 0, (0.0f64, String::new()));
    for i in 0..frame.depth.len() {
        let Some(q) = seen_at(view, &frame, i) else {
            continue;
        };
        let d = pixel_dir(view, i);
        if d.y >= 0.0 || !(near_far[0]..=near_far[1]).contains(&length(q)) {
            continue;
        }
        let far = eye.y / f64::from(-d.y);
        let p = [
            eye.x + f64::from(d.x) * far,
            0.0,
            eye.z + f64::from(d.z) * far,
        ];
        // The water, not the bank before it.
        if basin.bed(p[0], p[2]) > -0.1 || (q[1] + eye.y).abs() > 0.02 {
            continue;
        }
        checked += 1;
        let want = basin.reach(p, bent_down(d));
        let got = ruled(frame.hdr[i]);
        let off = (got / want - 1.0).abs();
        wrong += u32::from(off.is_nan() || off > 0.1);
        if off.is_nan() || off > worst.0 {
            let (x, y) = (i as u32 % view.width, i as u32 / view.width);
            worst = (
                off,
                format!("at ({x}, {y}), {far:.1} m away: {got:.3} m for {want:.3} m"),
            );
        }
    }
    println!(
        "{name}: {checked} pixels, {wrong} over 10%, the worst {:.2}% {}",
        100.0 * worst.0,
        worst.1
    );
    assert!(checked > 10_000, "{name}: {checked} pixels of water");
    assert_eq!(wrong, 0, "{name}: {:.2}% {}", 100.0 * worst.0, worst.1);
}

/// `rows` high, from `eye` toward `target`.
fn wide(rows: u32, eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 0.9, rows * 16 / 9, rows).looking_at(target)
}

#[test]
fn a_shelving_sea_bed_is_as_far_as_it_is() {
    // The golden's shore: through height 0 at z 0, down 1 in 8 toward -z, level at 14 m.
    let shore = Basin(vec![(0.0, [0.0, 0.125]), (-14.0, [0.0; 2])]);
    for rows in [160, 720] {
        let view = wide(rows, at(0.0, 9.0, 11.0), at(0.0, 0.0, -30.0));
        assert_paths(&format!("shore, {rows} rows"), &shore, &view, [20.0, 150.0]);
    }
}

#[test]
fn a_60_m_pond_is_as_deep_as_it_is() {
    let view = wide(720, at(0.0, 1.7, 30.0), at(0.0, 0.0, 0.0));
    assert_paths("60 m pond", &Basin::pond(60.0, 4.0, 3.0), &view, [0.0, 1e3]);
}

#[test]
fn a_200_m_pond_is_as_deep_as_it_is() {
    let view = wide(720, at(0.0, 1.7, 100.0), at(0.0, 0.0, 0.0));
    let pond = Basin::pond(200.0, 3.0, 6.0);
    assert_paths("200 m pond", &pond, &view, [0.0, 1e3]);
}

#[test]
fn water_with_no_bed_to_find_is_no_longer_than_the_straight_way() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // A post in water with no bottom, whose face is seen bent. A look bent under its foot meets
    // nothing, so no try lands, while the plane of its face goes on down, further along the look
    // than the face behind.
    let glow = rig.glowing([1_000.0; 3]);
    rig.add_box(at(0.0, -0.5, -11.0), Vec3::new(8.0, 3.0, 2.0), glow);
    rig.env.set_ocean_look(ruler());
    rig.env.set_ocean(calm(0.0));
    let view = View::perspective(ViewId(0), at(0.0, 9.0, 0.0), 0.4, SIZE, SIZE)
        .looking_at(at(0.0, -1.0, -10.0));
    let frame = rig.settle(&view);
    let mut checked = [0; 2];
    for y in 0..SIZE {
        let i = (y * SIZE + SIZE / 2) as usize;
        let d = pixel_dir(&view, i);
        // Where the look meets the water, and the face straight on from there and bent.
        let (dx, dy, dz) = (f64::from(d.x), f64::from(d.y), f64::from(d.z));
        let far = 9.0 / -dy;
        let left = 10.0 + dz * far;
        let straight = left / -dz;
        let t = bent_down(d);
        let bent = left / -t[2];
        // Clear of the foot, at 2 m, by a quarter of a metre: the bent look meets the face, or it
        // passes under the foot while the straight one meets the face.
        let foot = bent * -t[1];
        let (case, want) = if left > 0.05 && foot < 1.75 {
            (0, bent)
        } else if left > 0.05 && foot > 2.25 && straight * -dy < 1.75 {
            (1, straight)
        } else {
            continue;
        };
        assert!((dx * far).abs() < 1.0);
        checked[case] += 1;
        let got = ruled(frame.hdr[i]);
        println!("row {y}: {got:.3} m, straight {straight:.3} m, bent {bent:.3} m");
        assert!((got / want - 1.0).abs() < 0.02, "{got} for {want}");
    }
    assert!(checked.iter().all(|c| *c >= 3), "{checked:?} rows");
}

#[test]
fn particles_rest_on_the_sea_whichever_feature_is_added_first() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let system = VfxSystem::from_ron(
        "(version: 1, name: \"fall\", category: Weather, bounds_m: 20.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: 50), \
         Lifetime(min_s: 30.0, max_s: 30.0), ShapeBox(half_extents_m: (1.5, 0.5, 1.5)), \
         VelocityCone(direction: (0.0, -1.0, 0.0), angle_deg: 0.0, min_mps: 2.0, max_mps: 2.0), \
         Gravity(acceleration: (0.0, -9.81, 0.0)), CollideDepth(bounce: 0.0, friction: 1.0), \
         Sprite(blend: Alpha, soft_m: 0.0)])])",
    )
    .expect("effect");
    for vfx_first in [false, true] {
        // The bed is 5 m under the sea; without one the particles fall to it.
        for (sea, rest) in [(calm(0.0), 0.0), (None, -5.0)] {
            let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
                .expect("materials")
                .shared();
            let feature = VfxFeature::new(runtime.clone());
            let vfx = feature.vfx();
            let features: Vec<Box<dyn RenderFeature>> = vec![
                Box::new(MaterialFeature::new(runtime.clone())),
                Box::new(feature),
            ];
            let mut rig = if vfx_first {
                Rig::around(&device, features, Vec::new())
            } else {
                Rig::around(&device, Vec::new(), features)
            };
            let bed = rig.glowing([1_000.0; 3]);
            rig.add_box(at(0.0, -6.0, 0.0), Vec3::new(60.0, 2.0, 60.0), bed);
            rig.env.set_ocean(sea);
            let system = vfx.load(&system).expect("load");
            let id = vfx
                .spawn(SpawnVfx::new(system, at(0.0, 2.0, 0.0), VfxSeed(5)))
                .expect("spawn");
            let view = camera(at(0.0, 9.0, 9.0), at(0.0, -1.0, 0.0));
            for k in 0..=45u32 {
                let input = FrameInput {
                    views: std::slice::from_ref(&view),
                    time: f64::from(k * 4) as f32 / 60.0,
                };
                rig.r.render(&input).expect("frame");
            }
            rig.no_errors();
            let origin = rig.r.scene().origin();
            let heights: Vec<f64> = vfx
                .read_particles(&device, id)
                .expect("particles")
                .into_iter()
                .filter(|p| p.age < p.lifetime)
                .map(|p| origin.0.y + f64::from(p.position.y))
                .collect();
            assert_eq!(heights.len(), 50);
            let off = heights.iter().map(|y| (y - rest).abs()).fold(0.0, f64::max);
            println!("vfx first {vfx_first}: all within {off:.4} m of {rest} m");
            assert!(off < 0.1, "vfx first {vfx_first}, {rest} m: {heights:?}");
        }
    }
}

// ----- goldens -----

const SHOT: [u32; 2] = [256, 160];

/// Nits to display at `exposure`: a soft shoulder, then the sRGB curve.
fn tonemap(view: &View, radiance: &[[f32; 4]], exposure: f32) -> Image {
    let shown = |c: f32| {
        let v = 1.0 - (-c.max(0.0) * exposure * 1.5).exp();
        let srgb = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    let rgba = radiance
        .iter()
        .flat_map(|px| [shown(px[0]), shown(px[1]), shown(px[2]), 255])
        .collect();
    Image::new(view.width, view.height, rgba).expect("image")
}

/// On a software driver, compares `image` with golden `name`, or writes it when blessing.
fn against_golden(device: &Device, name: &str, image: &Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"));
    if std::env::var_os(BLESS_ENV).is_some() {
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    let result = flip(&golden, image, DEFAULT_PPD, &[]).expect("flip");
    println!("{name}: FLIP mean {}", result.mean);
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// [`wind_sea`] drawn from as many waves as a sea can have.
fn choppy_sea(speed_mps: f32) -> OceanSurface {
    let mut sea = wind_sea(0.0, speed_mps);
    if let OceanWaves::Spectrum { count, .. } = &mut sea.waves {
        *count = MAX_WAVES as _;
    }
    surface(sea, TICK)
}

/// A day at sea: the physical sky with its cubemap captured, the sun `elevation_deg` up toward
/// `-z`, turned by `azimuth_deg`, and the light it gives at the ground.
fn under_the_sky(rig: &mut Rig, elevation_deg: f32, azimuth_deg: f32) -> Vec3 {
    let (e, a) = (elevation_deg.to_radians(), azimuth_deg.to_radians());
    let to_sun = Vec3::new(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos());
    let sky = AtmosphereSky {
        star_brightness: 0.0,
        ..AtmosphereSky::default()
    };
    rig.env.set_atmosphere(Some(sky));
    rig.env.set_sky_inputs(SkyInputs {
        to_sun,
        to_moon: Vec3::new(0.3, -0.8, 0.5).normalize_or_zero(),
        ..SkyInputs::default()
    });
    rig.env.set_sky_capture(true);
    let through =
        AtmosphereLuts::build(&sky.params).transmittance(sky.params.planet_radius_km, e.sin());
    let light = [0, 1, 2].map(|c| sky.sun_illuminance_lux * sky.sun_color[c] * through[c]);
    let lux = 0.2126 * light[0] + 0.7152 * light[1] + 0.0722 * light[2];
    let mut sun = LightDesc::directional(to_sun * -1.0, lux);
    sun.color = light.map(|c| c / lux);
    rig.lighting.set_light(1, sun);
    to_sun
}

/// Renders until the sky's cubemap is whole, then reads the frame.
fn shoot(rig: &mut Rig, view: &View) -> Frame {
    for _ in 0..12 {
        rig.frame(std::slice::from_ref(view));
    }
    assert!(rig.env.sky_cubemap().is_some(), "the sky is captured");
    rig.settle(view)
}

fn shot_from(eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 0.9, SHOT[0], SHOT[1]).looking_at(target)
}

/// The mean over `pixels` of `value`.
fn mean_of(frame: &Frame, pixels: &[usize], value: impl Fn([f32; 4]) -> f32) -> f32 {
    mean(pixels.iter().map(|i| value(frame.hdr[*i])))
}

#[test]
fn a_sea_does_not_reflect_the_sky_captured_before_capture_went_off() {
    // Nothing comes back out of this water, so what is seen is reflected.
    let mirror = OceanLook {
        absorption_per_m: [1e4; 3],
        scattering_per_m: [0.0; 3],
        ..OceanLook::default()
    };
    let view = shot_from(at(0.0, 25.0, 0.0), at(0.0, 0.0, -69.0));
    let sea_luma = |rig: &mut Rig, captured_noon: bool| {
        rig.env.set_ocean_look(mirror);
        rig.env.set_ocean(calm(0.0));
        let mut noon = 0.0;
        if captured_noon {
            under_the_sky(rig, 40.0, 12.0);
            let frame = shoot(rig, &view);
            noon = luma(frame.hdr[centre_of_shot()]);
        }
        under_the_sky(rig, -20.0, 12.0);
        rig.env.set_sky_capture(false);
        let frame = rig.settle(&view);
        assert!(frame.depth[centre_of_shot()] > 0.0, "the sea");
        (noon, luma(frame.hdr[centre_of_shot()]))
    };
    let Some(mut fresh) = Rig::new() else {
        return;
    };
    let (_, never_captured) = sea_luma(&mut fresh, false);
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let (noon, night) = sea_luma(&mut rig, true);
    println!("noon {noon}, night {night}, night without a capture {never_captured} nits");
    assert!(
        night < 0.1 * noon,
        "{night} at night against {noon} at noon"
    );
    assert!((night - never_captured).abs() <= 0.02 * never_captured.max(1e-3));
}

/// The pixel in the middle of a [`shot_from`] frame.
fn centre_of_shot() -> usize {
    (SHOT[1] / 2 * SHOT[0] + SHOT[0] / 2) as usize
}

#[test]
fn ocean_noon_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let to_sun = under_the_sky(&mut rig, 40.0, 12.0);
    rig.env.set_ocean(Some(choppy_sea(6.0)));
    let view = shot_from(at(0.0, 25.0, 0.0), at(0.0, 0.0, -69.0));
    let frame = shoot(&mut rig, &view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 4_000.0);
    // The brightest hundredth of the sea is the sun's glitter: it lies under the sun.
    let mut sea: Vec<usize> = (0..frame.depth.len())
        .filter(|i| frame.depth[*i] > 0.0)
        .collect();
    sea.sort_by(|a, b| luma(frame.hdr[*b]).total_cmp(&luma(frame.hdr[*a])));
    let bright = &sea[..sea.len() / 100];
    let aside = |i: usize| {
        let d = pixel_dir(&view, i);
        let across = d.x * to_sun.z - d.z * to_sun.x;
        across
            .atan2(d.x * to_sun.x + d.z * to_sun.z)
            .to_degrees()
            .abs()
    };
    let widest = bright.iter().map(|i| aside(*i)).fold(0.0, f32::max);
    let lumas = [mean_of(&frame, bright, luma), mean_of(&frame, &sea, luma)];
    println!("noon: the brightest hundredth within {widest} degrees of the sun; {lumas:?} nits");
    assert!(widest < 20.0 && lumas[0] > 3.0 * lumas[1]);
    against_golden(rig.r.device(), "ocean_noon", &image);
}

#[test]
fn ocean_sunset_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let to_sun = under_the_sky(&mut rig, 4.0, 0.0);
    rig.env.set_ocean(Some(choppy_sea(5.0)));
    let view = shot_from(at(0.0, 6.0, 0.0), at(0.0, 4.5, -10.0));
    let frame = shoot(&mut rig, &view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 900.0);
    // Under the sun, and well to its side.
    let columns = |want: &dyn Fn(f32) -> bool| -> Vec<usize> {
        (0..frame.depth.len())
            .filter(|i| {
                frame.depth[*i] > 0.0 && want((i % SHOT[0] as usize) as f32 / SHOT[0] as f32)
            })
            .collect()
    };
    let (under, away) = (
        columns(&|x| (x - 0.5).abs() < 0.08),
        columns(&|x| (x - 0.5).abs() > 0.38),
    );
    let red = |c: [f32; 4]| c[0] / luma(c).max(1e-3);
    let reds = [mean_of(&frame, &under, red), mean_of(&frame, &away, red)];
    println!("sunset ({to_sun:?}): red share {reds:?} under the sun and away from it");
    assert!(reds[0] > 1.1 * reds[1], "{reds:?}");
    against_golden(rig.r.device(), "ocean_sunset", &image);
}

/// The shore's bed falls one metre in this many.
const SHORE_SLOPE: f32 = 8.0;

#[test]
fn ocean_shore_golden() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    under_the_sky(&mut rig, 50.0, 150.0);
    let sand = rig.material(MaterialParams {
        base_color: [0.55, 0.45, 0.3, 1.0],
        roughness: 0.95,
        ..MaterialParams::default()
    });
    let rock = rig.material(MaterialParams {
        base_color: [0.16, 0.15, 0.14, 1.0],
        roughness: 0.9,
        ..MaterialParams::default()
    });
    // A bed through height 0 at z 0, falling away toward -z.
    let tilt = -(1.0 / SHORE_SLOPE).atan();
    let turned = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), tilt);
    let down = turned.rotate(Vec3::new(0.0, -10.0, 0.0));
    let centre = at(0.0, f64::from(down.y), f64::from(down.z));
    rig.add_turned_box(centre, Vec3::new(600.0, 20.0, 600.0), turned, sand);
    // It levels out at 14 m.
    rig.add_box(
        at(0.0, -24.0, -5_000.0),
        Vec3::new(20_000.0, 20.0, 9_900.0),
        sand,
    );
    for (x, z, size) in [(-6.0, -7.0, 2.2f32), (-3.6, -9.5, 1.5), (7.5, -14.0, 3.4)] {
        let bed = z / f64::from(SHORE_SLOPE);
        let turn = Quat::from_axis_angle(Vec3::Y, size);
        rig.add_turned_box(at(x, bed + 0.3, z), Vec3::ONE * size, turn, rock);
    }
    rig.env.set_ocean(Some(choppy_sea(2.5)));
    let view = shot_from(at(0.0, 9.0, 11.0), at(0.0, 0.0, -9.0));
    let frame = shoot(&mut rig, &view);
    let image = tonemap(&view, &frame.hdr, 0.18 / 5_000.0);
    // Bluer against red with every metre of water under it.
    let eye = view.position.0;
    let mut bands = [const { Vec::new() }; 4];
    for i in 0..frame.depth.len() {
        let Some(p) = seen_at(&view, &frame, i) else {
            continue;
        };
        let (x, y, z) = (eye.x + p[0], eye.y + p[1], eye.z + p[2]);
        let deep = -z / f64::from(SHORE_SLOPE);
        // The water, clear of the rocks.
        if y.abs() < 0.25 && deep > 0.4 && (x - 1.5).abs() < 2.5 {
            let band = deep.log2().floor() + 1.0;
            bands[band.clamp(0.0, 3.0) as usize].push(i);
        }
    }
    let blues = bands.map(|b| mean_of(&frame, &b, |c| c[2] / c[0]));
    println!("shore: blue over red by depth, from half a metre and doubling: {blues:?}");
    assert!(blues.windows(2).all(|w| w[1] > w[0]), "{blues:?}");
    against_golden(rig.r.device(), "ocean_shore", &image);
}
