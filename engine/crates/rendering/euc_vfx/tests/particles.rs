//! GPU tests of particle simulation and drawing on whatever adapter is present (lavapipe here).
//! Each test returns early when there is no adapter.

mod common;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, View, ViewId};
use euc_vfx::{
    heap_page_limit, PassTimings, SpawnVfx, Vfx, VfxSeed, VfxState, VfxSystem, VfxSystemId,
    EXAMPLE_EFFECT, OFFSCREEN_GRACE_STEPS,
};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer with the VFX feature and a small 8 MB heap, set through the renderer's settings.
fn setup() -> Option<(Renderer, Vfx, PassTimings)> {
    let (mut r, runtime, feature) = common::renderer()?;
    let timings = feature.timings();
    let vfx = common::add_vfx(&mut r, &runtime, feature);
    let applied = r.apply_settings(&|key| match key {
        "vfx.heap_mb" => Some(SettingValue::Int(8)),
        _ => None,
    });
    assert!(applied.iter().any(|k| k == "vfx.heap_mb"), "{applied:?}");
    Some((r, vfx, timings))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

fn frame(r: &mut Renderer, time: f32) {
    r.render(&FrameInput {
        views: &[camera()],
        time,
    })
    .expect("frame");
}

fn load(vfx: &Vfx, modules: &str, max_particles: u32) -> VfxSystemId {
    let text = format!(
        "(version: 1, name: \"test\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: {max_particles}, modules: [{modules}])])"
    );
    vfx.load(&VfxSystem::from_ron(&text).expect("asset"))
        .expect("load")
}

#[test]
fn particles_spawn_and_die_by_count_over_ticks() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 100), SpawnBurst(at_s: 1.0, count: 50), \
         Lifetime(min_s: 0.5, max_s: 0.5), ShapeSphere(radius_m: 0.2)",
        1024,
    );
    let id = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1)))
        .unwrap();
    // No time has passed: nothing is simulated yet.
    frame(&mut r, 0.0);
    assert_eq!(vfx.stats().steps, 0);
    // Renders every 60 Hz frame up to `step`, then reads the live count.
    let mut done = 0;
    let mut alive_at = |r: &mut Renderer, step: u32| {
        for k in done + 1..=step {
            frame(r, k as f32 / 60.0);
        }
        done = step;
        vfx.read_alive(&device, id).expect("alive")[0]
    };
    assert_eq!(alive_at(&mut r, 1), 100);
    assert_eq!(alive_at(&mut r, 20), 100);
    // The first burst lived half a second.
    assert_eq!(alive_at(&mut r, 45), 0);
    assert_eq!(alive_at(&mut r, 62), 50);
    assert_eq!(alive_at(&mut r, 85), 50);
    assert!(r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view0/vfx.simulate"));
    // It ends once its last particles are dead, and frees its pages.
    for k in 86..=120 {
        frame(&mut r, k as f32 / 60.0);
    }
    assert_eq!(vfx.instance(id).unwrap().state, VfxState::Finished);
    assert_eq!(vfx.stats().pages_used, 0);
    assert!(device.take_validation_errors().is_empty());
}

fn red(image: &[u8], x: u32, y: u32) -> bool {
    let i = ((y * SIZE + x) * 4) as usize;
    image[i] as i32 > image[i + 1] as i32 + 60 && image[i] > 100
}

#[test]
fn a_burst_draws_pixels_where_it_is_and_hides_behind_opaque_depth() {
    let Some((mut r, vfx, timings)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 400), Lifetime(min_s: 10.0, max_s: 10.0), \
         ShapeSphere(radius_m: 0.25), InitSize(min_m: 0.15, max_m: 0.15), \
         ColorOverLife(keys: [(0.0, (4.0, 0.0, 0.0, 1.0))]), Sprite(blend: Alpha, soft_m: 0.0)",
        1024,
    );
    // One effect right of centre.
    vfx.spawn(SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(3)))
        .unwrap();
    frame(&mut r, 1.0 / 60.0);
    let image = r.capture(ViewId(0)).unwrap().to_rgba8().unwrap();
    // (1, 0, 0) seen from 4 m with a 1 rad field of view lands near x = 46.
    assert!(red(&image, 46, 32), "no particles at the effect");
    assert!(!red(&image, 18, 32), "particles where there is no effect");
    assert!(!red(&image, 32, 32));
    assert!(r.last_report().passes.iter().any(|p| p == "view0/vfx.draw"));

    // An opaque box between the camera and the effect hides it.
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.4))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams {
        base_color: [0.0, 0.0, 1.0, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(geometry, at(0.75, 0.0, 1.5));
    desc.material = material;
    scene.spawn(desc).unwrap();
    frame(&mut r, 2.0 / 60.0);
    let image = r.capture(ViewId(0)).unwrap().to_rgba8().unwrap();
    assert!(
        !red(&image, 46, 32),
        "particles drew over an opaque box in front"
    );
    for (name, ms) in timings.read(&device) {
        println!("lavapipe GPU time {name}: {ms:.3} ms");
    }
    assert!(device.take_validation_errors().is_empty());
}

fn run(fps: f64, seed: u64, seconds: f64) -> Option<Vec<[f32; 3]>> {
    let (mut r, vfx, _) = setup()?;
    let device = r.device().clone();
    let text = EXAMPLE_EFFECT.replace("SpawnDuration(seconds: 1.0)", "SpawnDuration(seconds: 6.0)");
    let system = vfx.load(&VfxSystem::from_ron(&text).unwrap()).unwrap();
    let id = vfx
        .spawn(SpawnVfx::new(system, at(0.0, -1.0, 0.0), VfxSeed(seed)))
        .unwrap();
    let frames = (seconds * fps).round() as u32;
    for k in 1..=frames {
        frame(&mut r, (k as f64 / fps) as f32);
    }
    assert_eq!(vfx.stats().steps, (seconds * 60.0).round() as u64);
    let mut positions: Vec<[f32; 3]> = vfx
        .read_particles(&device, id)
        .unwrap()
        .iter()
        .map(|p| [p.position.x, p.position.y, p.position.z])
        .collect();
    positions.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(positions)
}

#[test]
fn the_same_seed_gives_the_same_particles_at_60_and_144_fps() {
    let Some(a) = run(60.0, 9, 5.0) else {
        return;
    };
    let b = run(144.0, 9, 5.0).unwrap();
    assert!(a.len() > 100, "{} particles", a.len());
    assert_eq!(a.len(), b.len());
    let worst = a
        .iter()
        .zip(&b)
        .map(|(p, q)| Vec3::new(p[0] - q[0], p[1] - q[1], p[2] - q[2]).length())
        .fold(0.0f32, f32::max);
    assert!(worst <= 0.001, "worst difference {worst} m");
    let c = run(60.0, 10, 5.0).unwrap();
    assert_ne!(a, c, "a different seed gave the same particles");
}

#[test]
fn budgets_cap_live_particles_on_the_gpu() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let applied = r.apply_settings(&|key| {
        (key == "vfx.budget.ambient.particles").then_some(SettingValue::Int(400))
    });
    assert_eq!(applied, vec!["vfx.budget.ambient.particles".to_string()]);
    // Each effect asks for a 1000-particle burst into 256 slots; the ambient budget is 400.
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 1000), Lifetime(min_s: 5.0, max_s: 5.0)",
        256,
    );
    let near = vfx
        .spawn(SpawnVfx::new(system, at(0.0, 0.0, 1.0), VfxSeed(1)))
        .unwrap();
    let mid = vfx
        .spawn(SpawnVfx::new(system, at(0.0, 0.0, -5.0), VfxSeed(2)))
        .unwrap();
    let far = vfx
        .spawn(SpawnVfx::new(system, at(0.0, 0.0, -50.0), VfxSeed(3)))
        .unwrap();
    frame(&mut r, 1.0 / 60.0);
    assert_eq!(vfx.read_alive(&device, near).unwrap(), vec![256]);
    // The second drops to LOD 1: half the slots and half the burst.
    assert_eq!(vfx.instance(mid).unwrap().lod, 1);
    assert_eq!(vfx.read_alive(&device, mid).unwrap(), vec![128]);
    assert_eq!(vfx.instance(far).unwrap().state, VfxState::Culled);
    let stats = vfx.stats();
    assert!(stats.category_particles.iter().sum::<u32>() <= 400);
    assert_eq!(stats.culled, 1);
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn the_heap_grows_to_the_devices_storage_binding_limit() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    // 512 MB asks for more than the WebGPU default binding of 128 MiB holds (682 pages).
    r.apply_settings(&|key| (key == "vfx.heap_mb").then_some(SettingValue::Int(512)));
    let asked = vfx.settings().heap_pages();
    assert!(asked > 682, "{asked}");
    let caps = device.caps();
    let limit = heap_page_limit(caps.max_storage_buffer_binding_size, caps.max_buffer_size);
    assert_eq!(vfx.budgets().heap_pages, asked.min(limit));
    // A heap at the limit is made and bound whole without errors.
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 64), Lifetime(min_s: 5.0, max_s: 5.0)",
        64,
    );
    let id = vfx
        .spawn(SpawnVfx::new(system, at(0.0, 0.0, 0.0), VfxSeed(4)))
        .unwrap();
    frame(&mut r, 1.0 / 60.0);
    assert_eq!(vfx.read_alive(&device, id).unwrap(), vec![64]);
    assert!(device.take_validation_errors().is_empty());
}

/// The mean column of the red pixels in the middle row band, or `None` when there are none.
fn red_centre(image: &[u8]) -> Option<f32> {
    let mut cols = Vec::new();
    for y in 28..36 {
        for x in 0..SIZE {
            if red(image, x, y) {
                cols.push(x as f32);
            }
        }
    }
    (!cols.is_empty()).then(|| cols.iter().sum::<f32>() / cols.len() as f32)
}

#[test]
fn interpolated_position_between_steps() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    // A tight cluster moving right at 30 m/s: half a metre (about 7 pixels) a step.
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 50), Lifetime(min_s: 10.0, max_s: 10.0), \
         ShapeSphere(radius_m: 0.02), \
         VelocityCone(direction: (1.0, 0.0, 0.0), angle_deg: 0.0, min_mps: 30.0, max_mps: 30.0), \
         InitSize(min_m: 0.3, max_m: 0.3), ColorOverLife(keys: [(0.0, (4.0, 0.0, 0.0, 1.0))]), \
         Sprite(blend: Alpha, soft_m: 0.0)",
        64,
    );
    vfx.spawn(SpawnVfx::new(system, at(-1.5, 0.0, 0.0), VfxSeed(5)))
        .unwrap();
    let centre = |r: &mut Renderer, time: f32| {
        frame(r, time);
        red_centre(&r.capture(ViewId(0)).unwrap().to_rgba8().unwrap()).expect("particles drawn")
    };
    frame(&mut r, 1.0 / 60.0);
    let a = centre(&mut r, 2.0 / 60.0);
    let mid = centre(&mut r, 2.5 / 60.0);
    // Half a step later no step has run, but the sprites have moved.
    assert_eq!(vfx.stats().steps, 2);
    let b = centre(&mut r, 3.0 / 60.0);
    assert!(b - a > 4.0, "{a} -> {b}");
    assert!(
        (mid - (a + b) * 0.5).abs() < 1.0,
        "half a step draws halfway: {a} {mid} {b}"
    );
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn offscreen_emitter_not_drawn() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let device = r.device().clone();
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 400), Lifetime(min_s: 10.0, max_s: 10.0), \
         ShapeSphere(radius_m: 0.25), InitSize(min_m: 0.15, max_m: 0.15), \
         ColorOverLife(keys: [(0.0, (4.0, 0.0, 0.0, 1.0))]), Sprite(blend: Alpha, soft_m: 0.0)",
        1024,
    );
    // Behind the camera, which sits at z = 4 looking towards -z.
    let behind = vfx
        .spawn(SpawnVfx::new(system, at(0.0, 0.0, 10.0), VfxSeed(6)))
        .unwrap();
    frame(&mut r, 1.0 / 60.0);
    let stats = vfx.stats();
    assert_eq!((stats.offscreen, stats.asleep), (1, 0));
    let image = r.capture(ViewId(0)).unwrap().to_rgba8().unwrap();
    assert!((0..SIZE * SIZE).all(|i| !red(&image, i % SIZE, i / SIZE)));
    // It is still simulated during the grace time, then sleeps with its particles kept.
    assert_eq!(vfx.read_alive(&device, behind).unwrap(), vec![400]);
    let steps = OFFSCREEN_GRACE_STEPS + 2;
    for k in 2..=steps {
        frame(&mut r, k as f32 / 60.0);
    }
    assert_eq!(vfx.stats().asleep, 1);
    assert_eq!(vfx.read_alive(&device, behind).unwrap(), vec![400]);
    // One in front is drawn as before.
    vfx.spawn(SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(3)))
        .unwrap();
    frame(&mut r, (steps + 1) as f32 / 60.0);
    let image = r.capture(ViewId(0)).unwrap().to_rgba8().unwrap();
    assert!(red(&image, 46, 32));
    assert_eq!(vfx.stats().offscreen, 1);
    assert!(device.take_validation_errors().is_empty());
}

/// REND-46: a view no longer drawn frees the VFX feature's buffers for it (its gather and sort
/// buffers and their groups) once the renderer says it is gone, so two views then one returns
/// the device to its one-view counts.
#[test]
fn an_undrawn_view_frees_its_particle_buffers() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 200), Lifetime(min_s: 1000.0, max_s: 1000.0), \
         ShapeSphere(radius_m: 0.25), InitSize(min_m: 0.1, max_m: 0.1), \
         Sprite(blend: Alpha, soft_m: 0.0)",
        1024,
    );
    vfx.spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(5)))
        .unwrap();
    let first = camera();
    let second = View::perspective(ViewId(7), at(4.0, 0.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    let mut time = 0.0;
    let mut frame = |r: &mut Renderer, views: &[View]| {
        time += 1.0 / 60.0;
        r.render(&FrameInput { views, time }).expect("frame");
    };
    let live = |r: &Renderer| {
        let device = r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    let one = std::slice::from_ref(&first);
    for _ in 0..=euc_renderer::VIEW_KEEP_FRAMES + 1 {
        frame(&mut r, one);
    }
    let alone = live(&r);
    for _ in 0..3 {
        frame(&mut r, &[first.clone(), second.clone()]);
        assert!(r.last_report().passes.iter().any(|p| p == "view7/vfx.draw"));
        let both = live(&r);
        assert!(both.1 > alone.1, "{both:?} against {alone:?}");
        for _ in 0..euc_renderer::VIEW_KEEP_FRAMES + 2 {
            frame(&mut r, one);
        }
        assert_eq!(live(&r), alone, "back to the one-view counts");
    }
    assert!(r.device().take_validation_errors().is_empty());
}

/// REND-50: a second view drawn every `VIEW_KEEP_FRAMES` frames keeps the VFX feature's
/// buffers for it (gather, sort, smoke and media): once settled, a cycle makes no texture or
/// buffer, where a two-frame grace rebuilt its smoke and media buffers every cycle.
#[test]
fn a_view_drawn_every_eighth_frame_keeps_its_particle_buffers() {
    let Some((mut r, vfx, _)) = setup() else {
        return;
    };
    let system = load(
        &vfx,
        "SpawnBurst(at_s: 0.0, count: 200), Lifetime(min_s: 1000.0, max_s: 1000.0), \
         ShapeSphere(radius_m: 0.25), InitSize(min_m: 0.1, max_m: 0.1), \
         Sprite(blend: Alpha, soft_m: 0.0)",
        1024,
    );
    vfx.spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(5)))
        .unwrap();
    let first = camera();
    let second = View::perspective(ViewId(7), at(4.0, 0.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    let mut time = 0.0;
    let mut cycle = |r: &mut Renderer| {
        for i in 0..euc_renderer::VIEW_KEEP_FRAMES {
            time += 1.0 / 60.0;
            let views = if i == 0 {
                vec![first.clone(), second.clone()]
            } else {
                vec![first.clone()]
            };
            r.render(&FrameInput {
                views: &views,
                time,
            })
            .expect("frame");
        }
    };
    let created = |r: &Renderer| {
        let device = r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers, m.textures_created, m.buffers_created)
    };
    for _ in 0..2 {
        cycle(&mut r);
    }
    let settled = created(&r);
    for round in 0..3 {
        cycle(&mut r);
        assert!(r
            .last_report()
            .passes
            .iter()
            .all(|p| !p.starts_with("view7/")));
        assert_eq!(created(&r), settled, "round {round}: nothing new was made");
    }
    assert!(r.device().take_validation_errors().is_empty());
}
