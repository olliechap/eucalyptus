//! GPU tests of the rain occlusion map (ENV-34) on whatever adapter is present (lavapipe in
//! CI): what the map covers against rays cast up through the same boxes, when it is drawn, what
//! it costs in dry weather, and the roofs it wets. Each test returns early without an adapter.

mod common;

use std::sync::{Arc, Mutex};

use common::*;

use euc_ecs::{World, WorldDesc};
use euc_env_render::{
    follow_wetness, EnvironmentFeature, RAIN_MAP_PASS, RAIN_MAP_VIEW, SURFACE_WEATHER_PASS,
};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::{Quat, Vec3};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, VIEW_WGSL};
use euc_renderer::{
    rain_covered, rain_layout_entries, BuildContext, FrameInput, FrameReport, GraphTextureDesc,
    InsertionPoint, MaterialParams, PassKind, PrepareContext, RainMap, RainReads, RenderError,
    RenderFeature, RenderGraph, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind,
    GBUFFER_DEPTH, RAIN_MAP_SIDE, RAIN_OCCLUSION, RAIN_OCCLUSION_WGSL,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindingResource, ColorTarget, Device, Format,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, ShaderStages, StoreOp, Texture,
    TextureDesc, TextureRegion, TextureUsage,
};
use euc_vfx::{VfxFeature, VfxSeed, WeatherDrive, WeatherEffects, WeatherLayer, WeatherVfx};
use euc_weather::{
    ClimateProfile, SeasonCalendar, ShelterMap, ShelterMask, SurfaceSample, SurfaceWetness,
    WeatherGrid, WeatherGridDesc, WeatherOverride, WeatherState, WetnessClipmap, WetnessDrivers,
    WorldClock,
};
use euc_world::{CellId, GridDesc};

// ----- a reader of the contract -----

/// Pixels along a side of the probe.
const PROBE: u32 = 256;
/// Metres between two pixels' points.
const STEP_M: f32 = 0.173;

/// Reads `rain_covered` over a tilted sheet of points about the scene's origin, as an effect
/// that knows only the renderer's contract would.
const PROBE_WGSL: &str = r#"
@group(1) @binding(0) var rain_map_tex: texture_2d<f32>;
@group(1) @binding(1) var<uniform> rain_params: RainParams;

@fragment
fn fs_probe(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let i = floor(pos.xy);
    let y = (i.x * 7.0 + i.y * 13.0) % 61.0;
    let p = vec3<f32>((i.x - 128.0) * 0.173 + 0.031, y * 0.2 + 0.05, (i.y - 128.0) * 0.173 + 0.017);
    return vec4<f32>(rain_covered(p), rain_params.rate.x, rain_params.rate.y, 1.0);
}
"#;

/// The point of probe pixel `(i, j)` in metres from the scene's origin.
fn probe_point(i: u32, j: u32) -> Vec3 {
    let y = (i * 7 + j * 13) % 61;
    Vec3::new(
        (i as f32 - 128.0) * STEP_M + 0.031,
        y as f32 * 0.2 + 0.05,
        (j as f32 - 128.0) * STEP_M + 0.017,
    )
}

#[derive(Default)]
struct Seen {
    /// Views the last frame found a map published in, and those it did not.
    published: Vec<ViewId>,
    bare: Vec<ViewId>,
    probe: Option<Texture>,
    map: Option<Texture>,
}

#[derive(Clone, Default)]
struct Reader {
    seen: Arc<Mutex<Seen>>,
    gpu: Option<(PipelineHandle, BindGroupLayout)>,
}

impl RenderFeature for Reader {
    fn name(&self) -> &'static str {
        "test.rain_reader"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::PostOpaque,
            GBUFFER_DEPTH,
            UseKind::Read,
        )]
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        {
            let mut seen = self.seen.lock().unwrap();
            (seen.published, seen.bare) = (Vec::new(), Vec::new());
        }
        if self.gpu.is_some() {
            return Ok(());
        }
        let entries = rain_layout_entries(0, ShaderStages::FRAGMENT).to_vec();
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("test.probe", entries))?;
        let source = format!("{VIEW_WGSL}{FULLSCREEN_WGSL}{RAIN_OCCLUSION_WGSL}{PROBE_WGSL}");
        let mut desc =
            GraphicsPipelineDesc::new("test.probe", ctx.shaders.stage(&source, "vs_fullscreen"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs_probe"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
        desc.layouts = vec![ctx.view_layout, layout];
        let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
        self.gpu = Some((pipeline, layout));
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some((pipeline, layout)) = self.gpu else {
            return;
        };
        let target = |label: &str, side: u32, format: Format| {
            let usage = TextureUsage::COPY_DST | TextureUsage::COPY_SRC;
            let desc = TextureDesc::d2(label, side, side, format, usage);
            ctx.device.create_texture(&desc).expect("texture")
        };
        let mut seen = self.seen.lock().unwrap();
        let probe = *seen
            .probe
            .get_or_insert_with(|| target("test.probe", PROBE, Format::Rgba16Float));
        let map = *seen
            .map
            .get_or_insert_with(|| target("test.map", RAIN_MAP_SIDE, Format::R32Float));
        drop(seen);
        let (id, view_layout, seen) = (view.id, ctx.view_layout, self.seen.clone());
        graph.create_texture(
            "test.probe",
            GraphTextureDesc::new(PROBE, PROBE, Format::Rgba16Float),
        );
        graph.add_pass(
            "test.probe",
            InsertionPoint::PostOpaque,
            PassKind::Raster,
            move |pass| {
                let rain = RainReads::declare(pass);
                {
                    let mut seen = seen.lock().unwrap();
                    if rain.published() {
                        seen.published.push(id);
                    } else {
                        seen.bare.push(id);
                    }
                }
                if let Some(t) = pass.texture("test.probe") {
                    pass.color_target(0, t, LoadOp::Clear([9.0; 4]), StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some((map, params)), Some(view)) =
                        (rain.resolve(ctx), ctx.view_uniforms())
                    else {
                        return;
                    };
                    if ctx.begin_render_pass() {
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(0, "v", view_layout, [BindingResource::buffer(view)]);
                        ctx.bind_sequential(
                            1,
                            "test.probe",
                            layout,
                            [
                                BindingResource::Texture(map),
                                BindingResource::buffer(params),
                            ],
                        );
                        ctx.encoder.draw(3, 1, 0, 0);
                        ctx.end_render_pass();
                    }
                })
            },
        );
        for (name, dst, side) in [
            ("test.probe", probe, PROBE),
            (RAIN_OCCLUSION, map, RAIN_MAP_SIDE),
        ] {
            graph.add_pass(
                &format!("test.copy.{name}"),
                InsertionPoint::PostOpaque,
                PassKind::Copy,
                move |pass| {
                    pass.side_effect();
                    let src = pass
                        .texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Copy));
                    Box::new(move |ctx| {
                        if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(side, side);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    })
                },
            );
        }
    }
}

// ----- the world -----

/// One region over open ground `ground`, with no weather of its own yet.
fn world(ground: SurfaceSample) -> World {
    let grid = WeatherGrid::new(WeatherGridDesc::default(), ClimateProfile::temperate()).unwrap();
    let mut wetness = SurfaceWetness::default();
    wetness.update(&grid, WetnessDrivers::default());
    for id in 0..grid.region_count() {
        wetness.set_region(euc_weather::RegionId(id), ground);
    }
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(grid);
    world.insert_resource(wetness);
    world.insert_resource(WorldClock::new(1_000.0, 60.0));
    falls(&mut world, 0.0);
    world
}

/// Rain at `mm` an hour everywhere from now on.
fn falls(world: &mut World, mm: f32) {
    let state = WeatherState {
        temperature_c: 15.0,
        precip_mm_per_h: mm,
        ..WeatherState::default()
    };
    let grid = world.resource_mut::<WeatherGrid>().unwrap();
    // The last of a rank wins.
    grid.push_override(WeatherOverride::world(1, state));
}

fn counter(rig: &Rig, name: &str) -> u64 {
    let counters = rig.r.feature_counters(EnvironmentFeature::NAME);
    let found = counters.into_iter().find(|(n, _)| *n == name);
    found.expect("the counter").1
}

fn drew_a_map(report: &FrameReport) -> bool {
    let of = format!("view{}/", RAIN_MAP_VIEW.0);
    let passes = report.passes.iter().filter(|p| p.starts_with(&of));
    let names: Vec<_> = passes.collect();
    assert_eq!(
        names.iter().any(|p| p.ends_with(RAIN_MAP_PASS)),
        !names.is_empty(),
        "{names:?}"
    );
    // Whoever reads the map in the frame that draws it reads the new one.
    let place = |end: &str| report.passes.iter().position(|p| p.ends_with(end));
    if let Some(drawn) = place(RAIN_MAP_PASS) {
        for reader in [SURFACE_WEATHER_PASS, "vfx.simulate", "test.probe"] {
            assert!(place(reader).is_none_or(|p| p > drawn), "{reader}");
        }
    }
    !names.is_empty()
}

/// A box of `size` turned by `rotation` about its centre.
struct Block {
    centre: Vec3,
    size: Vec3,
    rotation: Quat,
}

impl Block {
    /// The height at which the vertical line through `(x, z)` leaves the box, if it meets it.
    fn top(&self, x: f32, z: f32) -> Option<f32> {
        let back = self.rotation.inverse();
        let from = back.rotate(Vec3::new(x, 0.0, z) - self.centre);
        let along = back.rotate(Vec3::Y);
        let half = self.size * 0.5;
        let (mut enter, mut leave) = (f32::MIN, f32::MAX);
        for (p, d, h) in [
            (from.x, along.x, half.x),
            (from.y, along.y, half.y),
            (from.z, along.z, half.z),
        ] {
            if d.abs() < 1e-6 {
                if p.abs() > h {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-h - p) / d, (h - p) / d);
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        (enter < leave).then_some(leave)
    }
}

fn blocks() -> Vec<Block> {
    let turned = |axis: Vec3, degrees: f32| Quat::from_axis_angle(axis, degrees.to_radians());
    let block = |c: [f32; 3], s: [f32; 3], rotation| Block {
        centre: Vec3::new(c[0], c[1], c[2]),
        size: Vec3::new(s[0], s[1], s[2]),
        rotation,
    };
    vec![
        // The ground, a house, a canopy on nothing, a turned house, a pitched roof and a bridge.
        block([0.0, -0.5, 0.0], [90.0, 1.0, 90.0], Quat::IDENTITY),
        block([-12.0, 3.0, -9.0], [9.0, 6.0, 7.0], Quat::IDENTITY),
        block([4.3, 4.0, -12.1], [6.0, 0.3, 5.0], Quat::IDENTITY),
        block([11.0, 2.5, 8.0], [7.0, 5.0, 5.0], turned(Vec3::Y, 31.0)),
        block([-8.0, 7.0, 10.0], [8.0, 0.4, 6.0], turned(Vec3::X, 28.0)),
        block([2.0, 9.0, 3.0], [30.0, 0.6, 2.6], turned(Vec3::Y, -12.0)),
    ]
}

// ----- tests -----

#[test]
fn what_is_covered_is_what_a_ray_up_meets() {
    // Far from the world's origin, where the map's own places must not lose bits.
    for centre in [at(0.0, 0.0, 0.0), at(90_000.3, 140.7, -61_234.9)] {
        let reader = Reader::default();
        let Some(mut rig) = Rig::with(vec![Box::new(reader.clone())]) else {
            return;
        };
        let blocks = blocks();
        for b in &blocks {
            rig.add_turned_box(
                centre.offset(b.centre),
                b.size,
                b.rotation,
                Default::default(),
            );
        }
        let eye = centre.offset(Vec3::new(3.0, 1.7, 14.0));
        let view = camera(eye, centre);
        let mut world = world(SurfaceSample::default());
        falls(&mut world, 12.5);
        for _ in 0..4 {
            rig.r.extract(&world);
            rig.frame(std::slice::from_ref(&view));
        }
        rig.no_errors();
        assert_eq!(counter(&rig, "env.rain_maps"), 1);
        let seen = reader.seen.lock().unwrap();
        assert_eq!(seen.published, [view.id]);
        let read = |t: Option<Texture>| {
            let data = rig.r.device().read_texture(t.unwrap(), 0, 0).expect("read");
            data.to_f32().expect("texels")
        };
        let (probe, texels) = (read(seen.probe), read(seen.map));
        let heights: Vec<f32> = texels.iter().map(|t| t[0]).collect();
        let origin = rig.r.scene_mut().origin();
        let from_centre = origin.relative_to(centre);
        let map = RainMap::about(eye);

        let (mut asked, mut near, mut covered) = (0, 0, 0);
        for j in 0..PROBE {
            for i in 0..PROBE {
                let p = probe_point(i, j);
                let got = probe[(j * PROBE + i) as usize];
                assert_eq!([got[1], got[2]], [12.5, 0.0], "what falls");
                let twin = rain_covered(&map, &heights, origin, p);
                assert!((got[0] - twin).abs() < 0.02, "{p:?}: {} {twin}", got[0]);
                let q = p + from_centre;
                let over = |dx: f32, dz: f32| {
                    let tops = blocks.iter().filter_map(|b| b.top(q.x + dx, q.z + dz));
                    tops.fold(f32::MIN, f32::max)
                };
                let top = over(0.0, 0.0);
                // A texel's width of an edge, or a surface too close above or below to say:
                // a steep face stands up to two texels of its slope low in a shadow view.
                let r = 0.125;
                let edge = [-r, 0.0, r].iter().any(|dx| {
                    [-r, 0.0, r]
                        .iter()
                        .any(|dz| (over(*dx, *dz) > q.y) != (top > q.y))
                });
                if edge || (top - q.y).abs() < 0.75 {
                    near += 1;
                    continue;
                }
                asked += 1;
                covered += u32::from(top > q.y);
                let want = f32::from(u8::from(top > q.y));
                assert_eq!(got[0], want, "{q:?} under {top}");
            }
        }
        println!("{asked} points, {covered} of them covered; {near} too near an edge to ask");
        assert!(asked > 55_000 && covered > 2_000);
    }
}

#[test]
fn rain_and_its_splashes_follow_the_drawn_map() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
        .expect("materials")
        .shared();
    let feature = VfxFeature::new(runtime.clone());
    let vfx = feature.vfx();
    // Before the environment: the step must read the map all the same.
    let before: Vec<Box<dyn RenderFeature>> =
        vec![Box::new(MaterialFeature::new(runtime)), Box::new(feature)];
    let mut rig = Rig::around(&device, before, Vec::new());
    let blocks = blocks();
    for b in &blocks {
        let centre = at(0.0, 0.0, 0.0).offset(b.centre);
        rig.add_turned_box(centre, b.size, b.rotation, Default::default());
    }
    let mut world = world(SurfaceSample::default());
    falls(&mut world, 50.0);
    let effects = WeatherEffects::examples(&vfx).expect("examples");
    let mut weather = WeatherVfx::new(effects, VfxSeed(3));
    // Under the canopy, beside the house and the bridge.
    let eye = at(1.0, 2.0, -9.0);
    let view = camera(eye, at(-4.0, 2.0, 0.0));
    let drive = WeatherDrive {
        rain_mm_per_h: 50.0,
        ..WeatherDrive::default()
    };
    let top = |x: f32, z: f32| {
        let tops = blocks.iter().filter_map(|b| b.top(x, z));
        tops.fold(f32::MIN, f32::max)
    };
    // Whether every place a texel's width about `(x, z)` has the same top, within 0.1 m.
    let level = |x: f32, z: f32| {
        let r = [-0.125, 0.0, 0.125];
        let here = top(x, z);
        r.iter()
            .all(|dx| r.iter().all(|dz| (top(x + dx, z + dz) - here).abs() < 0.1))
    };
    for step in 1..=150u32 {
        weather.update(&vfx, eye, &drive).expect("update");
        rig.r.extract(&world);
        let input = FrameInput {
            views: std::slice::from_ref(&view),
            time: step as f32 / 60.0,
        };
        rig.r.render(&input).expect("frame");
    }
    rig.no_errors();
    let origin = rig.r.scene().origin();
    let of = |layer| {
        let id = weather.instance(layer).expect("running");
        let particles = vfx.read_particles(&device, id).expect("particles");
        let places = particles.into_iter().map(|p| {
            let at = origin.offset(p.position).relative_to(at(0.0, 0.0, 0.0));
            (at, p.age)
        });
        places.collect::<Vec<_>>()
    };
    let rain = of(WeatherLayer::Rain);
    let (mut asked, mut indoors) = (0, 0);
    for (p, _) in &rain {
        if level(p.x, p.z) {
            asked += 1;
            // Steep faces stand a little low in the map, so half a metre of them is let off.
            indoors += u32::from(top(p.x, p.z) > p.y + 0.5);
        }
    }
    println!("{asked} of {} drops asked", rain.len());
    assert!(
        asked > 1_000 && indoors == 0,
        "{indoors} of {asked} indoors"
    );
    let splashes = of(WeatherLayer::Splash);
    let (mut asked, mut raised) = (0, 0);
    for (p, _) in splashes
        .iter()
        .filter(|(p, age)| *age == 0.0 && level(p.x, p.z))
    {
        asked += 1;
        let up = p.y - 0.05 - top(p.x, p.z);
        assert!(up.abs() < 0.2, "a splash {up} m off its surface at {p:?}");
        raised += u32::from(p.y > 1.0);
    }
    println!(
        "{asked} new splashes of {}, {raised} on roofs",
        splashes.len()
    );
    assert!(asked > 30 && raised > 5 && raised < asked);
}

#[test]
fn a_new_map_is_read_in_the_frame_that_draws_it() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
        .expect("materials")
        .shared();
    let feature = VfxFeature::new(runtime.clone());
    let vfx = feature.vfx();
    let after: Vec<Box<dyn RenderFeature>> =
        vec![Box::new(MaterialFeature::new(runtime)), Box::new(feature)];
    let mut rig = Rig::around(&device, Vec::new(), after);
    // Ground 10 m under the world's zero, and a roof over x in 30..42 only.
    let block = MaterialParams::default();
    let grey = rig.material(block);
    rig.add_box(at(0.0, -10.5, 0.0), Vec3::new(200.0, 1.0, 60.0), grey);
    rig.add_box(at(36.0, -4.9, 0.0), Vec3::new(12.0, 0.2, 60.0), grey);
    let top = |x: f32| {
        if (30.0..42.0).contains(&x) {
            -4.8
        } else {
            -10.0
        }
    };
    let mut world = world(SurfaceSample::default());
    follow_wetness(&mut world, at(0.0, -8.0, 0.0));
    let effects = WeatherEffects::examples(&vfx).expect("examples");
    let mut weather = WeatherVfx::new(effects, VfxSeed(3));
    let drive = WeatherDrive {
        rain_mm_per_h: 50.0,
        ..WeatherDrive::default()
    };
    let mut frame = |world: &World, step: u32, x: f64| {
        let eye = at(x, -8.0, 0.0);
        let view = camera(eye, eye.offset(Vec3::new(0.0, -0.5, -4.0)));
        weather.update(&vfx, eye, &drive).expect("update");
        rig.r.extract(world);
        let input = FrameInput {
            views: std::slice::from_ref(&view),
            time: step as f32 / 60.0,
        };
        let report = rig.r.render(&input).expect("frame").clone();
        rig.no_errors();
        let origin = rig.r.scene().origin();
        let mut lost = 0;
        for layer in [WeatherLayer::Rain, WeatherLayer::Splash] {
            let id = weather.instance(layer).expect("running");
            for p in vfx.read_particles(&device, id).expect("particles") {
                let q = origin.offset(p.position).relative_to(at(0.0, 0.0, 0.0));
                if [30.0, 42.0].iter().any(|e: &f32| (q.x - e).abs() < 0.2) {
                    continue;
                }
                lost += u32::from(top(q.x) > q.y + 0.2);
                if layer == WeatherLayer::Splash && p.age == 0.0 {
                    let up = q.y - 0.05 - top(q.x);
                    assert!(up.abs() < 0.05, "a splash {up} m up at {q:?}");
                }
            }
        }
        let rain = weather.instance(WeatherLayer::Rain).expect("rain");
        let drops = vfx.read_alive(&device, rain).expect("alive")[0];
        (drew_a_map(&report), drops, lost)
    };
    // Dry skies first, so the drops fall through the ground as they do with no map.
    let mut step = 0;
    let mut before = 0;
    for _ in 0..90 {
        step += 1;
        let (drew, drops, _) = frame(&world, step, 0.0);
        assert!(!drew);
        before = drops;
    }
    // The frame the map comes, and one 33 m on, half of it under the roof.
    falls(&mut world, 50.0);
    step += 1;
    let (drew, after, lost) = frame(&world, step, 0.0);
    println!("{before} drops with no map, {after} after the first, {lost} under the ground");
    assert!(drew && lost == 0);
    assert!(after > before * 9 / 10, "drops under the ground go round");
    step += 1;
    let (drew, _, lost) = frame(&world, step, 33.0);
    assert!(drew && lost == 0, "{lost} under the roof");
    // The air over open ground stays as full as it was with no map.
    for _ in 0..120 {
        step += 1;
        frame(&world, step, 0.0);
    }
    let (_, steady, _) = frame(&world, step + 1, 0.0);
    println!("{steady} drops in steady rain");
    // Of 7,200 with no map, the ten sixteenths of the box that are over the ground.
    assert!((4_300..4_700).contains(&steady));
}

#[test]
fn a_map_is_drawn_when_the_eye_moves_and_once_a_second() {
    let reader = Reader::default();
    let Some(mut rig) = Rig::with(vec![Box::new(reader.clone())]) else {
        return;
    };
    let floor = rig.material(MaterialParams::default());
    rig.add_box(at(0.0, -0.5, 0.0), Vec3::new(400.0, 1.0, 400.0), floor);
    let mut world = world(SurfaceSample::default());
    let start = at(10.0, 2.0, 5.0);
    let mut frame = |world: &World, moved: Vec3| {
        let eye = start.offset(moved);
        let view = camera(eye, eye.offset(Vec3::new(0.0, -1.0, -3.0)));
        let mut cube = view.clone();
        (cube.id, cube.kind) = (ViewId(5), ViewKind::Capture);
        rig.r.extract(world);
        let report = rig.frame(&[view, cube]);
        let bytes = rig.r.device().labelled_bytes(RAIN_OCCLUSION);
        assert_eq!(bytes, counter(&rig, "env.rain_map_bytes"));
        rig.no_errors();
        (drew_a_map(&report), bytes)
    };
    let still = Vec3::ZERO;
    let side = u64::from(RAIN_MAP_SIDE);
    for _ in 0..3 {
        assert_eq!(
            frame(&world, still),
            (false, 0),
            "dry weather asks for nothing"
        );
    }
    assert!(reader.seen.lock().unwrap().published.is_empty());
    assert_eq!(reader.seen.lock().unwrap().bare.len(), 2);

    falls(&mut world, 3.0);
    let (drawn, bytes) = frame(&world, still);
    assert!(drawn && bytes == side * side * 4, "16 MB: {bytes}");
    assert_eq!(reader.seen.lock().unwrap().published.len(), 2);
    assert!(!frame(&world, still).0);
    assert!(!frame(&world, Vec3::new(31.0, 0.0, 0.0)).0);
    assert!(frame(&world, Vec3::new(0.0, 0.0, -33.0)).0);
    assert!(!frame(&world, Vec3::new(0.0, 0.0, -33.0)).0);
    assert!(
        frame(&world, Vec3::new(0.0, 33.0, -33.0)).0,
        "up counts too"
    );
    assert!(frame(&world, still).0);

    let tick = |world: &mut World, seconds: f64| {
        // A day of the game in 24 minutes: the map's second is not the game's.
        let clock = world.resource_mut::<WorldClock>().unwrap();
        clock.advance(seconds);
    };
    tick(&mut world, 0.6);
    assert!(!frame(&world, still).0);
    tick(&mut world, 0.6);
    assert!(frame(&world, still).0, "a second has passed");
    assert!(!frame(&world, still).0);

    // It ends with the weather.
    falls(&mut world, 0.0);
    assert_eq!(frame(&world, still), (false, 0));
    assert!(reader.seen.lock().unwrap().published.is_empty());
}

#[test]
fn a_roof_is_wet_over_a_dry_floor() {
    let grid = GridDesc::new(64.0, 3, 6, 64.0).unwrap();
    // A house of open sides: a roof 3 m up over x and z in 4..12, as the shelter mask has it.
    let cell = CellId::from_world(at(1.0, 0.0, 1.0), 0, &grid);
    let mut mask = ShelterMask::open(cell, 1.0, 64);
    for z in 4..12 {
        for x in 4..12 {
            mask.exposure[z * 64 + x] = 0;
            mask.puddle_capacity[z * 64 + x] = 0;
        }
    }
    let mut shelter = ShelterMap::new(grid);
    shelter.insert(mask).unwrap();
    let mut world = world(SurfaceSample::default());
    // Half an hour of heavy rain, in the open and under the roof.
    falls(&mut world, 40.0);
    let mut clock = *world.resource::<WorldClock>().unwrap();
    let mut wetness = world.remove_resource::<SurfaceWetness>().unwrap();
    let grid = world.resource_mut::<WeatherGrid>().unwrap();
    for _ in 0..30 {
        clock.set_seconds(clock.seconds() + 60.0);
        grid.update(&clock, &SeasonCalendar::default());
        wetness.update(grid, WetnessDrivers::default());
        wetness.update_classes(grid, WetnessDrivers::default(), grid.region_count());
    }
    world.insert_resource(wetness);
    let from_above = at(8.0, 30.0, 8.01);
    follow_wetness(&mut world, from_above);
    let mut clipmap = world.remove_resource::<WetnessClipmap>().unwrap();
    clipmap.refresh(
        world.resource::<SurfaceWetness>().unwrap(),
        Some(&shelter),
        768,
    );
    world.insert_resource(clipmap);

    let shoot = |view: &View, world: Option<&World>| {
        let mut rig = Rig::new()?;
        let grey = rig.material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 0.95,
            ..MaterialParams::default()
        });
        rig.add_box(at(0.0, -0.5, 0.0), Vec3::new(120.0, 1.0, 120.0), grey);
        rig.add_box(at(8.0, 3.1, 8.0), Vec3::new(8.0, 0.2, 8.0), grey);
        for _ in 0..4 {
            if let Some(world) = world {
                rig.r.extract(world);
            }
            rig.frame(std::slice::from_ref(view));
        }
        rig.no_errors();
        // The stored albedo's red.
        let frame = rig.read(view.id);
        Some(frame.bytes[0][centre(view) * 4])
    };
    let roof = camera(from_above, at(8.0, 3.2, 8.0));
    let floor = camera(at(8.0, 1.5, 11.0), at(8.0, 0.0, 8.0));
    let yard = camera(at(20.0, 9.0, 20.0), at(20.0, 0.0, 18.0));
    let Some(dry) = shoot(&roof, None) else {
        return;
    };
    let [on_roof, on_floor, in_yard] =
        [&roof, &floor, &yard].map(|view| shoot(view, Some(&world)).expect("a device"));
    println!("dry {dry}; wet: roof {on_roof}, floor {on_floor}, yard {in_yard}");
    assert_eq!(on_floor, dry, "the floor is under the roof");
    // The same floor from 140 m off, past the map's edge: the shelter mask still has it.
    let far = at(8.0, 1.5, 148.0);
    let far = View::perspective(ViewId(0), far, 0.005, SIZE, SIZE).looking_at(at(8.0, 0.0, 8.0));
    assert_eq!(shoot(&far, Some(&world)), Some(dry), "the floor from afar");
    assert_eq!(on_roof, in_yard, "the roof is as wet as open ground");
    assert!(on_roof < dry - 40);
}

#[test]
fn dry_weather_keeps_its_bits() {
    let view = camera(at(3.0, 4.0, 9.0), at(0.0, 0.0, 0.0));
    let shoot = |world: Option<World>| {
        let mut rig = Rig::new()?;
        rig.even_sky([800.0; 3]);
        let grey = rig.material(MaterialParams::default());
        rig.add_box(at(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0), grey);
        rig.add_box(at(0.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 2.0), grey);
        let mut passes = Vec::new();
        for _ in 0..4 {
            if let Some(world) = &world {
                rig.r.extract(world);
            }
            passes = rig.frame(std::slice::from_ref(&view)).passes;
        }
        rig.no_errors();
        Some((passes, rig.read(view.id).bytes))
    };
    let Some(bare) = shoot(None) else {
        return;
    };
    let mut dry = world(SurfaceSample::default());
    follow_wetness(&mut dry, view.position);
    assert!(shoot(Some(dry)).unwrap() == bare);
    // Rain that has wet nothing yet changes no picture either: only the map is drawn.
    let mut rain = world(SurfaceSample::default());
    falls(&mut rain, 5.0);
    let (_, bytes) = shoot(Some(rain)).unwrap();
    assert!(bytes == bare.1);
}
