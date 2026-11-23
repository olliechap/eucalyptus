//! Particles in the renderer's translucency queue (VFX-26), on whatever adapter is present
//! (lavapipe here): a glass pane between two effects blends between them, emitters with one
//! draw merge into one run unless glass falls between, and with no queue drawn the particles
//! are counted late. Numbers only, no goldens. Each test returns early when there is no adapter.

mod common;

use common::rig::{at, Rig};
use euc_math::Vec3;
use euc_renderer::{
    InstanceDesc, MaterialParams, MeshData, FLAG_CAST_SHADOW, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_vfx::{SpawnVfx, VfxFeature, VfxSeed, VfxSystem};

const QUEUE: &str = "renderer.translucency";

/// An effect: where it is along the camera's axis (world z), its colour and its sprites' size.
type Effect = (f32, [f32; 4], f32);

/// A tight clump of four `size` m sprites in `color`, drawn with the default alpha sprite.
fn clump(color: [f32; 4], size: f32) -> VfxSystem {
    let [r, g, b, a] = color;
    let text = format!(
        "(version: 1, name: \"clump\", category: Ambient, bounds_m: 1.0, emitters: [(name: \
         \"e\", max_particles: 8, modules: [SpawnBurst(at_s: 0.0, count: 4), \
         Lifetime(min_s: 100.0, max_s: 100.0), ShapeBox(half_extents_m: (0.05, 0.05, 0.05)), \
         InitSize(min_m: {size}, max_m: {size}), ColorOverLife(keys: [(0.0, ({r}, {g}, {b}, {a}))]), \
         Sprite(blend: Alpha, soft_m: 0.0)])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

/// A point on the rig camera's axis, `z` metres along world z.
fn on_axis(z: f32) -> Vec3 {
    // The camera is at (0, 1, 2.5) looking at (0, 0.9, -0.6).
    let t = (2.5 - z) / 3.1;
    Vec3::new(0.0, 1.0 - 0.1 * t, z)
}

struct Scene {
    rig: Rig,
    backdrop: euc_renderer::MaterialId,
}

impl Scene {
    /// An emissive backdrop at z = -14, a glass pane at `pane` (if any), and a clump at each
    /// of `effects` (z, colour).
    fn new(pane: Option<f32>, effects: &[Effect]) -> Option<Self> {
        let mut rig = Rig::new(Vec::new())?;
        let device = rig.r.device().clone();
        let scene = rig.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let backdrop = scene.add_material(MaterialParams::default());
        let place = |scene: &mut euc_renderer::GpuScene, z: f32, scale: Vec3, material| {
            let p = on_axis(z);
            let mut desc = InstanceDesc::new(geometry, at(0.0, p.y as f64, z as f64));
            desc.scale = scale;
            desc.material = material;
            desc.flags = FLAG_CAST_SHADOW;
            scene.spawn(desc).unwrap();
        };
        place(scene, -14.0, Vec3::new(60.0, 60.0, 1.0), backdrop);
        if let Some(z) = pane {
            let glass = scene.add_material(MaterialParams {
                base_color: [0.2, 0.5, 0.9, 0.45],
                emissive: [0.05, 0.02, 0.0],
                roughness: 0.4,
                metallic: 0.0,
                occlusion: 1.0,
            });
            scene
                .set_material_flags(glass, MATERIAL_FLAG_TRANSLUCENT)
                .unwrap();
            place(scene, z, Vec3::new(30.0, 30.0, 0.02), glass);
        }
        for (k, &(z, color, size)) in effects.iter().enumerate() {
            let system = rig.vfx.load(&clump(color, size)).expect("load");
            let p = on_axis(z);
            rig.vfx
                .spawn(SpawnVfx::new(
                    system,
                    at(p.x as f64, p.y as f64, p.z as f64),
                    VfxSeed(11 + k as u64),
                ))
                .expect("spawn");
        }
        let mut out = Self { rig, backdrop };
        out.set_backdrop(1.0);
        out.rig.frame(0);
        out.rig.wait();
        Some(out)
    }

    fn set_backdrop(&mut self, emitted: f32) {
        let params = MaterialParams {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive: [emitted; 3],
            roughness: 1.0,
            metallic: 0.0,
            occlusion: 1.0,
        };
        self.rig
            .r
            .scene_mut()
            .set_material_params(self.backdrop, params)
            .unwrap();
    }

    /// `scene.hdr` at step 6 over a backdrop emitting `emitted`.
    fn hdr(&mut self, emitted: f32) -> Vec<[f32; 4]> {
        self.set_backdrop(emitted);
        self.rig.frame(6);
        self.rig.frame(6);
        self.rig.read().hdr()
    }
}

/// Per pixel and channel, a layer as `c + t × behind`, from its frames over two backdrops
/// whose own pixels were `b1` and `b2`.
fn layer(
    over1: &[[f32; 4]],
    over2: &[[f32; 4]],
    b1: &[[f32; 4]],
    b2: &[[f32; 4]],
) -> Vec<[(f32, f32); 3]> {
    (0..over1.len())
        .map(|i| {
            std::array::from_fn(|c| {
                let t = (over1[i][c] - over2[i][c]) / (b1[i][c] - b2[i][c]);
                (over1[i][c] - t * b1[i][c], t)
            })
        })
        .collect()
}

fn over(layer: [(f32, f32); 3], behind: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|c| layer[c].0 + layer[c].1 * behind[c])
}

#[test]
fn a_pane_between_two_emitters_blends_between_them() {
    // Far: opaque where it covers; near: about a third transparent, so the layers behind it
    // show through.
    const FAR: Effect = (-8.0, [0.1, 1.0, 0.2, 0.8], 2.0);
    const NEAR: Effect = (-0.5, [1.0, 0.2, 0.1, 0.25], 1.0);
    const PANE: f32 = -4.0;
    let Some(mut none) = Scene::new(None, &[]) else {
        return;
    };
    let both = |pane, effects: &[Effect]| {
        let mut s = Scene::new(pane, effects).expect("scene");
        (s.hdr(1.0), s.hdr(0.0), s)
    };
    let (b1, b2) = (none.hdr(1.0), none.hdr(0.0));
    let (p1, p2, _) = both(Some(PANE), &[]);
    let (f1, f2, _) = both(None, &[FAR]);
    let (n1, n2, _) = both(None, &[NEAR]);
    let (a1, _, mut all) = both(Some(PANE), &[FAR, NEAR]);
    let (pane, far, near) = (
        layer(&p1, &p2, &b1, &b2),
        layer(&f1, &f2, &b1, &b2),
        layer(&n1, &n2, &b1, &b2),
    );
    let rgb = |p: [f32; 4]| [p[0], p[1], p[2]];
    // Each layer is measured from half-float frames, so its terms carry about 1e-3 each.
    let tolerance = |v: f32| 1e-2 + 1e-2 * v.abs();
    let (mut checked, mut apart, mut worst) = (0, 0, 0.0f32);
    for i in 0..a1.len() {
        // Only where all three cover the pixel and the backdrops told them apart.
        let covered = |l: &[(f32, f32); 3]| l.iter().all(|&(_, t)| t.is_finite() && t < 0.97);
        let split = (0..3).all(|c| (b1[i][c] - b2[i][c]).abs() > 0.5);
        if !split || !covered(&pane[i]) || !covered(&far[i]) || !covered(&near[i]) {
            continue;
        }
        checked += 1;
        let expect = over(near[i], over(pane[i], over(far[i], rgb(b1[i]))));
        // Before VFX-26: glass, then every particle.
        let old = over(near[i], over(far[i], over(pane[i], rgb(b1[i]))));
        for c in 0..3 {
            let got = a1[i][c];
            worst = worst.max((got - expect[c]).abs());
            assert!(
                (got - expect[c]).abs() <= tolerance(expect[c]),
                "pixel {i} channel {c}: {got} against {expect:?} (old order {old:?})"
            );
        }
        if (0..3).any(|c| (old[c] - expect[c]).abs() > 3.0 * tolerance(expect[c])) {
            apart += 1;
        }
    }
    println!("checked {checked}, worst {worst}, apart from the old order {apart}");
    assert!(checked >= 40, "{checked} pixels covered by all three");
    assert!(apart * 2 >= checked, "{apart} of {checked}");
    // Three items in one source would be three spans: glass splits the clumps' one draw.
    assert_eq!(all.rig.counter(VfxFeature::NAME, "draw_runs"), 2);
    assert_eq!(all.rig.counter(QUEUE, "translucent.queue_spans"), 3);
    assert_eq!(all.rig.r.last_report().translucent_late, 0);
    let _ = all.hdr(1.0);
    assert_eq!(all.rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn equal_draws_merge_unless_glass_falls_between() {
    const A: Effect = (-3.0, [1.0, 0.4, 0.1, 0.5], 1.0);
    const B: Effect = (-5.0, [0.1, 0.4, 1.0, 0.5], 1.0);
    // The pane behind both: one span, one run.
    let Some(mut behind) = Scene::new(Some(-9.0), &[A, B]) else {
        return;
    };
    let _ = behind.hdr(1.0);
    assert_eq!(behind.rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    assert_eq!(behind.rig.counter(QUEUE, "translucent.queue_items"), 3);
    assert_eq!(behind.rig.counter(QUEUE, "translucent.queue_spans"), 2);
    // The pane between them: the run splits.
    let mut between = Scene::new(Some(-4.0), &[A, B]).expect("scene");
    let _ = between.hdr(1.0);
    assert_eq!(between.rig.counter(VfxFeature::NAME, "draw_runs"), 2);
    assert_eq!(between.rig.counter(QUEUE, "translucent.queue_spans"), 3);
    // No glass: one item per emitter, one run, as before the queue.
    let mut alone = Scene::new(None, &[A, B]).expect("scene");
    let _ = alone.hdr(1.0);
    assert_eq!(alone.rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    assert_eq!(alone.rig.counter(QUEUE, "translucent.queue_items"), 2);
    assert_eq!(alone.rig.counter(QUEUE, "translucent.queue_spans"), 1);
}

#[test]
fn particles_without_the_queue_are_counted_late() {
    const A: Effect = (-3.0, [1.0, 0.4, 0.1, 1.0], 1.0);
    let Some(mut none) = Scene::new(None, &[]) else {
        return;
    };
    let backdrop = none.hdr(0.0);
    let mut with = Scene::new(None, &[A]).expect("scene");
    let drawn = with.hdr(0.0);
    let mut without = Scene::new(None, &[A]).expect("scene");
    assert!(without.rig.r.set_feature_enabled(QUEUE, false));
    let dark = without.hdr(0.0);
    assert!(without.rig.r.last_report().translucent_late >= 1);
    assert_eq!(without.rig.counter(VfxFeature::NAME, "draw_runs"), 0);
    // The clump drew with the queue and not without it.
    let centre = 32 * 64 + 32;
    assert!(drawn[centre][0] > 0.5, "{:?}", drawn[centre]);
    assert_eq!(dark[centre], backdrop[centre]);
}
