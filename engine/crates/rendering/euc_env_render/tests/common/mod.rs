//! What the water's GPU tests share (`ocean.rs`, `water.rs`): a renderer with lighting and the
//! environment whose targets are read back, the geometry of a pixel, a basin with a known bed,
//! and the goldens. Each test file uses a part of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_env_render::settings::WATER_QUALITY;
use euc_env_render::{
    AnalyticSky, AtmosphereLuts, AtmosphereSky, EnvironmentFeature, EnvironmentHandle, FogSettings,
    OceanLook, SkyBrightness, SkyGradient, SkyInputs, OCEAN_COPY_PASS, OCEAN_PASS,
};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle};
use euc_math::{DVec3, Quat, Vec3, Vec4, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::gbuffer_uses;
use euc_renderer::{
    BuildContext, FrameInput, FrameReport, GeometryId, InsertionPoint, InstanceDesc, InstanceId,
    MaterialId, MaterialParams, MeshData, PassKind, RenderFeature, RenderGraph, Renderer,
    RendererDesc, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, GBUFFER_ALBEDO,
    GBUFFER_DEPTH, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, SCENE_HDR,
};
use euc_rhi::{Device, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

pub const SIZE: u32 = 128;
pub const BLESS_ENV: &str = "EUC_ENV_BLESS";
/// Water's reflectance facing it, as the shader has it.
pub const WATER_F0: f32 = 0.0204;

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- the frame, read back -----

pub const CAPTURED: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
    SCENE_HDR,
];

/// A view, a target, and the size it was copied at.
pub type Copies = BTreeMap<(ViewId, &'static str), Texture>;

/// Copies every view's G-buffer and lit image out after the environment's passes.
#[derive(Clone, Default)]
pub struct Capture(Arc<Mutex<Copies>>);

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
pub struct Frame {
    /// Every target's bytes, in [`CAPTURED`]'s order.
    pub bytes: Vec<Vec<u8>>,
    pub motion: Vec<[f32; 4]>,
    pub depth: Vec<f32>,
    pub hdr: Vec<[f32; 4]>,
}

// ----- the renderer -----

pub struct Rig {
    pub r: Renderer,
    pub env: EnvironmentHandle,
    pub lighting: LightingHandle,
    pub capture: Capture,
    pub cube: GeometryId,
}

impl Rig {
    /// The environment and lighting, with no fog, no light and a black sky.
    pub fn new() -> Option<Self> {
        Self::with(Vec::new())
    }

    pub fn with(extra: Vec<Box<dyn RenderFeature>>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        Some(Self::around(&device, Vec::new(), extra))
    }

    /// With features added before lighting and the environment, and after them.
    pub fn around(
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

    /// Sets `r.env.water_quality`.
    pub fn quality(&mut self, name: &str) {
        let value = SettingValue::Text(name.into());
        let used = self
            .r
            .apply_settings(&|k| (k == WATER_QUALITY).then(|| value.clone()));
        assert_eq!(used, [WATER_QUALITY.to_string()]);
    }

    /// A sky of one radiance, in nits, in every direction above the horizon.
    pub fn even_sky(&mut self, nits: [f32; 3]) {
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
            // Even light has no direction. Lit by direction (ENV-31), what stands in it is up to
            // 2% off itself from a frame to the next, which these tests would take for the water.
            directional_ambient: false,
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

    pub fn material(&mut self, params: MaterialParams) -> MaterialId {
        self.r.scene_mut().add_material(params)
    }

    /// Matt black that gives off `nits`.
    pub fn glowing(&mut self, nits: [f32; 3]) -> MaterialId {
        self.material(MaterialParams {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive: nits,
            ..MaterialParams::default()
        })
    }

    pub fn add_box(&mut self, centre: WorldPos, size: Vec3, material: MaterialId) -> InstanceId {
        self.add_turned_box(centre, size, Quat::IDENTITY, material)
    }

    pub fn add_turned_box(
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

    pub fn frame(&mut self, views: &[View]) -> FrameReport {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame")
            .clone()
    }

    /// Three frames of `view`; the last is read.
    pub fn settle(&mut self, view: &View) -> Frame {
        for _ in 0..3 {
            self.frame(std::slice::from_ref(view));
        }
        self.no_errors();
        self.read(view.id)
    }

    pub fn read(&self, view: ViewId) -> Frame {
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

    pub fn no_errors(&self) {
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }
}

/// The ocean passes that ran in `view`.
pub fn ocean_passes(report: &FrameReport, view: ViewId) -> usize {
    [OCEAN_COPY_PASS, OCEAN_PASS]
        .iter()
        .filter(|p| report.passes.contains(&format!("view{}/{p}", view.0)))
        .count()
}

pub fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// Straight down on `(x, z)`.
pub fn down_from(x: f64, y: f64, z: f64) -> View {
    let mut view = camera(at(x, y, z), at(x, y, z - 1.0));
    view.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    view
}

/// From the eye to what pixel `i` of `view` drew, in metres; `None` for the sky.
pub fn seen_at(view: &View, frame: &Frame, i: usize) -> Option<[f64; 3]> {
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
pub fn pixel_dir(view: &View, i: usize) -> Vec3 {
    let (x, y) = (i as u32 % view.width, i as u32 / view.width);
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    view.rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
        .normalize_or_zero()
}

pub fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

pub fn centre(view: &View) -> usize {
    ((view.height / 2) * view.width + view.width / 2) as usize
}

pub fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

pub fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = values.fold((0.0f64, 0u32), |(s, n), v| (s + f64::from(v), n + 1));
    assert!(n > 0, "nothing to average");
    (sum / f64::from(n)) as f32
}

/// The exact reflectance of a dielectric of index `n` at the cosine `c`, unpolarised.
pub fn dielectric(n: f32, c: f32) -> f32 {
    let t = (1.0 - (1.0 - c * c) / (n * n)).sqrt();
    let (s, p) = ((c - n * t) / (c + n * t), (n * c - t) / (n * c + t));
    0.5 * (s * s + p * p)
}

/// A basin whose floor and sides all glow alike: each is a slab under the plane at
/// `level + along . (x, z)`, given as `(level, along)`, and the bed at a point is the highest.
pub struct Basin(pub Vec<(f64, [f64; 2])>);

impl Basin {
    /// A square pond `size_m` across, `depth_m` deep, with sides that fall one metre in `run`.
    /// The sides rise on past the shore, over the horizon.
    pub fn pond(size_m: f64, run: f64, depth_m: f64) -> Self {
        let side = |x: f64, z: f64| (-0.5 * size_m / run, [x / run, z / run]);
        let floor = (-depth_m, [0.0; 2]);
        let sides = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
        Self(
            std::iter::once(floor)
                .chain(sides.map(|(x, z)| side(x, z)))
                .collect(),
        )
    }

    pub fn build(&self, rig: &mut Rig, material: MaterialId) {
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
    pub fn bed(&self, x: f64, z: f64) -> f64 {
        let over = self.0.iter().map(|(h, a)| h + a[0] * x + a[1] * z);
        over.fold(f64::NEG_INFINITY, f64::max)
    }

    /// Metres from the point `p` in the water along the unit direction `t` to the bed.
    pub fn reach(&self, p: [f64; 3], t: [f64; 3]) -> f64 {
        let to = self.0.iter().filter_map(|(h, a)| {
            let over = p[1] - (h + a[0] * p[0] + a[1] * p[2]);
            let closing = a[0] * t[0] + a[1] * t[2] - t[1];
            (closing > 0.0).then_some(over / closing)
        });
        to.fold(f64::INFINITY, f64::min)
    }
}

/// The unit direction of a look `d` bent into flat water.
pub fn bent_down(d: Vec3) -> [f64; 3] {
    let n = 1.333;
    let (x, z) = (f64::from(d.x) / n, f64::from(d.z) / n);
    [x, -(1.0 - x * x - z * z).sqrt(), z]
}

/// Water that only absorbs, each channel at its own rate, so a colour tells the way through it.
pub const RULER_PER_M: [f32; 3] = [0.0, 0.03, 0.5];

pub fn ruler() -> OceanLook {
    OceanLook {
        absorption_per_m: RULER_PER_M,
        scattering_per_m: [0.0; 3],
        ..OceanLook::default()
    }
}

/// The metres of water a white light was seen through by [`ruler`].
pub fn ruled(c: [f32; 4]) -> f64 {
    let by = |i: usize| -f64::from((c[i] / c[0]).ln()) / f64::from(RULER_PER_M[i]);
    if by(2) < 8.0 {
        by(2)
    } else {
        by(1)
    }
}

// ----- the sky and the goldens -----

pub const SHOT: [u32; 2] = [256, 160];

/// Nits to display at `exposure`: a soft shoulder, then the sRGB curve.
pub fn tonemap(view: &View, radiance: &[[f32; 4]], exposure: f32) -> Image {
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
pub fn against_golden(device: &Device, name: &str, image: &Image) {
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

/// A day at sea: the physical sky with its cubemap captured, the sun `elevation_deg` up toward
/// `-z`, turned by `azimuth_deg`, and the light it gives at the ground.
pub fn under_the_sky(rig: &mut Rig, elevation_deg: f32, azimuth_deg: f32) -> Vec3 {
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
pub fn shoot(rig: &mut Rig, view: &View) -> Frame {
    for _ in 0..12 {
        rig.frame(std::slice::from_ref(view));
    }
    assert!(rig.env.sky_cubemap().is_some(), "the sky is captured");
    rig.settle(view)
}

pub fn shot_from(eye: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 0.9, SHOT[0], SHOT[1]).looking_at(target)
}

/// The mean over `pixels` of `value`.
pub fn mean_of(frame: &Frame, pixels: &[usize], value: impl Fn([f32; 4]) -> f32) -> f32 {
    mean(pixels.iter().map(|i| value(frame.hdr[*i])))
}

/// The pixel in the middle of a [`shot_from`] frame.
pub fn centre_of_shot() -> usize {
    (SHOT[1] / 2 * SHOT[0] + SHOT[0] / 2) as usize
}
