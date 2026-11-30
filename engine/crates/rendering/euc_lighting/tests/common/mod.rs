//! The rig the screen-space and area-light tests share: one list of boxes that builds both the
//! renderer's instances and the reference's [`RefScene`], the run that renders it, and the
//! FLIP helpers. Each test file uses part of it.

#![allow(dead_code)]

pub mod gi;

use euc_lighting::reference::{
    PathTracer, RefArea, RefAreaShape, RefCamera, RefMaterial, RefPoint, RefScene, RefSun,
};
use euc_lighting::{
    AoMethod, EmissiveMeshLight, EmitterId, EmitterMesh, GiMethod, LightDesc, LightKind,
    LightingFeature, LightingHandle, LightingSettings, ProbeVolume, SkyLight, GI_SOURCE,
    LINEAR_DEPTH, LIT_HDR, SSR_TRACE,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::graph::RenderGraph;
use euc_renderer::{
    BuildContext, FrameInput, InstanceDesc, InstanceId, Mat4Ext, MaterialParams, MeshData,
    QualityTier, RenderFeature, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;
use euc_verify::image::{flip, Image, Rect, DEFAULT_PPD};

/// Raster size; it is box-filtered to [`GOLDEN`], since the reference is anti-aliased by its
/// pixel jitter.
pub const RENDER: u32 = 256;
/// Golden and reference size.
pub const GOLDEN: u32 = 128;
/// Reference samples per pixel.
pub const REF_SPP: u32 = 256;
/// Frames rendered for a golden, and how many of the last are averaged: the stand-in for TAA,
/// since lighting tests have no post.
pub const FRAMES: u32 = 32;
pub const AVERAGED: u32 = 8;

pub fn at(v: Vec3) -> WorldPos {
    WorldPos(DVec3::new(v.x as f64, v.y as f64, v.z as f64))
}

pub fn arr(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Albedo after the sRGB8 G-buffer round trip.
pub fn stored(linear: f32) -> f32 {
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
pub struct Surface {
    pub base: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: [f32; 3],
}

impl Surface {
    pub fn new(base: f32, roughness: f32, metallic: f32) -> Self {
        Self {
            base,
            roughness,
            metallic,
            emissive: [0.0; 3],
        }
    }

    pub fn glow(emissive: [f32; 3]) -> Self {
        Self {
            base: 0.0,
            roughness: 1.0,
            metallic: 0.0,
            emissive,
        }
    }
}

/// A grey, fully rough, dielectric surface.
pub fn plain() -> Surface {
    Surface::new(0.5, 1.0, 0.0)
}

/// An axis-aligned box: its centre and size in metres.
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub centre: Vec3,
    pub size: Vec3,
    pub surface: Surface,
}

impl Block {
    /// A box standing on y = 0 with its footprint centred on `(x, z)`.
    pub fn on_ground(x: f32, z: f32, size: Vec3, surface: Surface) -> Self {
        Self {
            centre: Vec3::new(x, size.y * 0.5, z),
            size,
            surface,
        }
    }

    pub fn min(&self) -> Vec3 {
        self.centre - self.size * 0.5
    }

    pub fn max(&self) -> Vec3 {
        self.centre + self.size * 0.5
    }

    /// Distance along a ray to the box, if it hits.
    pub fn hit(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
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
pub struct Setup {
    pub blocks: Vec<Block>,
    pub sun: Option<LightDesc>,
    pub lamp: Option<LightDesc>,
    pub sky: f32,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov: f32,
    pub probes: Option<ProbeVolume>,
    /// A 20 m floor quad at y = 0 whose vertex normals all point this way: a shading normal
    /// tilted against the true surface, as a normal map or smoothed normals give.
    pub tilted_floor: Option<Vec3>,
    /// Area lights, set on the handle as keys `10 + i`; in the reference they light the scene
    /// but camera rays do not see them.
    pub areas: Vec<LightDesc>,
    /// Indices of blocks that are emissive-mesh lights: each a cube emitter posed by its
    /// instance, range 200 m. In the reference a black box with a visible, one-sided sheet of
    /// its emission 1 mm outside each face.
    pub emitters: Vec<usize>,
}

impl Setup {
    pub fn view(&self, size: u32) -> View {
        View::perspective(ViewId(0), at(self.eye), self.fov, size, size).looking_at(at(self.target))
    }

    pub fn reference(&self) -> RefScene {
        let mut scene = RefScene {
            sky: [self.sky; 3],
            ..RefScene::default()
        };
        for (i, block) in self.blocks.iter().enumerate() {
            let s = block.surface;
            let material = if self.emitters.contains(&i) {
                RefMaterial::diffuse([0.0; 3])
            } else if s.emissive != [0.0; 3] {
                RefMaterial::emissive(s.emissive)
            } else {
                RefMaterial::surface([stored(s.base); 3], s.roughness, s.metallic)
            };
            let m = scene.material(material);
            scene.cuboid(arr(block.min()), arr(block.max()), m);
            if self.emitters.contains(&i) {
                scene.areas.extend(sign_faces(block));
            }
        }
        for light in &self.areas {
            scene.areas.push(ref_area(light, false));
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

    pub fn camera(&self, size: u32) -> RefCamera {
        RefCamera::looking_at(arr(self.eye), arr(self.target), self.fov, size, size)
    }
}

/// Sets the same sub-pixel jitter on every frame and adds no passes.
pub struct FixedJitter(pub [f32; 2]);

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
pub struct Shot {
    pub hdr: Vec<[f32; 3]>,
    pub depth: Vec<f32>,
    pub trace: Option<Vec<[f32; 4]>>,
    /// `GI_SOURCE` of the last frame.
    pub gi: Vec<[f32; 3]>,
    pub size: u32,
}

impl Shot {
    pub fn at(&self, x: u32, y: u32) -> usize {
        (y * self.size + x) as usize
    }

    /// 2×2 box filter.
    pub fn half(&self) -> Vec<[f32; 3]> {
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
pub fn base_settings() -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

/// Applies `changes` through the setting keys, as a game would.
pub fn with(mut settings: LightingSettings, changes: &[(&str, SettingValue)]) -> LightingSettings {
    for (key, value) in changes {
        assert!(settings.apply(key, value), "{key} = {value:?}");
    }
    settings
}

pub fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

/// A renderer set up with a scene, ready to render frames.
pub struct Rig {
    pub r: Renderer,
    pub lighting: LightingHandle,
    pub view: View,
    /// The instance of each block, in order.
    pub instances: Vec<InstanceId>,
    /// The cube emitter, when the setup has emissive-mesh lights.
    pub emitter: Option<EmitterId>,
}

/// Key of the emissive-mesh light of block `i`.
pub fn sign_key(i: usize) -> u64 {
    100 + i as u64
}

impl Rig {
    /// `setup` under `settings` at `size`, capturing the lit HDR, linear depth, SSR trace and
    /// GI source. `None` without an adapter.
    pub fn new(
        setup: &Setup,
        settings: LightingSettings,
        size: u32,
        jitter: Option<[f32; 2]>,
    ) -> Option<Self> {
        Some(Self::on(
            Device::headless_for_test()?,
            setup,
            settings,
            size,
            jitter,
        ))
    }

    /// [`Rig::new`] on a device the test made.
    pub fn on(
        device: Device,
        setup: &Setup,
        settings: LightingSettings,
        size: u32,
        jitter: Option<[f32; 2]>,
    ) -> Self {
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        if let Some(j) = jitter {
            r.add_feature(Box::new(FixedJitter(j))).expect("jitter");
        }
        let feature = LightingFeature::new();
        let lighting: LightingHandle = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&[LIT_HDR, LINEAR_DEPTH, SSR_TRACE, GI_SOURCE]);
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
        for (i, light) in setup.areas.iter().enumerate() {
            lighting.set_light(10 + i as u64, *light);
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
        let mut instances = Vec::new();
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
            instances.push(scene.spawn(desc).expect("instance"));
        }
        let emitter = (!setup.emitters.is_empty()).then(|| {
            lighting
                .add_emitter(&EmitterMesh::from_mesh(&MeshData::cube(0.5)))
                .expect("emitter")
        });
        for &i in &setup.emitters {
            let light = EmissiveMeshLight::new(emitter.expect("emitter"), instances[i], 200.0);
            lighting.set_emissive_mesh(sign_key(i), light);
        }
        Self {
            r,
            lighting,
            view: setup.view(size),
            instances,
            emitter,
        }
    }

    pub fn render(&mut self) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .expect("frame");
    }

    /// The captured `name` of the last frame as floats, if it was captured.
    pub fn read(&self, name: &str) -> Option<Vec<[f32; 4]>> {
        self.lighting
            .read_capture(self.r.device(), self.view.id, name)
            .ok()
            .map(|c| c.to_f32().expect("float texels"))
    }

    /// Renders `frames` frames and averages the lit HDR of the last `averaged`.
    pub fn shoot(&mut self, frames: u32, averaged: u32) -> Shot {
        let size = self.view.width;
        let pixels = (size * size) as usize;
        let mut hdr = vec![[0.0f32; 3]; pixels];
        for frame in 0..frames {
            self.render();
            if frame + averaged >= frames {
                let lit = self.read(LIT_HDR).expect("lit HDR");
                for (sum, c) in hdr.iter_mut().zip(&lit) {
                    for k in 0..3 {
                        sum[k] += c[k] / averaged as f32;
                    }
                }
            }
        }
        Shot {
            hdr,
            depth: self
                .read(LINEAR_DEPTH)
                .expect("depth")
                .iter()
                .map(|c| c[0])
                .collect(),
            trace: self.read(SSR_TRACE),
            gi: self
                .read(GI_SOURCE)
                .expect("GI source")
                .iter()
                .map(|c| [c[0], c[1], c[2]])
                .collect(),
            size,
        }
    }
}

/// Renders `setup` at `size` for `frames` frames and averages the lit HDR of the last
/// `averaged`. `None` without an adapter.
pub fn run(
    setup: &Setup,
    settings: LightingSettings,
    size: u32,
    frames: u32,
    averaged: u32,
    jitter: Option<[f32; 2]>,
) -> Option<Shot> {
    Some(Rig::new(setup, settings, size, jitter)?.shoot(frames, averaged))
}

/// The reference's sheet for an area light.
pub fn ref_area(light: &LightDesc, visible: bool) -> RefArea {
    let shape = match light.kind {
        LightKind::Quad { half_u, half_v } => RefAreaShape::Quad {
            u: arr(half_u),
            v: arr(half_v),
        },
        LightKind::Disc { radius } => RefAreaShape::Disc {
            normal: arr(light.direction),
            radius,
        },
        kind => panic!("the reference has no {kind:?} lights"),
    };
    RefArea {
        center: arr(light.position.relative_to(WorldPos::ORIGIN)),
        shape,
        radiance: light.color.map(|c| c * light.intensity),
        two_sided: light.two_sided,
        visible,
    }
}

/// A drawn sign in the reference: a visible, one-sided sheet of the block's emission 1 mm
/// outside each face.
pub fn sign_faces(block: &Block) -> Vec<RefArea> {
    let half = block.size * 0.5;
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let mut out = Vec::new();
    for k in 0..3 {
        let (n, a, b) = (axes[k], axes[(k + 1) % 3], axes[(k + 2) % 3]);
        let extent = |v: Vec3| v.dot(half);
        for sign in [1.0f32, -1.0] {
            let normal = n * sign;
            // u × v faces out: a × b = n.
            let (u, v) = (a * (extent(a) * sign), b * extent(b));
            out.push(RefArea {
                center: arr(block.centre + normal * (extent(n) + 0.001)),
                shape: RefAreaShape::Quad {
                    u: arr(u),
                    v: arr(v),
                },
                radiance: block.surface.emissive,
                two_sided: false,
                visible: true,
            });
        }
    }
    out
}

/// Linear radiance times `exposure`, sRGB-encoded into 8 bits.
pub fn to_image(linear: &[[f32; 3]], size: u32, exposure: f32) -> Image {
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
pub fn flip_of(reference: &Image, test: &Image, roi: Rect) -> (f32, f32) {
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
pub fn reference(setup: &Setup, seed: u32) -> Option<Vec<[f32; 3]>> {
    let device = Device::headless_for_test()?;
    let tracer = PathTracer::new(&device, &setup.reference()).expect("tracer");
    Some(
        tracer
            .render(&setup.camera(GOLDEN), REF_SPP, seed)
            .expect("trace")
            .pixels,
    )
}

/// The pixel a world point lands on in a `size` view.
pub fn pixel_of(view: &View, p: Vec3) -> (f32, f32) {
    let clip = view.view_proj(WorldPos::ORIGIN).clip_point(p);
    let (x, y) = (clip[0] / clip[3], clip[1] / clip[3]);
    (
        (x * 0.5 + 0.5) * view.width as f32,
        (0.5 - y * 0.5) * view.height as f32,
    )
}

/// The screen rectangle around world points.
pub fn screen_box(view: &View, points: &[Vec3]) -> Rect {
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
pub fn world_at(view: &View, x: u32, y: u32, d: f32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let local = Vec3::new(ndc_x * d / p.at(0, 0), ndc_y * d / p.at(1, 1), -d);
    view.rotation.rotate(local) + view.position.relative_to(WorldPos::ORIGIN)
}

/// Golden FLIP of `setup` under `settings` against references of seeds 1 and 2: the full and
/// ROI scores, and the full-image noise floor between the two seeds.
pub struct Golden {
    pub full: f32,
    pub roi: f32,
    /// Mean FLIP over the reference's shadowed pixels and over the rest.
    pub shadowed: f32,
    pub lit: f32,
}

/// Mean FLIP over pixels whose reference luminance is under a quarter of the image's 95th
/// percentile, and over the rest.
pub fn split_by_shadow(reference: &Image, error: &[f32]) -> (f32, f32) {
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

pub fn golden(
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

pub fn noise_floor(setup: &Setup, exposure: f32, first: &[[f32; 3]]) -> Option<f32> {
    let second = reference(setup, 2)?;
    let (a, b) = (
        to_image(first, GOLDEN, exposure),
        to_image(&second, GOLDEN, exposure),
    );
    Some(flip(&a, &b, DEFAULT_PPD, &[]).expect("flip").mean)
}
