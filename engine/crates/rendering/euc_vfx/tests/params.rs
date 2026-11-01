//! Spawn parameters (VFX-18): values per spawn, per `Emitter` and on running instances. The CPU
//! tests drive a `VfxWorld`; the GPU tests run on whatever adapter is present (lavapipe here)
//! and return early without one.

mod common;

use euc_ecs::{ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::SurfaceType;
use euc_physics::WorldTransform;
use euc_renderer::{FrameInput, Renderer, View, ViewId};
use euc_vfx::{
    DecalSet, Emitter, ImpactEvent, ImpactKind, ImpactTable, ImpactTableSource, Impacts, ParamId,
    ParticleSample, SpawnVfx, StopMode, Vfx, VfxError, VfxGraph, VfxParamValue, VfxParams, VfxSeed,
    VfxSettings, VfxSystemId, VfxWorld, ENERGY_SCALE, EXAMPLE_IMPACT_EFFECT, EXAMPLE_IMPACT_TABLE,
    EXAMPLE_VOLUME_EFFECT, MAX_SPAWN_PARAMS,
};

const SIZE: u32 = 64;
const SPEED: ParamId = ParamId::from_name("start_speed");
const START_SIZE: ParamId = ParamId::from_name("start_size");
const VOLUME: ParamId = ParamId::from_name("volume_extent");

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A stream of particles whose speed and size are user parameters, with no forces, so each
/// particle's speed and size are exactly the values it spawned with. `cone` is folded by
/// `VelocityCone`; `fade` is a curve; `burst` an integer the spawn schedule reads.
const STREAM: &str = r#"(
    version: 2,
    name: "stream",
    category: Ambient,
    bounds_m: 4.0,
    user_params: [
        (name: "start_speed", default: Float(1.0)),
        (name: "start_size", default: Float(0.1)),
        (name: "cone", default: Float(10.0)),
        (name: "fade", default: Curve([(0.0, 1.0)])),
        (name: "burst", default: Int(4)),
    ],
    emitters: [
        (name: "a", max_particles: 1024, nodes: [
            (module: "SpawnBurst", stage: Spawn, inputs: {"count": User("burst")}),
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(120.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(3.0)), "max_s": Value(Float(3.0))}),
            (module: "VelocityRadial", stage: Init, inputs: {"min_mps": User("start_speed"), "max_mps": User("start_speed")}),
            (module: "InitSize", stage: Init, inputs: {"min_m": User("start_size"), "max_m": User("start_size")}),
            (module: "SizeOverLife", stage: Update, inputs: {"keys": User("fade")}),
        ]),
        (name: "b", max_particles: 256, nodes: [
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(60.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(3.0)), "max_s": Value(Float(3.0))}),
            (module: "VelocityCone", stage: Init, inputs: {"angle_deg": User("cone"), "min_mps": User("start_speed"), "max_mps": User("start_speed")}),
            (module: "InitSize", stage: Init, inputs: {"min_m": Value(Float(0.02)), "max_m": Value(Float(0.02))}),
        ]),
    ],
)"#;

fn graph(text: &str) -> VfxGraph {
    VfxGraph::from_ron(text).expect("graph")
}

fn world_with(text: &str) -> (VfxWorld, VfxSystemId) {
    let mut world = VfxWorld::new(VfxSettings::default());
    let system = world.load_graph(&graph(text)).expect("load");
    (world, system)
}

fn float(v: f32) -> VfxParamValue {
    VfxParamValue::Float(v)
}

#[test]
fn defaults_share_rows() {
    let (mut world, system) = world_with(STREAM);
    let base = world.param_row_count();
    for k in 0..1000 {
        world
            .spawn(SpawnVfx::new(system, at(k as f64, 0.0, 0.0), VfxSeed(k)))
            .unwrap();
    }
    // A value equal to its default costs nothing either.
    world
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1)).with_param(SPEED, float(1.0)))
        .unwrap();
    world.plan_step();
    assert_eq!(world.stats().param_rows, 0);
    assert_eq!(world.param_row_count(), base);

    let one = world
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(2)).with_param(SPEED, float(2.0)))
        .unwrap();
    world.plan_step();
    // One row per emitter.
    assert_eq!(world.stats().param_rows, 2);
    for step in 0..600 {
        world
            .set_param(one, SPEED, float(2.0 + step as f32 * 0.01))
            .unwrap();
        world.plan_step();
        assert_eq!(world.stats().param_rows, 2, "step {step}");
    }
    // The table never grew past the first value's rows.
    assert_eq!(world.param_row_count(), base + 2);
    world.stop(one, StopMode::Immediate);
    assert_eq!(world.stats().param_rows, 0);
    // A new instance reuses the pooled rows.
    world
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(3)).with_param(SPEED, float(5.0)))
        .unwrap();
    world.plan_step();
    assert_eq!(world.stats().param_rows, 2);
    assert_eq!(world.param_row_count(), base + 2);
}

#[test]
fn rows_carry_the_values() {
    let (mut world, system) = world_with(STREAM);
    let default = world
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1)))
        .unwrap();
    let set = world
        .spawn(
            SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1))
                .with_param(SPEED, float(3.0))
                .with_param(ParamId::from_name("burst"), VfxParamValue::Int(40)),
        )
        .unwrap();
    let jobs = world.plan_step();
    let job = |id: euc_vfx::VfxInstanceId, k: usize| {
        let record = world.records(id).unwrap()[k].0;
        *jobs.iter().find(|j| j.record == record).unwrap()
    };
    let (d, s) = (job(default, 0), job(set, 0));
    assert_ne!(d.params, s.params, "the instance reads a row of its own");
    assert_ne!(d.user, s.user, "and a user block of its own");
    // The integer reaches the CPU spawn schedule: 4 against 40 in the first step, plus the rate.
    assert_eq!(s.spawn - d.spawn, 36);
    // The fused kernel's block holds the value; the shared kernel's row too.
    let block = world.user_block()[(s.user / euc_vfx::MAX_USER_PARAMS as u32) as usize];
    assert_eq!(block[0][0], 3.0);
    assert_ne!(world.param_row(d.params), world.param_row(s.params));
}

#[test]
fn bad_params_refused() {
    let (mut world, system) = world_with(STREAM);
    let spawn = |params: VfxParams| {
        let mut s = SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1));
        s.params = params;
        s
    };
    let one = |id, v| VfxParams::new().with(id, v);
    let unknown = ParamId::from_name("nope");
    assert!(matches!(
        world.spawn(spawn(one(unknown, float(1.0)))),
        Err(VfxError::UnknownParam { param, .. }) if param == unknown
    ));
    assert!(matches!(
        world.spawn(spawn(one(SPEED, VfxParamValue::Int(1)))),
        Err(VfxError::ParamType { param, .. }) if param == SPEED
    ));
    let fade = ParamId::from_name("fade");
    assert!(matches!(
        world.spawn(spawn(one(fade, float(1.0)))),
        Err(VfxError::ParamNotSettable { param, .. }) if param == fade
    ));
    let cone = ParamId::from_name("cone");
    match world.spawn(spawn(one(cone, float(20.0)))) {
        Err(VfxError::ParamNotSettable { param, reason }) => {
            assert_eq!(param, cone);
            assert!(reason.contains("VelocityCone"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        world.spawn(spawn(one(SPEED, float(f32::NAN)))),
        Err(VfxError::BadParamValue { .. })
    ));
    let mut nine = VfxParams::new();
    for k in 0..=MAX_SPAWN_PARAMS {
        nine = nine.with(ParamId(k as u32), float(1.0));
    }
    assert!(matches!(
        world.spawn(spawn(nine)),
        Err(VfxError::TooManyParams)
    ));
    let mut full = VfxParams::new();
    for k in 0..MAX_SPAWN_PARAMS {
        full.set(ParamId(k as u32), float(1.0)).unwrap();
    }
    assert!(matches!(
        full.set(ParamId(99), float(1.0)),
        Err(VfxError::TooManyParams)
    ));
    // `set_param` refuses the same way.
    let id = world.spawn(spawn(VfxParams::new())).unwrap();
    assert!(matches!(
        world.set_param(id, unknown, float(1.0)),
        Err(VfxError::UnknownParam { .. })
    ));
    assert!(matches!(
        world.set_param(id, cone, float(1.0)),
        Err(VfxError::ParamNotSettable { .. })
    ));
    assert!(world.set_param(id, SPEED, float(2.0)).is_ok());
    // An effect loaded without its graph has no parameters.
    let plain = world
        .load(&euc_vfx::VfxSystem::from_ron(euc_vfx::EXAMPLE_EFFECT).unwrap())
        .unwrap();
    assert!(world.params_of(plain).is_empty());
    let mut s = SpawnVfx::new(plain, WorldPos::ORIGIN, VfxSeed(1));
    s.params = one(SPEED, float(1.0));
    assert!(matches!(world.spawn(s), Err(VfxError::UnknownParam { .. })));

    // The event path has no caller: it counts, logs and spawns at the defaults.
    let mut ecs = World::new(WorldDesc::default());
    for _ in 0..3 {
        ecs.send_event(spawn(one(unknown, float(1.0))));
    }
    ecs.run_label(ScheduleLabel::Frame);
    let before = world.stats().running;
    assert_eq!(world.drain(&ecs).unwrap(), 3);
    assert_eq!(world.stats().running, before + 3);
    assert_eq!(world.stats().param_errors, 3);
    world.plan_step();
    // Only the instance given a value by `set_param` holds rows.
    assert_eq!(world.stats().param_rows, 2);
}

#[test]
fn param_id_collisions_refused() {
    let text = STREAM.replace(
        r#"(name: "burst", default: Int(4)),"#,
        r#"(name: "burst", default: Int(4)), (name: "costarring", default: Float(1.0)), (name: "liquid", default: Float(1.0)),"#,
    );
    let mut world = VfxWorld::new(VfxSettings::default());
    match world.load_graph(&graph(&text)) {
        Err(VfxError::ParamIdCollision { first, second }) => {
            assert_eq!((first.as_str(), second.as_str()), ("costarring", "liquid"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn params_of_lists_settable() {
    let (world, system) = world_with(STREAM);
    let params = world.params_of(system);
    let settable: Vec<(&str, bool)> = params
        .iter()
        .map(|p| (p.name.as_str(), p.settable))
        .collect();
    assert_eq!(
        settable,
        [
            ("start_speed", true),
            ("start_size", true),
            ("cone", false),
            ("fade", false),
            ("burst", true)
        ]
    );
    assert_eq!(params[0].id, SPEED);
}

#[test]
fn emitter_param_change_does_not_restart() {
    let (mut vfx, system) = world_with(STREAM);
    let other = vfx.load_graph(&graph(STREAM)).unwrap();
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    world
        .insert(entity, Emitter::new(system, VfxSeed(4)))
        .unwrap();
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    let id = vfx.emitter_instance(entity).unwrap();
    for _ in 0..10 {
        vfx.plan_step();
    }
    let age = vfx.instance(id).unwrap().age_steps;

    // Only the values change: the same instance, the values from the next step.
    world.get_mut::<Emitter>(entity).unwrap().params = VfxParams::new().with(SPEED, float(4.0));
    world.run_label(ScheduleLabel::Frame);
    let report = vfx.sync_ecs(&world);
    assert_eq!(report.spawned, 0);
    assert_eq!(vfx.emitter_instance(entity), Some(id));
    assert_eq!(
        vfx.instance_params(id).unwrap().get(SPEED),
        Some(float(4.0))
    );
    assert_eq!(vfx.stats().param_rows, 0, "not before the next step");
    vfx.plan_step();
    assert_eq!(vfx.stats().param_rows, 2);
    assert_eq!(
        vfx.instance(id).unwrap().age_steps,
        age + 1,
        "not restarted"
    );

    // Back to the defaults: the rows go back to the pool.
    world.get_mut::<Emitter>(entity).unwrap().params = VfxParams::new();
    world.run_label(ScheduleLabel::Frame);
    vfx.sync_ecs(&world);
    vfx.plan_step();
    assert_eq!(vfx.emitter_instance(entity), Some(id));
    assert_eq!(vfx.stats().param_rows, 0);

    // Any other change restarts.
    world.get_mut::<Emitter>(entity).unwrap().system = other;
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    assert_ne!(vfx.emitter_instance(entity), Some(id));
}

#[test]
fn impact_energy_scales_the_effect() {
    let Some((_, _, feature)) = common::renderer() else {
        return;
    };
    let vfx = feature.vfx();
    let effect = vfx.load_graph(&graph(EXAMPLE_IMPACT_EFFECT)).unwrap();
    let plain = vfx
        .load(&euc_vfx::VfxSystem::from_ron(euc_vfx::EXAMPLE_EFFECT).unwrap())
        .unwrap();
    let source = ImpactTableSource::from_ron(EXAMPLE_IMPACT_TABLE).unwrap();
    let large = ImpactKind::from_name("large");
    let surface = SurfaceType(0);
    let table = ImpactTable::cook(&source, &[surface], &[large]).unwrap();
    // The large cue's effect is `impact.example`; every other cue an effect without the
    // parameter.
    let mut impacts = Impacts::bind(
        table,
        |name| Some(if name == "impact.dust" { effect } else { plain }),
        |_| Some(DecalSet::default()),
    )
    .unwrap();
    let mut fire = |energy_j: f32, seed: u64| {
        let mut hit = ImpactEvent::new(large, surface, WorldPos::ORIGIN, Vec3::Y, VfxSeed(seed));
        hit.energy_j = energy_j;
        let outcome = impacts.fire(&hit, &vfx, None);
        assert!(outcome.spawned_vfx);
        outcome.scale
    };
    assert_eq!(fire(100.0, 1), 0.5);
    assert_eq!(fire(2000.0, 2), 1.5);
    let (spawned, scales) = vfx.with_world(|w| {
        let ids: Vec<_> = w.emitter_bounds().iter().map(|b| b.instance).collect();
        let scales: Vec<_> = ids
            .iter()
            .map(|id| w.instance_params(*id).unwrap().get(ENERGY_SCALE))
            .collect();
        let records: Vec<u32> = ids.iter().map(|id| w.records(*id).unwrap()[0].0).collect();
        let mut spawned = vec![0u32; ids.len()];
        for _ in 0..240 {
            for job in w.plan_step() {
                if let Some(k) = records.iter().position(|r| *r == job.record) {
                    spawned[k] += job.spawn;
                }
            }
        }
        (spawned, scales)
    });
    assert_eq!(scales, [Some(float(0.5)), Some(float(1.5))]);
    // The 2,000 J puff spawns three times as many particles.
    assert_eq!(spawned, [60, 180]);
    // An effect without `energy_scale` spawns as before.
    let small = ImpactKind::from_name("small");
    let table = ImpactTable::cook(&source, &[surface], &[small]).unwrap();
    let mut impacts = Impacts::bind(table, |_| Some(plain), |_| Some(DecalSet::default())).unwrap();
    let hit = ImpactEvent::new(small, surface, WorldPos::ORIGIN, Vec3::Y, VfxSeed(3));
    assert!(impacts.fire(&hit, &vfx, None).spawned_vfx);
    assert_eq!(impacts.stats().failed, 0);
}

/// A renderer with the VFX feature.
fn setup() -> Option<(Renderer, Vfx)> {
    let (mut r, runtime, feature) = common::renderer()?;
    let vfx = common::add_vfx(&mut r, &runtime, feature);
    Some((r, vfx))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 6.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

fn frame(r: &mut Renderer, time: f64) {
    r.render(&FrameInput {
        views: &[camera()],
        time: time as f32,
    })
    .expect("frame");
}

fn sorted(mut particles: Vec<ParticleSample>) -> Vec<ParticleSample> {
    particles.sort_by(|a, b| {
        let key = |p: &ParticleSample| (p.serial, p.random.to_bits());
        key(a).cmp(&key(b))
    });
    particles
}

/// Two instances of the stream with different values, run on one kernel for 1.5 s.
fn two_instances(fused: bool) -> Option<[Vec<ParticleSample>; 2]> {
    let (mut r, vfx) = setup()?;
    vfx.set_fused_kernels(fused);
    let device = r.device().clone();
    let system = vfx.load_graph(&graph(STREAM)).unwrap();
    let slow = vfx
        .spawn(
            SpawnVfx::new(system, at(-1.0, 0.0, 0.0), VfxSeed(5))
                .with_param(SPEED, float(0.5))
                .with_param(START_SIZE, float(0.05)),
        )
        .unwrap();
    let fast = vfx
        .spawn(
            SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(5))
                .with_param(SPEED, float(2.0))
                .with_param(START_SIZE, float(0.2)),
        )
        .unwrap();
    for k in 1..=90 {
        frame(&mut r, k as f64 / 60.0);
    }
    let stats = vfx.kernel_stats();
    assert!(stats.errors.is_empty(), "{:?}", stats.errors);
    assert_eq!(stats.fused_groups > 0, fused);
    let read = |id| sorted(vfx.read_particles(&device, id).unwrap());
    let out = [read(slow), read(fast)];
    assert!(device.take_validation_errors().is_empty());
    Some(out)
}

#[test]
fn spawn_params_reach_the_particles() {
    let Some(shared) = two_instances(false) else {
        return;
    };
    let fused = two_instances(true).unwrap();
    for (k, (speed, size)) in [(0.5f32, 0.05f32), (2.0, 0.2)].into_iter().enumerate() {
        let particles = &fused[k];
        assert!(particles.len() > 100, "{} particles", particles.len());
        // Emitter `a`'s particles take the size; both emitters' particles take the speed.
        let sized = particles
            .iter()
            .filter(|p| (p.size - size).abs() < 1e-6)
            .count();
        assert!(sized > 50, "{sized} particles of size {size}");
        for p in particles {
            assert!(
                (p.velocity.length() - speed).abs() < 1e-4,
                "speed {} against {speed}",
                p.velocity.length()
            );
        }
        // The fused and shared kernels agree.
        assert_eq!(shared[k].len(), fused[k].len());
        let mut worst = 0.0f32;
        for (a, b) in shared[k].iter().zip(&fused[k]) {
            assert_eq!(a.random.to_bits(), b.random.to_bits());
            assert_eq!(a.age.to_bits(), b.age.to_bits());
            let close = |x: f32, y: f32| (x - y).abs() <= 1e-6 * x.abs().max(1.0);
            assert!(
                close(a.lifetime, b.lifetime),
                "{} {}",
                a.lifetime,
                b.lifetime
            );
            assert!(close(a.size, b.size), "{} {}", a.size, b.size);
            worst = worst.max((a.position - b.position).length());
        }
        println!("instance {k}: worst position difference {worst} m");
        assert!(worst <= 1e-5, "worst difference {worst} m");
    }
}

/// The stream at `fps`, with `start_size` set to 0.3 once 10 steps have run. Returns its
/// particles after 1 s.
fn sized_at(fps: f64) -> Option<Vec<ParticleSample>> {
    let (mut r, vfx) = setup()?;
    let device = r.device().clone();
    let system = vfx.load_graph(&graph(STREAM)).unwrap();
    let id = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(8)))
        .unwrap();
    let mut set = false;
    let frames = fps as u32;
    for k in 1..=frames {
        frame(&mut r, k as f64 / fps);
        if !set && vfx.stats().steps == 10 {
            let before = sorted(vfx.read_particles(&device, id).unwrap());
            vfx.set_param(id, START_SIZE, float(0.3)).unwrap();
            set = true;
            // A frame that runs no step changes nothing: particles, rows and draws stay.
            let t = (k as f64 + 0.25) / fps;
            if (t * 60.0 + 1e-4).floor() as u64 == 10 {
                frame(&mut r, t);
                assert_eq!(vfx.stats().steps, 10);
                let after = sorted(vfx.read_particles(&device, id).unwrap());
                assert_eq!(before.len(), after.len());
                for (p, q) in before.iter().zip(&after) {
                    assert_eq!(p.size.to_bits(), q.size.to_bits());
                    assert_eq!(p.position, q.position);
                }
            }
        }
    }
    assert!(set);
    Some(sorted(vfx.read_particles(&device, id).unwrap()))
}

#[test]
fn set_param_applies_from_the_next_step() {
    let Some(a) = sized_at(60.0) else {
        return;
    };
    let b = sized_at(144.0).unwrap();
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert_eq!(p.serial, q.serial);
        assert_eq!(p.size.to_bits(), q.size.to_bits(), "serial {}", p.serial);
        assert!((p.position - q.position).length() <= 1e-3);
    }
    // Emitter `a`'s first 10 steps (a burst of 4 and 2 a step) spawned at the default size,
    // and every later particle at the new one.
    let a_old: Vec<_> = a.iter().filter(|p| (p.size - 0.1).abs() < 1e-6).collect();
    let a_new = a.iter().filter(|p| (p.size - 0.3).abs() < 1e-6).count();
    assert_eq!(a_old.len(), 4 + 2 * 10);
    assert!(a_old.iter().all(|p| p.serial < 24));
    assert!(a_new > 50);
}

fn volume(fused: bool) -> Option<Vec<ParticleSample>> {
    let (mut r, vfx) = setup()?;
    vfx.set_fused_kernels(fused);
    let device = r.device().clone();
    let system = vfx.load_graph(&graph(EXAMPLE_VOLUME_EFFECT)).unwrap();
    let id = vfx
        .spawn(
            SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(2))
                .with_param(VOLUME, VfxParamValue::Vec3([2.0, 1.0, 3.0])),
        )
        .unwrap();
    frame(&mut r, 1.0 / 60.0);
    Some(vfx.read_particles(&device, id).unwrap())
}

#[test]
fn volume_extent_shapes_the_spawn() {
    let Some(shared) = volume(false) else {
        return;
    };
    let fused = volume(true).unwrap();
    for particles in [shared, fused] {
        assert!(particles.len() >= 256, "{} particles", particles.len());
        let extent = [2.0f32, 1.0, 3.0];
        let mut reach = [0.0f32; 3];
        for p in &particles {
            let v = [p.position.x, p.position.y, p.position.z];
            for i in 0..3 {
                assert!(v[i].abs() <= extent[i] + 1e-4, "{v:?}");
                reach[i] = reach[i].max(v[i].abs());
            }
        }
        // The box is filled, not the default unit cube.
        assert!(reach[0] > 1.5 && reach[2] > 2.5, "{reach:?}");
    }
}
