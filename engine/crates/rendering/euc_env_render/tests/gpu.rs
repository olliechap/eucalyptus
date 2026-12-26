//! GPU tests of the sky and fog pass on whatever adapter is present (lavapipe in CI). Each test
//! renders offscreen, copies `scene.hdr` out after the pass and compares pixels with the CPU
//! references in `euc_env_render::sky`. They return early without an adapter.
//!
//! The sunset and haze goldens in `tests/goldens/` are checked on a software driver; after a
//! deliberate change to the look, rewrite them with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test gpu goldens` and review the PNGs.

use std::sync::{Arc, Mutex};

use euc_env_render::{
    composite, fog_amount_ray, fog_inscatter, sky_ambient, sky_radiance, AnalyticSky,
    AtmosphereSky, DistanceFog, EnvironmentFeature, EnvironmentHandle, FogMedia, FogReference,
    FogSettings, HeightFog, SkyBrightness, SkyGradient, Sun, SKY_FOG_PASS,
};
use euc_lighting::{LightDesc, LightingFeature, SkyLight};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, GeometryId, InsertionPoint, InstanceDesc, MaterialId, MaterialParams,
    MeshData, PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer,
    RendererDesc, TextureRead, TextureWrite, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const SIZE: u32 = 64;

fn hdr_texture(ctx: &PrepareContext<'_>, label: &str) -> Result<Texture, RenderError> {
    Ok(ctx.device.create_texture(&TextureDesc::d2(
        label,
        SIZE,
        SIZE,
        Format::Rgba16Float,
        TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
    ))?)
}

/// Clears `scene.hdr` to black after the deferred path's shading, so fog over geometry shows
/// as inscatter times fog amount.
struct Blackout(Option<Texture>);

impl RenderFeature for Blackout {
    fn name(&self) -> &'static str {
        "test.blackout"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let t = hdr_texture(ctx, "test.black")?;
        ctx.device.write_texture(
            t,
            &TextureRegion::full(SIZE, SIZE),
            &vec![0u8; (SIZE * SIZE * 8) as usize],
            None,
        )?;
        self.0 = Some(t);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(black) = self.0 else { return };
        graph.add_pass(
            "test.blackout",
            InsertionPoint::Lighting,
            PassKind::Copy,
            move |pass| {
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = hdr.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(black, &region, dst, &region);
                    }
                })
            },
        );
    }
}

/// Copies `scene.hdr` out after the environment pass.
struct Grab(Arc<Mutex<Option<Texture>>>);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.0.lock().unwrap() = Some(hdr_texture(ctx, "test.grab")?);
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

struct Rig {
    r: Renderer,
    env: EnvironmentHandle,
    grab: Arc<Mutex<Option<Texture>>>,
    cube: GeometryId,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

impl Rig {
    fn new(blackout: bool, lighting: Option<LightingFeature>) -> Option<Self> {
        Self::build(blackout, lighting, false)
    }

    /// With `env_first`, the environment is added before lighting, the wrong way round.
    fn build(blackout: bool, lighting: Option<LightingFeature>, env_first: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut env = EnvironmentFeature::new();
        let handle = env.handle();
        if let Some(lighting) = &lighting {
            env = env.with_lighting(lighting.handle());
        }
        let mut env = Some(env);
        if env_first {
            r.add_feature(Box::new(env.take().unwrap()))
                .expect("environment");
        }
        if let Some(lighting) = lighting {
            r.add_feature(Box::new(lighting)).expect("lighting");
        }
        if blackout {
            r.add_feature(Box::new(Blackout(None))).expect("blackout");
        }
        if let Some(env) = env {
            r.add_feature(Box::new(env)).expect("environment");
        }
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        Some(Self {
            r,
            env: handle,
            grab,
            cube,
        })
    }

    fn add_box(&mut self, center: Vec3, size: Vec3) -> MaterialId {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
        material
    }

    fn render(&mut self, view: &View) -> Vec<[f32; 4]> {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        let texture = self.grab.lock().unwrap().expect("grab texture");
        self.r
            .device()
            .read_texture(texture, 0, 0)
            .expect("read")
            .to_f32()
            .expect("texels")
    }
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// World direction through the centre of pixel `(x, y)`.
fn pixel_dir(view: &View, x: u32, y: u32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0;
    view.rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
        .normalize_or_zero()
}

fn rel(a: f32, b: f32) -> f32 {
    (a - b).abs() / b.abs().max(1e-3)
}

fn no_fog() -> FogSettings {
    FogSettings {
        enabled: false,
        ..FogSettings::default()
    }
}

#[test]
fn sky_matches_the_cpu_model_at_sample_directions() {
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    let sky = AnalyticSky::default();
    // A wide sun so its disc covers pixel centres.
    let sun = Sun {
        to_sun: Vec3::new(0.0, 0.25, -1.0).normalize_or_zero(),
        angular_radius_rad: 0.05,
        color: [1.0, 0.9, 0.8],
        illuminance_lux: 200.0,
    };
    rig.env.set_sun(sun);
    rig.env.set_fog(no_fog());
    let mut worst = 0.0f32;
    let mut checked = 0;
    for target in [at(0.0, 0.0, -1.0), at(0.0, 1.0, -0.3), at(1.0, -0.3, 0.0)] {
        let view = camera(at(0.0, 0.0, 0.0), target);
        let image = rig.render(&view);
        for y in (2..SIZE).step_by(6) {
            for x in (2..SIZE).step_by(6) {
                let dir = pixel_dir(&view, x, y);
                // Skip the disc's rim, where one ulp decides inside or out.
                let edge = dir.dot(sun.to_sun) - sun.angular_radius_rad.cos();
                if edge.abs() < 2e-3 {
                    continue;
                }
                let want = sky_radiance(&sky, &sun, dir);
                let got = image[(y * SIZE + x) as usize];
                for c in 0..3 {
                    worst = worst.max(rel(got[c], want[c]));
                }
                checked += 1;
            }
        }
    }
    assert!(
        checked > 200 && worst < 0.01,
        "worst {worst} over {checked}"
    );
    // Looking at the sun: the disc, at lux over its solid angle.
    let view = camera(at(0.0, 0.0, 0.0), WorldPos(DVec3::new(0.0, 0.25, -1.0)));
    let image = rig.render(&view);
    let centre = image[(32 * SIZE + 32) as usize];
    let want = sky_radiance(&sky, &sun, pixel_dir(&view, 32, 32));
    assert!(
        want[0] > 20_000.0 && rel(centre[0], want[0]) < 0.01,
        "{centre:?} vs {want:?}"
    );
    // The gradient: brighter and whiter toward the horizon than overhead, away from the sun.
    let up = sky_radiance(&sky, &sun, Vec3::new(0.0, 1.0, 0.3));
    let low = sky_radiance(&sky, &sun, Vec3::new(0.0, 0.05, 1.0));
    assert!(low[0] / low[2] > up[0] / up[2]);
}

/// A dusk ramp for the tests: a deep blue zenith, a lavender horizon, an orange band.
fn dusk() -> SkyGradient {
    SkyGradient {
        zenith: [0.3, 0.38, 0.9],
        horizon: [0.9, 0.7, 0.85],
        horizon_sun: [1.0, 0.5, 0.2],
        sun_side_power: 3.0,
        falloff: 4.0,
        glow: 2.5,
        glow_power: 8.0,
    }
}

/// Distance haze over the sky on the GPU agrees with the CPU's `composite`: it pales the
/// horizon and leaves the zenith its gradient colour.
#[test]
fn distance_haze_over_the_sky_spares_the_zenith() {
    let Some(mut rig) = Rig::new(true, None) else {
        return;
    };
    let sky = AnalyticSky {
        gradient: Some(dusk()),
        sun_disc: false,
        ..AnalyticSky::default()
    };
    let e = 5f32.to_radians();
    let sun = Sun {
        to_sun: Vec3::new(0.0, e.sin(), -e.cos()),
        ..Sun::default()
    };
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.0,
            height: 0.0,
        },
        distance: Some(DistanceFog::default()),
        ..FogSettings::default()
    };
    rig.env.set_sky(sky);
    rig.env.set_sun(sun);
    rig.env.set_fog(fog);
    let mut worst = 0.0f32;
    let mut checked = 0;
    for target in [at(0.0, 2.05, 1.0), at(0.0, 3.0, -0.3)] {
        let view = camera(at(0.0, 2.0, 0.0), target);
        let image = rig.render(&view);
        for y in (2..SIZE).step_by(6) {
            for x in (2..SIZE).step_by(6) {
                let dir = pixel_dir(&view, x, y);
                let want = composite(&sky, &sun, &fog, 2.0, dir, None);
                let got = image[(y * SIZE + x) as usize];
                for c in 0..3 {
                    worst = worst.max(rel(got[c], want[c]));
                }
                checked += 1;
            }
        }
    }
    assert!(
        checked > 150 && worst < 0.02,
        "worst {worst} over {checked}"
    );
    // Straight up the sky is as it is without haze, within a few percent.
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 3.0, -0.001));
    let hazy = rig.render(&view)[(32 * SIZE + 32) as usize];
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..fog
    });
    let clear = rig.render(&view)[(32 * SIZE + 32) as usize];
    for c in 0..3 {
        assert!(
            rel(hazy[c], clear[c]) < 0.03,
            "zenith {hazy:?} vs {clear:?}"
        );
    }
}

/// A sunset gradient sky on the GPU agrees with the CPU reference, and is warmer toward the
/// sun's horizon than overhead.
#[test]
fn a_gradient_sky_matches_the_cpu_model() {
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    let sky = AnalyticSky {
        gradient: Some(dusk()),
        sun_disc: false,
        ..AnalyticSky::default()
    };
    let e = 5f32.to_radians();
    let sun = Sun {
        to_sun: Vec3::new(0.0, e.sin(), -e.cos()),
        ..Sun::default()
    };
    rig.env.set_sky(sky);
    rig.env.set_sun(sun);
    rig.env.set_fog(no_fog());
    let mut worst = 0.0f32;
    let mut checked = 0;
    for target in [
        at(0.0, 0.05, -1.0),
        at(0.0, 1.0, -0.3),
        at(0.0, 0.1, 1.0),
        at(1.0, -0.2, 0.0),
    ] {
        let view = camera(at(0.0, 0.0, 0.0), target);
        let image = rig.render(&view);
        for y in (2..SIZE).step_by(6) {
            for x in (2..SIZE).step_by(6) {
                let dir = pixel_dir(&view, x, y);
                let want = sky_radiance(&sky, &sun, dir);
                let got = image[(y * SIZE + x) as usize];
                for c in 0..3 {
                    worst = worst.max(rel(got[c], want[c]));
                }
                checked += 1;
            }
        }
    }
    assert!(
        checked > 300 && worst < 0.01,
        "worst {worst} over {checked}"
    );
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.05, -1.0));
    let image = rig.render(&view);
    let band = image[(34 * SIZE + 32) as usize];
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 1.0, -0.001));
    let image = rig.render(&view);
    let zenith = image[(32 * SIZE + 32) as usize];
    assert!(
        band[0] / band[2] > 3.0 * zenith[0] / zenith[2],
        "band {band:?} zenith {zenith:?}"
    );
}

/// Camera-relative height fog and distance haze on the GPU agree with the CPU's
/// `FogSettings::amount`, and fog a far wall the same from two camera heights.
#[test]
fn camera_fog_and_distance_haze_match_the_cpu_model() {
    let Some(mut rig) = Rig::new(true, None) else {
        return;
    };
    let sky = AnalyticSky::default();
    let sun = Sun::default();
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.004,
            height: -20.0,
        },
        reference: FogReference::Camera,
        distance: Some(DistanceFog {
            start_m: 60.0,
            density: 0.003,
            sky_fade_deg: 15.0,
            max_opacity: 1.0,
        }),
        ..FogSettings::default()
    };
    rig.env.set_sun(sun);
    rig.env.set_fog(fog);
    // A tall wall 300 m ahead.
    rig.add_box(Vec3::new(0.0, 150.0, -300.5), Vec3::new(2000.0, 600.0, 1.0));
    let mut centre = Vec::new();
    for eye in [5.0f32, 120.0] {
        let view = camera(at(0.0, eye as f64, 0.0), at(0.0, eye as f64, -1.0));
        let image = rig.render(&view);
        for y in (4..SIZE).step_by(8) {
            let x = 32;
            let dir = pixel_dir(&view, x, y);
            let distance = 300.0 / -dir.z;
            let want = fog.amount(eye, dir.y, distance);
            let inscatter = fog_inscatter(&sky, &sun, &fog, dir);
            let got = image[(y * SIZE + x) as usize][1] / inscatter[1];
            assert!(
                (got - want).abs() < 0.01,
                "eye {eye}: {got} vs {want} at {distance} m"
            );
        }
        centre.push(image[(32 * SIZE + 32) as usize][1]);
    }
    assert!(
        rel(centre[0], centre[1]) < 0.01 && centre[0] > 0.0,
        "the far wall is fogged alike from 5 m and 120 m: {centre:?}"
    );

    // The haze stops at the most it may hide.
    let clear = FogSettings {
        distance: fog.distance.map(|d| DistanceFog {
            max_opacity: 0.25,
            ..d
        }),
        ..fog
    };
    rig.env.set_fog(clear);
    let view = camera(at(0.0, 5.0, 0.0), at(0.0, 5.0, -1.0));
    let image = rig.render(&view);
    let dir = pixel_dir(&view, 32, 32);
    let want = clear.amount(5.0, dir.y, 300.0 / -dir.z);
    let got = image[(32 * SIZE + 32) as usize][1] / fog_inscatter(&sky, &sun, &clear, dir)[1];
    assert!((got - want).abs() < 0.01, "capped: {got} vs {want}");
    assert!(want < fog.amount(5.0, dir.y, 300.0 / -dir.z) - 0.1);
}

/// ENV-45: a material's share of the fog, with each kind of fog. The scene under it is black,
/// so what is drawn is the fog alone.
#[test]
fn a_material_takes_its_share_of_every_kind_of_fog() {
    let Some(mut rig) = Rig::new(true, None) else {
        return;
    };
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.004,
            height: 0.0,
        },
        ..FogSettings::default()
    };
    // Two walls side by side, 200 m ahead, with the sky over them.
    let left = rig.add_box(Vec3::new(-100.0, 0.0, -200.0), Vec3::new(198.0, 60.0, 1.0));
    rig.add_box(Vec3::new(100.0, 0.0, -200.0), Vec3::new(198.0, 60.0, 1.0));
    let view = camera(at(0.0, 5.0, 0.0), at(0.0, 5.0, -1.0));
    let pixel = |x: u32, y: u32| (y * SIZE + x) as usize;
    let (near_left, near_right, sky) = (pixel(12, 32), pixel(52, 32), pixel(12, 2));
    for kind in ["analytic", "atmosphere", "froxel"] {
        rig.env.set_fog(fog);
        rig.env
            .set_atmosphere((kind == "atmosphere").then(AtmosphereSky::default));
        rig.env.set_fog_media((kind == "froxel").then(|| FogMedia {
            density: 0.01,
            ..FogMedia::default()
        }));
        let render = |rig: &mut Rig, share: f32| {
            rig.r.scene_mut().set_material_fog(left, share).unwrap();
            rig.render(&view)
        };
        let all = render(&mut rig, 1.0);
        assert!(all[near_left][2] > 0.0, "{kind}: no fog to see");
        for share in [0.0, 0.25] {
            let some = render(&mut rig, share);
            // Far off, the froxel fog wavers a few percent from frame to frame whatever the share.
            let far = if kind == "froxel" { 0.1 } else { 0.01 };
            for (what, at, share, within) in [
                ("the wall", near_left, share, 0.01),
                ("the other wall", near_right, 1.0, 0.01),
                ("the sky", sky, 1.0, far),
            ] {
                for c in 0..3 {
                    let (got, want) = (some[at][c], all[at][c] * share);
                    assert!(
                        (got - want).abs() <= all[at][c] * within,
                        "{kind} at {share}, {what}: {got}, not {want}"
                    );
                }
            }
        }
    }
    let nan = rig.r.scene_mut().set_material_fog(left, f32::NAN);
    assert!(nan.is_ok() && !rig.r.scene().has_material_fog());
}

#[test]
fn fog_grows_with_distance_and_thins_with_height() {
    let Some(mut rig) = Rig::new(true, None) else {
        return;
    };
    let sky = AnalyticSky::default();
    let sun = Sun::default();
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.02,
            height: 0.0,
        },
        ..FogSettings::default()
    };
    rig.env.set_sun(sun);
    rig.env.set_fog(fog);
    // A floor at y = 0 and a wall 50 m ahead, seen from 2 m up.
    rig.add_box(Vec3::new(0.0, -0.5, -100.0), Vec3::new(400.0, 1.0, 400.0));
    rig.add_box(Vec3::new(0.0, 30.0, -50.5), Vec3::new(400.0, 60.0, 1.0));
    let eye = 2.0f32;
    let view = camera(at(0.0, eye as f64, 0.0), at(0.0, eye as f64, -1.0));
    let image = rig.render(&view);
    let amount_at = |y: u32| {
        let x = 32;
        let dir = pixel_dir(&view, x, y);
        let to_wall = 50.0 / -dir.z;
        let to_floor = if dir.y < 0.0 {
            eye / -dir.y
        } else {
            f32::INFINITY
        };
        let distance = to_wall.min(to_floor);
        let want = fog_amount_ray(fog.height_fog, eye, dir.y, distance);
        let inscatter = fog_inscatter(&sky, &sun, &fog, dir);
        let got = image[(y * SIZE + x) as usize][1] / inscatter[1];
        (got, want, distance)
    };
    // Floor rows, from near (bottom) to far: more fog with distance.
    let floor: Vec<(f32, f32, f32)> = (36..SIZE).rev().step_by(4).map(amount_at).collect();
    // Wall rows, from low to high: less fog with height.
    let wall: Vec<(f32, f32, f32)> = (2..30).rev().step_by(4).map(amount_at).collect();
    for (got, want, distance) in floor.iter().chain(&wall) {
        assert!((got - want).abs() < 0.01, "{got} vs {want} at {distance} m");
    }
    assert!(floor.windows(2).all(|w| w[1].0 > w[0].0), "{floor:?}");
    assert!(wall.windows(2).all(|w| w[1].0 < w[0].0), "{wall:?}");
    assert!(floor[0].0 > 0.0 && wall[0].0 > 0.15);
    // Timings of a warm frame (the first includes pipeline creation on some drivers).
    rig.render(&view);
    rig.render(&view);
    let timings = rig.env.pass_timings(rig.r.device());
    for (name, ms) in &timings {
        eprintln!("env pass {name}: {ms:.3} ms");
    }
    if !timings.is_empty() {
        assert!(timings[0].0.ends_with(SKY_FOG_PASS));
    }
}

#[test]
fn the_sky_follows_lightings_sun_and_feeds_its_ambient() {
    let lighting = LightingFeature::new();
    let handle = lighting.handle();
    let Some(mut rig) = Rig::new(false, Some(lighting)) else {
        return;
    };
    handle.set_light(
        1,
        LightDesc::directional(Vec3::new(-1.0, -0.15, 0.0).normalize_or_zero(), 50_000.0),
    );
    // The environment's own sun points the other way; lighting's wins.
    rig.env.set_sun(Sun {
        to_sun: Vec3::new(-1.0, 0.15, 0.0).normalize_or_zero(),
        ..Sun::default()
    });
    rig.env.set_fog(no_fog());
    let view = camera(at(0.0, 0.0, 0.0), at(1.0, 0.1, 0.0));
    rig.render(&view);
    let image = rig.render(&view);
    let lit_sun = handle.sun().expect("lighting publishes the sun");
    let sun = Sun {
        to_sun: lit_sun.to_sun,
        angular_radius_rad: lit_sun.angular_radius_rad,
        color: lit_sun.color,
        illuminance_lux: lit_sun.illuminance_lux,
    };
    assert!(sun.to_sun.x > 0.9);
    let sky = AnalyticSky::default();
    let (x, y) = (20, 40);
    let dir = pixel_dir(&view, x, y);
    let want = sky_radiance(&sky, &sun, dir);
    let got = image[(y * SIZE + x) as usize];
    assert!(rel(got[1], want[1]) < 0.01, "{got:?} vs {want:?}");
    assert!(rig.env.draws() >= 2);
    // Lighting gets the sky's ambient.
    let fed = |handle: &euc_lighting::LightingHandle| handle.sky_radiance().unwrap();
    let (upper, _) = fed(&handle);
    let (want_up, _) = sky_ambient(&sky, &sun);
    assert!(rel(upper[1], want_up[1]) < 1e-3, "{upper:?} vs {want_up:?}");

    // With its own ambient, lighting gets that and the drawn sky stays.
    let lights = SkyBrightness::Hemispheres {
        upper: [300.0, 320.0, 360.0],
        lower: [60.0, 60.0, 55.0],
    };
    rig.env.set_sky(AnalyticSky {
        ambient: Some(lights),
        ..sky
    });
    let image = rig.render(&view);
    let (upper, lower) = fed(&handle);
    assert!(
        rel(upper[2], 360.0) < 1e-3 && rel(lower[0], 60.0) < 1e-3,
        "{upper:?} {lower:?}"
    );
    let got = image[(y * SIZE + x) as usize];
    assert!(rel(got[1], want[1]) < 0.01, "{got:?} vs {want:?}");
}

/// ENV-31: lighting gets the analytic sky's light by direction while that sky lights the scene,
/// and nothing a game gave lighting itself is replaced or hidden.
#[test]
fn lighting_gets_the_analytic_sky_by_direction() {
    let lighting = LightingFeature::new();
    let handle = lighting.handle();
    let Some(mut rig) = Rig::new(false, Some(lighting)) else {
        return;
    };
    rig.env.set_fog(no_fog());
    handle.set_light(
        1,
        LightDesc::directional(Vec3::new(-1.0, -0.1, 0.0).normalize_or_zero(), 20_000.0),
    );
    let sunset = AnalyticSky {
        gradient: Some(SkyGradient {
            zenith: [0.15, 0.2, 0.45],
            horizon: [0.5, 0.35, 0.5],
            horizon_sun: [1.6, 0.6, 0.2],
            ..SkyGradient::default()
        }),
        ..AnalyticSky::default()
    };
    rig.env.set_sky(sunset);
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.1, -1.0));
    // The first frame publishes the sun, the second feeds its sky.
    rig.render(&view);
    rig.render(&view);
    let sh = handle.sky_sh().expect("the sky's light by direction");
    let warmth = |n: Vec3| sh.irradiance(n)[0] / sh.irradiance(n)[2];
    assert!(
        warmth(Vec3::X) > 1.3 * warmth(-Vec3::X),
        "the sun side is warmer"
    );
    // The hemisphere pair is the same sky's.
    let (upper, _) = handle.sky_radiance().unwrap();
    assert!(rel(sh.irradiance(Vec3::Y)[0], upper[0] * std::f32::consts::PI) < 0.15);

    // Flat ambient on request, and back.
    let flat = AnalyticSky {
        directional_ambient: false,
        ..sunset
    };
    rig.env.set_sky(flat);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), None);
    assert_eq!(handle.sky_radiance().unwrap().0, upper);
    rig.env.set_sky(sunset);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), Some(sh));

    // A game's own harmonics stay, whatever the sky does, until the game takes them away.
    let own = euc_lighting::ShL2 {
        coeffs: [[7.0; 3]; 9],
    };
    handle.set_sky_sh(Some(own));
    rig.env.set_sky(AnalyticSky {
        night_floor: 0.01,
        ..sunset
    });
    rig.render(&view);
    rig.env.set_sky(flat);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), Some(own));
    handle.set_sky_sh(None);
    rig.env.set_sky(sunset);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), Some(sh));

    // A game's own sky light is not hidden behind the analytic sky's harmonics.
    let given = SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [5.0, 6.0, 7.0],
        lower_hemisphere_color: [1.0; 3],
    };
    handle.set_sky(given);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), None);
    assert_eq!(handle.sky_radiance(), Some(given.radiance()));
    // Nor under the atmosphere, once the game lights that itself.
    rig.env.set_sky(AnalyticSky {
        night_floor: 0.03,
        ..sunset
    });
    rig.render(&view);
    assert!(handle.sky_sh().is_some());
    rig.env
        .set_atmosphere(Some(euc_env_render::AtmosphereSky::default()));
    handle.set_sky(given);
    rig.render(&view);
    assert_eq!(handle.sky_sh(), None);

    // Following lighting's sky light, the feature gives it nothing.
    rig.env.set_atmosphere(None);
    rig.env.set_sky(sunset);
    rig.render(&view);
    assert!(handle.sky_sh().is_some());
    rig.env.set_sky(AnalyticSky {
        brightness: SkyBrightness::Lighting,
        ..sunset
    });
    rig.render(&view);
    assert_eq!(handle.sky_sh(), None);
}

#[test]
fn the_sky_follows_lightings_sky_light_and_leaves_it_alone() {
    let lighting = LightingFeature::new();
    let handle = lighting.handle();
    let Some(mut rig) = Rig::new(false, Some(lighting)) else {
        return;
    };
    handle.set_light(
        1,
        LightDesc::directional(Vec3::new(-1.0, -0.4, 0.0).normalize_or_zero(), 80_000.0),
    );
    let sky_light = SkyLight {
        intensity_scale: 3_000.0,
        upper_hemisphere_color: [0.5, 0.6, 0.9],
        lower_hemisphere_color: [0.4, 0.35, 0.3],
    };
    handle.set_sky(sky_light);
    rig.env.set_sky(AnalyticSky {
        brightness: SkyBrightness::Lighting,
        ..AnalyticSky::default()
    });
    rig.env.set_fog(no_fog());
    // Away from the sun, with the horizon across the view.
    let view = camera(at(0.0, 0.0, 0.0), at(-1.0, 0.2, 0.3));
    rig.render(&view);
    let image = rig.render(&view);
    let lit_sun = handle.sun().expect("lighting publishes the sun");
    let sun = Sun {
        to_sun: lit_sun.to_sun,
        angular_radius_rad: lit_sun.angular_radius_rad,
        color: lit_sun.color,
        illuminance_lux: lit_sun.illuminance_lux,
    };
    let (upper, lower) = sky_light.radiance();
    assert_eq!(
        handle.sky_radiance(),
        Some((upper, lower)),
        "the feature leaves lighting's sky alone"
    );
    let follows = AnalyticSky {
        brightness: SkyBrightness::Hemispheres { upper, lower },
        ..AnalyticSky::default()
    };
    let mut worst = 0.0f32;
    for (x, y) in [(8, 4), (32, 16), (56, 30), (20, 44), (40, 60)] {
        let want = sky_radiance(&follows, &sun, pixel_dir(&view, x, y));
        let got = image[(y * SIZE + x) as usize];
        for c in 0..3 {
            worst = worst.max(rel(got[c], want[c]));
        }
    }
    assert!(worst < 0.01, "worst {worst}");

    // A sky light twice as bright doubles the sky.
    let (x, y) = (32, 16);
    let before = image[(y * SIZE + x) as usize];
    handle.set_sky(SkyLight {
        intensity_scale: 6_000.0,
        ..sky_light
    });
    let after = rig.render(&view)[(y * SIZE + x) as usize];
    assert!(
        rel(after[1], before[1] * 2.0) < 0.01,
        "{before:?} then {after:?}"
    );
}

#[test]
fn the_sky_draws_over_lighting_whichever_is_added_first() {
    let image = |env_first: bool| {
        let lighting = LightingFeature::new();
        let handle = lighting.handle();
        let mut rig = Rig::build(false, Some(lighting), env_first)?;
        handle.set_light(
            1,
            LightDesc::directional(Vec3::new(-1.0, -0.3, 0.0).normalize_or_zero(), 50_000.0),
        );
        rig.env.set_fog(no_fog());
        // A lit box in front of the sky.
        rig.add_box(Vec3::new(0.0, 0.0, -4.0), Vec3::new(1.0, 1.0, 1.0));
        let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0));
        rig.render(&view);
        let names: Vec<&str> = rig.r.features().into_iter().map(|(n, _)| n).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap();
        assert!(
            at(LightingFeature::NAME) < at(EnvironmentFeature::NAME),
            "{names:?}"
        );
        Some(rig.render(&view))
    };
    let Some(right) = image(false) else {
        return;
    };
    let wrong = image(true).expect("adapter");
    // The sky is drawn in the corner and beside the box, and the box in the middle is not sky.
    let corner = right[(2 * SIZE + 2) as usize];
    let beside = right[(32 * SIZE + 2) as usize];
    let middle = right[(32 * SIZE + 32) as usize];
    assert!(corner[2] > 100.0 && corner[2] > corner[0], "{corner:?}");
    assert!(
        middle[0] > 0.0 && rel(middle[2], beside[2]) > 0.05,
        "{middle:?} {beside:?}"
    );
    let worst = right
        .iter()
        .zip(&wrong)
        .flat_map(|(a, b)| (0..3).map(move |c| rel(a[c], b[c])))
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "worst {worst}");
}

#[test]
fn fog_settings_cap_distance_and_density_and_show_fog_views() {
    use euc_reflect::settings::SettingValue;
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    let fog = FogSettings {
        height_fog: HeightFog {
            density: 0.004,
            height: 0.0,
        },
        ..FogSettings::default()
    };
    rig.env.set_sun(Sun::default());
    rig.env.set_fog(fog);
    // Looking level at the sky from 2 m up: the sky counts as 2,000 m away.
    let eye = 2.0f32;
    let view = camera(at(0.0, eye as f64, 0.0), at(0.0, eye as f64, -1.0));
    let (x, y) = (32, 32);
    let dir = pixel_dir(&view, x, y);
    // The fog media view draws the fog amount as grey.
    let used = rig.r.apply_settings(&|key| {
        (key == "r.env.debug_view").then(|| SettingValue::Text("fog_media".into()))
    });
    assert!(used.iter().any(|k| k == "r.env.debug_view"), "{used:?}");
    let amount = |rig: &mut Rig| {
        let px = rig.render(&view)[(y * SIZE + x) as usize];
        assert!(
            (px[0] - px[1]).abs() < 1e-3 && (px[1] - px[2]).abs() < 1e-3,
            "{px:?}"
        );
        px[0]
    };
    let full = amount(&mut rig);
    let want = fog_amount_ray(fog.height_fog, eye, dir.y, fog.sky_distance_m);
    assert!((full - want).abs() < 0.01, "{full} vs {want}");

    let used = rig.r.apply_settings(&|key| match key {
        "r.env.fog_far_m" => Some(SettingValue::Int(200)),
        "r.env.competitive_max_extinction" => Some(SettingValue::Float(0.001)),
        _ => None,
    });
    for key in ["r.env.fog_far_m", "r.env.competitive_max_extinction"] {
        assert!(used.iter().any(|k| k == key), "{key} in {used:?}");
    }
    // Fog stops at 200 m.
    let capped = amount(&mut rig);
    let want = fog_amount_ray(fog.height_fog, eye, dir.y, 200.0);
    assert!((capped - want).abs() < 0.01, "{capped} vs {want}");
    assert!(capped < full - 0.1);
    // Competitive: the density is capped too.
    rig.env.set_competitive(true);
    let thin = amount(&mut rig);
    let capped_fog = HeightFog {
        density: 0.001,
        height: 0.0,
    };
    let want = fog_amount_ray(capped_fog, eye, dir.y, 200.0);
    assert!((thin - want).abs() < 0.01, "{thin} vs {want}");
    assert!(thin < capped);
}

#[test]
fn wind_volume_texture_matches_cpu() {
    use euc_env_render::{WindTexture, WindVolume};
    use euc_weather::WindField;
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let field = WindField::default();
    let mut volume = WindVolume::new([16, 4, 8], Vec3::new(160.0, 40.0, 80.0));
    volume.rebuild(&field, at(30.0, 5.0, -20.0), 1.0, 7.25);
    let wind = WindTexture::new(&device, &volume).expect("wind texture");
    assert_eq!(wind.size(), [16, 4, 8]);
    assert_eq!(wind.read(&device).expect("read"), volume.texels());
    // A later frame's volume uploads into the same texture.
    volume.rebuild(&field, at(80.0, 5.0, 40.0), 1.0, 9.0);
    wind.upload(&device, &volume).expect("upload");
    assert_eq!(wind.read(&device).expect("read"), volume.texels());
    let other = WindVolume::new([4, 4, 4], Vec3::new(10.0, 10.0, 10.0));
    assert!(wind.upload(&device, &other).is_err());

    // Through the feature: the handle's volume uploads in the next prepare.
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    assert!(rig.env.wind_texture().is_none());
    rig.env.set_wind(volume.clone());
    rig.render(&camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0)));
    let texture = rig.env.wind_texture().expect("uploaded");
    let first = rig
        .r
        .device()
        .read_texture(texture, 0, 0)
        .unwrap()
        .to_f32()
        .unwrap();
    assert_eq!(first, volume.texels()[..16 * 4]);
}

/// ENV-12: with `follow_world_wind`, the feature samples the world's `WindField`, here one
/// that follows a stormy weather grid, around the main view at the clock's time.
#[test]
fn the_wind_texture_follows_the_worlds_weather_wind() {
    use euc_ecs::{World, WorldDesc};
    use euc_env_render::{WindVolume, WorldWind};
    use euc_weather::{
        ClimateProfile, FrontKind, SeasonCalendar, WeatherFront, WeatherGrid, WeatherGridDesc,
        WindField, WorldClock,
    };
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    let mut grid = WeatherGrid::new(
        WeatherGridDesc::centred(4, 4, 2048, 9),
        ClimateProfile::temperate(),
    )
    .unwrap();
    let clock = WorldClock::at(0, 200, 15.5);
    grid.update(&clock, &SeasonCalendar::default());
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        at(0.0, 0.0, 0.0),
        Vec3::ZERO,
        6_000.0,
    ))
    .unwrap();
    // A front builds over ten game minutes.
    let mut later = clock;
    later.set_seconds(clock.seconds() + 900.0);
    grid.update(&later, &SeasonCalendar::default());
    let mut field = WindField::default();
    field.follow(&grid);
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(field.clone());
    world.insert_resource(later);

    let follow = WorldWind {
        size: [16, 4, 8],
        extent_m: Vec3::new(160.0, 40.0, 80.0),
        ground_y_m: 1.5,
    };
    rig.env.follow_world_wind(Some(follow));
    assert_eq!(rig.env.world_wind(), Some(follow));
    // The CPU path is bit for bit; the GPU path (the default) is tested below.
    assert!(rig.env.wind_on_gpu());
    rig.env.set_wind_on_gpu(false);
    let eye = at(120.0, 30.0, -60.0);
    rig.r.extract(&world);
    rig.render(&camera(eye, at(120.0, 30.0, -61.0)));

    // The CPU reference: the same field over the same volume at the clock's time.
    let mut expect = WindVolume::new(follow.size, follow.extent_m);
    expect.rebuild(&field, eye, follow.ground_y_m, later.seconds());
    let texture = rig.env.wind_texture().expect("uploaded");
    let device = rig.r.device();
    let mut texels = Vec::new();
    for z in 0..follow.size[2] {
        texels.extend(
            device
                .read_texture(texture, 0, z)
                .unwrap()
                .to_f32()
                .unwrap(),
        );
    }
    assert_eq!(texels, expect.texels());
    assert_eq!(
        rig.env.wind_bounds(),
        Some((expect.min_corner(), follow.extent_m))
    );
    // It is the weather's wind, not the profile's steady one.
    let mut steady = WindVolume::new(follow.size, follow.extent_m);
    steady.rebuild(
        &WindField::default(),
        eye,
        follow.ground_y_m,
        later.seconds(),
    );
    assert_ne!(texels, steady.texels());

    // The next frame follows the camera and the clock.
    let mut next = later;
    next.set_seconds(later.seconds() + 2.0);
    world.insert_resource(next);
    let eye = at(400.0, 30.0, 90.0);
    rig.r.extract(&world);
    rig.render(&camera(eye, at(400.0, 30.0, 89.0)));
    expect.rebuild(&field, eye, follow.ground_y_m, next.seconds());
    let mut texels = Vec::new();
    for z in 0..follow.size[2] {
        texels.extend(
            rig.r
                .device()
                .read_texture(texture, 0, z)
                .unwrap()
                .to_f32()
                .unwrap(),
        );
    }
    assert_eq!(rig.env.wind_texture(), Some(texture));
    assert_eq!(texels, expect.texels());

    // Turned off, the last volume stays.
    rig.env.follow_world_wind(None);
    rig.r.extract(&world);
    rig.render(&camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0)));
    assert_eq!(rig.env.wind_bounds().unwrap().0, expect.min_corner());
}

/// ENV-13: the followed volume evaluated on the GPU is the CPU's `WindVolume::rebuild`, for a
/// field following a storm front far from the origin in the turn between two epochs, and for
/// a steady field after years of game time.
#[test]
fn the_gpu_wind_matches_the_cpu_volume() {
    use euc_ecs::{World, WorldDesc};
    use euc_env_render::{WindVolume, WorldWind};
    use euc_weather::{
        ClimateProfile, FrontKind, SeasonCalendar, WeatherFront, WeatherGrid, WeatherGridDesc,
        WindField, WorldClock, WIND_EPOCH_S, WIND_TURN_SHARE,
    };
    let Some(mut rig) = Rig::new(false, None) else {
        return;
    };
    let eye = at(91_234.5, 30.0, -47_321.25);
    let mut grid = WeatherGrid::new(
        WeatherGridDesc::covering(
            at(80_000.0, 0.0, -60_000.0),
            at(100_000.0, 0.0, -40_000.0),
            2048,
            3,
        ),
        ClimateProfile::temperate(),
    )
    .unwrap();
    let mut clock = WorldClock::at(0, 120, 9.0);
    grid.update(&clock, &SeasonCalendar::default());
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        at(91_000.0, 0.0, -47_000.0),
        Vec3::ZERO,
        5_000.0,
    ))
    .unwrap();
    let epoch = (clock.seconds() / WIND_EPOCH_S).floor() + 1.0;
    clock.set_seconds((epoch + 1.0 - WIND_TURN_SHARE * 0.4) * WIND_EPOCH_S + 0.37);
    grid.update(&clock, &SeasonCalendar::default());
    let mut field = WindField::default();
    field.follow(&grid);
    assert!(field.frame(clock.seconds()).turn > 0.0);
    let follow = WorldWind {
        size: [32, 8, 24],
        extent_m: Vec3::new(640.0, 128.0, 480.0),
        ground_y_m: 12.0,
    };
    rig.env.follow_world_wind(Some(follow));
    let check = |rig: &mut Rig, field: &WindField, t: f64| {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(field.clone());
        let mut at_t = WorldClock::at(0, 1, 0.0);
        at_t.set_seconds(t);
        world.insert_resource(at_t);
        rig.r.extract(&world);
        let before = rig.env.gpu_wind_frames();
        rig.render(&camera(eye, at(91_234.5, 30.0, -47_322.25)));
        assert_eq!(rig.env.gpu_wind_frames(), before + 1);
        let mut want = WindVolume::new(follow.size, follow.extent_m);
        want.rebuild(field, eye, follow.ground_y_m, t);
        assert_eq!(
            rig.env.wind_bounds(),
            Some((want.min_corner(), follow.extent_m))
        );
        let texture = rig.env.wind_texture().expect("texture");
        let mut got = Vec::new();
        for z in 0..follow.size[2] {
            got.extend(
                rig.r
                    .device()
                    .read_texture(texture, 0, z)
                    .unwrap()
                    .to_f32()
                    .unwrap(),
            );
        }
        let mut worst = 0.0f32;
        for (g, w) in got.iter().zip(want.texels()) {
            for c in 0..4 {
                let err = (g[c] - w[c]).abs() / (1.0 + w[c].abs());
                worst = worst.max(err);
            }
        }
        assert!(worst <= 1e-3, "t {t}: worst {worst}");
        // Not a uniform wind: gusts and turbulence vary over the volume.
        let spread = want
            .texels()
            .iter()
            .map(|w| w[3])
            .fold((f32::MAX, f32::MIN), |(lo, hi), g| (lo.min(g), hi.max(g)));
        assert!(spread.1 - spread.0 > 0.05, "{spread:?}");
    };
    check(&mut rig, &field, clock.seconds());
    // A steady field years in.
    let steady = WindField::default();
    check(&mut rig, &steady, 3.0 * 365.0 * 86_400.0 + 1_234.5);
}

// ----- goldens -----

const BLESS_ENV: &str = "EUC_ENV_BLESS";

/// Nits to display at `exposure`: a soft shoulder, then the sRGB curve.
fn tonemap(radiance: &[[f32; 4]], exposure: f32) -> Image {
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
    Image::new(SIZE, SIZE, rgba).expect("image")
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
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// A golden-hour gradient sky toward the setting sun, and hazy far walls (camera-relative fog
/// with distance haze) seen from two heights.
#[test]
fn sunset_and_haze_goldens() {
    let Some(mut rig) = Rig::new(true, None) else {
        return;
    };
    let e = 4f32.to_radians();
    let sun = Sun {
        to_sun: Vec3::new(0.0, e.sin(), -e.cos()),
        color: [1.0, 0.7, 0.45],
        ..Sun::default()
    };
    let sky = AnalyticSky {
        gradient: Some(dusk()),
        ..AnalyticSky::default()
    };
    rig.env.set_sky(sky);
    rig.env.set_sun(sun);
    rig.env.set_fog(no_fog());
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.25, -1.0));
    let image = rig.render(&view);
    let exposure = 0.18 / 3_000.0;
    against_golden(
        rig.r.device(),
        "sky_sunset_gradient",
        &tonemap(&image, exposure),
    );

    rig.env.set_fog(FogSettings {
        height_fog: HeightFog {
            density: 0.003,
            height: -10.0,
        },
        reference: FogReference::Camera,
        distance: Some(DistanceFog {
            start_m: 80.0,
            density: 0.004,
            sky_fade_deg: 15.0,
            max_opacity: 1.0,
        }),
        ..FogSettings::default()
    });
    // Ridges at 100, 200 and 400 m, each taller than the last.
    for (z, h) in [(100.0, 20.0), (200.0, 50.0), (400.0, 120.0)] {
        rig.add_box(Vec3::new(0.0, h * 0.5, -z), Vec3::new(4000.0, h, 1.0));
    }
    rig.add_box(Vec3::new(0.0, -0.5, -100.0), Vec3::new(4000.0, 1.0, 4000.0));
    for eye in [2.0, 60.0] {
        let view = camera(at(0.0, eye, 0.0), at(0.0, eye - 0.1, -1.0));
        let image = rig.render(&view);
        against_golden(
            rig.r.device(),
            &format!("fog_haze_eye{}", eye as u32),
            &tonemap(&image, exposure),
        );
    }
}
