//! GPU tests of wetness, puddles and snow (ENV-09) on whatever adapter is present (lavapipe in
//! CI): the surface pass against `euc_renderer`'s CPU twin, the clipmap's texture against the
//! clipmap, and what must not change. Each test returns early without an adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test wetness golden` and review the PNGs.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_char_render::{shading_models, CharacterFeature};
use euc_ecs::{World, WorldDesc};
use euc_env_render::{
    follow_wetness, AnalyticSky, EnvironmentFeature, EnvironmentHandle, FogSettings, SkyBrightness,
    WetnessParams, SURFACE_COPY_PASS, SURFACE_WEATHER_PASS, WETNESS_DEBUG_PASS,
};
use euc_geometry::{CullingFeature, ImpostorFeature, ImpostorPlacement, Impostors};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, SkyLight};
use euc_materials::{
    DecalChannels, DecalDesc, Material, MaterialDomain, MaterialFeature, MaterialGraph,
    MaterialInstance, MaterialRuntime, MaterialSettings, NodeOp, ShadingModelId, SharedRuntime,
};
use euc_math::{DVec3, OctNormal16, Quat, Vec3, Vec4, WorldPos};
use euc_post::PostFeature;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::gbuffer_uses;
use euc_renderer::Mat4;
use euc_renderer::{
    env_model_weather, env_snow, env_wetness, order_features, BuildContext, DeferredFeature,
    DirectDrawFeature, FrameInput, FrameReport, GeometryId, InsertionPoint, InstanceDesc,
    MaterialId, MaterialParams, MaterialWeather, MeshData, ModelWeather, PassKind, Projection,
    RenderFeature, RenderGraph, Renderer, RendererDesc, ResourceUse, ShadingModelDesc,
    SurfacePixel, SurfaceTakes, SurfaceWeather, TextureRead, UseKind, View, ViewId, ViewKind,
    VisBufferFeature, FLAG_MOVES, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS,
    GBUFFER_MOTION, GBUFFER_NORMAL, PARAM_NO_PUDDLES, SCENE_HDR, VIEW_KEEP_FRAMES,
};
use euc_rhi::{Device, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::{
    FoliageTier, FoliageType, GroundCoverRules, HeightfieldTile, ScatterRule, ShadowMode, Terrain,
    TerrainLayer, TerrainLayerId, TileParts,
};
use euc_terrain_render::{
    GroundCoverFeature, GroundCoverMesh, GroundCoverShape, GroundCoverTypeDraw, TerrainFeature,
    TerrainRenderConfig,
};
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_vfx::VfxFeature;
use euc_weather::{
    ClimateProfile, RegionId, ShelterMap, ShelterMask, SurfaceSample, SurfaceWetness, WeatherGrid,
    WeatherGridDesc, WeatherOverride, WeatherState, WetnessClipmap, WetnessDrivers, WetnessModel,
    WorldClock, CLIPMAP_LEVELS, CLIPMAP_SIDE, CLIPMAP_TEXEL_M,
};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 64;
const BLESS_ENV: &str = "EUC_ENV_BLESS";

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- the frame, read back -----

const CAPTURED: [&str; 7] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
    SCENE_HDR,
];

/// A view, a target, and the size it was copied at.
type Copies = BTreeMap<(ViewId, &'static str), (Texture, [u32; 2])>;

/// Copies every view's G-buffer and lit image out after the environment's passes.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Copies>>);

impl RenderFeature for Capture {
    fn name(&self) -> &'static str {
        "test.capture"
    }

    /// Named at a point nothing else declares, so it keeps its place, last, there.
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
            let (texture, _) = *copies.entry((view.id, name)).or_insert_with(|| {
                let texture = ctx
                    .device
                    .create_texture(&TextureDesc::d2(
                        format!("test.capture.{name}"),
                        size[0],
                        size[1],
                        desc.format,
                        TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                    ))
                    .expect("capture texture");
                (texture, size)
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
    albedo: Vec<[u8; 4]>,
    normal: Vec<[f32; 4]>,
    depth: Vec<f32>,
    hdr: Vec<[f32; 4]>,
}

impl Frame {
    /// The bytes of `name` alone.
    fn target(&self, name: &str) -> &[u8] {
        let i = CAPTURED.iter().position(|n| *n == name).unwrap();
        &self.bytes[i]
    }

    fn pixel(&self, i: usize) -> SurfacePixel {
        let (a, n) = (self.albedo[i], self.normal[i]);
        SurfacePixel {
            albedo: [a[0], a[1], a[2]].map(srgb_decode),
            normal: oct_decode([n[0], n[1]]),
            roughness: n[2],
            metallic: n[3],
        }
    }
}

impl Frame {
    /// The standard model's parameter at pixel `i`, or another model's.
    fn param(&self, i: usize) -> (u8, u32) {
        let word = &self.target(GBUFFER_EMISSIVE)[i * 8 + 6..i * 8 + 8];
        let word = f16_value(u16::from_le_bytes([word[0], word[1]]));
        euc_renderer::deferred::decode_model_word(word)
    }

    /// Holds pixel `i` to `want`: albedo within 1.5 of 255 as stored, roughness within 1/1024.
    /// Returns how far off both were.
    fn holds(&self, i: usize, want: SurfacePixel) -> (f32, f32) {
        let mut worst = 0.0f32;
        for c in 0..3 {
            let off = (f32::from(self.albedo[i][c]) - srgb_stored(want.albedo[c])).abs();
            worst = worst.max(off);
            assert!(
                off <= 1.5,
                "albedo at {i}: {:?} for {want:?}",
                self.albedo[i]
            );
        }
        let off = (self.normal[i][2] - want.roughness).abs();
        assert!(off <= 1.0 / 1024.0, "roughness at {i}: {off}");
        (worst, off)
    }

    /// Whether the pixel's albedo and normal target are the same bits in both.
    fn same(&self, other: &Self, i: usize) -> bool {
        self.albedo[i] == other.albedo[i]
            && self.normal[i].map(f32::to_bits) == other.normal[i].map(f32::to_bits)
    }
}

/// A model word's half float: a whole number up to 2047.
fn f16_value(bits: u16) -> f32 {
    let exponent = i32::from(bits >> 10 & 31);
    if exponent == 0 {
        return 0.0;
    }
    (1.0 + f32::from(bits & 1023) / 1024.0) * 2f32.powi(exponent - 15)
}

fn srgb_decode(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear to stored sRGB, in 255ths and not rounded.
fn srgb_stored(linear: f32) -> f32 {
    let l = linear.clamp(0.0, 1.0);
    255.0
        * if l <= 0.003_130_8 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        }
}

fn oct_decode(e: [f32; 2]) -> [f32; 3] {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    let n = n.normalize_or_zero();
    [n.x, n.y, n.z]
}

// ----- the renderer -----

struct Rig {
    r: Renderer,
    env: EnvironmentHandle,
    lighting: LightingHandle,
    runtime: SharedRuntime,
    capture: Capture,
    cube: GeometryId,
    /// The frames' time.
    seconds: f32,
}

/// The features a rig adds beside the environment, lighting and materials.
type Extra<'a> = &'a dyn Fn(&SharedRuntime) -> Vec<Box<dyn RenderFeature>>;

impl Rig {
    fn new() -> Option<Self> {
        Self::with(&|_| Vec::new(), false)
    }

    /// The environment, lighting, materials and `extra`, added in that order or, with
    /// `reverse`, backwards; then the capture.
    fn with(extra: Extra<'_>, reverse: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                ..MaterialSettings::default()
            },
        )
        .expect("materials")
        .shared();
        for model in shading_models() {
            runtime
                .lock()
                .unwrap()
                .register_shading_model(model)
                .expect("shading model");
        }
        let lighting = LightingFeature::new();
        let lights = lighting.handle();
        let env = EnvironmentFeature::new().with_lighting(lights.clone());
        let handle = env.handle();
        let mut features: Vec<Box<dyn RenderFeature>> = vec![
            Box::new(env),
            Box::new(lighting),
            Box::new(MaterialFeature::new(runtime.clone())),
        ];
        features.extend(extra(&runtime));
        if reverse {
            features.reverse();
        }
        for feature in features {
            r.add_feature(feature).expect("feature");
        }
        let capture = Capture::default();
        r.add_feature(Box::new(capture.clone())).expect("capture");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        handle.set_fog(FogSettings {
            enabled: false,
            ..FogSettings::default()
        });
        Some(Self {
            r,
            env: handle,
            lighting: lights,
            runtime,
            capture,
            cube,
            seconds: 0.0,
        })
    }

    fn plain(&mut self, params: MaterialParams) -> MaterialId {
        self.r.scene_mut().add_material(params)
    }

    fn add_box(&mut self, centre: WorldPos, size: Vec3, material: MaterialId) {
        self.add_flagged(self.cube, centre, size, material, 0);
    }

    fn add_flagged(
        &mut self,
        geometry: GeometryId,
        centre: WorldPos,
        size: Vec3,
        material: MaterialId,
        flags: u32,
    ) -> euc_renderer::InstanceId {
        let mut desc = InstanceDesc::new(geometry, centre);
        desc.scale = size;
        desc.material = material;
        desc.flags |= flags;
        self.r.scene_mut().spawn(desc).expect("instance")
    }

    /// A plane of `material` at height 0, `size` metres across, centred on `(x, z)`.
    fn add_floor(&mut self, x: f64, z: f64, size: f32, material: MaterialId) {
        self.add_box(at(x, -0.5, z), Vec3::new(size, 1.0, size), material);
    }

    fn add_material(&mut self, material: Material) -> MaterialId {
        let name = material.name.clone();
        let mut rt = self.runtime.lock().unwrap();
        rt.add_material(material).expect("material");
        rt.add_instance(
            self.r.scene_mut(),
            MaterialInstance::new(format!("{name}.i"), name),
        )
        .expect("material instance")
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert_eq!(used, [key.to_string()]);
    }

    fn debug_view(&mut self, name: &str) {
        self.set("r.env.debug_view", SettingValue::Text(name.into()));
    }

    fn frame(&mut self, views: &[View]) -> FrameReport {
        self.r
            .render(&FrameInput {
                views,
                time: self.seconds,
            })
            .expect("frame")
            .clone()
    }

    /// Two frames of `view` with every material compiled; the second is read.
    fn settle(&mut self, view: &View) -> Frame {
        let one = std::slice::from_ref(view);
        self.frame(one);
        self.runtime
            .lock()
            .unwrap()
            .wait_idle(Duration::from_secs(300));
        self.frame(one);
        self.frame(one);
        self.read(view.id)
    }

    fn read(&self, view: ViewId) -> Frame {
        let copies = self.capture.0.lock().unwrap();
        let data: Vec<_> = CAPTURED
            .iter()
            .map(|name| {
                let (texture, _) = copies[&(view, *name)];
                self.r.device().read_texture(texture, 0, 0).expect("read")
            })
            .collect();
        let floats = |i: usize| data[i].to_f32().expect("texels");
        Frame {
            albedo: data[0].bytes.as_chunks::<4>().0.to_vec(),
            normal: floats(1),
            depth: data[5]
                .bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
            hdr: floats(6),
            bytes: data.into_iter().map(|d| d.bytes).collect(),
        }
    }

    fn rows(&self) -> u64 {
        self.r
            .feature_counters(EnvironmentFeature::NAME)
            .into_iter()
            .find(|(name, _)| *name == "env.wetness_rows")
            .expect("the counter")
            .1
    }

    fn no_errors(&self) {
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }
}

/// Whether any of the surface pass's three passes ran in `view`.
fn wetted(report: &FrameReport, view: ViewId) -> bool {
    [SURFACE_COPY_PASS, SURFACE_WEATHER_PASS, WETNESS_DEBUG_PASS]
        .iter()
        .any(|p| report.passes.contains(&format!("view{}/{p}", view.0)))
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// Straight down on `(x, z)` from 100 m, `extent` metres across.
fn from_above(x: f64, z: f64, extent: f32) -> View {
    let mut view = View::perspective(ViewId(0), at(x, 100.0, z), 1.0, SIZE, SIZE);
    view.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    view.projection = Projection::Orthographic {
        height: extent,
        near: 0.1,
        far: 200.0,
    };
    view
}

/// Where pixel `(x, y)`'s centre meets the ground at height 0, in world metres.
fn ground_at(view: &View, x: u32, y: u32) -> Option<[f64; 2]> {
    let eye = view.position;
    let inv = view.view_proj(eye).inverse().expect("invertible");
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let point = |z: f32| {
        let h = inv.mul_vec4(Vec4::new(ndc_x, ndc_y, z, 1.0));
        [h.x / h.w, h.y / h.w, h.z / h.w].map(f64::from)
    };
    // Reverse-Z: 1 is the near plane.
    let (a, b) = (point(1.0), point(0.5));
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    if d[1] >= 0.0 {
        return None;
    }
    let t = (-eye.0.y - a[1]) / d[1];
    Some([eye.0.x + a[0] + d[0] * t, eye.0.z + a[2] + d[2] * t])
}

// ----- the world -----

fn soaked(wetness: f32, puddle: f32, snow_m: f32) -> SurfaceSample {
    SurfaceSample {
        wetness,
        puddle,
        snow_m,
        ..SurfaceSample::default()
    }
}

/// A world with the weather grid of `desc` and each region's surface from `ground`.
fn world_of(desc: WeatherGridDesc, ground: impl Fn(u32) -> SurfaceSample) -> World {
    modelled(SurfaceWetness::default(), desc, ground)
}

/// The same, wetted by a model of the test's own.
fn modelled(
    mut wetness: SurfaceWetness,
    desc: WeatherGridDesc,
    ground: impl Fn(u32) -> SurfaceSample,
) -> World {
    let grid = WeatherGrid::new(desc, ClimateProfile::temperate()).unwrap();
    // The first update takes the grid's layout; nothing has fallen yet.
    wetness.update(&grid, WetnessDrivers::default());
    for id in 0..grid.region_count() {
        wetness.set_region(RegionId(id), ground(id));
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(grid);
    world.insert_resource(wetness);
    world
}

/// One region with the same ground everywhere, the clipmap on `eye` and filled.
fn even_world(ground: SurfaceSample, eye: WorldPos) -> World {
    let mut world = world_of(WeatherGridDesc::default(), |_| ground);
    follow_wetness(&mut world, eye);
    refresh(&mut world, 768);
    world
}

/// `mm` an hour falling everywhere at `celsius` from now on.
fn falls(world: &mut World, mm: f32, celsius: f32) {
    let state = WeatherState {
        temperature_c: celsius,
        precip_mm_per_h: mm,
        ..WeatherState::default()
    };
    let grid = world.resource_mut::<WeatherGrid>().expect("grid");
    // The last of a rank wins.
    grid.push_override(WeatherOverride::world(1, state));
}

/// What the weather tick does to the clipmap: exposed texels, then `rows` rows.
fn refresh(world: &mut World, rows: u32) {
    let mut clipmap = world.remove_resource::<WetnessClipmap>().expect("clipmap");
    clipmap.refresh(
        world.resource::<SurfaceWetness>().expect("wetness"),
        world.resource::<ShelterMap>(),
        rows,
    );
    world.insert_resource(clipmap);
}

fn set_ground(world: &mut World, ground: impl Fn(u32) -> SurfaceSample) {
    let regions = world
        .resource::<WeatherGrid>()
        .expect("grid")
        .region_count();
    let wetness = world.resource_mut::<SurfaceWetness>().expect("wetness");
    for id in 0..regions {
        wetness.set_region(RegionId(id), ground(id));
    }
}

/// A small seeded stream (splitmix64), in 0..1.
fn random(seed: u64) -> f32 {
    let mut z = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 40) as f32 / 16_777_216.0
}

/// The clipmap as the GPU should read it: its levels, copied, and the open-sky bytes.
struct Reference {
    levels: Vec<([i64; 2], Vec<[u8; 4]>)>,
    open_sky: [f64; 3],
}

/// What a point reads.
struct Read {
    value: [f64; 3],
    /// The finest level that holds it, and whether that level alone answers.
    level: Option<usize>,
    alone: bool,
    /// How far the point is from an edge of that level's texel, in metres.
    edge_m: f64,
    /// Whether the texel lies past the torus's seam on x or z.
    wrapped: bool,
}

impl Reference {
    fn new(world: &World, eye: WorldPos) -> Self {
        let clipmap = world.resource::<WetnessClipmap>().expect("clipmap");
        let wetness = world.resource::<SurfaceWetness>().expect("wetness");
        let sky = wetness.sample_coarse(eye);
        let cap = wetness.model().snow_cap_m;
        Self {
            levels: (0..CLIPMAP_LEVELS)
                .map(|i| {
                    let level = clipmap.level(i).expect("level");
                    (level.min_texel, level.texels.to_vec())
                })
                .collect(),
            open_sky: [sky.wetness, sky.puddle, sky.snow_m / cap]
                .map(|v| f64::from((v * 255.0).round()) / 255.0),
        }
    }

    fn at(&self, [x, z]: [f64; 2]) -> Read {
        let side = i64::from(CLIPMAP_SIDE);
        let mut read = Read {
            value: self.open_sky,
            level: None,
            alone: true,
            edge_m: f64::MAX,
            wrapped: false,
        };
        for (index, ((min, texels), texel_m)) in
            self.levels.iter().zip(CLIPMAP_TEXEL_M).enumerate().rev()
        {
            let u = [x / texel_m, z / texel_m];
            let t = u.map(|v| v.floor() as i64);
            if (0..2).any(|a| t[a] < min[a] || t[a] >= min[a] + side) {
                continue;
            }
            let row = t[1].rem_euclid(side) * side;
            let texel = texels[(row + t[0].rem_euclid(side)) as usize];
            let value = [texel[0], texel[1], texel[2]].map(|b| f64::from(b) / 255.0);
            let from = [u[0] - min[0] as f64, u[1] - min[1] as f64];
            let near = from
                .iter()
                .flat_map(|f| [*f, side as f64 - f])
                .fold(f64::MAX, f64::min);
            let share = (near / 8.0).min(1.0);
            for (held, value) in read.value.iter_mut().zip(value) {
                *held += (value - *held) * share;
            }
            read.level = Some(index);
            read.alone = share >= 1.0;
            read.edge_m = u
                .iter()
                .map(|v| (v - v.round()).abs() * texel_m)
                .fold(f64::MAX, f64::min);
            read.wrapped = (0..2).any(|a| t[a].rem_euclid(side) < min[a].rem_euclid(side));
        }
        read
    }
}

// ----- graphs -----

/// A constant material of `domain`: `base`, `roughness`, metallic 0.
fn flat_graph(domain: MaterialDomain, base: [f32; 3], roughness: f32) -> MaterialGraph {
    let mut g = MaterialGraph::new(domain);
    let mut output = |value: &[f32], name: &str| {
        let c = g.add(NodeOp::Constant {
            value: value.to_vec(),
        });
        g.connect_output(c, "out", name);
    };
    output(&base, "base_color");
    output(&[roughness], "roughness");
    output(&[0.0], "metallic");
    if domain == MaterialDomain::Decal {
        output(&[1.0], "opacity");
    }
    g
}

/// The tile of the grid's cell just east and south of the origin, flat at height 0.
fn flat_tile(grid: &GridDesc, layer: TerrainLayerId) -> HeightfieldTile {
    let cell = CellId::from_world(at(1.0, 0.0, 1.0), 0, grid);
    let n = 129usize;
    let mut weights = vec![[0u8; 4]; 2 * n * n];
    weights[..n * n].fill([255, 0, 0, 0]);
    HeightfieldTile::new(TileParts {
        cell,
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -5,
        height_offset_steps: -64 * 32,
        heights: vec![64 * 32; n * n],
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights,
        layer_ids: vec![layer],
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .expect("tile")
}

// ----- tests -----

#[test]
fn a_dry_world_draws_the_same_bits() {
    let eye = at(3.0, 4.0, 5.0);
    let view = camera(eye, at(0.0, 0.0, -2.0));
    let shoot = |world: Option<World>, on: bool| {
        let mut rig = Rig::new()?;
        let floor = rig.plain(MaterialParams::default());
        rig.add_floor(0.0, 0.0, 200.0, floor);
        rig.add_box(at(0.0, 1.0, -2.0), Vec3::new(1.0, 2.0, 1.0), floor);
        rig.env.set_surface_weather(on);
        let mut report = FrameReport::default();
        for _ in 0..4 {
            if let Some(world) = &world {
                rig.r.extract(world);
            }
            report = rig.frame(std::slice::from_ref(&view));
        }
        rig.no_errors();
        let bytes = rig.r.device().labelled_bytes("env.wetness");
        Some((rig.read(view.id), report, bytes))
    };
    let Some((base, plain, _)) = shoot(None, true) else {
        return;
    };
    assert!(!wetted(&plain, view.id));
    let no_clipmap = world_of(WeatherGridDesc::default(), |_| soaked(1.0, 1.0, 1.0));
    let cases = [
        ("no clipmap", no_clipmap, true),
        (
            "an all-zero clipmap",
            even_world(soaked(0.0, 0.0, 0.0), eye),
            true,
        ),
        (
            "the handle off",
            even_world(soaked(1.0, 1.0, 1.0), eye),
            false,
        ),
    ];
    for (name, world, on) in cases {
        let (frame, report, bytes) = shoot(Some(world), on).unwrap();
        for (target, (a, b)) in CAPTURED.iter().zip(base.bytes.iter().zip(&frame.bytes)) {
            assert!(a == b, "{name}: {target} changed");
        }
        assert_eq!(report.passes, plain.passes, "{name}: the same passes");
        assert_eq!(bytes, 0, "{name}: no texture and no uniform");
    }
    // The comparison sees a change: the same world with the handle on does change it.
    let wet = even_world(soaked(1.0, 1.0, 0.0), eye);
    let (frame, report, bytes) = shoot(Some(wet), true).unwrap();
    assert!(wetted(&report, view.id));
    assert_ne!(base.target(GBUFFER_ALBEDO), frame.target(GBUFFER_ALBEDO));
    assert_ne!(base.target(SCENE_HDR), frame.target(SCENE_HDR));
    assert!(bytes >= 3 * 256 * 256 * 4, "{bytes} bytes");
}

#[test]
fn every_kind_of_surface_gets_wet() {
    let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let mut ground = Terrain::new(grid);
    let layer = TerrainLayerId(3);
    ground.insert_tile(flat_tile(&grid, layer)).unwrap();
    ground
        .set_layers(vec![TerrainLayer {
            roughness: 0.95,
            ..TerrainLayer::new(layer, "blue", [0.1, 0.15, 0.7])
        }])
        .unwrap();
    let terrain = |runtime: &SharedRuntime| -> Vec<Box<dyn RenderFeature>> {
        let mut feature = TerrainFeature::new(
            runtime.clone(),
            TerrainRenderConfig {
                pool_slots: 32,
                ..TerrainRenderConfig::default()
            },
        );
        feature.sync(&ground);
        vec![Box::new(feature)]
    };
    let Some(mut rig) = Rig::with(&terrain, false) else {
        return;
    };
    let red = rig.add_material(Material::new(
        "floor",
        flat_graph(MaterialDomain::Surface, [0.7, 0.2, 0.1], 0.9),
    ));
    // The graph floor west of x = 0, the terrain tile east of it.
    rig.add_box(at(-10.0, -0.5, 8.0), Vec3::new(20.0, 1.0, 20.0), red);
    let mut decal = Material::new(
        "decal",
        flat_graph(MaterialDomain::Decal, [0.1, 0.6, 0.15], 0.7),
    );
    decal.decal.channels = DecalChannels::ALL;
    let green = rig.add_material(decal);
    let down = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
    let mut desc = DecalDesc::new(green, at(-2.0, 0.0, 8.0), down);
    desc.size_m = Vec3::new(2.5, 2.5, 1.0);
    rig.runtime.lock().unwrap().decals().add(desc).unwrap();
    let eye = at(0.0, 8.0, 8.0);
    let view = from_above(0.0, 8.0, 8.0);
    let dry = rig.settle(&view);
    // Wetness alone, short of soaked, so both the film's halves are used.
    let world = even_world(soaked(0.8, 0.0, 0.0), eye);
    rig.r.extract(&world);
    let wet = rig.settle(&view);
    rig.no_errors();
    let w = SurfaceWeather {
        wetness: 204.0 / 255.0,
        ..SurfaceWeather::default()
    };
    let (mut counts, mut worst) = ([0; 3], (0.0f32, 0.0f32));
    for i in 0..(SIZE * SIZE) as usize {
        assert!(dry.depth[i] > 0.0);
        let before = dry.pixel(i);
        let [r, g, b] = before.albedo;
        let kind = if r > g && r > b {
            0
        } else if b > g {
            1
        } else {
            2
        };
        counts[kind] += 1;
        let all = SurfaceTakes::default();
        let want = env_snow(env_wetness(before, all, w, 0.4, [0.0; 2]), all, w, [0.0; 2]);
        assert!(want.albedo[0] < before.albedo[0]);
        let off = wet.holds(i, want);
        worst = (worst.0.max(off.0), worst.1.max(off.1));
    }
    println!(
        "graph, terrain, decal pixels {counts:?}; worst albedo {:.3}/255, roughness {:.6}",
        worst.0, worst.1
    );
    assert!(counts.iter().all(|n| *n > 200), "{counts:?}");
}

/// Shelter masks with a capacity of their own at every texel over 4 km about `(x, z)`: 2 m
/// texels whose 32 m blocks differ too, so every level's texels do.
fn rough_shelter(grid: &GridDesc, x: f64, z: f64) -> ShelterMap {
    let mut map = ShelterMap::new(*grid);
    let half = 9;
    for cz in -half..half {
        for cx in -half..half {
            let pos = at(
                x + (f64::from(cx) + 0.5) * 256.0,
                0.0,
                z + (f64::from(cz) + 0.5) * 256.0,
            );
            let cell = CellId::from_world(pos, 0, grid);
            let mut mask = ShelterMask::open(cell, 2.0, 128);
            for (i, capacity) in mask.puddle_capacity.iter_mut().enumerate() {
                let (tx, tz) = (i % 128, i / 128);
                let block = random(cell.to_bits() ^ ((tz / 8 * 16 + tx / 8) as u64) << 40);
                let texel = random(cell.to_bits() ^ (i as u64) << 24 ^ 7);
                *capacity = (255.0 * (0.7 * block + 0.3 * texel)) as u8;
            }
            map.insert(mask).expect("mask");
        }
    }
    map
}

#[test]
fn the_gpu_reads_the_texel_the_cpu_wrote() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.debug_view("wetness");
    let floor = rig.plain(MaterialParams::default());
    let grid = GridDesc::new(256.0, 4, 10, 64.0).unwrap();
    // 100 regions of 2 km a side, no two alike.
    let desc = WeatherGridDesc::centred(100, 100, 2_000, 1);
    let ground = |id: u32| {
        let of = |salt: u64| random(u64::from(id) << 8 ^ salt);
        // Puddles stand only on soaked ground.
        if (id ^ (id / 100)).is_multiple_of(2) {
            soaked(1.0, 0.5 + 0.5 * of(2), of(3))
        } else {
            soaked(0.8 * of(1), 0.0, of(3))
        }
    };
    // Points alone on a level, points on it past the seam, by place and level.
    let mut points = [[0usize; 2]; CLIPMAP_LEVELS];
    let (mut blended, mut worst) = (0, 0.0f64);
    for (x, z) in [
        (40.3, 25.8),
        (-731.4, -1_290.6),
        (90_000.7, -90_000.2),
        (-89_870.1, 63_333.3),
    ] {
        rig.add_floor(x, z, 6_000.0, floor);
        let eye = at(x, 100.0, z);
        let mut world = world_of(desc, ground);
        world.insert_resource(rough_shelter(&grid, x, z));
        follow_wetness(&mut world, eye);
        refresh(&mut world, 768);
        // Off drops what was held of the last place's world.
        rig.env.set_surface_weather(false);
        rig.r.extract(&world);
        rig.env.set_surface_weather(true);
        let want = Reference::new(&world, eye);
        for extent in [230.0, 1_000.0, 4_400.0] {
            let view = from_above(x, z, extent);
            // The open-sky sample is taken at the eye of the frame before.
            for _ in 0..2 {
                rig.r.extract(&world);
                rig.frame(std::slice::from_ref(&view));
            }
            let got = rig.read(view.id);
            for i in 0..SIZE * SIZE {
                let p = ground_at(&view, i % SIZE, i / SIZE).expect("ground");
                let read = want.at(p);
                // A pixel on a texel's edge may fall either side of it.
                if read.edge_m < 0.02 {
                    continue;
                }
                let hdr = got.hdr[i as usize];
                for (c, value) in read.value.iter().enumerate() {
                    let off = (f64::from(hdr[c]) - value).abs();
                    worst = worst.max(off);
                    assert!(
                        off <= 1.0 / 255.0,
                        "channel {c} at {p:?}, level {:?}: {hdr:?} for {:?}",
                        read.level,
                        read.value
                    );
                }
                match read.level {
                    Some(level) if read.alone => {
                        points[level][usize::from(read.wrapped)] += 1;
                    }
                    _ => blended += 1,
                }
            }
        }
    }
    rig.no_errors();
    println!(
        "points a level [before the seam, past it]: {points:?}, {blended} blended or past the \
         last level, worst {worst:.6}"
    );
    let total: usize = points.iter().flatten().sum();
    assert!(total >= 1_000, "{total} points");
    assert!(points.iter().flatten().all(|n| *n >= 50), "{points:?}");
}

#[test]
fn a_moved_clipmap_never_shows_another_place() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    rig.debug_view("wetness");
    let floor = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 6_000.0, floor);
    let grid = GridDesc::new(256.0, 4, 10, 64.0).unwrap();
    let mut world = world_of(WeatherGridDesc::centred(4, 4, 2_000, 1), |id| {
        soaked(1.0, 0.6 + 0.02 * id as f32, 0.0)
    });
    world.insert_resource(rough_shelter(&grid, 0.0, 0.0));
    follow_wetness(&mut world, at(0.0, 2.0, 0.0));
    refresh(&mut world, 768);
    // The camera stays while the clipmap moves under it.
    let view = from_above(60.0, -40.0, 420.0);
    let shoot = |rig: &mut Rig, world: &World| {
        for _ in 0..2 {
            rig.r.extract(world);
            rig.frame(std::slice::from_ref(&view));
        }
        rig.read(view.id)
    };
    let matches = |frame: &Frame, want: &Reference| {
        let (mut fine, mut checked) = (0, 0);
        for i in 0..SIZE * SIZE {
            let p = ground_at(&view, i % SIZE, i / SIZE).expect("ground");
            let read = want.at(p);
            if read.edge_m < 0.01 {
                continue;
            }
            checked += 1;
            fine += usize::from(read.level == Some(0));
            for (c, value) in read.value.iter().enumerate() {
                let got = f64::from(frame.hdr[i as usize][c]);
                assert!(
                    (got - value).abs() <= 1.0 / 255.0,
                    "{p:?}: {got} for {value}"
                );
            }
        }
        (fine, checked)
    };
    let before = shoot(&mut rig, &world);
    let old = Reference::new(&world, view.position);
    let first = matches(&before, &old);
    follow_wetness(&mut world, at(100.0, 2.0, -90.0));
    let moved = Reference::new(&world, view.position);
    assert_ne!(old.levels[0].0, moved.levels[0].0, "the finest level moved");
    let rows = rig.rows();
    let held = shoot(&mut rig, &world);
    assert_eq!(rig.rows(), rows, "nothing to upload before the refresh");
    for (name, (a, b)) in CAPTURED.iter().zip(before.bytes.iter().zip(&held.bytes)) {
        if *name == SCENE_HDR || *name == GBUFFER_ALBEDO || *name == GBUFFER_NORMAL {
            assert!(a == b, "{name}: the old picture stays until the refresh");
        }
    }
    refresh(&mut world, 0);
    let after = shoot(&mut rig, &world);
    let new = Reference::new(&world, view.position);
    let second = matches(&after, &new);
    // The points the move brought into the finest level show their own texels, not those the
    // toroidal slots held before.
    let stale = Reference {
        levels: vec![
            (new.levels[0].0, old.levels[0].1.clone()),
            new.levels[1].clone(),
            new.levels[2].clone(),
        ],
        open_sky: new.open_sky,
    };
    let differ = (0..SIZE * SIZE)
        .filter(|i| {
            let p = ground_at(&view, i % SIZE, i / SIZE).unwrap();
            (stale.at(p).value[1] - new.at(p).value[1]).abs() > 0.02
        })
        .count();
    println!("finest and all points: {first:?} before, {second:?} after; {differ} would be stale");
    assert!(differ > 300, "{differ} points would show another place");
    rig.no_errors();
}

#[test]
fn only_changed_rows_upload() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let eye = at(0.0, 2.0, 0.0);
    let view = camera(eye, at(0.0, 0.0, -4.0));
    let one = std::slice::from_ref(&view);
    let mut world = even_world(soaked(0.5, 0.0, 0.0), eye);
    let step = |rig: &mut Rig, world: &World| {
        let before = rig.rows();
        rig.r.extract(world);
        rig.frame(one);
        rig.rows() - before
    };
    assert_eq!(step(&mut rig, &world), 768, "the first upload is whole");
    assert_eq!(step(&mut rig, &world), 0, "a still clipmap uploads none");
    refresh(&mut world, 26);
    assert_eq!(step(&mut rig, &world), 0, "refreshed to the same values");
    set_ground(&mut world, |_| soaked(0.7, 0.0, 0.0));
    refresh(&mut world, 26);
    assert_eq!(step(&mut rig, &world), 26, "26 changed rows");
    assert_eq!(step(&mut rig, &world), 0);
    refresh(&mut world, 26);
    refresh(&mut world, 26);
    assert_eq!(step(&mut rig, &world), 52, "what two ticks changed");
    // Dry again: the pass stops, and the texture keeps up with what dried.
    set_ground(&mut world, |_| soaked(0.0, 0.0, 0.0));
    refresh(&mut world, 768);
    assert_eq!(step(&mut rig, &world), 768);
    assert!(!wetted(&rig.frame(one), view.id));
    rig.no_errors();
}

#[test]
fn the_puddle_byte_is_final() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let floor = rig.plain(MaterialParams {
        roughness: 0.9,
        ..MaterialParams::default()
    });
    rig.add_floor(0.0, 0.0, 100.0, floor);
    let threshold = 0.3;
    rig.env.set_puddle_threshold(threshold);
    let eye = at(0.0, 100.0, 0.0);
    let grid = GridDesc::new(64.0, 3, 6, 64.0).unwrap();
    let mut shelter = ShelterMap::new(grid);
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let cell = CellId::from_world(at(x, 0.0, z), 0, &grid);
        let mut mask = ShelterMask::open(cell, 1.0, 64);
        mask.puddle_capacity.fill(128);
        shelter.insert(mask).unwrap();
    }
    let mut world = world_of(WeatherGridDesc::default(), |_| soaked(1.0, 1.0, 0.0));
    world.insert_resource(shelter);
    follow_wetness(&mut world, eye);
    refresh(&mut world, 768);
    let view = from_above(0.0, 0.0, 12.0);
    let dry = rig.settle(&view);
    rig.r.extract(&world);
    let wet = rig.settle(&view);
    let byte = 128.0 / 255.0;
    let of = |i: u32, puddle: f32| {
        let p = ground_at(&view, i % SIZE, i / SIZE).unwrap();
        let w = SurfaceWeather {
            wetness: 1.0,
            puddle,
            snow: 0.0,
        };
        env_wetness(
            dry.pixel(i as usize),
            SurfaceTakes::default(),
            w,
            threshold,
            p,
        )
        .roughness
    };
    let (mut told_apart, mut worst) = (0, 0.0f32);
    for i in 0..SIZE * SIZE {
        let got = wet.normal[i as usize][2];
        let (once, twice) = (of(i, byte), of(i, byte * byte));
        worst = worst.max((got - once).abs());
        assert!((got - once).abs() < 0.01, "{i}: {got} for {once} ({twice})");
        told_apart += usize::from((once - twice).abs() > 0.1);
    }
    println!("{told_apart} pixels tell 128/255 from its square; worst roughness off {worst:.5}");
    assert!(told_apart > 1_000, "{told_apart}");
    rig.no_errors();
}

#[test]
fn eyes_and_sky_are_left_alone() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let mut graph = flat_graph(MaterialDomain::Surface, [0.8, 0.5, 0.4], 0.6);
    graph.shading_model = ShadingModelId(euc_char_render::eye_shading_model().id);
    let eye_white = rig.add_material(Material::new("eye", graph));
    let floor = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 40.0, floor);
    rig.add_box(at(0.0, 1.0, -3.0), Vec3::new(1.5, 2.0, 1.0), eye_white);
    let eye = at(0.0, 2.0, 2.0);
    let view = camera(eye, at(0.0, 1.5, -3.0));
    let dry = rig.settle(&view);
    rig.r.extract(&even_world(soaked(1.0, 1.0, 1.0), eye));
    let wet = rig.settle(&view);
    let emissive: Vec<f32> = dry
        .target(GBUFFER_EMISSIVE)
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| f32::from(u16::from_le_bytes([p[6], p[7]])))
        .collect();
    let mut counts = [0; 3];
    for (i, model) in emissive.iter().enumerate() {
        let same = dry.albedo[i] == wet.albedo[i]
            && dry.normal[i].map(f32::to_bits) == wet.normal[i].map(f32::to_bits);
        let kind = if dry.depth[i] <= 0.0 {
            0
        } else if *model != 0.0 {
            1
        } else {
            2
        };
        counts[kind] += 1;
        assert_eq!(same, kind != 2, "pixel {i} of kind {kind}");
    }
    println!("sky, eye, standard pixels: {counts:?}");
    assert!(counts.iter().all(|n| *n > 200), "{counts:?}");
    rig.no_errors();
}

// ----- falling rain (ENV-47) -----

/// Straight down on `(x, z)` from `y`, near enough for the rings to show: 0.6 m across.
fn close_above(x: f64, y: f64, z: f64) -> View {
    let mut view = from_above(x, z, 0.6);
    view.position = at(x, y, z);
    view
}

#[test]
fn no_rain_no_rings() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let grey = rig.plain(MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 0.8,
        ..MaterialParams::default()
    });
    rig.add_floor(0.0, 0.0, 20.0, grey);
    // A wall, a wall that moves, and the floor between them.
    rig.add_box(at(0.0, 1.0, -1.0), Vec3::new(4.0, 2.0, 1.0), grey);
    let cube = rig.cube;
    rig.add_flagged(
        cube,
        at(2.0, 1.0, 1.0),
        Vec3::new(1.0, 2.0, 1.0),
        grey,
        FLAG_MOVES,
    );
    let views = [
        close_above(-1.0, 1.0, 1.0),
        camera(at(0.0, 1.0, 0.2), at(0.0, 1.0, -0.5)),
        camera(at(2.0, 1.0, 2.2), at(2.0, 1.0, 1.5)),
    ];
    let mut shoot = |view: &View, mm: f32, celsius: f32, seconds: f32| {
        let mut world = even_world(soaked(1.0, 1.0, 0.0), view.position);
        falls(&mut world, mm, celsius);
        rig.seconds = seconds;
        rig.r.extract(&world);
        let frame = rig.settle(view);
        rig.no_errors();
        frame
    };
    let changed = |a: &Frame, b: &Frame| (0..a.depth.len()).filter(|i| !a.same(b, *i)).count();
    let mut raining = Vec::new();
    for view in &views {
        let still = shoot(view, 0.0, 12.0, 10.0);
        // Time alone moves nothing, and neither does snow that falls.
        for (mm, celsius, seconds) in [(0.0, 12.0, 25.3), (20.0, -5.0, 25.3)] {
            let other = shoot(view, mm, celsius, seconds);
            assert_eq!(changed(&still, &other), 0, "{mm} mm/h at {celsius} C");
        }
        let rain = [10.0, 10.4].map(|s| shoot(view, 50.0, 12.0, s));
        raining.push((changed(&still, &rain[0]), changed(&rain[0], &rain[1])));
    }
    println!("pixels the rain changes, and that move in 0.4 s: {raining:?}");
    let all = (SIZE * SIZE) as usize;
    for (rains, moves) in &raining[..2] {
        assert!(*rains > all / 10 && *moves > all / 10, "{raining:?}");
    }
    assert_eq!(raining[2], (0, 0), "what moves carries no runs");
}

/// The clipmap's bytes are shares of the model's cap: the same metres of snow look the same under
/// any cap.
#[test]
fn snow_is_as_deep_as_its_metres() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let grey = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 20.0, grey);
    let slope = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 0.35);
    let cube = rig.cube;
    let mut desc = InstanceDesc::new(cube, at(0.0, 0.0, 0.0));
    (desc.rotation, desc.scale) = (slope, Vec3::new(3.0, 1.0, 3.0));
    desc.material = grey;
    rig.r.scene_mut().spawn(desc).expect("instance");
    let view = camera(at(0.0, 5.0, 4.0), at(0.0, 0.0, 0.0));
    let mut shoot = |snow_m: f32, snow_cap_m: f32| {
        let model = WetnessModel {
            snow_cap_m,
            ..WetnessModel::default()
        };
        let desc = WeatherGridDesc::default();
        let mut world = modelled(SurfaceWetness::new(model), desc, |_| {
            soaked(1.0, 0.0, snow_m)
        });
        follow_wetness(&mut world, view.position);
        refresh(&mut world, 768);
        rig.r.extract(&world);
        let frame = rig.settle(&view);
        rig.no_errors();
        frame
    };
    // A whole byte under either cap.
    let snow_m = 15.0 / 255.0;
    let [metre, quarter, deeper] =
        [(snow_m, 1.0), (snow_m, 0.25), (4.0 * snow_m, 1.0)].map(|(m, cap)| shoot(m, cap));
    let unlike = |a: &Frame, b: &Frame| (0..a.depth.len()).filter(|i| !a.same(b, *i)).count();
    assert_eq!(unlike(&metre, &quarter), 0);
    let differs = unlike(&metre, &deeper);
    assert!(differs * 10 > metre.depth.len(), "{differs} pixels");
}

/// Drops fall in the frame's time, whatever the world's clock does, and the pattern comes round.
#[test]
fn rain_falls_at_any_time_scale() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let grey = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 20.0, grey);
    let view = close_above(0.0, 1.0, 0.0);
    let mut shoot = |clock: Option<(f64, f64)>, seconds: f32| {
        let mut world = even_world(soaked(1.0, 1.0, 0.0), view.position);
        falls(&mut world, 50.0, 12.0);
        if let Some((game_s, scale)) = clock {
            world.insert_resource(WorldClock::new(game_s, scale));
        }
        rig.r.extract(&world);
        rig.seconds = seconds;
        let frame = rig.settle(&view);
        rig.no_errors();
        frame
    };
    let unlike = |a: &Frame, b: &Frame| (0..a.depth.len()).filter(|i| !a.same(b, *i)).count();
    let first = shoot(None, 10.0);
    for clock in [(0.0, 0.0), (500.3, 1.0), (86_000.0, 120.0)] {
        assert_eq!(unlike(&first, &shoot(Some(clock), 10.0)), 0, "{clock:?}");
    }
    let moved = unlike(&first, &shoot(Some((500.3, 0.0)), 10.4));
    assert!(moved * 10 > first.depth.len(), "{moved} pixels moved");
    // 168 s on, by the frame's own `f32`.
    assert_eq!(unlike(&first, &shoot(None, 178.0)), 0);
}

#[test]
fn under_a_roof_nothing_rings() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let grey = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 20.0, grey);
    // A roof 3 m up over the west half, with puddles left under it.
    rig.add_box(at(-4.0, 3.1, 0.0), Vec3::new(8.0, 0.2, 8.0), grey);
    let view = close_above(0.0, 2.5, 0.0);
    let mut shoot = |mm: f32, seconds: f32| {
        let mut world = even_world(soaked(1.0, 1.0, 0.0), view.position);
        falls(&mut world, mm, 12.0);
        rig.seconds = seconds;
        rig.r.extract(&world);
        let frame = rig.settle(&view);
        rig.no_errors();
        frame
    };
    let still = shoot(0.0, 10.0);
    let (mut open, mut rings) = (0, 0);
    for seconds in [10.0, 10.5, 11.1] {
        let rain = shoot(50.0, seconds);
        for i in 0..still.depth.len() {
            let [x, _] = ground_at(&view, i as u32 % SIZE, i as u32 / SIZE).unwrap();
            if x < -0.125 {
                assert!(rain.same(&still, i), "a ring at x {x} under the roof");
            } else if x > 0.125 {
                open += 1;
                rings += usize::from(!rain.same(&still, i));
            }
        }
    }
    println!("{rings} of {open} open pixels ring");
    assert!(rings * 10 > open);
}

// ----- what a surface takes (ENV-35) -----

/// Five 1.6 m strips of ground side by side along x, one a material, seen from above.
fn strips(rig: &mut Rig, materials: &[MaterialId]) -> View {
    for (k, material) in materials.iter().enumerate() {
        let x = -3.2 + 1.6 * k as f64;
        rig.add_box(at(x, -0.5, 0.0), Vec3::new(1.6, 1.0, 9.0), *material);
    }
    from_above(0.0, 0.0, 8.0)
}

/// The strip pixel `i` is well inside.
fn strip_of(view: &View, i: usize) -> Option<usize> {
    let i = i as u32;
    let x = (ground_at(view, i % SIZE, i / SIZE)?[0] + 4.0) / 1.6;
    (x.fract() > 0.15 && x.fract() < 0.85).then_some(x as usize)
}

const FORCED: MaterialWeather = MaterialWeather {
    porosity: None,
    wets: true,
    puddles: Some(true),
    snow: Some(true),
};

#[test]
fn what_a_default_material_takes_is_all_of_it() {
    let eye = at(3.0, 4.0, 5.0);
    let view = camera(eye, at(0.0, 0.0, -2.0));
    let shoot = |weather: MaterialWeather, ground: SurfaceSample| {
        let mut rig = Rig::new()?;
        let floor = rig.plain(MaterialParams::default());
        rig.r
            .scene_mut()
            .set_material_weather(floor, weather)
            .unwrap();
        rig.add_floor(0.0, 0.0, 200.0, floor);
        let mut graph = Material::new(
            "graph",
            flat_graph(MaterialDomain::Surface, [0.7, 0.2, 0.1], 0.9),
        );
        graph.weather = weather;
        let graph = rig.add_material(graph);
        assert_eq!(rig.r.scene().material_weather(graph), Some(weather));
        rig.add_box(at(0.0, 0.5, -2.0), Vec3::new(3.0, 1.0, 3.0), graph);
        rig.r.extract(&even_world(ground, eye));
        let frame = rig.settle(&view);
        rig.no_errors();
        Some(frame)
    };
    for ground in [
        soaked(0.7, 0.0, 0.0),
        soaked(1.0, 0.9, 0.0),
        soaked(1.0, 0.9, 0.03),
    ] {
        let Some(default) = shoot(MaterialWeather::default(), ground) else {
            return;
        };
        let forced = shoot(FORCED, ground).unwrap();
        for (name, (a, b)) in CAPTURED.iter().zip(default.bytes.iter().zip(&forced.bytes)) {
            assert!(a == b, "{ground:?}: {name}");
        }
    }
}

#[test]
fn a_material_says_what_it_takes() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let takes: Vec<MaterialWeather> = [Some(0.0), Some(0.5), Some(1.0), None, None]
        .into_iter()
        .enumerate()
        .map(|(k, porosity)| MaterialWeather {
            porosity,
            wets: k < 4,
            ..MaterialWeather::default()
        })
        .collect();
    let materials: Vec<MaterialId> = takes
        .iter()
        .map(|weather| {
            let id = rig.plain(MaterialParams {
                roughness: 0.9,
                ..MaterialParams::default()
            });
            let scene = rig.r.scene_mut();
            scene.set_material_weather(id, *weather).unwrap();
            id
        })
        .collect();
    let view = strips(&mut rig, &materials);
    let dry = rig.settle(&view);
    rig.r
        .extract(&even_world(soaked(1.0, 0.0, 0.0), view.position));
    let wet = rig.settle(&view);
    rig.no_errors();
    let w = SurfaceWeather {
        wetness: 1.0,
        ..SurfaceWeather::default()
    };
    let mut counts = [0; 5];
    for i in 0..(SIZE * SIZE) as usize {
        let Some(k) = strip_of(&view, i) else {
            continue;
        };
        counts[k] += 1;
        let before = dry.pixel(i);
        wet.holds(
            i,
            env_wetness(before, takes[k].takes(false), w, 0.4, [0.0; 2]),
        );
        if k == 4 {
            assert!(wet.same(&dry, i), "pixel {i} refuses water");
        }
    }
    assert!(counts.iter().all(|n| *n > 300), "{counts:?}");
}

#[test]
fn each_model_says_what_it_takes() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let game = ShadingModelDesc {
        id: 9,
        name: "game".into(),
        uses_metallic_slot: true,
        param_bits: 7,
        lit_from_behind: false,
        weather: ModelWeather::default(),
        extra_gbuffer_bytes: 0,
        wgsl: "fn game_direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, \
               roughness: f32, slot: f32, param: u32) -> vec3<f32> { return base; }"
            .into(),
        direct_entry: "game_direct".into(),
        resources: Vec::new(),
    };
    {
        let mut rt = rig.runtime.lock().unwrap();
        rt.register_shading_model(game.clone()).unwrap();
        rt.register_shading_model(euc_materials::leaf_shading_model())
            .unwrap();
    }
    let models = [
        euc_char_render::skin_shading_model(),
        euc_char_render::cloth_shading_model(),
        euc_materials::leaf_shading_model(),
        euc_char_render::eye_shading_model(),
        game,
    ];
    let materials: Vec<MaterialId> = models
        .iter()
        .map(|m| {
            let mut material = Material::new(
                m.name.clone(),
                flat_graph(MaterialDomain::Surface, [0.8, 0.5, 0.4], 0.6),
            );
            if m.name == "leaf" {
                material.light_through = 0.5;
            } else {
                material.graph.shading_model = ShadingModelId(m.id);
            }
            rig.add_material(material)
        })
        .collect();
    let view = strips(&mut rig, &materials);
    let dry = rig.settle(&view);
    for ground in [soaked(0.8, 1.0, 0.0), soaked(1.0, 1.0, 0.2)] {
        rig.r.extract(&even_world(ground, view.position));
        let wet = rig.settle(&view);
        rig.no_errors();
        let w = SurfaceWeather {
            wetness: ground.wetness,
            puddle: ground.puddle,
            // Over 5 cm of the metre, so the whole of it.
            snow: ground.snow_m,
        };
        let mut counts = [0; 5];
        for i in 0..(SIZE * SIZE) as usize {
            let Some(k) = strip_of(&view, i) else {
                continue;
            };
            counts[k] += 1;
            assert_eq!(dry.param(i).0, models[k].id, "{}", models[k].name);
            let want = env_model_weather(
                dry.pixel(i),
                models[k].weather,
                SurfaceTakes::default(),
                w,
                [0.0; 2],
            );
            wet.holds(i, want);
            let kept =
                |f: &Frame| [f.normal[i][0], f.normal[i][1], f.normal[i][3]].map(f32::to_bits);
            assert_eq!(kept(&wet), kept(&dry), "{}", models[k].name);
            assert_eq!(wet.same(&dry, i), k > 2, "{}", models[k].name);
        }
        assert!(counts.iter().all(|n| *n > 300), "{counts:?}");
        assert!(dry.target(GBUFFER_EMISSIVE) == wet.target(GBUFFER_EMISSIVE));
    }
}

#[test]
fn what_moves_takes_no_puddle_and_no_snow() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        Stands,
        Skinned,
        Flagged,
    }
    let view = from_above(0.0, 0.0, 6.0);
    let shoot = |kind: Kind, weather: MaterialWeather| {
        let mut rig = Rig::new()?;
        let id = rig.plain(MaterialParams {
            roughness: 0.9,
            ..MaterialParams::default()
        });
        let scene = rig.r.scene_mut();
        scene.set_material_weather(id, weather).unwrap();
        let mut mesh = MeshData::cube(0.5);
        if kind == Kind::Skinned {
            mesh.joints = vec![[0; 4]; mesh.positions.len()];
            mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
        }
        let device = rig.r.device().clone();
        let meshes = rig.r.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &mesh).unwrap();
        let geometry = meshes.single(mesh).unwrap();
        let flags = if kind == Kind::Flagged { FLAG_MOVES } else { 0 };
        let size = Vec3::new(8.0, 1.0, 8.0);
        let thing = rig.add_flagged(geometry, at(0.0, -0.5, 0.0), size, id, flags);
        if kind == Kind::Skinned {
            rig.r
                .scene_mut()
                .set_skin(thing, &[Mat4::IDENTITY])
                .unwrap();
        }
        let dry = rig.settle(&view);
        rig.r
            .extract(&even_world(soaked(1.0, 1.0, 0.2), view.position));
        let wet = rig.settle(&view);
        rig.no_errors();
        Some((dry, wet))
    };
    let Some((_, stands)) = shoot(Kind::Stands, MaterialWeather::default()) else {
        return;
    };
    let film = SurfaceWeather {
        wetness: 1.0,
        ..SurfaceWeather::default()
    };
    for kind in [Kind::Skinned, Kind::Flagged] {
        let (dry, wet) = shoot(kind, MaterialWeather::default()).unwrap();
        for i in 0..(SIZE * SIZE) as usize {
            assert!(dry.depth[i] > 0.0);
            let all = SurfaceTakes::default();
            wet.holds(i, env_wetness(dry.pixel(i), all, film, 0.4, [0.0; 2]));
            let xy = |f: &Frame| [f.normal[i][0], f.normal[i][1]].map(f32::to_bits);
            assert_eq!(xy(&wet), xy(&dry), "{kind:?}");
        }
        // Told to, it takes them as a box does.
        let (_, forced) = shoot(kind, FORCED).unwrap();
        for i in 0..(SIZE * SIZE) as usize {
            assert!(forced.same(&stands, i), "{kind:?} at {i}");
        }
    }
}

/// [`flat_tile`] with two layers in bands along x: the first alone, both alike, the second alone.
fn banded_tile(grid: &GridDesc, layers: [TerrainLayerId; 2]) -> HeightfieldTile {
    let cell = CellId::from_world(at(1.0, 0.0, 1.0), 0, grid);
    let n = 129usize;
    let mut weights = vec![[0u8; 4]; 2 * n * n];
    for (i, w) in weights[..n * n].iter_mut().enumerate() {
        *w = match i % n {
            0..=5 => [255, 0, 0, 0],
            6..=11 => [128, 128, 0, 0],
            _ => [0, 255, 0, 0],
        };
    }
    HeightfieldTile::new(TileParts {
        cell,
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -5,
        height_offset_steps: -64 * 32,
        heights: vec![64 * 32; n * n],
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights,
        layer_ids: layers.to_vec(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .expect("tile")
}

#[test]
fn terrain_layers_refuse_water_and_snow() {
    let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let mut ground = Terrain::new(grid);
    let ids = [TerrainLayerId(3), TerrainLayerId(4)];
    ground.insert_tile(banded_tile(&grid, ids)).unwrap();
    ground
        .set_layers(vec![
            TerrainLayer {
                accepts_wetness: false,
                ..TerrainLayer::new(ids[0], "no water", [0.5, 0.4, 0.3])
            },
            TerrainLayer {
                accepts_snow: false,
                ..TerrainLayer::new(ids[1], "no snow", [0.3, 0.4, 0.5])
            },
        ])
        .unwrap();
    let terrain = |runtime: &SharedRuntime| -> Vec<Box<dyn RenderFeature>> {
        let config = TerrainRenderConfig {
            pool_slots: 32,
            ..TerrainRenderConfig::default()
        };
        let mut feature = TerrainFeature::new(runtime.clone(), config);
        feature.sync(&ground);
        vec![Box::new(feature)]
    };
    let Some(mut rig) = Rig::with(&terrain, false) else {
        return;
    };
    let view = from_above(9.0, 9.0, 17.0);
    let dry = rig.settle(&view);
    let sample = soaked(0.8, 0.0, 0.2);
    rig.r.extract(&even_world(sample, view.position));
    let wet = rig.settle(&view);
    rig.no_errors();
    let w = SurfaceWeather {
        wetness: 204.0 / 255.0,
        puddle: 0.0,
        snow: 0.2,
    };
    let mut counts = [0; 3];
    for i in 0..(SIZE * SIZE) as usize {
        let [x, _] = ground_at(&view, i as u32 % SIZE, i as u32 / SIZE).unwrap();
        // The first layer's share, between the bands' edges.
        let (band, share) = match x {
            x if x < 5.0 => (0, 1.0),
            x if (6.0..11.0).contains(&x) => (1, 0.5),
            x if x > 12.0 => (2, 0.0),
            _ => continue,
        };
        counts[band] += 1;
        let (model, param) = dry.param(i);
        assert_eq!((model, param & PARAM_NO_PUDDLES), (0, 0));
        let takes = SurfaceTakes::from_param(param);
        assert!(
            (1.0 - takes.water - share).abs() <= 1.0 / 14.0 + 1e-3,
            "{x}"
        );
        assert!((takes.snow - share).abs() <= 1.0 / 14.0 + 1e-3, "{x}");
        let want = env_wetness(dry.pixel(i), takes, w, 0.4, [0.0; 2]);
        wet.holds(i, env_snow(want, takes, w, [0.0; 2]));
    }
    assert!(counts.iter().all(|n| *n > 500), "{counts:?}");
    assert!(dry.target(GBUFFER_EMISSIVE) == wet.target(GBUFFER_EMISSIVE));
}

/// A 1 m cube as an impostor: its roof is a treetop facing straight up.
fn cube_impostor() -> euc_geometry_format::impostor::Impostor {
    use euc_geometry_build::impostor::{
        BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
    };
    let mesh = MeshData::cube(0.5);
    let sections = [BakeSection {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: 0,
    }];
    let bake_mesh = BakeMesh {
        positions: &mesh.positions,
        normals: &mesh.normals,
        indices: &mesh.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let material = BakeMaterial {
        base_color: [0.3, 0.5, 0.2, 1.0],
        roughness: 0.8,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        frames: 8,
        atlas_px: 512,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    bake.assemble(frames).unwrap().0
}

#[test]
fn grass_and_treetops_are_no_mirrors() {
    let grid = GridDesc::new(128.0, 3, 4, 64.0).unwrap();
    let mut ground = Terrain::new(grid);
    ground
        .insert_tile(flat_tile(&grid, TerrainLayerId(3)))
        .unwrap();
    let impostors = Impostors::new();
    let tree = impostors.register(cube_impostor()).unwrap();
    // Treetops west of x = 0, grass on the tile east of it.
    let tops = (0..6)
        .map(|i| ImpostorPlacement {
            impostor: tree,
            position: at(
                -2.0 - f64::from(i % 2) * 2.0,
                0.0,
                1.0 + f64::from(i / 2) * 2.0,
            ),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.6, 1.0, 1.6),
        })
        .collect();
    impostors.set_group(1, tops).unwrap();
    let extra = |runtime: &SharedRuntime| -> Vec<Box<dyn RenderFeature>> {
        let types = [FoliageType::new(0, "grass", FoliageTier::GroundCover, 0.25)];
        let rules = GroundCoverRules::new(42, &types, &[ScatterRule::new(0, 16.0, 1)]).unwrap();
        let grass = GroundCoverTypeDraw {
            height_m: 0.5,
            width_m: 0.1,
            scale_range: (1.0, 1.0),
            base_colour: [0.1, 0.5, 0.1],
            tip_colour: [0.2, 0.7, 0.1],
            stiffness_m_s: 4.0,
            cull_distance_m: 0.0,
            shadows: ShadowMode::All,
            shape: GroundCoverShape::Mesh(0),
            interaction: 1.0,
        };
        // An upright leaf whose normal, the default, is straight up. (A tuft's leans too far for a
        // puddle.)
        let leaf = GroundCoverMesh {
            positions: vec![[-0.1, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.5, 0.0]],
            indices: vec![0, 1, 2],
            ..GroundCoverMesh::default()
        };
        let cover = GroundCoverFeature::new(runtime.clone(), grid, rules, vec![Some(grass)])
            .unwrap()
            .with_meshes(vec![leaf])
            .unwrap();
        vec![
            Box::new(cover),
            Box::new(ImpostorFeature::new(impostors.clone())),
        ]
    };
    let Some(mut rig) = Rig::with(&extra, false) else {
        return;
    };
    rig.env.set_puddle_threshold(0.0);
    let view = camera(at(0.0, 7.0, 9.0), at(0.0, 0.0, 3.0));
    let mut world = even_world(soaked(1.0, 1.0, 0.0), view.position);
    world.insert_resource(ground);
    rig.r.extract(&world);
    rig.settle(&view);
    rig.r.extract(&world);
    let wet = rig.settle(&view);
    rig.no_errors();
    let ids = wet.target(GBUFFER_IDS).as_chunks::<4>().0;
    let (mut grass, mut tops) = (0, 0);
    for (i, id) in ids.iter().enumerate() {
        if wet.depth[i] <= 0.0 {
            continue;
        }
        assert_eq!(*id, [0; 4], "nothing here is an instance");
        assert_eq!(wet.param(i), (0, PARAM_NO_PUDDLES));
        let up = wet.pixel(i).normal[1];
        assert!(
            wet.normal[i][2] >= 0.1,
            "a mirror at {i}: {:?}",
            wet.normal[i]
        );
        if up > 0.95 {
            if i as u32 % SIZE < SIZE / 2 {
                tops += 1;
            } else {
                grass += 1;
            }
        }
    }
    println!("{grass} pixels of grass and {tops} of treetops face up");
    assert!(grass > 50 && tops > 200, "{grass} {tops}");
}

#[test]
fn captures_and_shadows_are_left_alone() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let floor = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 40.0, floor);
    let eye = at(0.0, 3.0, 4.0);
    let of = |id, kind| {
        let mut view = camera(eye, at(0.0, 0.0, 0.0)).with_kind(kind);
        view.id = ViewId(id);
        view
    };
    let views = [
        of(0, ViewKind::Main),
        of(1, ViewKind::Capture),
        of(2, ViewKind::Editor),
        View::shadow(ViewId(3), at(0.0, 20.0, 0.0), 20.0, 40.0, SIZE).looking_at(at(1.0, 0.0, 0.0)),
    ];
    rig.frame(&views);
    let dry = views[..3]
        .iter()
        .map(|v| rig.read(v.id))
        .collect::<Vec<_>>();
    rig.r.extract(&even_world(soaked(1.0, 1.0, 1.0), eye));
    let report = rig.frame(&views);
    let wet = views[..3]
        .iter()
        .map(|v| rig.read(v.id))
        .collect::<Vec<_>>();
    for (view, wets) in views.iter().zip([true, false, true, false]) {
        assert_eq!(wetted(&report, view.id), wets, "{:?}", view.kind);
    }
    for (i, wets) in [true, false, true].into_iter().enumerate() {
        for name in [GBUFFER_ALBEDO, GBUFFER_NORMAL] {
            let same = dry[i].target(name) == wet[i].target(name);
            assert_eq!(same, !wets, "{name} of {:?}", views[i].kind);
        }
    }
    rig.no_errors();
}

#[test]
fn occlusion_emissive_and_depth_keep_their_bits() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    for (i, occlusion) in [0.13, 0.5, 0.77, 1.0].into_iter().enumerate() {
        let material = rig.plain(MaterialParams {
            occlusion,
            emissive: [0.3 * i as f32, 1.7, 40.0],
            ..MaterialParams::default()
        });
        let x = i as f64 * 2.0 - 3.0;
        rig.add_box(at(x, -0.5, 0.0), Vec3::new(2.0, 1.0, 20.0), material);
    }
    let eye = at(0.0, 5.0, 4.0);
    let view = camera(eye, at(0.0, 0.0, 0.0));
    let dry = rig.settle(&view);
    rig.r.extract(&even_world(soaked(1.0, 1.0, 0.02), eye));
    let wet = rig.settle(&view);
    for name in [GBUFFER_EMISSIVE, GBUFFER_MOTION, GBUFFER_IDS, GBUFFER_DEPTH] {
        assert!(dry.target(name) == wet.target(name), "{name} changed");
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut changed = 0;
    for (a, b) in dry.albedo.iter().zip(&wet.albedo) {
        assert_eq!(a[3], b[3], "the occlusion in albedo's alpha");
        seen.insert(a[3]);
        changed += usize::from(a[..3] != b[..3]);
    }
    assert!(seen.len() >= 4, "occlusions {seen:?}");
    assert!(changed > 1_000, "{changed} pixels changed");
    rig.no_errors();
}

#[test]
fn the_surface_pass_runs_after_every_gbuffer_writer() {
    // The client's feature set, with the world's own G-buffer writers.
    let extra = |runtime: &SharedRuntime| -> Vec<Box<dyn RenderFeature>> {
        let impostors = euc_geometry::Impostors::new();
        vec![
            Box::new(CharacterFeature::new()),
            Box::new(VfxFeature::new(runtime.clone())),
            Box::new(PostFeature::new()),
            Box::new(TerrainFeature::new(
                runtime.clone(),
                TerrainRenderConfig {
                    pool_slots: 4,
                    ..TerrainRenderConfig::default()
                },
            )),
            Box::new(ImpostorFeature::new(impostors)),
            Box::new(CullingFeature::new()),
        ]
    };
    // The order the renderer gives them, whatever order they are added in.
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
        .expect("materials")
        .shared();
    let mut features = extra(&runtime);
    features.push(Box::new(EnvironmentFeature::new()));
    features.push(Box::new(LightingFeature::new()));
    features.push(Box::new(MaterialFeature::new(runtime.clone())));
    features.push(Box::new(DeferredFeature::new()));
    features.push(Box::new(DirectDrawFeature::new()));
    features.push(Box::new(VisBufferFeature::new()));
    let uses: Vec<(&str, Vec<ResourceUse>)> =
        features.iter().map(|f| (f.name(), f.uses())).collect();
    let writes = |uses: &[ResourceUse]| {
        uses.iter().any(|u| {
            [GBUFFER_ALBEDO, GBUFFER_NORMAL].contains(&u.resource)
                && matches!(
                    u.kind,
                    UseKind::Create | UseKind::Write | UseKind::Modify | UseKind::Fallback
                )
                && (u.kind == UseKind::Create || u.point == InsertionPoint::MaterialResolve)
        })
    };
    let writers = uses.iter().filter(|(_, u)| writes(u)).count();
    assert!(
        writers >= 3,
        "{writers} writers: deferred, visbuffer, materials"
    );
    let mut added: Vec<usize> = (0..uses.len()).collect();
    for round in 0..500u64 {
        for i in (1..added.len()).rev() {
            let j = (random(round * 64 + i as u64) * (i + 1) as f32) as usize;
            added.swap(i, j.min(i));
        }
        let list: Vec<(&str, &[ResourceUse])> = added
            .iter()
            .map(|i| (uses[*i].0, uses[*i].1.as_slice()))
            .collect();
        let order = order_features(&list).expect("an order");
        let place = |name: &str| order.iter().position(|i| list[*i].0 == name).unwrap();
        let env = place(EnvironmentFeature::NAME);
        for (name, uses) in &list {
            if writes(uses) {
                assert!(place(name) < env, "round {round}: {name} builds after it");
            }
        }
    }
    // And the passes of a frame: a graph material with a decal over it, both ways round.
    for reverse in [false, true] {
        let mut rig = Rig::with(&extra, reverse).unwrap();
        let floor = rig.add_material(Material::new(
            "floor",
            flat_graph(MaterialDomain::Surface, [0.7, 0.2, 0.1], 0.9),
        ));
        rig.add_floor(0.0, 0.0, 40.0, floor);
        let mut decal = Material::new(
            "decal",
            flat_graph(MaterialDomain::Decal, [0.1, 0.6, 0.15], 0.7),
        );
        decal.decal.channels = DecalChannels::ALL;
        let green = rig.add_material(decal);
        let down = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2);
        let desc = DecalDesc::new(green, at(0.0, 0.0, 0.0), down);
        rig.runtime.lock().unwrap().decals().add(desc).unwrap();
        let eye = at(0.0, 4.0, 4.0);
        let view = camera(eye, at(0.0, 0.0, 0.0));
        rig.r.extract(&even_world(soaked(1.0, 0.5, 0.0), eye));
        rig.settle(&view);
        let passes = rig.frame(std::slice::from_ref(&view)).passes;
        let place = |name: &str| {
            passes
                .iter()
                .position(|p| p == &format!("view0/{name}"))
                .unwrap_or_else(|| panic!("no {name} in {passes:?}"))
        };
        let surface = place(SURFACE_WEATHER_PASS);
        assert_eq!(place(SURFACE_COPY_PASS) + 1, surface);
        for writer in [
            "renderer.gbuffer",
            euc_materials::MATERIAL_PASS,
            "materials.decal",
            "materials.decal_merge",
        ] {
            assert!(place(writer) < surface, "{writer} in {passes:?}");
        }
        assert!(surface < place("lighting.resolve"), "{passes:?}");
        rig.no_errors();
    }
}

#[test]
fn wetness_params_follow_the_weather() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    assert_eq!(rig.env.wetness(), WetnessParams::default());
    assert_eq!(WetnessParams::default().puddle_threshold, 0.4);
    rig.env.set_puddle_threshold(0.25);
    rig.env.set_puddle_threshold(f32::NAN);
    assert_eq!(rig.env.wetness().puddle_threshold, 0.25, "NaN is ignored");
    rig.env.set_puddle_threshold(7.0);
    assert_eq!(rig.env.wetness().puddle_threshold, 1.0);
    rig.env.set_puddle_threshold(-7.0);
    assert_eq!(rig.env.wetness().puddle_threshold, 0.0);
    rig.env.set_puddle_threshold(0.25);

    // Two regions: the eye stands at the middle of the east one, where it alone counts.
    let desc = WeatherGridDesc::centred(2, 1, 2_000, 3);
    let mut world = world_of(desc, |id| match id {
        1 => soaked(0.75, 0.5, 0.25),
        _ => soaked(0.0, 0.0, 0.0),
    });
    let snow_below_c = world
        .resource::<SurfaceWetness>()
        .unwrap()
        .model()
        .snow_below_c;
    let eye = at(1_000.0, 2.0, 0.0);
    let view = camera(eye, at(1_000.0, 0.0, -4.0));
    rig.frame(std::slice::from_ref(&view));
    let mut rank = 0;
    let mut falls = |temperature_c: f32, precip_mm_per_h: f32| {
        // An override shows its weather whole, its temperature too.
        let state = WeatherState {
            temperature_c,
            precip_mm_per_h,
            ..WeatherState::default()
        };
        rank += 1;
        world
            .resource_mut::<WeatherGrid>()
            .unwrap()
            .push_override(WeatherOverride::world(rank, state));
        rig.r.extract(&world);
        rig.env.wetness()
    };
    let rain = falls(snow_below_c + 0.1, 6.5);
    assert_eq!(
        rain,
        WetnessParams {
            global: 0.75,
            puddle_threshold: 0.25,
            rain_rate_mmph: 6.5,
            snow_rate_mmph: 0.0,
            snow_cover: 0.25,
        }
    );
    let snow = falls(snow_below_c, 6.5);
    assert_eq!((snow.rain_rate_mmph, snow.snow_rate_mmph), (0.0, 6.5));
    let clear = falls(20.0, 0.0);
    assert_eq!((clear.rain_rate_mmph, clear.snow_rate_mmph), (0.0, 0.0));
    // No clipmap was ever inserted: the parameters need none.
    assert!(world.resource::<WetnessClipmap>().is_none());
    // Following needs `SurfaceWetness`.
    let mut empty = World::new(WorldDesc::default());
    follow_wetness(&mut empty, eye);
    assert!(empty.resource::<WetnessClipmap>().is_none());
}

#[test]
fn forgotten_views_free_the_wetness_targets() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let floor = rig.plain(MaterialParams::default());
    rig.add_floor(0.0, 0.0, 40.0, floor);
    let eye = at(0.0, 3.0, 4.0);
    let view = camera(eye, at(0.0, 0.0, 0.0));
    let mut second = view.clone();
    second.id = ViewId(7);
    let one = std::slice::from_ref(&view);
    let live = |rig: &Rig| {
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    let settle = |rig: &mut Rig| {
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(one);
        }
        live(rig)
    };
    let world = even_world(soaked(1.0, 0.5, 0.0), eye);
    rig.r.extract(&world);
    // The second view's first frames make its capture's textures, which stay.
    rig.frame(&[view.clone(), second.clone()]);
    // Nor is what the rain occlusion map was drawn with counted (ENV-34): one frame's transients.
    settle(&mut rig);
    let alone = settle(&mut rig);
    for _ in 0..2 {
        rig.frame(&[view.clone(), second.clone()]);
        assert!(rig.r.device().labelled_bytes("env.wetness_view7") > 0);
        assert_eq!(settle(&mut rig), alone, "back to the one view's counts");
        assert_eq!(rig.r.device().labelled_bytes("env.wetness_view7"), 0);
    }
    assert!(rig.r.device().labelled_bytes("env.wetness_view0") > 0);
    // Off frees the clipmap's texture (768 KB) and every view's uniform; on makes them again.
    let bytes = rig.r.device().labelled_bytes("env.wetness");
    assert!(bytes >= 3 * 256 * 256 * 4, "{bytes}");
    rig.env.set_surface_weather(false);
    rig.r.extract(&world);
    let off = settle(&mut rig);
    assert_eq!(rig.r.device().labelled_bytes("env.wetness"), 0);
    assert!(
        off.0 < alone.0 && off.1 < alone.1,
        "{off:?} under {alone:?}"
    );
    rig.env.set_surface_weather(true);
    rig.r.extract(&world);
    settle(&mut rig);
    assert_eq!(settle(&mut rig), alone);
    // Dropping the renderer frees the rest.
    let device = rig.r.device().clone();
    rig.no_errors();
    drop(rig);
    assert_eq!(device.labelled_bytes("env.wetness"), 0);
}

// ----- goldens -----

const SHOT: [u32; 2] = [256, 160];
/// The overcast sky over the street, in nits.
const OVERCAST: [f32; 3] = [2_300.0, 2_700.0, 3_400.0];

/// A street 8 m wide along z with kerbs, pavements and plain boxes for houses.
struct Street {
    rig: Rig,
    view: View,
}

/// The houses: x, z, width, height, depth. Their walls stand in the middle of a texel, so
/// rounding never picks another one for them.
const HOUSES: [[f32; 5]; 6] = [
    [-9.5, -4.0, 6.0, 4.0, 7.0],
    [-10.0, -13.5, 7.0, 6.0, 8.0],
    [-9.5, -24.5, 6.0, 3.5, 10.0],
    [9.5, -6.0, 6.0, 3.0, 9.0],
    [10.0, -16.5, 7.0, 5.0, 8.0],
    [9.5, -27.5, 6.0, 6.5, 10.0],
];

impl Street {
    fn new() -> Option<Self> {
        let mut rig = Rig::new()?;
        rig.env.set_sky(AnalyticSky {
            brightness: SkyBrightness::Lighting,
            sun_disc: false,
            ..AnalyticSky::default()
        });
        rig.overcast(1.0);
        let mut plain = |base: [f32; 3], roughness: f32| {
            rig.r.scene_mut().add_material(MaterialParams {
                base_color: [base[0], base[1], base[2], 1.0],
                roughness,
                ..MaterialParams::default()
            })
        };
        let asphalt = plain([0.16, 0.16, 0.17], 0.9);
        let kerb = plain([0.5, 0.49, 0.46], 0.8);
        let paving = plain([0.34, 0.32, 0.3], 0.85);
        let walls = [
            plain([0.42, 0.2, 0.14], 0.85),
            plain([0.55, 0.48, 0.36], 0.9),
            plain([0.3, 0.33, 0.36], 0.7),
        ];
        let ground = |rig: &mut Rig, x: f64, width: f32, top: f64, material| {
            rig.add_box(
                at(x, top - 0.5, -30.0),
                Vec3::new(width, 1.0, 90.0),
                material,
            );
        };
        ground(&mut rig, 0.0, 8.0, 0.0, asphalt);
        for side in [-1.0, 1.0] {
            ground(&mut rig, side * 4.1, 0.2, 0.15, kerb);
            ground(&mut rig, side * 24.2, 40.0, 0.14, paving);
        }
        for (i, [x, z, w, h, d]) in HOUSES.into_iter().enumerate() {
            let centre = at(f64::from(x), f64::from(h * 0.5), f64::from(z));
            rig.add_box(centre, Vec3::new(w, h, d), walls[i % 3]);
        }
        // Crates in the road.
        for (x, z, edge) in [(1.6, -9.0, 1.0), (2.4, -10.4, 0.7), (-2.2, -17.0, 1.2)] {
            rig.add_box(at(x, f64::from(edge) * 0.5, z), Vec3::ONE * edge, walls[1]);
        }
        let eye = at(-0.6, 7.5, 7.0);
        let view = View::perspective(ViewId(0), eye, 0.9, SHOT[0], SHOT[1])
            .looking_at(at(0.0, 0.5, -11.0));
        Some(Self { rig, view })
    }

    /// Lighting settled over the frames its histories take.
    fn shoot(&mut self, world: Option<&World>) -> Frame {
        for _ in 0..24 {
            if let Some(world) = world {
                self.rig.r.extract(world);
            }
            self.rig.frame(std::slice::from_ref(&self.view));
        }
        self.rig.no_errors();
        self.rig.read(self.view.id)
    }

    /// `ground` over the street, whose gutters hold the most water, its crown and the
    /// pavements less, and the houses' roofs none.
    fn world(&self, ground: SurfaceSample) -> World {
        let grid = GridDesc::new(64.0, 3, 6, 64.0).unwrap();
        let mut shelter = ShelterMap::new(grid);
        for (cx, cz) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
            let (x0, z0) = (f64::from(cx) * 64.0, f64::from(cz) * 64.0);
            let cell = CellId::from_world(at(x0 + 1.0, 0.0, z0 + 1.0), 0, &grid);
            let mut mask = ShelterMask::open(cell, 1.0, 64);
            for (i, capacity) in mask.puddle_capacity.iter_mut().enumerate() {
                let x = (x0 + (i % 64) as f64 + 0.5) as f32;
                let z = (z0 + (i / 64) as f64 + 0.5) as f32;
                let under_house = HOUSES
                    .iter()
                    .any(|[hx, hz, w, _, d]| (x - hx).abs() < w * 0.5 && (z - hz).abs() < d * 0.5);
                *capacity = match x.abs() {
                    _ if under_house => 0,
                    a if a < 2.0 => 130,
                    a if a < 4.0 => 200,
                    _ => 90,
                };
            }
            shelter.insert(mask).unwrap();
        }
        let mut world = world_of(WeatherGridDesc::default(), |_| ground);
        world.insert_resource(shelter);
        follow_wetness(&mut world, self.view.position);
        refresh(&mut world, 768);
        world
    }

    /// The world point under pixel `i`, or `None` for the sky.
    fn point(&self, frame: &Frame, i: usize) -> Option<[f64; 3]> {
        let depth = frame.depth[i];
        if depth <= 0.0 {
            return None;
        }
        let (x, y) = (i as u32 % self.view.width, i as u32 / self.view.width);
        let eye = self.view.position;
        let inv = self.view.view_proj(eye).inverse().expect("invertible");
        let ndc_x = (x as f32 + 0.5) / self.view.width as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (y as f32 + 0.5) / self.view.height as f32 * 2.0;
        let h = inv.mul_vec4(Vec4::new(ndc_x, ndc_y, depth, 1.0));
        let p = [h.x / h.w, h.y / h.w, h.z / h.w].map(f64::from);
        Some([eye.0.x + p[0], eye.0.y + p[1], eye.0.z + p[2]])
    }
}

impl Rig {
    /// An overcast sky at `scale` of [`OVERCAST`], and a faint sun through it.
    fn overcast(&mut self, scale: f32) {
        self.lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(0.35, -0.8, -0.45).normalize_or_zero(), 3_000.0),
        );
        self.lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: OVERCAST.map(|c| c * scale),
            lower_hemisphere_color: [500.0, 480.0, 450.0],
        });
    }
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = values.fold((0.0, 0), |(s, n), v| (s + v, n + 1));
    sum / n.max(1) as f32
}

/// Nits to display at `exposure`: a soft shoulder, then the sRGB curve.
fn tonemap(radiance: &[[f32; 4]], exposure: f32) -> Image {
    tonemap_at(SHOT, radiance, exposure)
}

/// The same for a picture of `size`.
fn tonemap_at(size: [u32; 2], radiance: &[[f32; 4]], exposure: f32) -> Image {
    let rgba = radiance
        .iter()
        .flat_map(|px| {
            let shown = |c: f32| {
                let v = 1.0 - (-c.max(0.0) * exposure * 1.5).exp();
                (srgb_stored(v) + 0.5) as u8
            };
            [shown(px[0]), shown(px[1]), shown(px[2]), 255]
        })
        .collect();
    Image::new(size[0], size[1], rgba).expect("image")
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

/// Exposure for the overcast street.
const EXPOSURE: f32 = 0.18 / 500.0;

/// The gate: the street soaked by rain, with puddles.
#[test]
fn city_rain_golden() {
    let Some(mut street) = Street::new() else {
        return;
    };
    let dry = street.shoot(None);
    let world = street.world(soaked(1.0, 1.0, 0.0));
    let wet = street.shoot(Some(&world));
    // The same rain under a sky twice as bright: what a pixel gains is what it takes from it.
    street.rig.overcast(2.0);
    let bright = street.shoot(Some(&world));
    let gain = |i: usize| luma(bright.hdr[i]) - luma(wet.hdr[i]);
    let road: Vec<usize> = (0..wet.depth.len())
        .filter(|i| {
            street
                .point(&wet, *i)
                .is_some_and(|p| p[0].abs() < 3.9 && p[1].abs() < 0.01)
        })
        .collect();
    let puddles: Vec<usize> = road
        .iter()
        .copied()
        .filter(|i| wet.normal[*i][2] < 0.06)
        .collect();
    let film: Vec<usize> = road
        .iter()
        .copied()
        .filter(|i| wet.normal[*i][2] > 0.5)
        .collect();
    let (before, after) = (
        mean(road.iter().map(|i| luma(dry.hdr[*i]))),
        mean(road.iter().map(|i| luma(wet.hdr[*i]))),
    );
    let (mirrors, dull) = (
        mean(puddles.iter().map(|i| gain(*i))),
        mean(film.iter().map(|i| gain(*i))),
    );
    println!(
        "road {} px, luma {before:.1} dry, {after:.1} wet; {} puddle px gain {mirrors:.1} nits, \
         {} film px {dull:.1}",
        road.len(),
        puddles.len(),
        film.len()
    );
    assert!(puddles.len() > 300 && film.len() > 300);
    assert!(after < before, "rain darkens the street");
    assert!(mirrors > 1.3 * dull, "puddles mirror the sky");
    against_golden(
        street.rig.r.device(),
        "city_rain",
        &tonemap(&wet.hdr, EXPOSURE),
    );
}

/// Rain at 20 mm/h on the soaked street, from as low and as near as a walker sees it: rings in the
/// gutter's puddles and water running down a house (ENV-47).
#[test]
fn city_rain_falling_golden() {
    let Some(mut street) = Street::new() else {
        return;
    };
    // Twice as wide as the others: a run is 4 cm across.
    let size = SHOT.map(|v| v * 2);
    street.view = View::perspective(ViewId(0), at(-4.3, 1.5, -0.6), 0.9, size[0], size[1])
        .looking_at(at(-5.0, 0.45, -3.2));
    let mut world = street.world(soaked(1.0, 1.0, 0.0));
    falls(&mut world, 0.0, 12.0);
    street.rig.seconds = 100.0;
    let still = street.shoot(Some(&world));
    falls(&mut world, 20.0, 12.0);
    let rain = street.shoot(Some(&world));
    let (mut puddle, mut wall) = ([0; 2], [0; 2]);
    for i in 0..still.depth.len() {
        let Some(p) = street.point(&still, i) else {
            continue;
        };
        let before = still.pixel(i);
        let changed = usize::from(!still.same(&rain, i));
        if before.normal[1] < 0.01 && p[1] > 0.5 {
            wall = [wall[0] + 1, wall[1] + changed];
        } else if before.roughness < 0.06 {
            puddle = [puddle[0] + 1, puddle[1] + changed];
        }
    }
    println!("changed: {puddle:?} puddle px, {wall:?} wall px");
    assert!(puddle[1] * 10 > puddle[0] && puddle[0] > 1_000);
    assert!(wall[1] * 10 > wall[0] && wall[0] > 1_000);
    against_golden(
        street.rig.r.device(),
        "city_rain_falling",
        &tonemap_at(size, &rain.hdr, EXPOSURE),
    );
}

#[test]
fn city_snow_golden() {
    let Some(mut street) = Street::new() else {
        return;
    };
    let world = street.world(soaked(0.4, 0.0, 0.2));
    let snow = street.shoot(Some(&world));
    let (mut roofs, mut walls) = (Vec::new(), Vec::new());
    for i in 0..snow.depth.len() {
        let Some(p) = street.point(&snow, i) else {
            continue;
        };
        let up = snow.pixel(i).normal[1];
        if p[1] > 2.9 && up > 0.99 {
            roofs.push(luma(snow.hdr[i]));
        } else if p[1] > 0.5 && up < 0.01 {
            walls.push(luma(snow.hdr[i]));
        }
    }
    let (roof, wall) = (mean(roofs.iter().copied()), mean(walls.iter().copied()));
    println!(
        "{} roof px at {roof:.1} nits, {} wall px at {wall:.1}",
        roofs.len(),
        walls.len()
    );
    assert!(roofs.len() > 300 && walls.len() > 300);
    assert!(roof > 1.5 * wall, "snow lies on the roofs, not the walls");
    against_golden(
        street.rig.r.device(),
        "city_snow",
        &tonemap(&snow.hdr, EXPOSURE),
    );
}

#[test]
fn wetness_debug_golden() {
    let Some(mut street) = Street::new() else {
        return;
    };
    street.rig.debug_view("wetness");
    let world = street.world(soaked(1.0, 1.0, 0.3));
    let shown = street.shoot(Some(&world));
    let want = Reference::new(&world, street.view.position);
    let (mut opaque, mut worst) = (0, 0.0f64);
    for i in 0..shown.depth.len() {
        let Some(p) = street.point(&shown, i) else {
            continue;
        };
        let read = want.at([p[0], p[2]]);
        // A wall stands on a texel's edge, and either side answers for it.
        if read.edge_m < 0.02 {
            continue;
        }
        opaque += 1;
        for (c, value) in read.value.iter().enumerate() {
            let off = (f64::from(shown.hdr[i][c]) - value).abs();
            worst = worst.max(off);
            assert!(
                off <= 1.0 / 255.0,
                "{p:?}: {:?} for {read_value:?}",
                shown.hdr[i],
                read_value = read.value
            );
        }
    }
    println!("{opaque} opaque pixels, worst channel off {worst:.6}");
    assert!(opaque > 20_000, "{opaque}");
    // The channels as they are: linear 0 to 1, with the sky, in nits, left white.
    let image = shown.hdr.iter().flat_map(|px| {
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        [byte(px[0]), byte(px[1]), byte(px[2]), 255]
    });
    let image = Image::new(SHOT[0], SHOT[1], image.collect()).expect("image");
    against_golden(street.rig.r.device(), "wetness_debug", &image);
}
