//! LGT-04's screen-space effects: contact shadows and SSR against the path-traced reference by
//! FLIP, the off-screen fallback, the settings that toggle them, and contact shadows under view
//! jitter. Each scene is one list of boxes that builds both the renderer's instances and the
//! reference's [`RefScene`]. Every test returns early when there is no adapter.
//!
//! The goldens follow POST-03's rule: a bound is the measured FLIP times 1.3, rounded up to three
//! decimals, with the measured value beside it. The module spec's High ceiling is a golden FLIP
//! mean of 0.05 or less.

use euc_lighting::reference::{PathTracer, RefCamera, RefMaterial, RefPoint, RefScene, RefSun};
use euc_lighting::settings::{
    CONTACT_LENGTH, CONTACT_SHADOWS, CONTACT_STEPS, LOCAL_RESOLUTION, MAX_LOCAL_LIGHTS,
    REFLECTION_METHOD, SHADOW_RESOLUTION,
};
use euc_lighting::units::luminance;
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings, ProbeVolume,
    SkyLight, LINEAR_DEPTH, LIT_HDR, SSR_TRACE,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::graph::RenderGraph;
use euc_renderer::{
    BuildContext, FrameInput, InstanceDesc, Mat4Ext, MaterialParams, MeshData, QualityTier,
    RenderFeature, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;
use euc_verify::image::{flip, Image, Rect, DEFAULT_PPD};

/// Raster size; it is box-filtered to [`GOLDEN`], since the reference is anti-aliased by its
/// pixel jitter.
const RENDER: u32 = 256;
/// Golden and reference size.
const GOLDEN: u32 = 128;
/// Reference samples per pixel.
const REF_SPP: u32 = 256;
/// Frames rendered for a golden, and how many of the last are averaged: the stand-in for TAA,
/// since lighting tests have no post.
const FRAMES: u32 = 32;
const AVERAGED: u32 = 8;

fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(v.x as f64, v.y as f64, v.z as f64))
}

fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Albedo after the sRGB8 G-buffer round trip.
fn stored(linear: f32) -> f32 {
    let s = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    let q = (s * 255.0).round() / 255.0;
    if q <= 0.04045 {
        q / 12.92
    } else {
        ((q + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Clone, Copy, Debug)]
struct Surface {
    base: f32,
    roughness: f32,
    metallic: f32,
    emissive: [f32; 3],
}

impl Surface {
    fn new(base: f32, roughness: f32, metallic: f32) -> Self {
        Self {
            base,
            roughness,
            metallic,
            emissive: [0.0; 3],
        }
    }

    fn glow(emissive: [f32; 3]) -> Self {
        Self {
            base: 0.0,
            roughness: 1.0,
            metallic: 0.0,
            emissive,
        }
    }
}

/// An axis-aligned box: its centre and size in metres.
#[derive(Clone, Copy, Debug)]
struct Block {
    centre: Vec3,
    size: Vec3,
    surface: Surface,
}

impl Block {
    /// A box standing on y = 0 with its footprint centred on `(x, z)`.
    fn on_ground(x: f32, z: f32, size: Vec3, surface: Surface) -> Self {
        Self {
            centre: Vec3::new(x, size.y * 0.5, z),
            size,
            surface,
        }
    }

    fn min(&self) -> Vec3 {
        self.centre - self.size * 0.5
    }

    fn max(&self) -> Vec3 {
        self.centre + self.size * 0.5
    }

    /// Distance along a ray to the box, if it hits.
    fn hit(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let (lo, hi) = (self.min(), self.max());
        let (mut near, mut far) = (0.0f32, f32::MAX);
        for (o, d, l, h) in [
            (origin.x, dir.x, lo.x, hi.x),
            (origin.y, dir.y, lo.y, hi.y),
            (origin.z, dir.z, lo.z, hi.z),
        ] {
            let (a, b) = ((l - o) / d, (h - o) / d);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some(near)
    }
}

/// A scene: boxes, lights, a uniform sky and a camera.
#[derive(Clone)]
struct Setup {
    blocks: Vec<Block>,
    sun: Option<LightDesc>,
    lamp: Option<LightDesc>,
    sky: f32,
    eye: Vec3,
    target: Vec3,
    fov: f32,
    probes: Option<ProbeVolume>,
    /// A 20 m floor quad at y = 0 whose vertex normals all point this way: a shading normal
    /// tilted against the true surface, as a normal map or smoothed normals give.
    tilted_floor: Option<Vec3>,
}

impl Setup {
    fn view(&self, size: u32) -> View {
        View::perspective(ViewId(0), at(self.eye), self.fov, size, size).looking_at(at(self.target))
    }

    fn reference(&self) -> RefScene {
        let mut scene = RefScene {
            sky: [self.sky; 3],
            ..RefScene::default()
        };
        for block in &self.blocks {
            let s = block.surface;
            let material = if s.emissive != [0.0; 3] {
                RefMaterial::emissive(s.emissive)
            } else {
                RefMaterial::surface([stored(s.base); 3], s.roughness, s.metallic)
            };
            let m = scene.material(material);
            scene.cuboid(arr(block.min()), arr(block.max()), m);
        }
        if let Some(sun) = self.sun {
            scene.sun = Some(RefSun {
                direction: arr(sun.direction * -1.0),
                illuminance: sun.color.map(|c| c * sun.intensity),
            });
        }
        if let Some(lamp) = self.lamp {
            scene.points.push(RefPoint {
                position: arr(lamp.position.relative_to(WorldPos::ORIGIN)),
                intensity: lamp.color.map(|c| c * lamp.intensity),
            });
        }
        scene
    }

    fn camera(&self, size: u32) -> RefCamera {
        RefCamera::looking_at(arr(self.eye), arr(self.target), self.fov, size, size)
    }
}

/// Sets the same sub-pixel jitter on every frame and adds no passes.
struct FixedJitter([f32; 2]);

impl RenderFeature for FixedJitter {
    fn name(&self) -> &'static str {
        "test.fixed_jitter"
    }

    fn jitter(&mut self, _view: &View, _frame: u64) -> Option<[f32; 2]> {
        Some(self.0)
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}
}

/// What a run read back. `hdr` is the mean of the last frames asked for.
struct Shot {
    hdr: Vec<[f32; 3]>,
    depth: Vec<f32>,
    trace: Option<Vec<[f32; 4]>>,
    size: u32,
}

impl Shot {
    fn at(&self, x: u32, y: u32) -> usize {
        (y * self.size + x) as usize
    }

    /// 2×2 box filter.
    fn half(&self) -> Vec<[f32; 3]> {
        let s = self.size / 2;
        let mut out = Vec::with_capacity((s * s) as usize);
        for y in 0..s {
            for x in 0..s {
                let mut sum = [0.0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = self.hdr[self.at(2 * x + dx, 2 * y + dy)];
                    for k in 0..3 {
                        sum[k] += c[k] * 0.25;
                    }
                }
                out.push(sum);
            }
        }
        out
    }
}

/// Base settings for the isolated tests: High with no AO and baked GI.
fn base_settings() -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

/// Applies `changes` through the setting keys, as a game would.
fn with(mut settings: LightingSettings, changes: &[(&str, SettingValue)]) -> LightingSettings {
    for (key, value) in changes {
        assert!(settings.apply(key, value), "{key} = {value:?}");
    }
    settings
}

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

/// Renders `setup` at `size` for `frames` frames and averages the lit HDR of the last
/// `averaged`. `None` without an adapter.
fn run(
    setup: &Setup,
    settings: LightingSettings,
    size: u32,
    frames: u32,
    averaged: u32,
    jitter: Option<[f32; 2]>,
) -> Option<Shot> {
    let device = Device::headless().ok()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    if let Some(j) = jitter {
        r.add_feature(Box::new(FixedJitter(j))).expect("jitter");
    }
    let feature = LightingFeature::new();
    let lighting: LightingHandle = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting");
    lighting.request_capture(&[LIT_HDR, LINEAR_DEPTH, SSR_TRACE]);
    lighting.set_settings(settings);
    lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [setup.sky; 3],
        lower_hemisphere_color: [setup.sky; 3],
    });
    if let Some(probes) = &setup.probes {
        lighting.set_probes(Some(probes.clone()));
    }
    if let Some(sun) = setup.sun {
        lighting.set_light(1, sun);
    }
    if let Some(lamp) = setup.lamp {
        lighting.set_light(2, lamp);
    }
    let mesh = r
        .scene_mut()
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .expect("mesh");
    let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
    if let Some(normal) = setup.tilted_floor {
        let mut quad = MeshData::new(
            vec![
                [-10.0, 0.0, -10.0],
                [-10.0, 0.0, 10.0],
                [10.0, 0.0, 10.0],
                [10.0, 0.0, -10.0],
            ],
            vec![0, 1, 2, 0, 2, 3],
        );
        quad.normals = vec![arr(normal); 4];
        quad.uvs = vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &quad)
            .expect("floor mesh");
        let floor = r.scene_mut().meshes_mut().single(mesh).expect("floor");
        let scene = r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 1.0,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(floor, at(Vec3::ZERO));
        desc.material = material;
        scene.spawn(desc).expect("floor instance");
    }
    for block in &setup.blocks {
        let s = block.surface;
        let scene = r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [s.base, s.base, s.base, 1.0],
            emissive: s.emissive,
            roughness: s.roughness,
            metallic: s.metallic,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(cube, at(block.centre));
        desc.scale = block.size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
    }
    let view = setup.view(size);
    let read = |r: &Renderer, name: &str| {
        lighting
            .read_capture(r.device(), view.id, name)
            .ok()
            .map(|c| c.to_f32().expect("float texels"))
    };
    let pixels = (size * size) as usize;
    let mut hdr = vec![[0.0f32; 3]; pixels];
    for frame in 0..frames {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
        if frame + averaged >= frames {
            let lit = read(&r, LIT_HDR).expect("lit HDR");
            for (sum, c) in hdr.iter_mut().zip(&lit) {
                for k in 0..3 {
                    sum[k] += c[k] / averaged as f32;
                }
            }
        }
    }
    Some(Shot {
        hdr,
        depth: read(&r, LINEAR_DEPTH)
            .expect("depth")
            .iter()
            .map(|c| c[0])
            .collect(),
        trace: read(&r, SSR_TRACE),
        size,
    })
}

/// Linear radiance times `exposure`, sRGB-encoded into 8 bits.
fn to_image(linear: &[[f32; 3]], size: u32, exposure: f32) -> Image {
    let encode = |c: f32| {
        let c = (c * exposure).clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    let rgba = linear
        .iter()
        .flat_map(|c| [encode(c[0]), encode(c[1]), encode(c[2]), 255])
        .collect();
    Image::new(size, size, rgba).expect("image")
}

/// FLIP of `test` against `reference`: the full-image mean and the mean over `roi`.
fn flip_of(reference: &Image, test: &Image, roi: Rect) -> (f32, f32) {
    let result = flip(reference, test, DEFAULT_PPD, &[]).expect("flip");
    let mut sum = 0.0;
    for y in roi.y..roi.y + roi.h {
        for x in roi.x..roi.x + roi.w {
            sum += result.error[(y * result.width + x) as usize];
        }
    }
    (result.mean, sum / (roi.w * roi.h).max(1) as f32)
}

/// The reference at [`GOLDEN`] with `seed`.
fn reference(setup: &Setup, seed: u32) -> Option<Vec<[f32; 3]>> {
    let device = Device::headless().ok()?;
    let tracer = PathTracer::new(&device, &setup.reference()).expect("tracer");
    Some(
        tracer
            .render(&setup.camera(GOLDEN), REF_SPP, seed)
            .expect("trace")
            .pixels,
    )
}

/// The pixel a world point lands on in a `size` view.
fn pixel_of(view: &View, p: Vec3) -> (f32, f32) {
    let clip = view.view_proj(WorldPos::ORIGIN).clip_point(p);
    let (x, y) = (clip[0] / clip[3], clip[1] / clip[3]);
    (
        (x * 0.5 + 0.5) * view.width as f32,
        (0.5 - y * 0.5) * view.height as f32,
    )
}

/// The screen rectangle around world points.
fn screen_box(view: &View, points: &[Vec3]) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in points {
        let (x, y) = pixel_of(view, *p);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let clamp = |v: f32| v.clamp(0.0, view.width as f32) as u32;
    Rect {
        x: clamp(x0),
        y: clamp(y0),
        w: clamp(x1) - clamp(x0),
        h: clamp(y1) - clamp(y0),
    }
}

/// World position of pixel `(x, y)` at view distance `d`.
fn world_at(view: &View, x: u32, y: u32, d: f32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let local = Vec3::new(ndc_x * d / p.at(0, 0), ndc_y * d / p.at(1, 1), -d);
    view.rotation.rotate(local) + view.position.relative_to(WorldPos::ORIGIN)
}

/// Golden FLIP of `setup` under `settings` against references of seeds 1 and 2: the full and
/// ROI scores, and the full-image noise floor between the two seeds.
struct Golden {
    full: f32,
    roi: f32,
    /// Mean FLIP over the reference's shadowed pixels and over the rest.
    shadowed: f32,
    lit: f32,
}

/// Mean FLIP over pixels whose reference luminance is under a quarter of the image's 95th
/// percentile, and over the rest.
fn split_by_shadow(reference: &Image, error: &[f32]) -> (f32, f32) {
    let lum: Vec<f32> = reference
        .rgba
        .chunks(4)
        .map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32)
        .collect();
    let mut sorted = lum.clone();
    sorted.sort_by(f32::total_cmp);
    let cut = 0.25 * sorted[sorted.len() * 95 / 100];
    let (mut s, mut sn, mut l, mut ln) = (0.0, 0, 0.0, 0);
    for (e, y) in error.iter().zip(&lum) {
        if *y < cut {
            s += e;
            sn += 1;
        } else {
            l += e;
            ln += 1;
        }
    }
    (s / sn.max(1) as f32, l / ln.max(1) as f32)
}

fn golden(
    setup: &Setup,
    settings: LightingSettings,
    exposure: f32,
    roi: Rect,
    reference: &Image,
) -> Option<Golden> {
    let shot = run(setup, settings, RENDER, FRAMES, AVERAGED, None)?;
    let test = to_image(&shot.half(), GOLDEN, exposure);
    let (full, roi) = flip_of(reference, &test, roi);
    let error = flip(reference, &test, DEFAULT_PPD, &[])
        .expect("flip")
        .error;
    let (shadowed, lit) = split_by_shadow(reference, &error);
    Some(Golden {
        full,
        roi,
        shadowed,
        lit,
    })
}

fn noise_floor(setup: &Setup, exposure: f32, first: &[[f32; 3]]) -> Option<f32> {
    let second = reference(setup, 2)?;
    let (a, b) = (
        to_image(first, GOLDEN, exposure),
        to_image(&second, GOLDEN, exposure),
    );
    Some(flip(&a, &b, DEFAULT_PPD, &[]).expect("flip").mean)
}

fn plain() -> Surface {
    Surface::new(0.5, 1.0, 0.0)
}

/// Test 1's floor and three low occluders, seen from above and in front.
fn contact_scene() -> Setup {
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(20.0, 1.0, 20.0),
                surface: plain(),
            },
            // A plank, a small cube and a low step: all lower than a shadow map resolves.
            Block::on_ground(0.0, 0.0, Vec3::new(0.6, 0.06, 0.15), plain()),
            Block::on_ground(0.5, 0.4, Vec3::new(0.1, 0.1, 0.1), plain()),
            Block::on_ground(-0.6, 0.3, Vec3::new(0.3, 0.08, 0.3), plain()),
        ],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.0, 1.2, 1.6),
        target: Vec3::ZERO,
        fov: 1.0,
        probes: None,
        tilted_floor: None,
    }
}

/// The sun case: 25° up, its shadows falling towards the camera.
fn contact_sun() -> (Setup, LightingSettings, f32) {
    let e = 25f32.to_radians();
    let az = 30f32.to_radians();
    let travel = Vec3::new(az.sin() * e.cos(), -e.sin(), az.cos() * e.cos());
    let setup = Setup {
        sun: Some(LightDesc::directional(travel, 10_000.0)),
        ..contact_scene()
    };
    // A coarse cascade, so its bias visibly lifts the small shadows off their casters.
    let settings = with(
        base_settings(),
        &[(SHADOW_RESOLUTION, SettingValue::Int(256))],
    );
    // The lit floor is 0.5 / π × 10 000 lux × sin 25°, about 670 nits.
    (setup, settings, 1.0 / 800.0)
}

/// The lamp case: a shadowed point light low over the occluders, no sun.
fn contact_lamp() -> (Setup, LightingSettings, f32) {
    // About 3.1 m from the occluders and 29° up, behind them: a 128 cube texel is about 5 cm
    // there and the bias about 12 cm, so the map lifts the small shadows off their casters as
    // the sun case's cascade does (see lgt04-test-deviations.md).
    let setup = Setup {
        lamp: Some(
            LightDesc::point(at(Vec3::new(0.8, 1.5, -2.6)), 10_000.0, 200.0).with_shadows(true),
        ),
        ..contact_scene()
    };
    let settings = with(
        base_settings(),
        &[(LOCAL_RESOLUTION, SettingValue::Int(128))],
    );
    // The floor under the occluders is about 6.3 nits (0.5 / π × 796 cd × cos 61° / 9.65 m²).
    (setup, settings, 1.0 / 8.0)
}

/// The floor rectangle around the occluders, on screen at [`GOLDEN`].
fn contact_roi(setup: &Setup) -> Rect {
    let view = setup.view(GOLDEN);
    screen_box(
        &view,
        &[
            Vec3::new(-0.9, 0.0, -0.5),
            Vec3::new(0.9, 0.0, -0.5),
            Vec3::new(-0.9, 0.0, 0.9),
            Vec3::new(0.9, 0.0, 0.9),
        ],
    )
}

#[test]
fn contact_shadows_match_the_reference() {
    // Measured on lavapipe. Sun: full 0.0728 (contact off 0.0980), ROI 0.1151 (off 0.1655),
    // noise floor 0.0064; above the High ceiling of 0.05 because the raster path has no
    // interreflection fill in the shadows (see the PR). Lamp: full 0.0556 (off 0.0800), ROI
    // 0.0959 (off 0.1447), noise floor 0.0052.
    let cases = [
        ("sun", contact_sun(), 0.095_f32),
        ("lamp", contact_lamp(), 0.073_f32),
    ];
    for (name, (setup, settings, exposure), bound) in cases {
        let Some(first) = reference(&setup, 1) else {
            return;
        };
        let reference_image = to_image(&first, GOLDEN, exposure);
        let roi = contact_roi(&setup);
        let floor = noise_floor(&setup, exposure, &first).unwrap();
        let on = golden(&setup, settings, exposure, roi, &reference_image).unwrap();
        let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
        let off = golden(&setup, off_settings, exposure, roi, &reference_image).unwrap();
        eprintln!(
            "{name}: full {:.4} (off {:.4}), ROI {:.4} (off {:.4}), noise floor {floor:.4}, \
             shadowed {:.4} lit {:.4}, roi {roi:?}",
            on.full, off.full, on.roi, off.roi, on.shadowed, on.lit
        );
        assert!(floor < bound / 2.0, "{name}: noise floor {floor}");
        assert!(on.full <= bound, "{name}: {}", on.full);
        assert!(
            on.roi <= 0.8 * off.roi,
            "{name}: ROI {} off {}",
            on.roi,
            off.roi
        );
    }
}

/// LGT-04's wet night street: SSR and lamp contact shadows.
fn wet_street() -> Setup {
    let wet = Surface::new(0.05, 0.12, 0.0);
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(40.0, 1.0, 40.0),
                surface: wet,
            },
            Block {
                centre: Vec3::new(0.0, 3.0, -12.0),
                size: Vec3::new(20.0, 6.0, 1.0),
                surface: Surface::new(0.3, 0.8, 0.0),
            },
            Block {
                centre: Vec3::new(-2.0, 2.0, -11.45),
                size: Vec3::new(3.0, 0.8, 0.1),
                surface: Surface::glow([8.0, 2.0, 1.5]),
            },
            Block {
                centre: Vec3::new(3.0, 1.2, -11.45),
                size: Vec3::new(1.5, 1.5, 0.1),
                surface: Surface::glow([1.0, 4.0, 8.0]),
            },
            Block::on_ground(
                -1.0,
                -4.0,
                Vec3::new(0.3, 0.9, 0.3),
                Surface::new(0.4, 0.6, 0.0),
            ),
        ],
        sun: None,
        lamp: Some(
            LightDesc::point(at(Vec3::new(1.5, 4.0, -6.0)), 4000.0, 200.0).with_shadows(true),
        ),
        sky: 0.005,
        eye: Vec3::new(0.0, 1.7, 4.0),
        target: Vec3::new(0.0, 0.8, -10.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
    }
}

/// Ground pixels of a [`GOLDEN`] view whose mirror ray hits one of `targets`, from depth.
fn mirror_hits(
    setup: &Setup,
    depth: &[f32],
    size: u32,
    targets: &[Block],
    avoid: &[Block],
) -> Vec<(u32, u32)> {
    let view = setup.view(size);
    let mut out = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let d = depth[(y * size + x) as usize];
            if d <= 0.0 {
                continue;
            }
            let p = world_at(&view, x, y, d);
            if p.y.abs() > 0.02 {
                continue;
            }
            let v = (p - setup.eye).normalize_or_zero();
            let r = Vec3::new(v.x, -v.y, v.z);
            let first = |blocks: &[Block]| {
                blocks
                    .iter()
                    .filter_map(|b| b.hit(p, r))
                    .fold(f32::MAX, f32::min)
            };
            let (hit, blocked) = (first(targets), first(avoid));
            if hit < f32::MAX && hit < blocked {
                out.push((x, y));
            }
        }
    }
    out
}

#[test]
fn wet_night_street_matches_the_reference() {
    let setup = wet_street();
    // The signs are 8 nits at most; the wet ground reflects a few percent of them.
    let exposure = 1.0 / 8.0;
    let Some(first) = reference(&setup, 1) else {
        return;
    };
    let reference_image = to_image(&first, GOLDEN, exposure);
    let floor = noise_floor(&setup, exposure, &first).unwrap();
    let ssr = with(base_settings(), &[(REFLECTION_METHOD, text("ssr"))]);
    let probes = with(base_settings(), &[(REFLECTION_METHOD, text("probes"))]);
    let shot = run(&setup, ssr, RENDER, FRAMES, AVERAGED, None).unwrap();
    let probe_shot = run(&setup, probes, RENDER, FRAMES, AVERAGED, None).unwrap();
    // The ROI is the ground whose mirror ray reaches a sign, at golden size.
    let golden_depth: Vec<f32> = {
        let s = GOLDEN;
        (0..s * s)
            .map(|i| {
                let (x, y) = (i % s, i / s);
                shot.depth[(2 * y * RENDER + 2 * x) as usize]
            })
            .collect()
    };
    let signs = &setup.blocks[2..4];
    let others = [setup.blocks[1], setup.blocks[4]];
    let region = mirror_hits(&setup, &golden_depth, GOLDEN, signs, &others);
    assert!(region.len() > 50, "{} pixels reflect a sign", region.len());
    let flip_with = |shot: &Shot| {
        let test = to_image(&shot.half(), GOLDEN, exposure);
        let result = flip(&reference_image, &test, DEFAULT_PPD, &[]).expect("flip");
        let roi: f32 = region
            .iter()
            .map(|&(x, y)| result.error[(y * GOLDEN + x) as usize])
            .sum::<f32>()
            / region.len() as f32;
        (result.mean, roi)
    };
    let (full, roi) = flip_with(&shot);
    {
        let test = to_image(&shot.half(), GOLDEN, exposure);
        let error = flip(&reference_image, &test, DEFAULT_PPD, &[])
            .expect("flip")
            .error;
        let (shadowed, lit) = split_by_shadow(&reference_image, &error);
        eprintln!("wet street: shadowed {shadowed:.4}, lit {lit:.4}");
    }
    let (probe_full, probe_roi) = flip_with(&probe_shot);
    eprintln!(
        "wet street: full {full:.4} (probes {probe_full:.4}), ROI {roi:.4} (probes \
         {probe_roi:.4}) over {} pixels, noise floor {floor:.4}",
        region.len()
    );
    // Measured 0.0608: above the High ceiling of 0.05 (see the PR). ROI 0.1952 against 0.7629
    // with probes only; noise floor 0.0183.
    let bound = 0.080;
    assert!(floor < bound / 2.0, "noise floor {floor}");
    assert!(full <= bound, "{full}");
    assert!(roi <= 0.8 * probe_roi, "ROI {roi} probes {probe_roi}");
}

/// Test 3's scene: a mirror floor, a panel in view and one above the camera, out of view.
fn offscreen_scene(probes: bool) -> Setup {
    let volume = probes.then(|| {
        let mut v = ProbeVolume::new(at(Vec3::new(-20.0, -2.0, -20.0)), 4.0, [11, 4, 11]);
        for p in &mut v.probes {
            // 0.5 nits from every direction: the fallback does not depend on the ray.
            p.coeffs[0] = [0.5 / 0.282_095; 3];
        }
        v.valid.fill(true);
        v
    });
    Setup {
        blocks: vec![
            Block {
                centre: Vec3::new(0.0, -0.5, 0.0),
                size: Vec3::new(40.0, 1.0, 40.0),
                surface: Surface::new(0.9, 0.05, 1.0),
            },
            Block {
                centre: Vec3::new(0.0, 1.0, -4.0),
                size: Vec3::new(1.0, 1.0, 0.1),
                surface: Surface::glow([4.0; 3]),
            },
            Block {
                centre: Vec3::new(0.0, 5.0, -1.0),
                size: Vec3::new(4.0, 0.1, 4.0),
                surface: Surface::glow([4.0; 3]),
            },
        ],
        sun: None,
        lamp: None,
        sky: 0.0,
        eye: Vec3::new(0.0, 2.0, 3.0),
        target: Vec3::new(0.0, 0.0, -1.0),
        fov: 1.0,
        probes: volume,
        tilted_floor: None,
    }
}

fn mean_lum(shot: &Shot, pixels: &[(u32, u32)]) -> f32 {
    pixels
        .iter()
        .map(|&(x, y)| luminance(shot.hdr[shot.at(x, y)]))
        .sum::<f32>()
        / pixels.len().max(1) as f32
}

fn mean_conf(shot: &Shot, pixels: &[(u32, u32)]) -> f32 {
    let trace = shot.trace.as_ref().expect("SSR trace");
    pixels
        .iter()
        .map(|&(x, y)| trace[shot.at(x, y)][3])
        .sum::<f32>()
        / pixels.len().max(1) as f32
}

#[test]
fn ssr_falls_back_offscreen() {
    const SIZE: u32 = 128;
    let setup = offscreen_scene(true);
    let ssr = with(base_settings(), &[(REFLECTION_METHOD, text("ssr"))]);
    let probes = with(base_settings(), &[(REFLECTION_METHOD, text("probes"))]);
    let Some(with_ssr) = run(&setup, ssr, SIZE, 24, 1, None) else {
        return;
    };
    let with_probes = run(&setup, probes, SIZE, 24, 1, None).unwrap();
    let dark = run(&offscreen_scene(false), ssr, SIZE, 24, 1, None).unwrap();

    // 1. B really is off screen: all eight corners fall outside the clip volume.
    let view = setup.view(SIZE);
    let b = setup.blocks[2];
    let vp = view.view_proj(WorldPos::ORIGIN);
    for i in 0..8 {
        let pick = |bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        let (lo, hi) = (b.min(), b.max());
        let corner = Vec3::new(
            pick(1, lo.x, hi.x),
            pick(2, lo.y, hi.y),
            pick(4, lo.z, hi.z),
        );
        let c = vp.clip_point(corner);
        let inside = c[3] > 0.0 && c[0].abs() <= c[3] && c[1].abs() <= c[3];
        assert!(!inside, "corner {corner:?} of B is on screen");
    }

    // 2. The regions: floor pixels whose mirror ray reaches B (and not A), or A.
    let a = setup.blocks[1];
    let r_off = mirror_hits(&setup, &with_ssr.depth, SIZE, &[b], &[a]);
    let r_on = mirror_hits(&setup, &with_ssr.depth, SIZE, &[a], &[]);
    assert!(r_off.len() >= 50, "R_off has {}", r_off.len());
    assert!(r_on.len() >= 50, "R_on has {}", r_on.len());

    // 3. Rays towards B leave the screen and miss.
    let trace = with_ssr.trace.as_ref().expect("SSR trace");
    let missed = r_off
        .iter()
        .filter(|&&(x, y)| trace[with_ssr.at(x, y)][3] == 0.0)
        .count();
    assert!(
        missed as f32 >= 0.99 * r_off.len() as f32,
        "{missed} of {} missed",
        r_off.len()
    );

    // 4. Where they miss, SSR gives exactly what the probes give.
    let (mut sum, mut worst) = (0.0f32, 0.0f32);
    for &(x, y) in &r_off {
        let i = with_ssr.at(x, y);
        let (s, p) = (luminance(with_ssr.hdr[i]), luminance(with_probes.hdr[i]));
        let e = (s - p).abs() / p.max(1e-6);
        sum += e;
        worst = worst.max(e);
    }
    let mean_err = sum / r_off.len() as f32;
    eprintln!(
        "R_off: {} pixels, mean error {mean_err}, worst {worst}",
        r_off.len()
    );
    assert!(mean_err <= 0.005, "{mean_err}");
    assert!(worst <= 0.02, "{worst}");

    // 5. The fallback is the probe, not black.
    let (lit, unlit) = (mean_lum(&with_ssr, &r_off), mean_lum(&dark, &r_off));
    assert!(lit > 10.0 * unlit, "{lit} with probes, {unlit} without");

    // 6. Control: SSR is on, and finds A where it is on screen.
    let conf = mean_conf(&with_ssr, &r_on);
    let (on, off) = (mean_lum(&with_ssr, &r_on), mean_lum(&with_probes, &r_on));
    eprintln!(
        "R_on: {} pixels, confidence {conf}, {on} with SSR, {off} probes",
        r_on.len()
    );
    assert!(conf >= 0.5, "{conf}");
    assert!(on >= 1.5 * off, "{on} {off}");
}

fn same_image(a: &Shot, b: &Shot) -> bool {
    a.hdr.iter().zip(&b.hdr).all(|(p, q)| {
        (0..3).all(|k| (p[k] - q[k]).abs() <= 1e-5 * p[k].abs().max(q[k].abs()).max(1e-3))
    })
}

fn roi_lum(setup: &Setup, shot: &Shot) -> f32 {
    let view = setup.view(shot.size);
    let roi = screen_box(
        &view,
        &[
            Vec3::new(-0.9, 0.0, -0.5),
            Vec3::new(0.9, 0.0, -0.5),
            Vec3::new(-0.9, 0.0, 0.9),
            Vec3::new(0.9, 0.0, 0.9),
        ],
    );
    let mut sum = 0.0;
    for y in roi.y..roi.y + roi.h {
        for x in roi.x..roi.x + roi.w {
            sum += luminance(shot.hdr[shot.at(x, y)]);
        }
    }
    sum / (roi.w * roi.h).max(1) as f32
}

#[test]
fn screen_space_effects_toggle_by_settings() {
    const SIZE: u32 = 96;
    let (setup, settings, _) = contact_lamp();
    let shoot = |setup: &Setup, settings| run(setup, settings, SIZE, 2, 1, None);

    // SSR's pass is in the graph only with `ssr`.
    let Some(ssr) = shoot(&setup, with(settings, &[(REFLECTION_METHOD, text("ssr"))])) else {
        return;
    };
    assert!(ssr.trace.is_some());
    let probes = shoot(
        &setup,
        with(settings, &[(REFLECTION_METHOD, text("probes"))]),
    )
    .unwrap();
    assert!(probes.trace.is_none());

    // Contact shadows off is the light opting out.
    let lamp = setup.lamp.unwrap();
    let opted_out = Setup {
        lamp: Some(lamp.with_contact_shadows(false)),
        ..setup.clone()
    };
    let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    let off = shoot(&setup, off_settings).unwrap();
    assert!(same_image(&off, &shoot(&opted_out, settings).unwrap()));

    // On, it darkens the floor around the occluders.
    let on = shoot(&setup, settings).unwrap();
    let (on_lum, off_lum) = (roi_lum(&setup, &on), roi_lum(&setup, &off));
    eprintln!("lamp ROI: {on_lum} contact on, {off_lum} off");
    // Measured 0.246 darker.
    assert!(off_lum - on_lum >= 0.189, "{on_lum} {off_lum}");

    // A light without a shadow map traces no contact rays.
    let unmapped = with(settings, &[(MAX_LOCAL_LIGHTS, SettingValue::Int(0))]);
    let unmapped_off = with(unmapped, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    assert!(same_image(
        &shoot(&setup, unmapped).unwrap(),
        &shoot(&setup, unmapped_off).unwrap()
    ));

    // The same for the sun.
    let (sun_setup, sun_settings, _) = contact_sun();
    let sun = sun_setup.sun.unwrap();
    let sun_opted_out = Setup {
        sun: Some(sun.with_contact_shadows(false)),
        ..sun_setup.clone()
    };
    let sun_off = with(
        sun_settings,
        &[(CONTACT_SHADOWS, SettingValue::Bool(false))],
    );
    assert!(same_image(
        &shoot(&sun_setup, sun_off).unwrap(),
        &shoot(&sun_opted_out, sun_settings).unwrap()
    ));
}

#[test]
fn contact_shadows_leave_open_ground_lit_under_jitter() {
    const SIZE: u32 = 96;
    let e = 8f32.to_radians();
    let flat = Setup {
        blocks: vec![contact_scene().blocks[0]],
        sun: Some(LightDesc::directional(
            Vec3::new(0.0, -e.sin(), e.cos()),
            10_000.0,
        )),
        ..contact_scene()
    };
    // The sun travels towards +z, so towards it is -z. Shading normals tilted 10° towards the
    // sun and 5° away (n·l stays positive at 8°): the plane test uses the depth's own facet.
    let tilted = |deg: f32| Setup {
        blocks: Vec::new(),
        tilted_floor: Some(Vec3::new(
            0.0,
            deg.to_radians().cos(),
            -deg.to_radians().sin(),
        )),
        ..flat.clone()
    };
    for (name, setup) in [
        ("flat", flat.clone()),
        ("towards", tilted(10.0)),
        ("away", tilted(-5.0)),
    ] {
        open_ground_ratio(name, &setup, SIZE);
    }
}

/// Asserts contact shadows leave `setup`'s open floor lit under a fixed view jitter.
fn open_ground_ratio(name: &str, setup: &Setup, size: u32) {
    const SIZE: u32 = 96;
    assert_eq!(size, SIZE);
    let settings = with(
        base_settings(),
        &[
            (CONTACT_STEPS, SettingValue::Int(32)),
            (CONTACT_LENGTH, SettingValue::Float(0.5)),
        ],
    );
    let jitter = Some([0.43, -0.31]);
    let Some(on) = run(setup, settings, SIZE, 2, 1, jitter) else {
        return;
    };
    let off_settings = with(settings, &[(CONTACT_SHADOWS, SettingValue::Bool(false))]);
    let off = run(setup, off_settings, SIZE, 2, 1, jitter).unwrap();
    let floor: Vec<(u32, u32)> = (0..SIZE * SIZE)
        .map(|i| (i % SIZE, i / SIZE))
        .filter(|&(x, y)| on.depth[on.at(x, y)] > 0.0)
        .collect();
    let ratio = mean_lum(&on, &floor) / mean_lum(&off, &floor);
    eprintln!("{name}: open ground under jitter: contact on / off = {ratio}");
    // Measured 1.000; the bound is that over 1.003, tighter than 0.995.
    assert!(ratio >= 0.997, "{name}: {ratio}");
}
