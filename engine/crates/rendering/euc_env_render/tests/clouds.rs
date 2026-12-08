//! GPU tests of the clouds (ENV-06) on whatever adapter is present (lavapipe in CI). The view
//! march and the shadow map are read back and compared with the CPU twin in
//! `euc_env_render::clouds`; the cover against the weather; the shadow map through lighting's
//! resolve and through the fog's light pass; the drift against the world's wind. Each test
//! returns early without an adapter.

use std::sync::{Arc, Mutex};

use euc_env_render::{
    air_in_front, cloud_density_point, cloud_history_at, cloud_jitter, cloud_sky_at,
    cloud_sky_coord, cloud_sky_direction, cloud_sky_radiance, cloud_texel_coord,
    cloud_update_texel_in, ground_distance_km, sky_capture_direction, AtmosphereLuts,
    AtmosphereSky, CloudCover, CloudCoverage, CloudKind, CloudLayer, CloudLighting, CloudTwin,
    Clouds, EnvironmentFeature, EnvironmentHandle, FogMedia, FroxelGrid, SkyInputs, SkySh,
    CLOUD_SKY_SIZE, CLOUD_UPDATE_BLOCK, CLOUD_UPDATE_FRAMES, FOG_TILE_PX, SKY_CAPTURE_DIRECTIONS,
};
use euc_lighting::{
    assign_lights, ClusterConfig, ClusterGrid, ClusterView, LightDesc, LightingFeature,
    LightingHandle, SkyLight,
};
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
        let device = Device::headless_for_test()?;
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

// ---------------------------------------------------------------- temporal clouds (ENV-16)

const DIV: u32 = 4;
const TEXELS: u32 = SIZE / DIV;

/// A view's cloud image: the outputs, the colour texels and the distances.
fn cloud_image(rig: &Rig) -> (euc_env_render::CloudOutputs, Vec<[f32; 4]>, Vec<f32>) {
    let out = rig.env.cloud_outputs(ViewId(0)).expect("cloud outputs");
    let color = rig.read(out.clouds, 0);
    let distance = rig.read(out.distance, 0).iter().map(|t| t[0]).collect();
    (out, color, distance)
}

/// A rig with a cumulus and a cirrus layer over the atmosphere, a cheap march and temporal
/// clouds on.
fn temporal_rig() -> Option<Rig> {
    let mut rig = Rig::new(false)?;
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(two_layers(0.55)));
    rig.set("r.env.cloud_steps", SettingValue::Int(16));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(2));
    Some(rig)
}

fn two_layers(cover: f32) -> Clouds {
    Clouds {
        layers: vec![
            CloudLayer {
                cover: CloudCover::Fixed(cover),
                ..CloudLayer::cumulus()
            },
            CloudLayer {
                cover: CloudCover::Fixed(0.7),
                extinction_per_m: 0.004,
                ..CloudLayer::cirrus()
            },
        ],
        wind_m_s: None,
    }
}

/// The view marched at every texel: one frame with `r.env.cloud_temporal` off (which drops
/// the history, so it is turned back on after).
fn full_march(rig: &mut Rig, view: &View) -> (Vec<[f32; 4]>, Vec<f32>) {
    rig.set("r.env.cloud_temporal", SettingValue::Bool(false));
    rig.frame(view);
    let (out, color, distance) = cloud_image(rig);
    assert_eq!(out.update, None);
    assert!(!out.history);
    rig.set("r.env.cloud_temporal", SettingValue::Bool(true));
    (color, distance)
}

fn in_update(x: u32, y: u32, update: [u32; 2]) -> bool {
    [x % CLOUD_UPDATE_BLOCK, y % CLOUD_UPDATE_BLOCK] == update
}

/// `got` within 0.5% of `want` for light, relative to `scale` (the brightest channel of the
/// four history texels the read blends), and 0.005 in transmittance: the history is
/// `Rgba16Float`, and at a cloud's edge a thousandth of a texel between the GPU's reprojection
/// and the twin's moves the bilinear read by a little. Returns the worst of the two errors, for
/// the caller's mean.
fn assert_texel(got: [f32; 4], want: [f32; 4], scale: f32, what: &str) -> f32 {
    let mut worst = (got[3] - want[3]).abs();
    for c in 0..3 {
        worst = worst.max((got[c] - want[c]).abs() / scale.max(1e-3));
    }
    assert!(worst <= 0.005, "{what}: {got:?} vs {want:?}");
    worst
}

/// The brightest light channel of the history texels a bilinear read at `g` blends.
fn neighbourhood(history: &[[f32; 4]], size: [u32; 2], g: [f32; 2]) -> f32 {
    let (x0, y0) = (g[0].floor() as i32, g[1].floor() as i32);
    let mut top = 0.0f32;
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let x = (x0 + dx).clamp(0, size[0] as i32 - 1);
        let y = (y0 + dy).clamp(0, size[1] as i32 - 1);
        let t = history[(y * size[0] as i32 + x) as usize];
        top = top.max(t[0]).max(t[1]).max(t[2]);
    }
    top
}

/// Checks a frame's texels against the twin of the temporal march: the frame's texel of each
/// block, and every texel whose history was rejected, is `fresh` (the full march) bit for bit;
/// the rest are last frame's image (`history`, `history_dist`) reprojected from `before` to
/// `after` with the clouds moved by `moved`. Returns (reprojected, rejected).
fn check_reprojection(
    rig: &Rig,
    before: &View,
    after: &View,
    moved: [f32; 2],
    history: &[[f32; 4]],
    history_dist: &[f32],
    fresh: &[[f32; 4]],
) -> (usize, usize) {
    let (out, color, _) = cloud_image(rig);
    assert!(out.history, "history not used");
    let update = out.update.expect("temporal on");
    let size = [TEXELS, TEXELS];
    let (mut kept, mut rejected) = (0, 0);
    let mut error = 0.0f32;
    for y in 0..TEXELS {
        for x in 0..TEXELS {
            let k = (y * TEXELS + x) as usize;
            if in_update(x, y, update) {
                assert_eq!(color[k], fresh[k], "marched texel {x},{y}");
                continue;
            }
            let dir = dir_at(
                after,
                (x as f32 + 0.5) * DIV as f32,
                (y as f32 + 0.5) * DIV as f32,
            );
            let p = after.position.relative_to(before.position) + dir * history_dist[k]
                - Vec3::new(moved[0], 0.0, moved[1]);
            match cloud_texel_coord(before, p, DIV, size) {
                None => {
                    rejected += 1;
                    assert_eq!(color[k], fresh[k], "rejected texel {x},{y}");
                }
                Some(g) => {
                    kept += 1;
                    let want = cloud_history_at(history, size, g);
                    let scale = neighbourhood(history, size, g);
                    error +=
                        assert_texel(color[k], want, scale, &format!("texel {x},{y} from {g:?}"));
                }
            }
        }
    }
    // No texel strays far, and on average the GPU's history is the twin's to rounding.
    let mean = error / kept.max(1) as f32;
    assert!(mean < 1e-3, "mean error {mean}");
    (kept, rejected)
}

#[test]
fn a_still_sky_keeps_the_full_march() {
    let Some(mut rig) = temporal_rig() else {
        return;
    };
    let view = camera(at(0.0, 10.0, 0.0), at(0.3, 10.5, -1.0));
    // Off: every texel every frame, the same twice running.
    let (full, full_dist) = full_march(&mut rig, &view);
    rig.set("r.env.cloud_temporal", SettingValue::Bool(false));
    rig.frame(&view);
    assert_eq!(cloud_image(&rig).1, full);
    rig.set("r.env.cloud_temporal", SettingValue::Bool(true));
    assert!(
        full.iter().filter(|t| t[3] < 0.9).count() > 20,
        "too few cloudy texels"
    );
    // On: the first frame has no history and marches everything; after that one texel in 16 is
    // marched a frame and the rest kept, so a still sky stays the full march bit for bit.
    let mut updates = Vec::new();
    for frame in 0..(CLOUD_UPDATE_FRAMES as usize + 4) {
        rig.frame(&view);
        let (out, color, distance) = cloud_image(&rig);
        assert_eq!(out.history, frame > 0, "frame {frame}");
        updates.push(out.update.expect("temporal on"));
        assert_eq!(color, full, "frame {frame}");
        assert_eq!(distance, full_dist, "frame {frame}");
    }
    // Sixteen frames running visit every texel of a block once.
    let mut first: Vec<[u32; 2]> = updates[..CLOUD_UPDATE_FRAMES as usize].to_vec();
    first.sort_unstable();
    first.dedup();
    assert_eq!(first.len(), CLOUD_UPDATE_FRAMES as usize);
}

#[test]
fn one_texel_in_sixteen_is_marched_a_frame() {
    let Some(mut rig) = temporal_rig() else {
        return;
    };
    let view = camera(at(0.0, 10.0, 0.0), at(0.3, 10.5, -1.0));
    let (thin, _) = full_march(&mut rig, &view);
    rig.env.set_clouds(Some(two_layers(0.85)));
    let (thick, _) = full_march(&mut rig, &view);
    let changed = thin.iter().zip(&thick).filter(|(a, b)| a != b).count();
    assert!(changed > 64, "only {changed} texels differ");
    rig.env.set_clouds(Some(two_layers(0.55)));
    rig.frame(&view);
    assert_eq!(cloud_image(&rig).1, thin);
    // The cover thickens: each frame one more texel of every block takes the new march; the
    // rest keep the old clouds until their turn comes.
    rig.env.set_clouds(Some(two_layers(0.85)));
    let mut seen: Vec<[u32; 2]> = Vec::new();
    for frame in 0..CLOUD_UPDATE_FRAMES {
        rig.frame(&view);
        let (out, color, _) = cloud_image(&rig);
        assert!(out.history);
        seen.push(out.update.expect("temporal on"));
        for y in 0..TEXELS {
            for x in 0..TEXELS {
                let k = (y * TEXELS + x) as usize;
                let marched = seen.iter().any(|u| in_update(x, y, *u));
                let want = if marched { thick[k] } else { thin[k] };
                assert_eq!(color[k], want, "frame {frame}, texel {x},{y}");
            }
        }
    }
    assert_eq!(cloud_image(&rig).1, thick);
}

#[test]
fn a_turning_camera_reprojects_the_history() {
    let Some(mut rig) = temporal_rig() else {
        return;
    };
    let before = camera(at(0.0, 10.0, 0.0), at(0.0, 10.5, -1.0));
    // A turn of a sixth of the field of view and a step to the side.
    let after = camera(at(30.0, 12.0, -5.0), at(30.17, 12.55, -6.0));
    let (fresh, _) = full_march(&mut rig, &after);
    rig.frame(&before);
    let (out, history, history_dist) = cloud_image(&rig);
    assert!(!out.history);
    rig.frame(&after);
    let (kept, rejected) = check_reprojection(
        &rig,
        &before,
        &after,
        [0.0; 2],
        &history,
        &history_dist,
        &fresh,
    );
    assert!(
        kept >= 100 && rejected >= 8,
        "{kept} kept, {rejected} rejected"
    );
}

#[test]
fn the_wind_carries_the_history() {
    let Some(mut rig) = temporal_rig() else {
        return;
    };
    let view = camera(at(0.0, 10.0, 0.0), at(0.3, 10.5, -1.0));
    let moved = [600.0f32, -300.0];
    rig.env
        .set_cloud_drift([f64::from(moved[0]), f64::from(moved[1])]);
    let (fresh, _) = full_march(&mut rig, &view);
    rig.env.set_cloud_drift([0.0; 2]);
    rig.frame(&view);
    let (_, history, history_dist) = cloud_image(&rig);
    rig.env
        .set_cloud_drift([f64::from(moved[0]), f64::from(moved[1])]);
    rig.frame(&view);
    let (kept, _) = check_reprojection(&rig, &view, &view, moved, &history, &history_dist, &fresh);
    assert!(kept >= 150, "{kept} kept");
    // The wind did move what was kept: the image is neither last frame's nor the new march.
    let (_, color, _) = cloud_image(&rig);
    let off_history = color
        .iter()
        .zip(&history)
        .filter(|(a, b)| (a[3] - b[3]).abs() > 0.01)
        .count();
    assert!(off_history > 8, "only {off_history} texels moved");
}

#[test]
fn a_camera_cut_or_new_geometry_drops_the_cloud_history() {
    let Some(mut rig) = temporal_rig() else {
        return;
    };
    let view = camera(at(0.0, 10.0, 0.0), at(0.3, 10.5, -1.0));
    rig.env.set_clouds(Some(two_layers(0.85)));
    let (thick, _) = full_march(&mut rig, &view);
    rig.env.set_clouds(Some(two_layers(0.55)));
    rig.frame(&view);
    rig.frame(&view);
    assert!(cloud_image(&rig).0.history);
    assert_ne!(cloud_image(&rig).1, thick);
    // Thicker clouds and a cut: every texel is marched, none kept.
    rig.env.set_clouds(Some(two_layers(0.85)));
    rig.r.reset_history();
    rig.frame(&view);
    let (out, color, _) = cloud_image(&rig);
    assert!(!out.history);
    assert_eq!(color, thick);

    // A wall 8 km off comes up in front of the clouds: every texel's march now stops at it, so
    // none keeps the history marched to the end of the sky. The same scene with the wall from
    // the start, marched in full, is the reference.
    let wall = |rig: &mut Rig| {
        rig.add_box(
            Vec3::new(0.0, 0.0, -8_000.0),
            Vec3::new(200_000.0, 200_000.0, 10.0),
        );
    };
    let Some(mut walled_rig) = temporal_rig() else {
        return;
    };
    walled_rig.env.set_clouds(Some(two_layers(0.85)));
    wall(&mut walled_rig);
    let (walled, _) = full_march(&mut walled_rig, &view);
    assert_ne!(walled, thick);
    rig.frame(&view);
    assert!(cloud_image(&rig).0.history);
    wall(&mut rig);
    rig.frame(&view);
    let (out, color, _) = cloud_image(&rig);
    assert!(out.history);
    assert_eq!(color, walled);
}

#[test]
fn fast_cameras_keep_almost_all_of_the_history() {
    // The spec's temporal test in numbers: a camera at 300 km/h near the ground and one at
    // 500 km/h at 1 km, each turning at 20 degrees a second, at 60 frames a second. Every
    // frame's kept texels are last frame's reprojected, and at most 2% are rejected.
    for (speed_m_s, height_m) in [(300.0f32 / 3.6, 10.0f64), (500.0 / 3.6, 1_000.0)] {
        let Some(mut rig) = temporal_rig() else {
            return;
        };
        let dt = 1.0 / 60.0;
        let turn = 20.0f32.to_radians() * dt;
        let view_at = |frame: u32| {
            let yaw = turn * frame as f32;
            let forward = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
            let travelled = speed_m_s * dt * frame as f32;
            let eye = at(
                f64::from(forward.x * travelled),
                height_m,
                f64::from(forward.z * travelled),
            );
            camera(eye, eye.offset(forward + Vec3::new(0.0, 0.45, 0.0)))
        };
        rig.frame(&view_at(0));
        let (mut kept, mut rejected) = (0, 0);
        for frame in 1..6 {
            let (before, after) = (view_at(frame - 1), view_at(frame));
            let (_, history, history_dist) = cloud_image(&rig);
            // The full march of this frame's view, from a rig of its own.
            let Some(mut reference) = temporal_rig() else {
                return;
            };
            let (fresh, _) = full_march(&mut reference, &after);
            rig.frame(&after);
            let (k, r) = check_reprojection(
                &rig,
                &before,
                &after,
                [0.0; 2],
                &history,
                &history_dist,
                &fresh,
            );
            kept += k;
            rejected += r;
        }
        let share = rejected as f32 / (kept + rejected) as f32;
        println!(
            "{speed_m_s:.0} m/s at {height_m} m: {rejected} of {} texels rejected",
            kept + rejected
        );
        assert!(share <= 0.02, "{share}");
    }
}

// ---- Dynamic resolution without reallocation (POST-18) ----

/// Answers a scripted render scale under a largest scale of 1, as dynamic resolution does.
struct Sweeper(Arc<Mutex<f32>>);

impl RenderFeature for Sweeper {
    fn name(&self) -> &'static str {
        "test.sweeper"
    }

    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(*self.0.lock().unwrap())
    }

    fn max_render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(1.0)
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}
}

#[test]
fn a_scale_sweep_keeps_the_lit_scene_and_its_histories() {
    // Lighting (its denoised histories), temporal fog and temporal clouds through every 1/32
    // step from 1 to 0.5 and back, three times: nothing is allocated after the first pass, and
    // the cloud history is kept across every step.
    let Some(mut rig) = Rig::new(true) else {
        return;
    };
    let scale = Arc::new(Mutex::new(1.0));
    rig.r
        .add_feature(Box::new(Sweeper(Arc::clone(&scale))))
        .expect("sweeper");
    let to_sun = Vec3::new(0.5, 0.6, -0.3).normalize_or_zero();
    let lighting = rig.lighting.clone().unwrap();
    lighting.set_light(1, LightDesc::directional(to_sun * -1.0, 80_000.0));
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(to_sun));
    rig.env.set_clouds(Some(two_layers(0.55)));
    rig.set("r.env.cloud_steps", SettingValue::Int(16));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(2));
    rig.set("r.env.fog_temporal", SettingValue::Bool(true));
    rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0));
    rig.add_box(Vec3::new(0.0, 2.0, -12.0), Vec3::new(4.0, 4.0, 4.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.5, -10.0));
    let down: Vec<f32> = (16..=32).rev().map(|k| k as f32 / 32.0).collect();
    let steps: Vec<f32> = down
        .iter()
        .chain(down.iter().rev().skip(1))
        .copied()
        .collect();
    let mut after = Vec::new();
    let mut kept = 0;
    for pass in 0..3 {
        for &s in &steps {
            *scale.lock().unwrap() = s;
            rig.frame(&view);
            if pass > 0 {
                kept += usize::from(rig.env.cloud_outputs(ViewId(0)).expect("clouds").history);
            }
        }
        let memory = rig.r.device().memory_report();
        after.push([
            rig.r.pool().created(),
            rig.r.pool().buffers_created(),
            memory.textures_created,
            memory.buffers_created,
        ]);
    }
    eprintln!("made after each pass: {after:?}");
    assert_eq!(after[0], after[1], "nothing allocated in the second pass");
    assert_eq!(after[1], after[2], "nor the third");
    assert_eq!(
        kept,
        2 * steps.len(),
        "the cloud history survives every step"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// A rig with lighting, volumetric fog and clouds, and lighting's clusters 8 pixels a tile so a
/// 64-pixel view has a grid to shrink (POST-27).
fn dispatch_rig(scale: Option<Arc<Mutex<f32>>>) -> Option<(Rig, View)> {
    let mut rig = Rig::new(true)?;
    if let Some(scale) = scale {
        rig.r
            .add_feature(Box::new(Sweeper(scale)))
            .expect("sweeper");
    }
    let lighting = rig.lighting.clone().unwrap();
    lighting.set_cluster_config(ClusterConfig {
        tile_px: 8,
        ..ClusterConfig::default()
    });
    let to_sun = Vec3::new(0.5, 0.6, -0.3).normalize_or_zero();
    lighting.set_light(1, LightDesc::directional(to_sun * -1.0, 80_000.0));
    for (key, x) in [(2, -3.0), (3, 0.0), (4, 3.0)] {
        lighting.set_light(key, LightDesc::point(at(x, 2.0, -8.0), 800.0, 4.0));
    }
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(to_sun));
    rig.env.set_clouds(Some(two_layers(0.55)));
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.01,
        base_y_m: 1e4,
        anisotropy: 0.0,
        ..FogMedia::NONE
    }));
    rig.set("r.env.cloud_steps", SettingValue::Int(16));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(2));
    rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0));
    rig.add_box(Vec3::new(0.0, 2.0, -12.0), Vec3::new(4.0, 4.0, 4.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.5, -10.0));
    Some((rig, view))
}

#[test]
fn at_half_scale_fog_clusters_and_clouds_dispatch_only_the_render_rectangle() {
    // POST-27: the grids cover the 64-pixel allocation, but at scale 0.5 the fog's light and
    // integrate passes, lighting's cluster pass and the cloud march cover the 32-pixel
    // rectangle (the fog one column and row more, which its filters read at the edge).
    let scale = Arc::new(Mutex::new(1.0));
    let Some((mut rig, view)) = dispatch_rig(Some(Arc::clone(&scale))) else {
        return;
    };
    rig.frame(&view);
    let lighting = rig.lighting.clone().unwrap();
    let fog = rig.env.fog_outputs(ViewId(0)).expect("fog");
    let clouds = rig.env.cloud_outputs(ViewId(0)).expect("clouds");
    assert_eq!(
        fog.dispatched, fog.grid.size,
        "at full scale the whole grid"
    );
    assert_eq!(clouds.dispatched, clouds.size);
    let full = lighting.stats();
    assert_eq!(full.cluster_froxels, full.froxels);
    *scale.lock().unwrap() = 0.5;
    rig.frame(&view);
    let fog = rig.env.fog_outputs(ViewId(0)).expect("fog");
    let [gx, gy, gz] = fog.grid.size;
    assert_eq!(
        [gx, gy],
        [SIZE / FOG_TILE_PX; 2],
        "the grid keeps the allocation"
    );
    let half = (SIZE / 2) / FOG_TILE_PX;
    assert_eq!(fog.dispatched, [half + 1, half + 1, gz]);
    let clouds = rig.env.cloud_outputs(ViewId(0)).expect("clouds");
    let div = SIZE / clouds.size[0];
    assert_eq!(
        clouds.size,
        [SIZE / div; 2],
        "the targets keep the allocation"
    );
    assert_eq!(clouds.dispatched, [SIZE / 2 / div; 2]);
    let stats = lighting.stats();
    let grid = ClusterGrid::for_view(&lighting.cluster_config(), SIZE, SIZE);
    assert_eq!(stats.froxels, grid.len());
    assert_eq!(stats.cluster_froxels, (SIZE / 2 / 8).pow(2) * grid.z);
    // The froxels over the rectangle hold the lights the CPU assigns for a native view of the
    // rectangle's size: the pass maps its invocations onto the larger grid's indices.
    let (_, lists) = lighting
        .read_froxels(rig.r.device(), ViewId(0))
        .expect("froxels");
    let small = View::perspective(ViewId(0), at(0.0, 3.0, 0.0), 1.0, SIZE / 2, SIZE / 2)
        .looking_at(at(0.0, 3.5, -10.0));
    let (native_grid, native_lists) = assign_lights(
        &ClusterView::new(&small, WorldPos::ORIGIN),
        &lighting.cluster_config(),
        &lighting.packed_lights(),
        lighting.settings().max_per_froxel,
    );
    let mut lit = 0;
    for z in 0..native_grid.z {
        for y in 0..native_grid.y {
            for x in 0..native_grid.x {
                let want = &native_lists[native_grid.index(x, y, z) as usize];
                lit += usize::from(!want.is_empty());
                assert_eq!(
                    &lists[grid.index(x, y, z) as usize],
                    want,
                    "froxel {x} {y} {z}"
                );
            }
        }
    }
    assert!(lit > 0, "some froxel lists a light");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_frame_is_the_same_reached_by_a_sweep_or_set() {
    // POST-27: the texels past this frame's rectangle are no longer filled, so a frame drawn
    // after larger ones must not read them. Fog and clouds without their histories: the lit
    // scene at 75% (the clouds cut to the rectangle) and at 50% (the fog too) after a sweep
    // that drew larger frames just before equals it at that scale from the start.
    for target in [24u32, 16] {
        let down = |from: u32, to: u32| (to..=from).rev().map(|k| k as f32 / 32.0);
        let frames: Vec<f32> = down(32, 16)
            .chain((16..=24).map(|k| k as f32 / 32.0))
            .chain(down(24, target))
            .collect();
        let size = (SIZE * target / 32) as usize;
        let draw = |sweep: bool| -> Option<Vec<[f32; 4]>> {
            let scale = Arc::new(Mutex::new(1.0));
            let mut rig = Rig::new(false)?;
            rig.r
                .add_feature(Box::new(Sweeper(Arc::clone(&scale))))
                .expect("sweeper");
            let to_sun = Vec3::new(0.5, 0.6, -0.3).normalize_or_zero();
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
            rig.env.set_clouds(Some(two_layers(0.55)));
            rig.env.set_fog_media(Some(FogMedia {
                density: 0.01,
                base_y_m: 1e4,
                anisotropy: 0.0,
                ..FogMedia::NONE
            }));
            rig.set("r.env.cloud_temporal", SettingValue::Bool(false));
            rig.set("r.env.cloud_steps", SettingValue::Int(16));
            rig.set("r.env.cloud_light_steps", SettingValue::Int(2));
            rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0));
            rig.add_box(Vec3::new(0.0, 2.0, -12.0), Vec3::new(4.0, 4.0, 4.0));
            let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.5, -10.0));
            for &s in &frames {
                *scale.lock().unwrap() = if sweep { s } else { target as f32 / 32.0 };
                rig.frame(&view);
            }
            let clouds = rig.env.cloud_outputs(ViewId(0)).expect("clouds");
            assert!(clouds.dispatched[0] < clouds.size[0], "the march is cut");
            let fog = rig.env.fog_outputs(ViewId(0)).expect("fog");
            assert_eq!(
                fog.dispatched[0] < fog.grid.size[0],
                target == 16,
                "the fog is cut at 50%"
            );
            assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
            // The rectangle of the 64-pixel HDR.
            let image = rig.image();
            Some(
                (0..size)
                    .flat_map(|y| image[y * SIZE as usize..][..size].to_vec())
                    .collect(),
            )
        };
        let Some(swept) = draw(true) else { return };
        let set = draw(false).expect("set");
        let differ = swept.iter().zip(&set).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "texels that differ at {target}/32");
    }
}

// ENV-22: the clouds in the sky light.

/// Frames until the cloudy sky table has stopped marching (the clouds and the eye still, the
/// clear sky's capture back and settled) and the capture and cube have followed it.
fn settle_cloud_sky(rig: &mut Rig, view: &View) {
    let mut still = 0;
    for _ in 0..120 {
        let before = rig.env.cloud_sky_marches();
        rig.frame(view);
        if rig.env.cloud_sky_marches() == before {
            still += 1;
            if still >= 12 {
                return;
            }
        } else {
            still = 0;
        }
    }
    panic!("the cloudy sky table kept marching");
}

fn read_cloud_sky(rig: &Rig) -> Vec<[f32; 4]> {
    let table = rig.env.cloud_sky().expect("cloudy sky table");
    let texels = rig.read(table, 0);
    let [w, h] = CLOUD_SKY_SIZE;
    assert_eq!(texels.len() as u32, w * h);
    texels
}

#[test]
fn the_cloud_sky_table_matches_the_cpu_twin() {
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
    rig.env.set_sky_capture(true);
    rig.set("r.env.cloud_steps", SettingValue::Int(32));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(4));
    let eye = at(300.0, 50.0, -200.0);
    let view = camera(eye, at(301.0, 50.7, -200.4));
    settle_cloud_sky(&mut rig, &view);
    let table = read_cloud_sky(&rig);
    let layer = rig.read(rig.env.cloud_layer().expect("cloud layer"), 0);
    let (shadow_frame, shadow) = rig.shadow();
    let occlusion = shadow_frame.occlusion(rig.env.cloud_shadow().expect("shadow").1);

    let params = sky.params_for(&inputs);
    let luts = AtmosphereLuts::build(&params);
    let lights = sky.lights(&inputs);
    let clear = rig.env.clear_sky_sh().expect("the clear sky's capture");
    let light = CloudLighting::new(&sky, &inputs, Some(clear.hemispheres()));
    let mut twin = CloudTwin::new(
        &clouds,
        CloudCoverage::uniform(inputs.cloud_cover, 0.0),
        [1_234.5, -987.0],
        params.planet_radius_km * 1000.0,
    );
    let altitude_km = sky.altitude_km(eye.0.y);
    let [w, h] = CLOUD_SKY_SIZE;
    let (mut cloudy, mut ground, mut checked) = (0, 0, 0);
    let mut worst = (0.0f32, 0.0f32);
    for y in (2..h).step_by(9) {
        for x in (0..w).step_by(17) {
            let dir = cloud_sky_direction(x, y);
            // Where one ulp decides ground or sky.
            if dir.y.abs() < 0.02 {
                continue;
            }
            let sample = twin.march(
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
            let shade = ground_distance_km(&params, altitude_km, dir).map_or(1.0, |km| {
                let m = f64::from(km) * 1000.0;
                let (px, pz) = (
                    eye.0.x + f64::from(dir.x) * m,
                    eye.0.z + f64::from(dir.z) * m,
                );
                occlusion.at(&shadow, at(px, sky.sea_level_m, pz))
            });
            ground += usize::from(dir.y < 0.0 && shade < 0.5);
            let want = cloud_sky_radiance(&luts, &lights, altitude_km, dir, 32, &sample, shade);
            let got = table[(y * w + x) as usize];
            let dt = (got[3] - sample.transmittance).abs();
            worst.0 = worst.0.max(dt);
            assert!(dt < 0.03, "T at {x},{y} ({dir:?}): {got:?} vs {sample:?}");
            let scale = want.iter().fold(1e-3f32, |a, v| a.max(*v));
            for c in 0..3 {
                let e = (got[c] - want[c]).abs() / scale;
                worst.1 = worst.1.max(e);
                assert!(
                    e < 0.08,
                    "light {c} at {x},{y} ({dir:?}): {got:?} vs {want:?}"
                );
            }
            // The layer (ENV-23): the clouds' part alone.
            let (t_air, s_air) =
                air_in_front(&luts, &lights, altitude_km, dir, sample.distance_m, 32);
            let part = layer[(y * w + x) as usize];
            assert_eq!(part[3], got[3], "the layer's transmittance is the table's");
            for c in 0..3 {
                let want = t_air[c] * sample.scattered[c] + (1.0 - sample.transmittance) * s_air[c];
                let e = (part[c] - want).abs() / scale;
                worst.1 = worst.1.max(e);
                assert!(
                    e < 0.08,
                    "layer {c} at {x},{y} ({dir:?}): {part:?} vs {want}"
                );
            }
            cloudy += usize::from(sample.transmittance < 0.9);
            checked += 1;
        }
    }
    println!(
        "cloud sky: {checked} texels, {cloudy} cloudy, {ground} shaded ground; worst T {:.4}, worst light {:.4}",
        worst.0, worst.1
    );
    assert!(cloudy >= 20, "only {cloudy} cloudy texels");
    assert!(ground >= 3, "only {ground} shaded ground texels");
}

#[test]
fn the_sky_capture_and_cube_see_the_clouds() {
    let Some(mut rig) = Rig::new(true) else {
        return;
    };
    let lighting = rig.lighting.clone().expect("lighting");
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(cumulus(0.6)));
    rig.env.set_sky_capture(true);
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.5, -1.0));
    settle_cloud_sky(&mut rig, &view);
    let table = read_cloud_sky(&rig);
    // The capture's SH is the projection of the table.
    let want = SkySh::project((0..SKY_CAPTURE_DIRECTIONS).map(|i| {
        let d = sky_capture_direction(i);
        let v = cloud_sky_at(&table, d);
        (d, [v[0], v[1], v[2]])
    }));
    let got = rig.env.sky_sh().expect("capture");
    let scale = want.coefficients[0].iter().fold(0.0f32, |a, v| a.max(*v));
    for (k, (g, w)) in got.coefficients.iter().zip(want.coefficients).enumerate() {
        for c in 0..3 {
            assert!(
                (g[c] - w[c]).abs() < 0.01 * scale,
                "coefficient {k}.{c}: {g:?} vs {w:?}"
            );
        }
    }
    assert_eq!(
        lighting.sky_sh(),
        Some(euc_lighting::ShL2 {
            coeffs: got.coefficients
        })
    );
    // The clear sky's capture is kept apart, for the clouds' own ambient.
    let clear = rig.env.clear_sky_sh().expect("clear capture");
    assert_ne!(clear, got);
    // The cube's mirror mip is the table at each texel's direction.
    let cube = rig.env.sky_cubemap().expect("cube");
    assert_eq!(lighting.sky_cubemap(), Some(cube));
    let mut checked = 0;
    for face in 0..6u32 {
        let texels = rig.read(cube.texture, face);
        let n = euc_env_render::SKY_CUBEMAP_SIZE;
        for y in (3..n).step_by(25) {
            for x in (5..n).step_by(25) {
                let d = euc_env_render::cube_texel_direction(face, 0, x, y);
                let want = cloud_sky_at(&table, d);
                let got = texels[(y * n + x) as usize];
                let scale = want[..3].iter().fold(1e-3f32, |a, v| a.max(*v));
                for c in 0..3 {
                    assert!(
                        (got[c] - want[c]).abs() < 0.01 * scale,
                        "face {face} texel {x},{y}: {got:?} vs {want:?}"
                    );
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= 150, "{checked}");
}

#[test]
fn an_overcast_sky_lights_grey() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Fixed(1.0),
            ..CloudLayer::stratus()
        }],
        wind_m_s: None,
    }));
    rig.env.set_sky_capture(true);
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.5, -1.0));
    settle_cloud_sky(&mut rig, &view);
    let (clear_up, clear_down) = rig.env.clear_sky_sh().expect("clear").hemispheres();
    let (up, down) = rig.env.sky_sh().expect("cloudy").hemispheres();
    let blue = |c: [f32; 3]| c[2] / c[0];
    println!(
        "clear up {clear_up:?} down {clear_down:?}; overcast up {up:?} down {down:?}; blue over red {} -> {}",
        blue(clear_up),
        blue(up)
    );
    assert!(blue(clear_up) > 1.3, "{clear_up:?}");
    assert!(
        (blue(up) - 1.0).abs() < 0.5 * (blue(clear_up) - 1.0),
        "{up:?}"
    );
    // The ground below is in the clouds' shadow.
    assert!(down[1] < 0.6 * clear_down[1], "{down:?} vs {clear_down:?}");
    // Clouds gone: the clear sky comes back.
    rig.env.set_clouds(None);
    let before = rig.env.sky_captures();
    for _ in 0..8 {
        rig.frame(&view);
    }
    assert!(rig.env.sky_captures() > before);
    assert_eq!(rig.env.cloud_sky(), None);
    assert_eq!(rig.env.sky_sh(), rig.env.clear_sky_sh());
}

#[test]
fn the_cloud_sky_is_marched_a_sixteenth_a_frame_and_not_while_still() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(cumulus(0.5)));
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.5, -1.0));
    // Without capture there is no table.
    rig.frame(&view);
    assert_eq!(
        (rig.env.cloud_sky(), rig.env.cloud_sky_marches()),
        (None, 0)
    );
    rig.env.set_sky_capture(true);
    rig.frame(&view);
    // The whole table the first frame.
    let [w, h] = CLOUD_SKY_SIZE;
    let whole = u64::from(w * h);
    assert_eq!(rig.env.cloud_sky_marches(), whole);
    assert!(rig.env.cloud_sky().is_some());
    settle_cloud_sky(&mut rig, &view);
    let (marches, faces) = (rig.env.cloud_sky_marches(), rig.env.sky_cube_faces());
    for _ in 0..20 {
        rig.frame(&view);
    }
    assert_eq!(rig.env.cloud_sky_marches(), marches, "a still sky marched");
    assert_eq!(
        rig.env.sky_cube_faces(),
        faces,
        "a still sky drew cube faces"
    );
    // Clouds that move march a sixteenth a frame, and every 16 frames the capture and the
    // cube follow.
    let captures = rig.env.sky_captures();
    for k in 1..=32u64 {
        rig.env.set_cloud_drift([k as f64 * 3.0, 0.0]);
        rig.frame(&view);
        assert_eq!(rig.env.cloud_sky_marches(), marches + k * whole / 16);
    }
    assert!(rig.env.sky_captures() > captures);
    assert!(rig.env.sky_cube_faces() >= faces + 6);
    // Capture off: the table goes.
    rig.env.set_sky_capture(false);
    rig.frame(&view);
    assert_eq!(rig.env.cloud_sky(), None);
}

// ENV-23: the flat mode.

/// The direction at continuous cloudy-sky-table coordinates `g` (texel centres at whole
/// numbers): `cloud_sky_direction` between texels.
fn coord_dir(g: [f32; 2]) -> Vec3 {
    let [w, h] = CLOUD_SKY_SIZE;
    let (u, v) = ((g[0] + 0.5) / w as f32, (g[1] + 0.5) / h as f32);
    let phi = u * std::f32::consts::TAU;
    let a = 0.5 - v;
    let e = a.signum() * 4.0 * a * a * std::f32::consts::FRAC_PI_2;
    Vec3::new(e.cos() * phi.cos(), e.sin(), e.cos() * phi.sin())
}

fn flat(rig: &mut Rig) {
    rig.set("r.env.cloud_mode", SettingValue::Text("flat".into()));
}

#[test]
fn flat_clouds_lay_the_cached_layer_over_the_sky() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(-0.3, 0.8, -0.2)));
    rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.2, -1.0));
    rig.frame(&view);
    let clear = rig.image();
    flat(&mut rig);
    rig.env.set_clouds(Some(cumulus(0.6)));
    rig.frame(&view);
    let image = rig.image();
    assert_eq!(rig.env.cloud_outputs(ViewId(0)), None, "a view marched");
    let layer = rig.read(rig.env.cloud_layer().expect("layer"), 0);
    let (mut sky_px, mut cloudy, mut ground) = (0, 0, 0);
    let mut worst = 0.0f32;
    for py in 0..SIZE {
        for px in 0..SIZE {
            let i = (py * SIZE + px) as usize;
            let dir = dir_at(&view, px as f32 + 0.5, py as f32 + 0.5);
            if dir.y < -0.03 {
                // The ground: left alone, bit for bit.
                assert_eq!(image[i], clear[i], "ground pixel {px},{py}");
                ground += 1;
            } else if dir.y > 0.02 {
                // The GPU's atan2 and asin round differently: the layer is read within a
                // twentieth of a texel of the twin's point, so the pixel lies between the
                // composites at those points.
                let g = cloud_sky_coord(dir);
                let mut lo = [f32::MAX; 3];
                let mut hi = [f32::MIN; 3];
                let mut t = 1.0f32;
                for (dx, dy) in [
                    (-0.05, -0.05),
                    (0.05, -0.05),
                    (-0.05, 0.05),
                    (0.05, 0.05),
                    (0.0, 0.0),
                ] {
                    let c = cloud_sky_at(&layer, coord_dir([g[0] + dx, g[1] + dy]));
                    t = t.min(c[3]);
                    for k in 0..3 {
                        let v = clear[i][k] * c[3] + c[k];
                        lo[k] = lo[k].min(v);
                        hi[k] = hi[k].max(v);
                    }
                }
                for k in 0..3 {
                    let slack = 2e-3 * hi[k].max(1.0);
                    let e =
                        (lo[k] - image[i][k]).max(image[i][k] - hi[k]).max(0.0) / hi[k].max(1.0);
                    worst = worst.max(e);
                    assert!(
                        image[i][k] >= lo[k] - slack && image[i][k] <= hi[k] + slack,
                        "sky pixel {px},{py}: {:?} vs {lo:?}..{hi:?}",
                        image[i]
                    );
                }
                sky_px += 1;
                cloudy += usize::from(t < 0.9);
            }
        }
    }
    println!(
        "flat clouds: {sky_px} sky pixels, {cloudy} cloudy, {ground} ground; worst {worst:.5}"
    );
    assert!(
        cloudy > 100 && ground > 500,
        "{cloudy} cloudy, {ground} ground"
    );
    for (pass, ms) in rig.env.pass_timings(rig.r.device()) {
        println!("{pass}: {ms:.3} ms");
    }
}

#[test]
fn flat_mode_refreshes_a_sixty_fourth_a_frame() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(cumulus(0.5)));
    flat(&mut rig);
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.5, -1.0));
    rig.frame(&view);
    let [w, h] = CLOUD_SKY_SIZE;
    let whole = u64::from(w * h);
    assert_eq!(rig.env.cloud_sky_marches(), whole);
    // Nothing moves: nothing is marched.
    for _ in 0..10 {
        rig.frame(&view);
    }
    assert_eq!(rig.env.cloud_sky_marches(), whole);
    // The clouds drift: a sixty-fourth a frame.
    for k in 1..=70u64 {
        rig.env.set_cloud_drift([k as f64 * 5.0, 0.0]);
        rig.frame(&view);
        assert_eq!(rig.env.cloud_sky_marches(), whole + k * whole / 64);
    }
    // Back to volumetric: the table goes with nothing reading it.
    rig.set("r.env.cloud_mode", SettingValue::Text("volumetric".into()));
    rig.frame(&view);
    assert_eq!(rig.env.cloud_layer(), None);
    assert!(rig.env.cloud_outputs(ViewId(0)).is_some());
}

#[test]
fn the_flat_shadow_map_is_held_and_refreshed_in_place() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.3, 0.8, 0.4)));
    rig.env.set_clouds(Some(cumulus(0.5)));
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.0, -1.0));
    rig.frame(&view);
    let (frame, volumetric) = rig.shadow();
    // The first flat frame marches the whole map: the volumetric one, bit for bit.
    flat(&mut rig);
    rig.frame(&view);
    let (held, first) = rig.shadow();
    assert_eq!(held, frame);
    assert_eq!(first, volumetric);
    // The clouds drift: each frame marches one texel of each 8 × 8 block, the rest is kept.
    rig.env.set_cloud_drift([700.0, -300.0]);
    let n = frame.size;
    let mut last = first;
    for step in 0..64u64 {
        rig.frame(&view);
        let (now, texels) = rig.shadow();
        assert_eq!(now, held, "the frame moved");
        let pick = cloud_update_texel_in(step, 8);
        let mut changed = 0;
        for j in 0..n {
            for i in 0..n {
                let k = (j * n + i) as usize;
                if [i % 8, j % 8] == pick {
                    changed += usize::from(texels[k] != last[k]);
                } else {
                    assert_eq!(
                        texels[k], last[k],
                        "step {step}: texel {i},{j} off the pick"
                    );
                }
            }
        }
        if step == 0 {
            assert!(changed > 50, "only {changed} texels changed");
        }
        last = texels;
    }
    // After 64 frames every texel holds this drift's march: the volumetric map, bit for bit.
    rig.set("r.env.cloud_mode", SettingValue::Text("volumetric".into()));
    rig.frame(&view);
    let (_, fresh) = rig.shadow();
    assert_eq!(last, fresh);
    // A step of 5 km in flat mode makes a new frame.
    flat(&mut rig);
    rig.frame(&view);
    rig.frame(&camera(at(5_000.0, 20.0, 0.0), at(5_000.0, 20.0, -1.0)));
    let (moved, _) = rig.shadow();
    assert_ne!(moved, held);
}

// ENV-25: the density view and the goldens.

#[test]
fn the_density_view_shows_the_twins_density() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    let sky = sky();
    let inputs = inputs(Vec3::new(0.3, 0.7, -0.2));
    let clouds = two_layers(0.6);
    rig.env.set_atmosphere(Some(sky));
    rig.env.set_sky_inputs(inputs);
    rig.env.set_cloud_drift([321.0, 77.0]);
    let eye = at(1_500.0, 40.0, -800.0);
    let view = camera(eye, at(1_500.0, 40.0, -801.0));
    // Without clouds the view is off: the frame is drawn as usual.
    rig.frame(&view);
    let plain = rig.image();
    rig.set(
        "r.env.debug_view",
        SettingValue::Text("cloud_density".into()),
    );
    rig.frame(&view);
    assert_eq!(rig.image(), plain, "the density view drew without clouds");
    rig.env.set_clouds(Some(clouds.clone()));
    rig.frame(&view);
    let image = rig.image();
    let params = sky.params_for(&inputs);
    let mut twin = CloudTwin::new(
        &clouds,
        CloudCoverage::uniform(inputs.cloud_cover, 0.0),
        [321.0, 77.0],
        params.planet_radius_km * 1000.0,
    );
    let layers = clouds.used();
    let (mut worst, mut dense) = (0.0f32, 0);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (li, x, z, alt) =
                cloud_density_point(&layers, eye, [SIZE, SIZE], px as f32 + 0.5, py as f32 + 0.5)
                    .expect("a layer");
            let want = twin.density(li, x, z, alt).min(1.0);
            let got = image[(py * SIZE + px) as usize];
            let e = (got[0] - want).abs();
            worst = worst.max(e);
            assert!(e < 0.02, "pixel {px},{py} (layer {li}): {got:?} vs {want}");
            assert_eq!([got[1], got[2], got[3]], [got[0], got[0], 1.0]);
            dense += usize::from(want > 0.1);
        }
    }
    println!("density view: worst {worst:.4}, {dense} dense pixels");
    assert!(dense > 200, "only {dense} dense pixels");
    // Off again: the clouds draw as before.
    rig.set("r.env.debug_view", SettingValue::Text("off".into()));
    rig.frame(&view);
    assert_ne!(rig.image(), image);
}

fn golden_tonemap(radiance: &[[f32; 4]], exposure: f32) -> euc_verify::image::Image {
    let mut rgba = Vec::with_capacity(radiance.len() * 4);
    for px in radiance {
        for c in &px[..3] {
            let v = 1.0 - (-c.max(0.0) * exposure * 1.5).exp();
            let srgb = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            rgba.push((srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        rgba.push(255);
    }
    euc_verify::image::Image::new(SIZE, SIZE, rgba).expect("image")
}

/// On a software driver, `image` against golden `name` (FLIP mean at most 0.01, ENV-03's
/// threshold), or written with `EUC_ENV_BLESS=1`.
fn against_golden(device: &Device, name: &str, image: &euc_verify::image::Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"));
    if std::env::var_os("EUC_ENV_BLESS").is_some() {
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = euc_verify::image::Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with EUC_ENV_BLESS=1", path.display()));
    let result =
        euc_verify::image::flip(&golden, image, euc_verify::image::DEFAULT_PPD, &[]).expect("flip");
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn sun_at(elevation_deg: f32, azimuth_deg: f32) -> Vec3 {
    let (e, a) = (elevation_deg.to_radians(), azimuth_deg.to_radians());
    Vec3::new(e.cos() * a.sin(), e.sin(), -e.cos() * a.cos())
}

/// The frame after clouds are set (every texel marched), tone-mapped about its median against
/// golden `name`.
fn shoot(
    rig: &mut Rig,
    view: &View,
    name: &str,
    inputs: SkyInputs,
    clouds: Clouds,
) -> Vec<[f32; 4]> {
    rig.env.set_clouds(None);
    rig.frame(view);
    rig.env.set_sky_inputs(inputs);
    rig.env.set_clouds(Some(clouds));
    rig.frame(view);
    let image = rig.image();
    let mut lumas: Vec<f32> = image.iter().map(|p| luma(*p)).collect();
    lumas.sort_by(f32::total_cmp);
    let median = lumas[lumas.len() / 2];
    against_golden(
        rig.r.device(),
        name,
        &golden_tonemap(&image, 0.18 / median.max(1e-3)),
    );
    image
}

fn day(elevation: f32, azimuth: f32) -> SkyInputs {
    SkyInputs {
        to_sun: sun_at(elevation, azimuth),
        to_moon: Vec3::new(0.3, -0.8, 0.5).normalize_or_zero(),
        ..SkyInputs::default()
    }
}

/// Cumulus and cirrus over a day, an overcast, a front and a moonlit night against their
/// goldens on the software driver, with numbers that hold on any GPU.
#[test]
fn cloud_goldens() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(AtmosphereSky {
        star_brightness: 0.0,
        moon_angular_radius_rad: 0.02,
        ..AtmosphereSky::default()
    }));
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.35, -1.0));
    for (name, elevation, azimuth) in [
        ("clouds_morning", 8.0, -50.0),
        ("clouds_noon", 60.0, 150.0),
        ("clouds_evening", 3.0, 20.0),
    ] {
        let image = shoot(
            &mut rig,
            &view,
            name,
            day(elevation, azimuth),
            two_layers(0.5),
        );
        assert!(
            image.iter().all(|p| p.iter().all(|c| c.is_finite())),
            "{name}"
        );
    }
    // An overcast: a raining stratus over the whole sky lights the frame grey.
    let overcast = Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Fixed(1.0),
            ..CloudLayer::stratus()
        }],
        wind_m_s: None,
    };
    rig.env
        .set_cloud_coverage(Some(CloudCoverage::uniform(1.0, 4.0)));
    let image = shoot(
        &mut rig,
        &view,
        "clouds_overcast",
        day(40.0, 30.0),
        overcast,
    );
    let upper = &image[..(SIZE * SIZE / 3) as usize];
    let mean = |c: usize| upper.iter().map(|p| p[c]).sum::<f32>() / upper.len() as f32;
    let blue_over_red = mean(2) / mean(0);
    assert!(
        (0.8..1.25).contains(&blue_over_red),
        "the overcast is not grey: {blue_over_red}"
    );
    // A front: 10% cover giving way to 90% six kilometres ahead.
    rig.env.set_cloud_coverage(Some(CloudCoverage::from_fn(
        64,
        1_000.0,
        (-32_000.0, -32_000.0),
        |_, z| if z > -6_000.0 { (0.1, 0.0) } else { (0.9, 0.0) },
    )));
    let front = Clouds {
        layers: vec![CloudLayer {
            cover: CloudCover::Weather { scale: 1.0 },
            ..CloudLayer::cumulus()
        }],
        wind_m_s: None,
    };
    shoot(&mut rig, &view, "clouds_front", day(35.0, 120.0), front);
    let out = rig.env.cloud_outputs(ViewId(0)).expect("outputs");
    let march = rig.read(out.clouds, 0);
    let w = out.size[0];
    // Low over the horizon the rays reach the overcast beyond the front; high up they meet the
    // clouds over the eye, where the cover is a tenth.
    let (mut far, mut near) = ((0, 0), (0, 0));
    for y in 0..out.size[1] {
        for x in 0..w {
            let d = dir_at(&view, (x as f32 + 0.5) * 4.0, (y as f32 + 0.5) * 4.0);
            let cloudy = usize::from(march[(y * w + x) as usize][3] < 0.5);
            if d.y > 0.03 && d.y < 0.15 {
                far.0 += cloudy;
                far.1 += 1;
            } else if d.y > 0.5 {
                near.0 += cloudy;
                near.1 += 1;
            }
        }
    }
    let (far, near) = (
        far.0 as f32 / far.1.max(1) as f32,
        near.0 as f32 / near.1.max(1) as f32,
    );
    println!("front: {far} cloudy low, {near} high");
    assert!(far > near + 0.3, "the front: {far} cloudy low, {near} high");
    rig.env.set_cloud_coverage(None);
    // A night under a three-quarter moon: dark, and the clouds lit above the sky between them.
    let night = SkyInputs {
        to_sun: Vec3::new(0.2, -0.7, 0.6).normalize_or_zero(),
        to_moon: Vec3::new(-0.3, 0.6, -0.7).normalize_or_zero(),
        moon_phase: 0.75,
        ..SkyInputs::default()
    };
    let image = shoot(&mut rig, &view, "clouds_night", night, two_layers(0.5));
    let out = rig.env.cloud_outputs(ViewId(0)).expect("outputs");
    let march = rig.read(out.clouds, 0);
    let w = out.size[0];
    let (mut thick, mut clear) = (Vec::new(), Vec::new());
    for py in 0..SIZE {
        for px in 0..SIZE {
            if dir_at(&view, px as f32 + 0.5, py as f32 + 0.5).y < 0.05 {
                continue;
            }
            let t = march[((py / 4) * w + px / 4) as usize][3];
            let l = luma(image[(py * SIZE + px) as usize]);
            if t < 0.3 {
                thick.push(l);
            } else if t > 0.98 {
                clear.push(l);
            }
        }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let all = image.iter().map(|p| luma(*p)).sum::<f32>() / image.len() as f32;
    println!(
        "night: mean {all} nits; moonlit clouds {} nits over {} pixels, clear sky {} over {}",
        mean(&thick),
        thick.len(),
        mean(&clear),
        clear.len()
    );
    assert!(all < 1.0, "the night is {all} nits");
    assert!(!thick.is_empty() && !clear.is_empty());
    assert!(
        mean(&thick) > mean(&clear),
        "the moon does not light the clouds"
    );
}

// ENV-21: the cooked noise set.

/// The procedural set, made once for every test of this binary (about 14 s in a debug build).
fn procedural_set() -> Arc<euc_env_render::CloudNoiseSet> {
    static SET: std::sync::OnceLock<Arc<euc_env_render::CloudNoiseSet>> =
        std::sync::OnceLock::new();
    Arc::clone(SET.get_or_init(|| Arc::new(euc_env_render::CloudNoiseSet::procedural())))
}

/// The three noise textures read back: the shape and detail noise's RGBA bytes, slice by
/// slice, and the coverage noise's values.
fn read_noise(rig: &Rig) -> (Vec<u8>, Vec<u8>, Vec<f32>) {
    let [shape, detail, cover] = rig.env.cloud_noise_textures().expect("noise textures");
    let device = rig.r.device();
    let slices = |texture: Texture, n: u32| -> Vec<u8> {
        (0..n)
            .flat_map(|z| device.read_texture(texture, 0, z).expect("read").bytes)
            .collect()
    };
    let cover = rig.read(cover, 0).iter().map(|t| t[0]).collect();
    (slices(shape, 128), slices(detail, 32), cover)
}

#[test]
fn the_cooked_noise_is_the_bake() {
    let Some(mut rig) = Rig::new(false) else {
        return;
    };
    rig.env.set_atmosphere(Some(sky()));
    rig.env.set_sky_inputs(inputs(Vec3::new(0.5, 0.6, -0.3)));
    rig.env.set_clouds(Some(cumulus(0.5)));
    rig.env.set_sky_capture(true);
    let view = camera(at(0.0, 20.0, 0.0), at(0.0, 20.5, -1.0));
    assert_eq!(
        rig.env.cloud_noise_source(),
        euc_env_render::CloudNoiseSource::None
    );
    rig.frame(&view);
    assert_eq!(
        rig.env.cloud_noise_source(),
        euc_env_render::CloudNoiseSource::Baked
    );
    let (shape, detail, cover) = read_noise(&rig);
    let set = procedural_set();

    // The bake against the cooked set: within one 8-bit step everywhere, and few texels off.
    let compare = |baked: &[u8], cooked: &[u8], channels: usize, what: &str| -> (usize, usize) {
        let mut off = 0;
        for (t, (b, c)) in baked
            .as_chunks::<4>()
            .0
            .iter()
            .zip(cooked.chunks_exact(channels))
            .enumerate()
        {
            for k in 0..channels {
                let d = b[k].abs_diff(c[k]);
                assert!(
                    d <= 1,
                    "{what} texel {t} channel {k}: baked {} cooked {}",
                    b[k],
                    c[k]
                );
                off += usize::from(d != 0);
            }
            assert_eq!(
                &b[channels..],
                &[0, 0, 255][channels - 1..],
                "{what} texel {t}"
            );
        }
        (off, cooked.len())
    };
    let cooked_shape: Vec<u8> = set.shape().iter().flatten().copied().collect();
    let (shape_off, shape_n) = compare(&shape, &cooked_shape, 2, "shape");
    let (detail_off, detail_n) = compare(&detail, set.detail(), 1, "detail");
    println!(
        "texels one step off the bake: shape {shape_off} of {shape_n} ({:.4}%), detail \
         {detail_off} of {detail_n} ({:.4}%)",
        100.0 * shape_off as f64 / shape_n as f64,
        100.0 * detail_off as f64 / detail_n as f64,
    );
    assert!(shape_off * 100 < shape_n && detail_off * 100 < detail_n);
    // The coverage noise is made on the CPU either way.
    assert_eq!(cover, set.cover_values());

    // With the set the textures hold its texels exactly, and the cloudy sky table is marched
    // whole again.
    settle_cloud_sky(&mut rig, &view);
    let marches = rig.env.cloud_sky_marches();
    rig.env.set_cloud_noise(Some(Arc::clone(&set)));
    rig.frame(&view);
    assert_eq!(
        rig.env.cloud_noise_source(),
        euc_env_render::CloudNoiseSource::Cooked
    );
    let [w, h] = CLOUD_SKY_SIZE;
    assert_eq!(rig.env.cloud_sky_marches(), marches + u64::from(w * h));
    let (up_shape, up_detail, up_cover) = read_noise(&rig);
    let expand = |cooked: &[u8], channels: usize| -> Vec<u8> {
        cooked
            .chunks_exact(channels)
            .flat_map(|c| {
                let mut t = [0, 0, 0, 255];
                t[..channels].copy_from_slice(c);
                t
            })
            .collect()
    };
    assert!(
        up_shape == expand(&cooked_shape, 2),
        "the shape noise is not the set's"
    );
    assert!(
        up_detail == expand(set.detail(), 1),
        "the detail noise is not the set's"
    );
    assert_eq!(up_cover, set.cover_values());
    // A frame with the same set uploads nothing new and marches nothing.
    let marches = rig.env.cloud_sky_marches();
    rig.frame(&view);
    assert_eq!(rig.env.cloud_sky_marches(), marches);

    // The set dropped: the bake again, bit for bit.
    rig.env.set_cloud_noise(None);
    rig.frame(&view);
    assert_eq!(
        rig.env.cloud_noise_source(),
        euc_env_render::CloudNoiseSource::Baked
    );
    let again = read_noise(&rig);
    assert!(
        again.0 == shape && again.1 == detail,
        "the bake is not the first bake"
    );
    assert_eq!(again.2, cover);
}

#[test]
fn cooked_noise_gives_the_twins_clouds() {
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
    let drift = [1_234.5, -987.0];
    rig.env.set_atmosphere(Some(sky));
    rig.env.set_sky_inputs(inputs);
    rig.env.set_clouds(Some(clouds.clone()));
    rig.env.set_cloud_drift(drift);
    rig.set("r.env.cloud_steps", SettingValue::Int(32));
    rig.set("r.env.cloud_light_steps", SettingValue::Int(4));
    rig.set("r.env.cloud_temporal", SettingValue::Bool(false));
    let eye = at(300.0, 50.0, -200.0);
    let view = camera(eye, at(301.0, 50.7, -200.4));

    // The bake's march and shadow map, then the cooked set's.
    rig.frame(&view);
    let out = rig.env.cloud_outputs(ViewId(0)).expect("cloud outputs");
    let baked = rig.read(out.clouds, 0);
    let (_, baked_shadow) = rig.shadow();
    let set = procedural_set();
    rig.env.set_cloud_noise(Some(Arc::clone(&set)));
    rig.frame(&view);
    let out = rig.env.cloud_outputs(ViewId(0)).expect("cloud outputs");
    let cooked = rig.read(out.clouds, 0);
    let (frame, cooked_shadow) = rig.shadow();

    // Against the twin reading the same set, at ENV-06's bounds.
    let params = sky.params_for(&inputs);
    let luts = AtmosphereLuts::build(&params);
    let light = CloudLighting::new(&sky, &inputs, None);
    let mut twin = CloudTwin::new(
        &clouds,
        CloudCoverage::uniform(inputs.cloud_cover, 0.0),
        drift,
        params.planet_radius_km * 1000.0,
    )
    .with_noise(Arc::clone(&set));
    let (mut cloudy, mut worst) = (0, (0.0f32, 0.0f32));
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
            let got = cooked[(y * 16 + x) as usize];
            let dt = (got[3] - want.transmittance).abs();
            worst.0 = worst.0.max(dt);
            assert!(dt < 0.03, "T at {x},{y}: {got:?} vs {want:?}");
            let scale = want.scattered.iter().fold(1.0f32, |a, v| a.max(*v));
            for c in 0..3 {
                let d = (got[c] - want.scattered[c]).abs() / scale;
                worst.1 = worst.1.max(d);
                assert!(d < 0.06, "light {c} at {x},{y}: {got:?} vs {want:?}");
            }
            cloudy += usize::from(want.transmittance < 0.9);
        }
    }
    assert!(cloudy >= 4, "only {cloudy} cloudy texels");
    let mut worst_shadow = 0.0f32;
    for j in (0..256).step_by(13) {
        for i in (0..256).step_by(13) {
            let (x, z) = frame.texel_xz(i, j);
            let want = twin.shadow(x, z, frame.plane_m, frame.to_light);
            let got = cooked_shadow[(j * 256 + i) as usize];
            worst_shadow = worst_shadow.max((got - want).abs());
            assert!((got - want).abs() < 0.02, "shadow {i},{j}: {got} vs {want}");
        }
    }

    // Against the bake: the one-step texels move the image by little.
    let mut image = (0.0f32, 0.0f32);
    for (b, c) in baked.iter().zip(&cooked) {
        image.0 = image.0.max((b[3] - c[3]).abs());
        let scale = b[..3].iter().fold(1.0f32, |a, v| a.max(*v));
        for k in 0..3 {
            image.1 = image.1.max((b[k] - c[k]).abs() / scale);
        }
    }
    let shadow_vs_bake = baked_shadow
        .iter()
        .zip(&cooked_shadow)
        .fold(0.0f32, |a, (b, c)| a.max((b - c).abs()));
    println!(
        "against the twin: worst transmittance {:.4}, light {:.4}, shadow {worst_shadow:.4}; \
         against the bake: transmittance {:.2e}, light {:.2e}, shadow {shadow_vs_bake:.2e}",
        worst.0, worst.1, image.0, image.1
    );
    assert!(image.0 < 0.002 && image.1 < 0.002 && shadow_vs_bake < 0.005);
}

/// No GPU needed: the twin reading the procedural set is the twin making its own texels, bit
/// for bit, so the cooked set gives the clouds the procedural noise gives on the CPU.
#[test]
fn the_twin_with_the_procedural_set_is_the_twin() {
    let clouds = Clouds {
        layers: vec![
            CloudLayer {
                cover: CloudCover::Fixed(0.6),
                ..CloudLayer::cumulus()
            },
            CloudLayer {
                cover: CloudCover::Fixed(0.8),
                ..CloudLayer::stratus()
            },
        ],
        wind_m_s: None,
    };
    let coverage = CloudCoverage::uniform(0.5, 0.3);
    let drift = [517.25, -3_001.5];
    let mut own = CloudTwin::new(&clouds, coverage.clone(), drift, 6.36e6);
    let mut cooked = CloudTwin::new(&clouds, coverage, drift, 6.36e6).with_noise(procedural_set());
    let mut cloudy = 0;
    for k in 0..4_000u32 {
        let x = f64::from(k) * 37.3 - 70_000.0;
        let z = f64::from(k % 97) * 211.7 - 9_000.0;
        for layer in 0..2 {
            let l = clouds.layers[layer];
            let alt = l.base_m + l.thickness_m * ((k % 13) as f32 + 0.5) / 13.0;
            let a = own.density(layer, x, z, alt);
            let b = cooked.density(layer, x, z, alt);
            assert_eq!(a.to_bits(), b.to_bits(), "layer {layer} at {x},{z},{alt}");
            assert_eq!(
                own.column_cover(layer, x, z).to_bits(),
                cooked.column_cover(layer, x, z).to_bits()
            );
            cloudy += usize::from(a > 0.0);
        }
    }
    assert!(cloudy > 1_000, "only {cloudy} cloudy samples");
}
