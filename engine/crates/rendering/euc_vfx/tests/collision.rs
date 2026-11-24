//! Collision with the scene off screen (VFX-20), on whatever adapter is present (lavapipe
//! here): particles with `CollideScene` die on, rest on, or pass under a physics roof the
//! camera never sees, through the scene field. Numbers from read-back particles; no goldens.
//! Each test returns early when there is no adapter.

mod common;

use std::sync::Arc;

use common::rig::{at, Rig};
use euc_math::Vec3;
use euc_physics::{BodyDesc, ColliderDesc, LayerMask, PhysicsWorld, PhysicsWorldDesc, ShapeRef};
use euc_reflect::settings::SettingValue;
use euc_renderer::{View, ViewId};
use euc_vfx::{
    PhysicsCollision, SpawnVfx, VfxCollisionQuery, VfxFeature, VfxInstanceId, VfxSeed, VfxSystem,
};

/// The roof's top: a fixed box at y = 5 with half height 0.25, 12 m square about the origin.
const ROOF_TOP: f32 = 5.25;

fn roof() -> Arc<dyn VfxCollisionQuery> {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).expect("physics");
    let body = world
        .create_body(&BodyDesc::fixed(at(0.0, 5.0, 0.0)))
        .expect("body");
    world
        .attach_collider(
            body,
            &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(6.0, 0.25, 6.0))),
        )
        .expect("collider");
    Arc::new(PhysicsCollision::new(world.query(), LayerMask::ALL))
}

/// 200 particles in a 6 m square, falling at 5 m/s under gravity, living 10 s.
fn falling(collide: &str) -> VfxSystem {
    let text = format!(
        "(version: 1, name: \"fall\", category: Weather, bounds_m: 20.0, emitters: [(name: \
         \"e\", max_particles: 256, modules: [SpawnBurst(at_s: 0.0, count: 200), \
         Lifetime(min_s: 10.0, max_s: 10.0), ShapeBox(half_extents_m: (3.0, 0.5, 3.0)), \
         VelocityCone(direction: (0.0, -1.0, 0.0), angle_deg: 0.0, min_mps: 5.0, max_mps: 5.0), \
         Gravity(acceleration: (0.0, -9.81, 0.0)), {collide} \
         Sprite(blend: Alpha, soft_m: 0.0)])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

struct Fall {
    rig: Rig,
    id: VfxInstanceId,
}

impl Fall {
    /// The effect at height `y` over the roof's centre; the camera at (0, 1, 20) looking away
    /// along +z, so the roof and the effect are never on screen. The field is filled before
    /// the first step.
    fn new(y: f32, collide: &str, query: Option<Arc<dyn VfxCollisionQuery>>) -> Option<Self> {
        Self::with_kernels(y, collide, query, true)
    }

    fn with_kernels(
        y: f32,
        collide: &str,
        query: Option<Arc<dyn VfxCollisionQuery>>,
        fused: bool,
    ) -> Option<Self> {
        let mut rig = Rig::new(Vec::new())?;
        rig.vfx.set_fused_kernels(fused);
        rig.view = View::perspective(ViewId(0), at(0.0, 1.0, 20.0), 1.0, 64, 64)
            .looking_at(at(0.0, 1.0, 40.0));
        // The first frame centres the field on the origin (the camera is set as the view
        // builds); the next four, of 1,024 rays each, fill the 64 × 64 field about the camera.
        let applied = rig.r.apply_settings(&|key| {
            (key == "vfx.cpu_collision_queries").then_some(SettingValue::Int(1024))
        });
        assert!(applied.iter().any(|k| k == "vfx.cpu_collision_queries"));
        rig.vfx.set_collision_query(query);
        let system = rig.vfx.load(&falling(collide)).expect("load");
        let id = rig
            .vfx
            .spawn(SpawnVfx::new(system, at(0.0, y as f64, 0.0), VfxSeed(5)))
            .expect("spawn");
        for _ in 0..6 {
            rig.frame(0);
        }
        rig.wait();
        Some(Self { rig, id })
    }

    /// Renders to step `k`, a frame every 4 steps, and reads the particles back.
    fn run_to(&mut self, from: u32, k: u32) -> Vec<Vec3> {
        let mut s = from;
        while s < k {
            s = (s + 4).min(k);
            self.rig.frame(s);
        }
        let origin = self.rig.r.scene().origin();
        self.rig
            .particles(self.id)
            .into_iter()
            .filter(|p| p.age < p.lifetime)
            .map(|p| p.position + origin.relative_to(euc_math::WorldPos::ORIGIN))
            .collect()
    }
}

#[test]
fn rain_dies_on_a_roof_off_screen() {
    let collide = "CollideScene(bounce: 0.0, friction: 0.0, kill: true),";
    let Some(mut with) = Fall::new(12.0, collide, Some(roof())) else {
        return;
    };
    assert!(with.rig.vfx.scene_field_height(at(1.0, 0.0, 1.0)).is_some());
    let h = with.rig.vfx.scene_field_height(at(1.0, 0.0, 1.0)).unwrap();
    assert!((h - ROOF_TOP as f64).abs() < 1e-3, "{h}");
    // No surface beside the roof: no ground in this world.
    assert_eq!(with.rig.vfx.scene_field_height(at(9.0, 0.0, 1.0)), None);
    assert!(with.rig.counter(VfxFeature::NAME, "scene_field_cells") >= 144);
    // Above the roof a third of a second in; all gone by 1 s (they reach it in about 0.8 s).
    let early = with.run_to(0, 20);
    assert_eq!(early.len(), 200);
    assert!(early.iter().all(|p| p.y > ROOF_TOP));
    let late = with.run_to(20, 58);
    assert!(
        late.is_empty(),
        "{} left, lowest {:?}",
        late.len(),
        lowest(&late)
    );

    // Without the field they fall through it.
    let mut without = Fall::new(12.0, collide, None).expect("rig");
    let late = without.run_to(0, 58);
    assert_eq!(late.len(), 200);
    let below = late.iter().filter(|p| p.y < ROOF_TOP - 0.5).count();
    assert!(below >= 190, "{below} below the roof");
    assert_eq!(without.rig.counter(VfxFeature::NAME, "scene_field_rays"), 0);
}

#[test]
fn snow_rests_on_the_roof() {
    let collide = "CollideScene(bounce: 0.0, friction: 1.0),";
    let Some(mut fall) = Fall::new(12.0, collide, Some(roof())) else {
        return;
    };
    let rest = fall.run_to(0, 52);
    assert_eq!(rest.len(), 200);
    for p in &rest {
        assert!(
            (p.y - ROOF_TOP).abs() < 0.02,
            "a flake at {p:?}, not on the roof at {ROOF_TOP}"
        );
    }
    let later = fall.run_to(52, 58);
    assert!(later.iter().all(|p| (p.y - ROOF_TOP).abs() < 0.02));
}

#[test]
fn particles_under_a_roof_are_not_lifted() {
    let collide = "CollideScene(bounce: 0.0, friction: 1.0),";
    // Spawned at 3 m, under the roof's underside at 4.75 m.
    let Some(mut fall) = Fall::new(3.0, collide, Some(roof())) else {
        return;
    };
    let late = fall.run_to(0, 40);
    assert_eq!(late.len(), 200);
    assert!(late.iter().all(|p| p.y < 2.0), "lowest {:?}", lowest(&late));
}

#[test]
fn no_query_or_no_colliding_effect_casts_nothing() {
    let Some(mut bare) = Fall::new(12.0, "", Some(roof())) else {
        return;
    };
    let _ = bare.run_to(0, 8);
    assert_eq!(bare.rig.counter(VfxFeature::NAME, "scene_field_rays"), 0);
    assert_eq!(bare.rig.vfx.scene_field_height(at(0.0, 0.0, 0.0)), None);
    let collide = "CollideScene(bounce: 0.0, friction: 0.0, kill: true),";
    let mut unset = Fall::new(12.0, collide, None).expect("rig");
    let _ = unset.run_to(0, 8);
    assert_eq!(unset.rig.counter(VfxFeature::NAME, "scene_field_rays"), 0);
    // Set, it casts within the budget each frame.
    unset.rig.vfx.set_collision_query(Some(roof()));
    let _ = unset.run_to(8, 12);
    let rays = unset.rig.counter(VfxFeature::NAME, "scene_field_rays");
    assert!((1..=1024).contains(&rays), "{rays}");
}

#[test]
fn fused_and_shared_kernels_collide_alike() {
    let collide = "CollideScene(bounce: 0.3, friction: 0.5),";
    let Some(mut fused) = Fall::with_kernels(12.0, collide, Some(roof()), true) else {
        return;
    };
    let mut shared = Fall::with_kernels(12.0, collide, Some(roof()), false).expect("rig");
    let (a, b) = (fused.run_to(0, 56), shared.run_to(0, 56));
    assert_eq!(a.len(), 200);
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert!((*p - *q).length() < 1e-4, "{p:?} against {q:?}");
    }
    // They bounced: every particle is at or above the roof, some above it.
    assert!(a.iter().all(|p| p.y >= ROOF_TOP - 1e-3));
    assert!(a.iter().any(|p| p.y > ROOF_TOP + 0.01));
}

fn lowest(points: &[Vec3]) -> Option<f32> {
    points.iter().map(|p| p.y).min_by(f32::total_cmp)
}
