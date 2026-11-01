//! Fused kernels per effect (VFX-04) against the shared kernel, on whatever adapter is present
//! (lavapipe here). Each test returns early when there is no adapter.

mod common;

use euc_math::{DVec3, WorldPos};
use euc_renderer::{FrameInput, InstanceDesc, MaterialParams, MeshData, View, ViewId};
use euc_vfx::{
    ParticleSample, SpawnVfx, Vfx, VfxGraph, VfxKernelStats, VfxParamValue, VfxSeed, VfxSystem,
    ENERGY_SCALE, EXAMPLE_EFFECT, EXAMPLE_IMPACT_EFFECT,
};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The effects compared: the example fountain (it collides with the floor), module sets that
/// cover every Init and Update module, one with two emitters, and the example impact graph with
/// its `energy_scale` set, which its fused kernel reads from the user block (VFX-18).
fn effects() -> Vec<String> {
    let one = |modules: &str| {
        format!(
            "(version: 1, name: \"probe\", category: Ambient, bounds_m: 4.0, emitters: [(name: \
             \"e\", max_particles: 2048, modules: [{modules}])])"
        )
    };
    vec![
        EXAMPLE_EFFECT.to_string(),
        one(
            "SpawnBurst(at_s: 0.0, count: 300), SpawnRate(per_second: 90.0), \
             Lifetime(min_s: 0.6, max_s: 1.4), ShapeBox(half_extents_m: (0.3, 0.1, 0.2)), \
             VelocityCone(direction: (1.0, 2.0, 0.5), angle_deg: 35.0, min_mps: 1.0, max_mps: 2.5), \
             InitSize(min_m: 0.02, max_m: 0.08), Gravity(acceleration: (0.5, -4.0, 0.0)), \
             Drag(per_second: 1.5), Sprite(blend: Additive, soft_m: 0.0)",
        ),
        "(version: 1, name: \"pair\", category: Ambient, bounds_m: 4.0, emitters: [\
         (name: \"puff\", max_particles: 1024, modules: [SpawnBurst(at_s: 0.0, count: 200), \
          Lifetime(min_s: 0.5, max_s: 2.0), ShapeSphere(radius_m: 0.4), \
          VelocityRadial(min_mps: 0.5, max_mps: 1.5), Drag(per_second: 0.8)]), \
         (name: \"rain\", max_particles: 1024, modules: [SpawnRate(per_second: 200.0), \
          Lifetime(min_s: 1.0, max_s: 1.0), ShapeBox(half_extents_m: (0.5, 0.0, 0.5)), \
          Gravity(acceleration: (0.0, -9.81, 0.0)), CollideDepth(bounce: 0.2, friction: 0.6)])])"
            .to_string(),
        EXAMPLE_IMPACT_EFFECT.to_string(),
    ]
}

/// Runs `effect` for `seconds` at 60 fps over an opaque floor and reads its particles, sorted.
fn run(effect: &str, fused: bool, seconds: f64) -> Option<(Vec<ParticleSample>, VfxKernelStats)> {
    let (mut r, runtime, feature) = common::renderer()?;
    let vfx: Vfx = common::add_vfx(&mut r, &runtime, feature);
    vfx.set_fused_kernels(fused);
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(1.0))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams::default());
    let mut desc = InstanceDesc::new(geometry, at(0.0, -2.2, 0.0));
    desc.material = material;
    scene.spawn(desc).unwrap();

    let spawn_at = |system| SpawnVfx::new(system, at(0.0, -0.6, 0.0), VfxSeed(21));
    let spawn = if effect.contains("version: 2") {
        // A graph with a user parameter, set away from its default.
        let system = vfx
            .load_graph(&VfxGraph::from_ron(effect).unwrap())
            .unwrap();
        spawn_at(system).with_param(ENERGY_SCALE, VfxParamValue::Float(1.4))
    } else {
        spawn_at(vfx.load(&VfxSystem::from_ron(effect).unwrap()).unwrap())
    };
    let id = vfx.spawn(spawn).unwrap();
    let view = View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    let frames = (seconds * 60.0).round() as u32;
    for k in 1..=frames {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: k as f32 / 60.0,
        })
        .expect("frame");
    }
    let mut particles = vfx.read_particles(&device, id).unwrap();
    particles.sort_by(|a, b| {
        let key = |p: &ParticleSample| (p.random, p.position.x, p.position.y, p.position.z);
        key(a).partial_cmp(&key(b)).unwrap()
    });
    assert!(device.take_validation_errors().is_empty());
    Some((particles, vfx.kernel_stats()))
}

#[test]
fn fused_kernel_matches_shared_kernel() {
    for effect in effects() {
        let Some((shared, shared_stats)) = run(&effect, false, 1.5) else {
            return;
        };
        let (fused, fused_stats) = run(&effect, true, 1.5).unwrap();
        // Each run took the path it was asked for.
        assert_eq!(shared_stats.fused_groups, 0);
        assert!(shared_stats.shared_groups > 0);
        assert!(fused_stats.errors.is_empty(), "{:?}", fused_stats.errors);
        assert_eq!(fused_stats.fused_systems, 1);
        assert!(fused_stats.fused_groups > 0);
        assert_eq!(fused_stats.shared_groups, 0);

        assert!(shared.len() > 50, "{} particles", shared.len());
        assert_eq!(shared.len(), fused.len());
        let mut worst = 0.0f32;
        for (a, b) in shared.iter().zip(&fused) {
            assert_eq!(a.random.to_bits(), b.random.to_bits());
            assert_eq!(a.age.to_bits(), b.age.to_bits());
            // Folded constants may round a `mix` differently in the last place.
            let close = |x: f32, y: f32| (x - y).abs() <= 1e-6 * x.abs().max(1.0);
            assert!(
                close(a.lifetime, b.lifetime),
                "{} {}",
                a.lifetime,
                b.lifetime
            );
            assert!(close(a.size, b.size), "{} {}", a.size, b.size);
            worst = worst
                .max((a.position - b.position).length())
                .max((a.velocity - b.velocity).length());
        }
        println!("worst position or velocity difference: {worst}");
        assert!(worst <= 1e-4, "worst difference {worst}");
    }
}
