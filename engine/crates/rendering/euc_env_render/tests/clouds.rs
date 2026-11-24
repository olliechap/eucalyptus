//! GPU tests of the clouds (ENV-06) on whatever adapter is present (lavapipe in CI). The view
//! march and the shadow map are read back and compared with the CPU twin in
//! `euc_env_render::clouds`; the cover against the weather; the shadow map through lighting's
//! resolve and through the fog's light pass; the drift against the world's wind. Each test
//! returns early without an adapter.

use std::sync::{Arc, Mutex};

use euc_env_render::{
    cloud_jitter, AtmosphereLuts, AtmosphereSky, CloudCover, CloudCoverage, CloudKind, CloudLayer,
    CloudLighting, CloudTwin, Clouds, EnvironmentFeature, EnvironmentHandle, FogMedia, FroxelGrid,
    SkyInputs,
};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, SkyLight};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, ForwardDirectional, ForwardLight, FrameInput, GeometryId, InsertionPoint,
    InstanceDesc, MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Copies `scene.hdr` out after the environment's passes.
struct Grab(Arc<Mutex<Option<Texture>>>);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.0.lock().unwrap() = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.grab",
            SIZE,
            SIZE,
            Format::Rgba16Float,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = *self.0.lock().unwrap() else {
            return;
        };
        graph.add_pass(
            "test.grab",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = hdr.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }
}

/// Sets the frame's forward light, for the fog without a lighting feature.
struct LightSetter(Arc<Mutex<Option<ForwardLight>>>);

impl RenderFeature for LightSetter {
    fn name(&self) -> &'static str {
        "test.forward_light"
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if let Some(light) = self.0.lock().unwrap().clone() {
            ctx.scene.set_forward_light(light);
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}
}

struct Rig {
    r: Renderer,
    env: EnvironmentHandle,
    lighting: Option<LightingHandle>,
    light: Arc<Mutex<Option<ForwardLight>>>,
    grab: Arc<Mutex<Option<Texture>>>,
    cube: GeometryId,
}

impl Rig {
    fn new(lighting: bool) -> Option<Self> {
        let device = Device::headless().ok()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut env = EnvironmentFeature::new();
        let handle = env.handle();
        let light = Arc::default();
        r.add_feature(Box::new(LightSetter(Arc::clone(&light))))
            .expect("light setter");
        let mut lit = None;
        if lighting {
            let feature = LightingFeature::new();
            lit = Some(feature.handle());
            env = env.with_lighting(feature.handle());
            r.add_feature(Box::new(feature)).expect("lighting");
        }
        r.add_feature(Box::new(env)).expect("environment");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        let mut rig = Self {
            r,
            env: handle,
            lighting: lit,
            light,
            grab,
            cube,
        };
        rig.set("r.env.cloud_shadow_res", SettingValue::Int(256));
        // The fog these tests read is ENV-05's, sampled at the froxels' centres.
        rig.set("r.env.fog_temporal", SettingValue::Bool(false));
        Some(rig)
    }

    fn add_box(&mut self, center: Vec3, size: Vec3) {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert_eq!(used, [key.to_string()]);
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }

    fn image(&self) -> Vec<[f32; 4]> {
        let texture = self.grab.lock().unwrap().expect("grab texture");
        self.read(texture, 0)
    }

    fn read(&self, texture: Texture, layer: u32) -> Vec<[f32; 4]> {
        self.r
            .device()
            .read_texture(texture, 0, layer)
            .expect("read")
            .to_f32()
            .expect("texels")
    }

    /// The shadow map's texels and where it lies.
    fn shadow(&self) -> (euc_env_render::CloudShadowFrame, Vec<f32>) {
        let (frame, texture) = self.env.cloud_shadow().expect("shadow map");
        let texels = self.read(texture, 0).iter().map(|t| t[0]).collect();
        (frame, texels)
    }
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// World direction through render pixel `(px, py)` (continuous coordinates).
fn dir_at(view: &View, px: f32, py: f32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = px / SIZE as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - py / SIZE as f32 * 2.0;
    view.rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
        .normalize_or_zero()
}

fn sky() -> AtmosphereSky {
    AtmosphereSky {
        star_brightness: 0.0,
        ..AtmosphereSky::default()
    }
}

fn inputs(to_sun: Vec3) -> SkyInputs {
    SkyInputs {
        to_sun: to_sun.normalize_or_zero(),
        cloud_cover: 0.5,
        ..SkyInputs::default()
    }
}

fn cumulus(cover: f32) -> Clouds {
    Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Fixed(cover),
            ..CloudLayer::cumulus()
        }],
        wind_m_s: None,
    }
}

fn the_shadow_at(rig: &Rig, texels: &[f32], p: WorldPos) -> f32 {
    let (frame, texture) = rig.env.cloud_shadow().expect("shadow map");
    frame.occlusion(texture).at(texels, p)
}

#[test]
fn no_clouds_leave_the_image_untouched() {
    // Without lighting's feature, whose shadow filter changes with the frame, so frames can
    // be compared bit for bit.
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(-0.3, 0.8, -0.2)));
    rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.5, -1.0));
    rig.frame(&view);
    let before = rig.image();
    rig.env.set_clouds(None);
    rig.frame(&view);
    assert_eq!(before, rig.image(), "clouds set to None changed the image");
    rig.env.set_clouds(Some(Clouds {
        layers: Vec::new(),
        wind_m_s: None,
    }));
    rig.frame(&view);
    assert_eq!(
        before,
        rig.image(),
        "a cloud set with no layers changed the image"
    );
    assert_eq!(rig.env.cloud_frames(), 0);
    // Clear clouds change nothing either: nothing is drawn.
    rig.env.set_clouds(Some(cumulus(0.0)));
    rig.frame(&view);
    assert_eq!(rig.env.cloud_frames(), 1);
    assert_eq!(before, rig.image(), "clear clouds changed the image");
    // Clouds do change it, and turned off they leave nothing behind.
    rig.env.set_clouds(Some(cumulus(0.7)));
    rig.frame(&view);
    assert_ne!(before, rig.image());
    rig.env.set_clouds(None);
    rig.frame(&view);
    assert_eq!(before, rig.image());
}

#[test]
fn the_cloud_march_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    let sky = sky();
    let inputs = inputs(Vec3::new(0.5, 0.6, -0.3));
    let clouds = Clouds {
        layers: vec![
            CloudLayer {
                cover: CloudCover::Fixed(0.6),
                ..CloudLayer::cumulus()
            },
            CloudLayer {
                cover: CloudCover::Fixed(0.7),
                extinction_per_m: 0.004,
                ..CloudLayer::cirrus()
            },
        ],
        wind_m_s: None,
    };
    rig.env.set_atmosphere(Some(sky));
    rig.env.set_sky_inputs(inputs);
    rig.env.set_clouds(Some(clouds.clone()));
    rig.env.set_cloud_drift([1_234.5, -987.0]);
    rig.set("r.env.cloud_steps", SettingValue::Int(32));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(4));
    let eye = at(300.0, 50.0, -200.0);
    let view = camera(eye, at(301.0, 50.7, -200.4));
    rig.frame(&view);
    let out = rig.env.cloud_outputs(ViewId(0)).expect("cloud outputs");
    assert_eq!(out.size, [16, 16]);
    let clouds_gpu = rig.read(out.clouds, 0);
    let distances = rig.read(out.distance, 0);

    let params = sky.params_for(&inputs);
    let luts = AtmosphereLuts::build(&params);
    let light = CloudLighting::new(&sky, &inputs, None);
    let mut twin = CloudTwin::new(
        &clouds,
        CloudCoverage::uniform(inputs.cloud_cover, 0.0),
        [1_234.5, -987.0],
        params.planet_radius_km * 1000.0,
    );
    let mut cloudy = 0;
    let mut worst = (0.0f32, 0.0f32);
    for y in (0..16).step_by(3) {
        for x in (0..16).step_by(3) {
            let dir = dir_at(&view, (x as f32 + 0.5) * 4.0, (y as f32 + 0.5) * 4.0);
            let want = twin.march(
                &luts,
                &light,
                eye,
                eye.0.y as f32 - sky.sea_level_m as f32,
                dir,
                f32::INFINITY,
                32,
                4,
                cloud_jitter(x, y),
            );
            let got = clouds_gpu[(y * 16 + x) as usize];
            let dt = (got[3] - want.transmittance).abs();
            worst.0 = worst.0.max(dt);
            assert!(dt < 0.03, "T at {x},{y}: {got:?} vs {want:?}");
            let scale = want.scattered.iter().fold(1.0f32, |a, v| a.max(*v));
            for c in 0..3 {
                let d = (got[c] - want.scattered[c]).abs() / scale;
                worst.1 = worst.1.max(d);
                assert!(d < 0.06, "light {c} at {x},{y}: {got:?} vs {want:?}");
            }
            if want.transmittance < 0.9 {
                cloudy += 1;
                let d = distances[(y * 16 + x) as usize][0];
                assert!(
                    (d - want.distance_m).abs() <= 0.03 * want.distance_m,
                    "distance at {x},{y}: {d} vs {}",
                    want.distance_m
                );
            }
        }
    }
    println!(
        "worst transmittance {:.4}, worst light {:.4}",
        worst.0, worst.1
    );
    assert!(cloudy >= 4, "only {cloudy} cloudy texels");
    for (pass, ms) in rig.env.pass_timings(rig.r.device()) {
        println!("{pass}: {ms:.3} ms");
    }
}

#[test]
fn the_shadow_map_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    let sky = sky();
    let inputs = inputs(Vec3::new(0.3, 0.8, 0.4));
    let clouds = Clouds::default();
    rig.env.set_atmosphere(Some(sky));
    rig.env.set_sky_inputs(inputs);
    rig.env.set_clouds(Some(clouds.clone()));
    rig.env
        .set_cloud_coverage(Some(CloudCoverage::uniform(0.55, 1.0)));
    let eye = at(-5_000.0, 20.0, 7_000.0);
    rig.frame(&camera(eye, at(-5_000.0, 20.0, 6_999.0)));
    let (frame, texels) = rig.shadow();
    assert_eq!(frame.size, 256);
    assert_eq!(texels.len(), 256 * 256);
    let params = sky.params_for(&inputs);
    let mut twin = CloudTwin::new(
        &clouds,
        CloudCoverage::uniform(0.55, 1.0),
        [0.0; 2],
        params.planet_radius_km * 1000.0,
    );
    let (mut shaded, mut checked) = (0, 0);
    for j in (0..256).step_by(13) {
        for i in (0..256).step_by(13) {
            let (x, z) = frame.texel_xz(i, j);
            let want = twin.shadow(x, z, frame.plane_m, frame.to_light);
            let got = texels[(j * 256 + i) as usize];
            assert!((got - want).abs() < 0.02, "{i},{j}: {got} vs {want}");
            shaded += usize::from(want < 0.5);
            checked += 1;
        }
    }
    assert!(
        shaded > checked / 5 && shaded < checked,
        "{shaded} of {checked}"
    );
}

#[test]
fn cloud_cover_follows_the_weather() {
    use euc_ecs::{World, WorldDesc};
    use euc_weather::{ClimateProfile, RegionId, WeatherGrid, WeatherGridDesc, WeatherState};
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    // The sun overhead, so a texel's shadow is its own column's.
    rig.env.set_sky_inputs(inputs(Vec3::Y));
    rig.env.set_clouds(Some(Clouds {
        layers: vec![CloudLayer {
            kind: CloudKind::Stratus,
            cell_m: 1_000.0,
            ..CloudLayer::stratus()
        }],
        wind_m_s: None,
    }));
    // A game's own map: 20% cover west of x = 0, 80% east.
    rig.env.set_cloud_coverage(Some(CloudCoverage::from_fn(
        64,
        1_000.0,
        (-32_000.0, -32_000.0),
        |x, _| if x < 0.0 { (0.2, 0.0) } else { (0.8, 0.0) },
    )));
    let view = camera(at(0.0, 10.0, 0.0), at(0.0, 10.0, -1.0));
    rig.frame(&view);
    let shares = |rig: &Rig| {
        let (frame, texels) = rig.shadow();
        let (mut west, mut east) = ((0, 0), (0, 0));
        for j in 0..frame.size {
            for i in 0..frame.size {
                let (x, _) = frame.texel_xz(i, j);
                // Away from the blend between the two halves.
                if x.abs() < 2_000.0 {
                    continue;
                }
                let shaded = texels[(j * frame.size + i) as usize] < 0.99;
                let side = if x < 0.0 { &mut west } else { &mut east };
                side.0 += usize::from(shaded);
                side.1 += 1;
            }
        }
        (west.0 as f32 / west.1 as f32, east.0 as f32 / east.1 as f32)
    };
    let (west, east) = shares(&rig);
    assert!((west - 0.2).abs() < 0.06, "west {west}");
    assert!((east - 0.8).abs() < 0.06, "east {east}");

    // The world's weather grid, sampled about the main view: clear west, overcast east.
    rig.env.set_cloud_coverage(None);
    let mut grid = WeatherGrid::new(
        WeatherGridDesc::centred(2, 1, 8_192, 3),
        ClimateProfile::temperate(),
    )
    .unwrap();
    let clear = WeatherState {
        cloud_cover: 0.0,
        ..WeatherState::default()
    };
    grid.set_region(RegionId(0), clear);
    grid.set_region(
        RegionId(1),
        WeatherState {
            cloud_cover: 1.0,
            ..clear
        },
    );
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(grid);
    rig.r.extract(&world);
    rig.frame(&view);
    let (frame, texels) = rig.shadow();
    let column = |x: f64| {
        let i = (((x - frame.centre.0.x) / f64::from(frame.extent_m) + 0.5) * f64::from(frame.size))
            as u32;
        (0..frame.size)
            .map(|j| texels[(j * frame.size + i) as usize])
            .sum::<f32>()
            / frame.size as f32
    };
    assert!(
        column(-14_000.0) > 0.99,
        "clear west: {}",
        column(-14_000.0)
    );
    assert!(
        column(14_000.0) < 0.01,
        "overcast east: {}",
        column(14_000.0)
    );
}

#[test]
fn cloud_shadows_reach_lit_surfaces() {
    let Some(mut rig) = Rig::new(true) else {
        return;
    };
    let lighting = rig.lighting.clone().unwrap();
    let to_sun = Vec3::new(0.05, 1.0, -0.08).normalize_or_zero();
    lighting.set_light(1, LightDesc::directional(to_sun * -1.0, 80_000.0));
    lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [0.0; 3],
        lower_hemisphere_color: [0.0; 3],
    });
    rig.set("r.env.aerial_perspective", SettingValue::Bool(false));
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(to_sun));
    rig.add_box(
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(20_000.0, 1.0, 20_000.0),
    );
    // Looking over the ground from 600 m, out to a dozen kilometres.
    let eye = at(0.0, 600.0, 0.0);
    let view = camera(eye, at(0.0, 0.0, -1_500.0));
    rig.frame(&view);
    let clear = rig.image();
    rig.env.set_clouds(Some(Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Fixed(0.5),
            cell_m: 1_000.0,
            ..CloudLayer::cumulus()
        }],
        wind_m_s: None,
    }));
    rig.frame(&view);
    let cloudy = rig.image();
    let (frame, texels) = rig.shadow();
    let occlusion = lighting
        .sun_occlusion()
        .expect("lighting has the cloud shadow");
    assert_eq!(occlusion.size, frame.size);
    assert_eq!(occlusion.centre, frame.centre);
    let (mut lit, mut shaded, mut checked) = (0, 0, 0);
    for y in (2..SIZE).step_by(5) {
        for x in (2..SIZE).step_by(5) {
            let dir = dir_at(&view, x as f32 + 0.5, y as f32 + 0.5);
            if dir.y > -0.05 {
                continue;
            }
            let t = eye.0.y as f32 / -dir.y;
            let p = eye.offset(dir * t);
            // On the ground box, clear of its edge.
            if p.0.x.abs() > 8_000.0 || p.0.z.abs() > 8_000.0 {
                continue;
            }
            let want = the_shadow_at(&rig, &texels, at(p.0.x, 0.0, p.0.z));
            let i = (y * SIZE + x) as usize;
            let base = clear[i][1];
            if base <= 1.0 {
                continue;
            }
            let ratio = cloudy[i][1] / base;
            assert!(
                (ratio - want).abs() < 0.05,
                "pixel {x},{y}: {ratio} vs {want} ({:?} / {:?})",
                cloudy[i],
                clear[i]
            );
            lit += usize::from(want > 0.9);
            shaded += usize::from(want < 0.1);
            checked += 1;
        }
    }
    assert!(checked > 40, "{checked}");
    assert!(
        lit > 0 && shaded > 0,
        "lit {lit}, shaded {shaded} of {checked}"
    );
    // Turned off, lighting's sun is whole again.
    rig.env.set_clouds(None);
    rig.frame(&view);
    assert!(lighting.sun_occlusion().is_none());
}

#[test]
fn cloud_shadows_reach_the_fog() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.set("r.env.fog_slices", SettingValue::Int(16));
    rig.set("r.env.fog_far_m", SettingValue::Int(400));
    let grid = FroxelGrid::for_view(SIZE, SIZE, 16, 400.0);
    let to_sun = Vec3::Y;
    *rig.light.lock().unwrap() = Some(ForwardLight {
        directional: vec![ForwardDirectional {
            direction: to_sun * -1.0,
            color: [1_000.0; 3],
        }],
        sky_up: [0.0; 3],
        sky_down: [0.0; 3],
    });
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(to_sun));
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.01,
        base_y_m: 1e4,
        anisotropy: 0.0,
        ..FogMedia::NONE
    }));
    let eye = at(0.0, 20.0, 0.0);
    let view = camera(eye, at(0.0, 20.0, -1.0));
    rig.frame(&view);
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog");
    let clear: Vec<Vec<[f32; 4]>> = (1..16).map(|z| rig.read(out.lit_media, z)).collect();
    rig.env.set_clouds(Some(Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Fixed(0.5),
            cell_m: 250.0,
            ..CloudLayer::cumulus()
        }],
        wind_m_s: None,
    }));
    rig.frame(&view);
    let (_, texels) = rig.shadow();
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog");
    let axis = view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
    let (mut lit, mut shaded) = (0, 0);
    for z in 1..16u32 {
        let cloudy = rig.read(out.lit_media, z);
        for y in 0..grid.size[1] {
            for x in 0..grid.size[0] {
                let [px, py] = grid.tile_centre(x, y, SIZE, SIZE);
                let dir = dir_at(&view, px, py);
                let depth = grid.slice_depth(z as f32 + 0.5);
                let p = eye.offset(dir * (depth / dir.dot(axis)));
                let want = the_shadow_at(&rig, &texels, p);
                let i = (y * grid.size[0] + x) as usize;
                let base = clear[z as usize - 1][i][1];
                assert!(base > 0.0);
                let ratio = cloudy[i][1] / base;
                assert!(
                    (ratio - want).abs() < 0.02,
                    "froxel {x},{y},{z}: {ratio} vs {want}"
                );
                lit += usize::from(want > 0.9);
                shaded += usize::from(want < 0.1);
            }
        }
    }
    assert!(lit > 0 && shaded > 0, "lit {lit}, shaded {shaded}");
}

#[test]
fn clouds_drift_with_the_world_wind() {
    use euc_ecs::{World, WorldDesc};
    use euc_weather::{WindField, WorldClock};
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.3, 0.8, 0.1)));
    rig.env.set_clouds(Some(Clouds::default()));
    let eye = at(40.0, 10.0, -20.0);
    let view = camera(eye, at(40.0, 10.0, -21.0));
    let field = WindField::default();
    let clock = WorldClock::at(0, 150, 10.0);
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(field.clone());
    world.insert_resource(clock);
    rig.r.extract(&world);
    rig.frame(&view);
    assert_eq!(rig.env.cloud_drift(), [0.0, 0.0]);
    // Ten game seconds on, the clouds have moved by the wind at the cumulus's middle.
    let mut later = clock;
    later.set_seconds(clock.seconds() + 10.0);
    world.insert_resource(later);
    rig.r.extract(&world);
    rig.frame(&view);
    let altitude = CloudLayer::cumulus().base_m + 0.5 * CloudLayer::cumulus().thickness_m;
    let wind = field.sample(eye, altitude, later.seconds()).velocity_m_s;
    let drift = rig.env.cloud_drift();
    assert!(wind.length() > 0.1, "{wind:?}");
    assert!(
        (drift[0] - f64::from(wind.x) * 10.0).abs() < 1e-3,
        "{drift:?} {wind:?}"
    );
    assert!(
        (drift[1] - f64::from(wind.z) * 10.0).abs() < 1e-3,
        "{drift:?} {wind:?}"
    );
    // A clock set two hours on is a jump, not a drift.
    let mut jump = later;
    jump.set_seconds(later.seconds() + 7_200.0);
    world.insert_resource(jump);
    rig.r.extract(&world);
    assert_eq!(rig.env.cloud_drift(), drift);
    // A fixed wind.
    rig.env.set_clouds(Some(Clouds {
        wind_m_s: Some(Vec3::new(5.0, 0.0, -2.0)),
        ..Clouds::default()
    }));
    let mut next = jump;
    next.set_seconds(jump.seconds() + 4.0);
    world.insert_resource(next);
    rig.r.extract(&world);
    let moved = rig.env.cloud_drift();
    assert!((moved[0] - drift[0] - 20.0).abs() < 1e-6, "{moved:?}");
    assert!((moved[1] - drift[1] + 8.0).abs() < 1e-6, "{moved:?}");
}

#[test]
fn clouds_are_stable_frame_to_frame() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.4, 0.5, -0.3)));
    rig.env.set_clouds(Some(cumulus(0.6)));
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.6, -1.0));
    rig.frame(&view);
    let first = rig.image();
    rig.frame(&view);
    assert_eq!(first, rig.image(), "the same frame twice differs");
    // A tenth of a second at 10 m/s moves the clouds a metre: the image barely changes.
    rig.env.set_cloud_drift([1.0, 0.0]);
    rig.frame(&view);
    let moved = rig.image();
    let (mut diff, mut total) = (0.0f64, 0.0f64);
    for (a, b) in first.iter().zip(&moved) {
        for c in 0..3 {
            diff += f64::from((a[c] - b[c]).abs());
            total += f64::from(a[c].abs());
        }
    }
    assert!(diff > 0.0, "the drift moved nothing");
    assert!(
        diff < 0.02 * total,
        "a metre of drift changed {:.2}%",
        100.0 * diff / total
    );
}
