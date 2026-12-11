//! Occluding smoke (VFX-11): its opacity is the gameplay volume's, times the floor, on every
//! tier and along every sight line; its particles only paint colour inside it. The CPU tests
//! drive a `VfxWorld`; the GPU tests run on whatever adapter is present (lavapipe here) and
//! return early without one.
//!
//! The GPU tests recover each pixel's opacity from four renders of the same step: the smoke over
//! a white and a black emissive backdrop, and the same two with the floor at 0, which draws no
//! smoke. With `h` the frame with smoke and `b` the one without, `α = 1 − (h_white − h_black) /
//! (b_white − b_black)`. The CPU twin is `SightVolume::optical_depth` along each pixel's ray from
//! the near plane to its depth in the captured G-buffer.

mod common;

use std::sync::OnceLock;

use euc_ecs::{ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, SightShape, SightVolume, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::settings::SettingValue;
use euc_renderer::{InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData, View, ViewId};
use euc_vfx::{
    Emitter, Occluder, ParticleSample, SpawnVfx, StopMode, VfxError, VfxGraph, VfxImportance,
    VfxInstanceId, VfxSeed, VfxSettings, VfxState, VfxSystemId, VfxWorld, ViewFrustum,
    MAX_OCCLUDERS, SMOKE_SKY_M,
};

use common::capture::Frame;
use common::rig::{Rig, SIZE};

/// One 255th: the tolerance on every opacity.
const TOL: f32 = 1.0 / 255.0;

const SMOKE: &str = r#"(
    version: 2,
    name: "smoke",
    category: Ambient,
    bounds_m: 3.0,
    emitters: [
        (name: "puffs", max_particles: 2048, nodes: [
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(240.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(4.0)), "max_s": Value(Float(4.0))}),
            (module: "VelocityRadial", stage: Init, inputs: {"min_mps": Value(Float(0.2)), "max_mps": Value(Float(0.6))}),
            (module: "InitSize", stage: Init, inputs: {"min_m": Value(Float(0.3)), "max_m": Value(Float(0.5))}),
        ]),
    ],
)"#;

/// Particles that fly far beyond any volume, large.
const WIDE: &str = r#"(
    version: 2,
    name: "wide",
    category: Ambient,
    bounds_m: 20.0,
    emitters: [
        (name: "puffs", max_particles: 2048, nodes: [
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(240.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(4.0)), "max_s": Value(Float(4.0))}),
            (module: "VelocityRadial", stage: Init, inputs: {"min_mps": Value(Float(3.0)), "max_mps": Value(Float(4.0))}),
            (module: "InitSize", stage: Init, inputs: {"min_m": Value(Float(1.0)), "max_m": Value(Float(1.5))}),
        ]),
    ],
)"#;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A sphere of radius `radius` at `centre` whose core is `opacity` opaque.
fn sphere(centre: WorldPos, radius: f32, opacity: f32) -> Occluder {
    Occluder {
        volume: SightVolume {
            centre,
            shape: SightShape::Sphere { radius },
            core_depth: -(1.0 - opacity).ln(),
        },
        colour: [0.5, 0.5, 0.55],
    }
}

/// A box of `half_extents` turned by `rotation` at `centre` whose core is `opacity` opaque.
fn cuboid(centre: WorldPos, half_extents: Vec3, rotation: Quat, opacity: f32) -> Occluder {
    Occluder {
        volume: SightVolume {
            centre,
            shape: SightShape::Box {
                half_extents,
                rotation,
            },
            core_depth: -(1.0 - opacity).ln(),
        },
        colour: [0.45, 0.5, 0.5],
    }
}

/// Puffs for 1 s that live 0.5 s: its particles are gone after about 1.5 s.
const SHORT: &str = r#"(
    version: 2,
    name: "short",
    category: Ambient,
    bounds_m: 3.0,
    emitters: [
        (name: "puffs", max_particles: 256, nodes: [
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(60.0))}),
            (module: "SpawnDuration", stage: Spawn, inputs: {"seconds": Value(Float(1.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(0.5)), "max_s": Value(Float(0.5))}),
        ]),
    ],
)"#;

/// The 9 × 9 grid of sight lines: pixel indices.
fn grid() -> Vec<usize> {
    let mut out = Vec::new();
    for j in 0..9u32 {
        for i in 0..9u32 {
            let (x, y) = (8 + 6 * i, 8 + 6 * j);
            out.push((y * SIZE + x) as usize);
        }
    }
    out
}

struct Session {
    rig: Rig,
    backdrop: MaterialId,
    system: VfxSystemId,
}

impl Session {
    /// A rig with an emissive backdrop scaled (40, 40, 1) at `backdrop_z`, the camera `view`, and
    /// `effect` loaded.
    fn new(view: View, backdrop_z: f32, effect: &str) -> Option<Self> {
        let mut rig = Rig::new(Vec::new())?;
        rig.view = view;
        let backdrop = rig.r.scene_mut().add_material(MaterialParams::default());
        let mut session = Self {
            rig,
            backdrop,
            system: VfxSystemId(0),
        };
        session.add_box(Vec3::new(0.0, 0.0, backdrop_z), Vec3::new(40.0, 40.0, 1.0));
        session.system = session
            .rig
            .vfx
            .load_graph(&VfxGraph::from_ron(effect).expect("graph"))
            .expect("load");
        session.set_backdrop(1.0);
        session.rig.frame(0);
        session.rig.wait();
        Some(session)
    }

    /// An opaque `cube(0.5)` scaled by `scale` at `position`, in the backdrop's material.
    fn add_box(&mut self, position: Vec3, scale: Vec3) -> InstanceId {
        let device = self.rig.r.device().clone();
        let scene = self.rig.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let mut desc = InstanceDesc::new(
            geometry,
            at(position.x as f64, position.y as f64, position.z as f64),
        );
        desc.scale = scale;
        desc.material = self.backdrop;
        scene.spawn(desc).unwrap()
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

    fn set_floor(&mut self, floor: f64) {
        let applied = self.rig.r.apply_settings(&|key| {
            (key == "vfx.competitive_smoke_floor").then_some(SettingValue::Float(floor))
        });
        assert!(applied.iter().any(|k| k == "vfx.competitive_smoke_floor"));
    }

    fn spawn(&self, occluder: Occluder, at: WorldPos) -> VfxInstanceId {
        self.rig
            .vfx
            .spawn(SpawnVfx::new(self.system, at, VfxSeed(7)).occluding(occluder))
            .expect("spawn")
    }

    /// Renders up to step `k`, a frame every 4 steps.
    fn run_to(&mut self, from: u32, k: u32) {
        let mut s = from;
        while s < k {
            s = (s + 4).min(k);
            self.rig.frame(s);
        }
    }

    /// Each pixel's opacity at step `k` with `floor`, and the white frame.
    fn opacity(&mut self, k: u32, floor: f64) -> (Vec<f32>, Frame) {
        let read = |s: &mut Self, emitted: f32, floor: f64| {
            s.set_backdrop(emitted);
            s.set_floor(floor);
            s.rig.frame(k);
            s.rig.read()
        };
        let hw = read(self, 1.0, floor);
        let bw = read(self, 1.0, 0.0);
        let bb = read(self, 0.0, 0.0);
        let hb = read(self, 0.0, floor);
        self.set_backdrop(1.0);
        self.set_floor(floor);
        let (hw_c, bw_c, bb_c, hb_c) = (hw.hdr(), bw.hdr(), bb.hdr(), hb.hdr());
        let alphas = (0..hw_c.len())
            .map(|i| {
                let ratio: f32 = (0..3)
                    .map(|c| (hw_c[i][c] - hb_c[i][c]) / (bw_c[i][c] - bb_c[i][c]))
                    .sum::<f32>()
                    / 3.0;
                1.0 - ratio
            })
            .collect();
        (alphas, hw)
    }

    fn particles(&self, id: VfxInstanceId) -> Vec<ParticleSample> {
        let mut p = self.rig.particles(id);
        p.sort_by_key(|s| s.serial);
        p
    }
}

/// The twin's ray for pixel `i`: from the near plane to the scene depth, or `SMOKE_SKY_M` on.
fn twin_ray(view: &View, frame: &Frame, i: usize) -> (WorldPos, WorldPos) {
    let origin = WorldPos::ORIGIN;
    let inv = view.view_proj(origin).inverse().unwrap();
    let (x, y) = ((i as u32 % SIZE) as f32, (i as u32 / SIZE) as f32);
    let ndc_x = (x + 0.5) / SIZE as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y + 0.5) / SIZE as f32 * 2.0;
    let near = inv.project_point(Vec3::new(ndc_x, ndc_y, 1.0));
    let depth = frame.depth()[i];
    let far = if depth > 0.0 {
        inv.project_point(Vec3::new(ndc_x, ndc_y, depth))
    } else {
        let mid = inv.project_point(Vec3::new(ndc_x, ndc_y, 0.5));
        near + (mid - near).normalize_or_zero() * SMOKE_SKY_M
    };
    (origin.offset(near), origin.offset(far))
}

/// The twin's opacity of pixel `i`: floor × (1 − exp(−τ)).
fn twin(view: &View, frame: &Frame, i: usize, volumes: &[SightVolume], floor: f32) -> f32 {
    let (from, to) = twin_ray(view, frame, i);
    let tau: f32 = volumes.iter().map(|v| v.optical_depth(from, to)).sum();
    floor * (1.0 - (-tau).exp())
}

fn outside_view() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 6.0), 0.9, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

/// One tier session of the fairness test: opacities and twins on the grid, and the paint.
struct TierResult {
    alphas: Vec<f32>,
    twins: Vec<f32>,
    paint: Vec<ParticleSample>,
}

fn tier_session(tier: &str, starved: bool) -> Option<TierResult> {
    let mut s = Session::new(outside_view(), -4.0, SMOKE)?;
    let tier = tier.to_string();
    s.rig.r.apply_settings(&|key| match key {
        "vfx.tier" => Some(SettingValue::Text(tier.clone())),
        k if starved && k.starts_with("vfx.budget.") => Some(SettingValue::Int(0)),
        _ => None,
    });
    let occluder = sphere(WorldPos::ORIGIN, 1.5, 0.95);
    let id = s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 120);
    let (alphas, frame) = s.opacity(120, 1.0);
    let view = s.rig.view.clone();
    let lines = grid();
    Some(TierResult {
        alphas: lines.iter().map(|&i| alphas[i]).collect(),
        twins: lines
            .iter()
            .map(|&i| twin(&view, &frame, i, &[occluder.volume], 1.0))
            .collect(),
        paint: s.particles(id),
    })
}

/// The four tier sessions, low to ultra, the low one with every category budget at 0.
fn tiers() -> Option<&'static [TierResult]> {
    static TIERS: OnceLock<Option<Vec<TierResult>>> = OnceLock::new();
    TIERS
        .get_or_init(|| {
            ["low", "medium", "high", "ultra"]
                .iter()
                .map(|t| tier_session(t, *t == "low"))
                .collect()
        })
        .as_deref()
}

#[test]
fn smoke_fairness_across_tiers() {
    let Some(tiers) = tiers() else {
        return;
    };
    let first = &tiers[0];
    // The volume covers some lines and misses others.
    assert!(first.twins.iter().any(|&t| t > 0.9));
    assert!(first.twins.contains(&0.0));
    for (k, session) in tiers.iter().enumerate() {
        for (line, (&a, &t)) in session.alphas.iter().zip(&session.twins).enumerate() {
            assert!(
                (a - t).abs() <= TOL,
                "tier {k} line {line}: {a} against {t}"
            );
            let other = first.alphas[line];
            assert!(
                (a - other).abs() <= TOL,
                "tier {k} line {line}: {a} against {other}"
            );
        }
    }
}

#[test]
fn occluding_paint_matches_across_tiers() {
    let Some(tiers) = tiers() else {
        return;
    };
    let first = &tiers[0].paint;
    assert!(first.len() > 300, "{} particles", first.len());
    for (k, session) in tiers.iter().enumerate() {
        assert_eq!(session.paint.len(), first.len(), "tier {k}");
        for (p, q) in session.paint.iter().zip(first) {
            assert_eq!(format!("{p:?}"), format!("{q:?}"), "tier {k}");
        }
    }
}

#[test]
fn smoke_floor_holds_to_a_target_inside() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    // An opaque box whose front face is 1 m inside the sphere's front.
    s.add_box(Vec3::new(0.0, 0.0, 0.25), Vec3::new(0.8, 0.8, 0.5));
    let occluder = sphere(WorldPos::ORIGIN, 1.5, 0.95);
    s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 60);
    let (alphas, frame) = s.opacity(60, 1.0);
    let view = s.rig.view.clone();
    let mut target = 0;
    for (i, &alpha) in alphas.iter().enumerate() {
        let expected = twin(&view, &frame, i, &[occluder.volume], 1.0);
        assert!(
            (alpha - expected).abs() <= TOL,
            "pixel {i}: {alpha} against {expected}"
        );
        let depth = frame.depth()[i];
        let (from, to) = twin_ray(&view, &frame, i);
        // Pixels on the target: the box is the nearest surface, 4.5 m to 5.5 m away.
        let distance = (to.relative_to(from)).length();
        if depth > 0.0 && distance < 5.5 {
            target += 1;
            let mid = from.offset(to.relative_to(from) * 0.5);
            let beyond = from.offset(mid.relative_to(from).normalize_or_zero() * 20.0);
            let chord = occluder.volume.optical_depth(from, beyond);
            let full = 1.0 - (-chord).exp();
            assert!(alpha < full - TOL, "pixel {i}: {alpha} not under {full}");
        }
    }
    assert!(target > 20, "{target} target pixels");
}

#[test]
fn smoke_never_hides_more_than_its_volume() {
    let Some(mut s) = Session::new(outside_view(), -6.0, WIDE) else {
        return;
    };
    let radius = 1.0;
    let occluder = sphere(WorldPos::ORIGIN, radius, 0.95);
    // The particles cover the whole view, far beyond the volume.
    s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 60);
    let (alphas, frame) = s.opacity(60, 1.0);
    let view = s.rig.view.clone();
    let mut outside = 0;
    for (i, &a) in alphas.iter().enumerate() {
        let (from, to) = twin_ray(&view, &frame, i);
        let d = to.relative_to(from);
        let c = WorldPos::ORIGIN.relative_to(from);
        let along = c.dot(d) / d.dot(d);
        let closest = from.offset(d * along.clamp(0.0, 1.0));
        if closest.relative_to(WorldPos::ORIGIN).length() > radius + 0.05 {
            outside += 1;
            assert!(a.abs() <= TOL, "pixel {i}: {a}");
        }
    }
    assert!(outside > 1000, "{outside} lines outside");
}

#[test]
fn camera_inside_the_smoke() {
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.2, SIZE, SIZE)
        .looking_at(at(0.0, 0.0, -1.0));
    let Some(mut s) = Session::new(view, -8.0, SMOKE) else {
        return;
    };
    let occluder = sphere(WorldPos::ORIGIN, 2.0, 0.95);
    s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 60);
    let (alphas, frame) = s.opacity(60, 1.0);
    let view = s.rig.view.clone();
    for &i in &grid() {
        let expected = twin(&view, &frame, i, &[occluder.volume], 1.0);
        // From the centre every line leaves through the sphere: half the core depth.
        assert!(expected > 0.7, "pixel {i}: {expected}");
        assert!(
            (alphas[i] - expected).abs() <= TOL,
            "pixel {i}: {} against {expected}",
            alphas[i]
        );
    }
}

#[test]
fn competitive_floor_setting_is_read() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    let occluder = sphere(WorldPos::ORIGIN, 1.5, 0.95);
    let id = s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 60);
    let (full, _) = s.opacity(60, 1.0);
    let (half, _) = s.opacity(60, 0.5);
    for &i in &grid() {
        assert!(
            (half[i] - 0.5 * full[i]).abs() <= TOL,
            "pixel {i}: {} against half of {}",
            half[i],
            full[i]
        );
    }
    assert!(grid().iter().any(|&i| full[i] > 0.9));
    // A floor of 0 gives the frame without the effect, bit for bit.
    s.set_floor(0.0);
    s.rig.frame(60);
    let floor_zero = s.rig.read().textures[euc_renderer::SCENE_HDR].clone();
    s.rig.vfx.stop(id, StopMode::Immediate);
    s.rig.frame(60);
    let without = s.rig.read().textures[euc_renderer::SCENE_HDR].clone();
    assert!(floor_zero == without, "a floor of 0 changed the frame");
}

#[test]
fn box_and_overlapping_volumes_match_the_twin() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    let axis = Vec3::new(1.0, 2.0, 0.5).normalize_or_zero();
    let boxed = cuboid(
        at(-0.5, 0.2, 0.0),
        Vec3::new(1.0, 0.5, 0.7),
        Quat::from_axis_angle(axis, 0.7),
        0.8,
    );
    let ball = sphere(at(0.7, -0.3, 0.3), 1.0, 0.7);
    s.spawn(boxed, at(-0.5, 0.2, 0.0));
    s.spawn(ball, at(0.7, -0.3, 0.3));
    s.run_to(0, 60);
    let (alphas, frame) = s.opacity(60, 1.0);
    let view = s.rig.view.clone();
    let volumes = [boxed.volume, ball.volume];
    let (mut box_only, mut both) = (0, 0);
    for (i, &alpha) in alphas.iter().enumerate() {
        let expected = twin(&view, &frame, i, &volumes, 1.0);
        assert!(
            (alpha - expected).abs() <= TOL,
            "pixel {i}: {alpha} against {expected}"
        );
        let (from, to) = twin_ray(&view, &frame, i);
        let (a, b) = (
            boxed.volume.optical_depth(from, to),
            ball.volume.optical_depth(from, to),
        );
        box_only += (a > 0.1 && b == 0.0) as u32;
        both += (a > 0.1 && b > 0.1) as u32;
    }
    // The grid holds lines through the turned box alone and through both volumes.
    assert!(box_only > 50, "{box_only} lines through the box alone");
    assert!(both > 50, "{both} lines through both");
}

#[test]
fn occluder_updates_apply_without_restart() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    let small = sphere(WorldPos::ORIGIN, 0.8, 0.95);
    let id = s.spawn(small, WorldPos::ORIGIN);
    s.run_to(0, 60);
    let before = s.particles(id);
    let grown = sphere(WorldPos::ORIGIN, 1.6, 0.95);
    s.rig.vfx.set_occluder(id, grown).unwrap();
    assert_eq!(s.rig.vfx.occluders(), vec![(id, grown)]);
    s.rig.frame(64);
    let (alphas, frame) = s.opacity(64, 1.0);
    let view = s.rig.view.clone();
    let mut grew = 0;
    for &i in &grid() {
        let expected = twin(&view, &frame, i, &[grown.volume], 1.0);
        assert!(
            (alphas[i] - expected).abs() <= TOL,
            "pixel {i}: {} against {expected}",
            alphas[i]
        );
        if expected > TOL && twin(&view, &frame, i, &[small.volume], 1.0) == 0.0 {
            grew += 1;
        }
    }
    assert!(grew > 0, "the grown volume covers new lines");
    // The same instance, its particles kept.
    let after = s.particles(id);
    assert!(s.rig.vfx.instance(id).is_some());
    let first = before.first().map(|p| p.serial);
    assert!(after.iter().any(|p| Some(p.serial) == first));
}

fn world_with(text: &str) -> (VfxWorld, VfxSystemId) {
    let mut world = VfxWorld::new(VfxSettings::default());
    let system = world
        .load_graph(&VfxGraph::from_ron(text).unwrap())
        .unwrap();
    (world, system)
}

#[test]
fn emitter_occluder_updates_in_place() {
    let (mut vfx, system) = world_with(SMOKE);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let mut emitter = Emitter::new(system, VfxSeed(4));
    emitter.importance = VfxImportance::Occluding;
    emitter.occluder = Some(sphere(WorldPos::ORIGIN, 1.0, 0.9));
    world.insert(entity, emitter).unwrap();
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    let id = vfx.emitter_instance(entity).unwrap();
    for _ in 0..10 {
        vfx.plan_step();
    }
    let age = vfx.instance(id).unwrap().age_steps;
    let grown = sphere(WorldPos::ORIGIN, 2.0, 0.9);
    world.get_mut::<Emitter>(entity).unwrap().occluder = Some(grown);
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.sync_ecs(&world).spawned, 0);
    assert_eq!(vfx.emitter_instance(entity), Some(id));
    assert_eq!(vfx.occluders(), vec![(id, grown)]);
    vfx.plan_step();
    assert_eq!(
        vfx.instance(id).unwrap().age_steps,
        age + 1,
        "not restarted"
    );
}

#[test]
fn occluder_mismatch_refused() {
    let (mut vfx, system) = world_with(SMOKE);
    let mut bare = SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1));
    bare.importance = VfxImportance::Occluding;
    assert!(matches!(vfx.spawn(bare), Err(VfxError::OccluderMismatch)));
    let mut critical = SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(2));
    critical.importance = VfxImportance::Critical;
    critical.occluder = Some(sphere(WorldPos::ORIGIN, 1.0, 0.9));
    assert!(matches!(
        vfx.spawn(critical),
        Err(VfxError::OccluderMismatch)
    ));
    assert!(vfx.occluders().is_empty());
    assert_eq!(vfx.stats().running, 0);
    // A normal effect is not occluding.
    let normal = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(3)))
        .unwrap();
    assert!(matches!(
        vfx.set_occluder(normal, sphere(WorldPos::ORIGIN, 1.0, 0.9)),
        Err(VfxError::NotOccluding(_))
    ));

    // On the ECS path the refusal is logged and counted, and nothing runs.
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let mut emitter = Emitter::new(system, VfxSeed(4));
    emitter.importance = VfxImportance::Occluding;
    world.insert(entity, emitter).unwrap();
    assert_eq!(vfx.sync_ecs(&world).spawned, 0);
    assert!(vfx.emitter_instance(entity).is_none());
    assert_eq!(vfx.stats().occluder_errors, 1);
    assert!(vfx.occluders().is_empty());

    // Clearing a running occluding `Emitter`'s occluder ends its effect, logged and counted.
    world.get_mut::<Emitter>(entity).unwrap().occluder = Some(sphere(WorldPos::ORIGIN, 1.0, 0.9));
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    let id = vfx.emitter_instance(entity).unwrap();
    assert_eq!(vfx.occluders().len(), 1);
    world.get_mut::<Emitter>(entity).unwrap().occluder = None;
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.sync_ecs(&world).spawned, 0);
    assert!(vfx.occluders().is_empty());
    assert_eq!(vfx.instance(id).unwrap().state, VfxState::Finished);
    assert_eq!(vfx.stats().occluder_errors, 2);
    // Counted once, not again at every sync.
    vfx.sync_ecs(&world);
    assert_eq!(vfx.stats().occluder_errors, 2);
}

/// An occluding spawn of `system` at the origin.
fn occluding(system: VfxSystemId, seed: u64) -> SpawnVfx {
    SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(seed)).occluding(sphere(
        WorldPos::ORIGIN,
        1.5,
        0.95,
    ))
}

#[test]
fn occluder_ends_when_stopped() {
    let (mut vfx, system) = world_with(SMOKE);
    // Stopped by id: either mode ends the volume at once, though particles are alive.
    for mode in [StopMode::StopSpawning, StopMode::Immediate] {
        let id = vfx.spawn(occluding(system, 1)).unwrap();
        for _ in 0..30 {
            vfx.plan_step();
        }
        vfx.stop(id, mode);
        assert!(vfx.occluders().is_empty(), "{mode:?}");
        assert_eq!(vfx.instance(id).unwrap().state, VfxState::Finished);
    }

    // Ended by its `Emitter`: the component removed, then the entity despawned.
    let mut world = World::new(WorldDesc::default());
    for despawn in [false, true] {
        let entity = world.spawn();
        world
            .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
            .unwrap();
        let mut emitter = Emitter::new(system, VfxSeed(4));
        assert_eq!(emitter.on_end, StopMode::StopSpawning);
        emitter.importance = VfxImportance::Occluding;
        emitter.occluder = Some(sphere(WorldPos::ORIGIN, 1.0, 0.9));
        world.insert(entity, emitter).unwrap();
        vfx.sync_ecs(&world);
        let id = vfx.emitter_instance(entity).unwrap();
        for _ in 0..30 {
            vfx.plan_step();
        }
        assert_eq!(vfx.occluders().len(), 1);
        if despawn {
            world.despawn(entity).unwrap();
        } else {
            world.remove::<Emitter>(entity).unwrap();
        }
        world.run_label(ScheduleLabel::Frame);
        vfx.sync_ecs(&world);
        assert!(vfx.occluders().is_empty(), "despawn {despawn}");
        assert_eq!(vfx.instance(id).unwrap().state, VfxState::Finished);
    }
}

#[test]
fn unstoppable_occluding_events_are_refused() {
    let (mut vfx, system) = world_with(SMOKE);
    let mut world = World::new(WorldDesc::default());
    let owner = world.spawn();
    world
        .insert(owner, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    // At a world position with no owner: no id comes back and nothing could end it.
    world.send_event(occluding(system, 1));
    // With an owner, or on an entity, its despawn ends it.
    let mut owned = occluding(system, 2);
    owned.owner = Some(owner);
    world.send_event(owned);
    let mut attached = SpawnVfx::attached(system, owner, VfxSeed(3));
    attached = attached.occluding(sphere(WorldPos::ORIGIN, 1.0, 0.9));
    world.send_event(attached);
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.drain(&world), 2);
    assert_eq!(vfx.stats().occluder_errors, 1);
    assert_eq!(vfx.occluders().len(), 2);
    world.despawn(owner).unwrap();
    world.run_label(ScheduleLabel::Frame);
    vfx.sync_ecs(&world);
    assert!(vfx.occluders().is_empty(), "the owner's despawn ended both");
}

#[test]
fn occluder_outlives_its_particles() {
    let (mut vfx, system) = world_with(SHORT);
    let id = vfx.spawn(occluding(system, 2)).unwrap();
    // 5 s: the emitter ended after 1 s and its last particle after 1.5 s.
    for _ in 0..300 {
        vfx.plan_step();
    }
    assert_eq!(vfx.instance(id).unwrap().state, VfxState::Running);
    assert_eq!(vfx.occluders().len(), 1);
    assert!(vfx.last_jobs().iter().all(|j| j.spawn == 0));
    vfx.set_occluder(id, sphere(WorldPos::ORIGIN, 2.0, 0.95))
        .unwrap();
    // The same effect without its occluder ends on its own.
    let plain = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(3)))
        .unwrap();
    for _ in 0..300 {
        vfx.plan_step();
    }
    assert_eq!(vfx.instance(plain).unwrap().state, VfxState::Finished);
    assert_eq!(vfx.instance(id).unwrap().state, VfxState::Running);
    vfx.stop(id, StopMode::StopSpawning);
    assert!(vfx.occluders().is_empty());
}

#[test]
fn occluder_survives_a_full_heap() {
    let (mut vfx, system) = world_with(SMOKE);
    vfx.set_page_limit(4);
    // Critical effects fill the heap, a page each, and cannot be evicted.
    for seed in 0..8 {
        let mut critical = SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(seed));
        critical.importance = VfxImportance::Critical;
        vfx.spawn(critical).unwrap();
    }
    assert_eq!(vfx.stats().pages_used, 4);
    let id = vfx.spawn(occluding(system, 9)).unwrap();
    assert_eq!(vfx.instance(id).unwrap().state, VfxState::Running);
    assert_eq!(vfx.occluders().len(), 1);
    assert_eq!(vfx.stats().unpainted_occluders, 1);
    for _ in 0..10 {
        vfx.plan_step();
        assert!(vfx.last_jobs().iter().all(|j| !j.occluding), "no paint");
    }
    assert_eq!(vfx.occluders().len(), 1, "the volume still blocks sight");
    vfx.stop(id, StopMode::StopSpawning);
    assert!(vfx.occluders().is_empty());
    assert_eq!(vfx.stats().unpainted_occluders, 0);
}

#[test]
fn occluder_survives_a_heap_rebuild() {
    let (mut vfx, system) = world_with(SMOKE);
    vfx.set_page_limit(8);
    let smoke = vfx.spawn(occluding(system, 1)).unwrap();
    let other = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(2)))
        .unwrap();
    for _ in 0..30 {
        vfx.plan_step();
    }
    // A preset change resizes the heap: the other effect is culled, the smoke stays.
    let generation = vfx.heap_generation();
    vfx.set_page_limit(6);
    assert_eq!(vfx.heap_generation(), generation + 1);
    assert_eq!(vfx.instance(other).unwrap().state, VfxState::Culled);
    assert_eq!(vfx.instance(smoke).unwrap().state, VfxState::Running);
    assert_eq!(vfx.occluders().len(), 1);
    assert_eq!(vfx.stats().unpainted_occluders, 0);
    assert_eq!(vfx.budgets().occluding_particles, 2048);
    // It paints again in the new heap from fresh slots.
    vfx.plan_step();
    let job = vfx
        .last_jobs()
        .iter()
        .find(|j| j.occluding)
        .copied()
        .expect("the smoke steps");
    assert!(job.fresh && job.spawn > 0);
}

#[test]
fn occluding_smoke_never_lods_or_sleeps() {
    let mut settings = VfxSettings::default();
    settings.budgets[euc_vfx::VfxCategory::Ambient.index()] = Some(65_536);
    let mut world = VfxWorld::new(settings);
    let system = world
        .load_graph(&VfxGraph::from_ron(SMOKE).unwrap())
        .unwrap();
    world.reserve_instances(4096);
    world.set_camera(WorldPos::ORIGIN);
    let mut spawn = SpawnVfx::new(system, at(250.0, 0.0, 0.0), VfxSeed(9)).occluding(sphere(
        at(250.0, 0.0, 0.0),
        2.0,
        0.95,
    ));
    spawn.importance = VfxImportance::Occluding;
    let smoke = world.spawn(spawn).unwrap();
    // The spawn storm: 4,000 requests in one frame, nearer than the smoke.
    for i in 0..4000u64 {
        let _ = world.spawn(SpawnVfx::new(
            system,
            at(((i * 7) % 200) as f64, 0.0, 0.0),
            VfxSeed(i),
        ));
    }
    // No view sees anything, for 5 s.
    world.set_views(vec![ViewFrustum {
        origin: WorldPos::ORIGIN,
        planes: [[0.0, 0.0, 0.0, -1.0]; 6],
    }]);
    let budgets = world.budgets();
    let ambient = euc_vfx::VfxCategory::Ambient.index();
    for step in 0..300 {
        world.plan_step();
        let info = world.instance(smoke).unwrap();
        assert_eq!(info.state, VfxState::Running, "step {step}");
        assert_eq!(info.lod, 0, "step {step}");
        let job = world
            .last_jobs()
            .iter()
            .find(|j| j.occluding)
            .copied()
            .expect("the smoke steps");
        assert!(job.drawn, "step {step}");
        if step < 200 {
            assert!(job.spawn > 0, "step {step}");
        }
        let used = world.stats().category_particles[ambient];
        assert!(used <= budgets.category_particles[ambient].unwrap());
    }
    let budgets = world.budgets();
    assert_eq!(budgets.occluding_effects, 1);
    assert_eq!(budgets.occluding_particles, 2048);
    assert!(world.stats().asleep > 0, "the others sleep");
}

/// NETC-15: a cosmetic effect on a smoothed pawn follows the pawn's drawn pose; an occluding one
/// keeps the simulated pose, as its gameplay volume does.
#[test]
fn only_cosmetic_effects_follow_the_drawn_pose() {
    let (mut vfx, system) = world_with(SMOKE);
    let mut world = World::new(WorldDesc::default());
    let pawn = world.spawn();
    world
        .insert(pawn, WorldTransform::at(at(2.0, 0.0, 0.0)))
        .unwrap();
    world
        .insert(
            pawn,
            euc_physics::VisualOffset {
                translation: Vec3::new(0.0, 0.0, 0.5),
                rotation: Quat::IDENTITY,
            },
        )
        .unwrap();
    let cosmetic = world.spawn();
    world.insert(cosmetic, euc_ecs::ChildOf(pawn)).unwrap();
    world
        .insert(cosmetic, WorldTransform::at(at(2.0, 0.0, 0.0)))
        .unwrap();
    let mut puff = Emitter::new(system, VfxSeed(3));
    puff.target = Some(pawn);
    world.insert(cosmetic, puff).unwrap();
    let smoke = world.spawn();
    world.insert(smoke, euc_ecs::ChildOf(pawn)).unwrap();
    world
        .insert(smoke, WorldTransform::at(at(2.0, 0.0, 0.0)))
        .unwrap();
    let mut wall = Emitter::new(system, VfxSeed(4));
    wall.target = Some(pawn);
    wall.importance = VfxImportance::Occluding;
    wall.occluder = Some(sphere(at(2.0, 0.0, 0.0), 1.0, 0.9));
    world.insert(smoke, wall).unwrap();
    assert_eq!(vfx.sync_ecs(&world).spawned, 2);
    vfx.sync_ecs(&world);
    let jobs = vfx.plan_step();
    let at_of = |entity| {
        let id = vfx.emitter_instance(entity).expect("running");
        let record = vfx.records(id).expect("running")[0].0;
        jobs.iter()
            .find(|j| j.record == record)
            .expect("job")
            .position
    };
    assert_eq!(at_of(cosmetic), at(2.0, 0.0, 0.5));
    assert_eq!(at_of(smoke), at(2.0, 0.0, 0.0));
}

/// Occluders that break `Occluder::is_valid` one way each (VFX-22).
fn invalid_occluders() -> Vec<(&'static str, Occluder)> {
    let good = sphere(WorldPos::ORIGIN, 1.0, 0.9);
    let with = |f: &dyn Fn(&mut Occluder)| {
        let mut o = good;
        f(&mut o);
        o
    };
    vec![
        (
            "NaN centre",
            with(&|o| o.volume.centre = at(f64::NAN, 0.0, 0.0)),
        ),
        (
            "infinite radius",
            with(&|o| {
                o.volume.shape = SightShape::Sphere {
                    radius: f32::INFINITY,
                }
            }),
        ),
        (
            "negative radius",
            with(&|o| o.volume.shape = SightShape::Sphere { radius: -1.0 }),
        ),
        ("NaN core depth", with(&|o| o.volume.core_depth = f32::NAN)),
        (
            "non-unit rotation",
            cuboid(
                WorldPos::ORIGIN,
                Vec3::ONE,
                Quat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 2.0,
                },
                0.9,
            ),
        ),
        (
            "NaN half extent",
            cuboid(
                WorldPos::ORIGIN,
                Vec3::new(1.0, f32::NAN, 1.0),
                Quat::IDENTITY,
                0.9,
            ),
        ),
        ("NaN colour", with(&|o| o.colour = [f32::NAN, 0.5, 0.5])),
    ]
}

#[test]
fn invalid_occluders_are_refused() {
    let (mut vfx, system) = world_with(SMOKE);
    for (what, bad) in invalid_occluders() {
        assert!(!bad.is_valid(), "{what}");
        let spawn = SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(1)).occluding(bad);
        assert!(
            matches!(vfx.spawn(spawn), Err(VfxError::InvalidOccluder)),
            "{what}"
        );
    }
    assert!(vfx.occluders().is_empty());
    // On a running effect the bad volume is refused and the good one kept.
    let good = sphere(WorldPos::ORIGIN, 1.0, 0.9);
    let id = vfx
        .spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(2)).occluding(good))
        .unwrap();
    for (what, bad) in invalid_occluders() {
        assert!(
            matches!(vfx.set_occluder(id, bad), Err(VfxError::InvalidOccluder)),
            "{what}"
        );
    }
    assert_eq!(vfx.occluders(), vec![(id, good)]);

    // An `Emitter` with a bad volume is refused, and one changed to a bad volume ends.
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let mut emitter = Emitter::new(system, VfxSeed(4));
    emitter.importance = VfxImportance::Occluding;
    emitter.occluder = Some(invalid_occluders()[0].1);
    world.insert(entity, emitter).unwrap();
    let before = vfx.stats().occluder_errors;
    assert_eq!(vfx.sync_ecs(&world).spawned, 0);
    assert_eq!(vfx.stats().occluder_errors, before + 1);
    world.get_mut::<Emitter>(entity).unwrap().occluder = Some(good);
    world.run_label(ScheduleLabel::Frame);
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    let running = vfx.emitter_instance(entity).unwrap();
    world.get_mut::<Emitter>(entity).unwrap().occluder = Some(invalid_occluders()[3].1);
    world.run_label(ScheduleLabel::Frame);
    vfx.sync_ecs(&world);
    assert_eq!(vfx.instance(running).unwrap().state, VfxState::Finished);
    assert_eq!(vfx.stats().occluder_errors, before + 2);
    assert_eq!(vfx.occluders(), vec![(id, good)]);
}

#[test]
fn occluders_past_the_composite_bound_are_refused() {
    let (mut vfx, system) = world_with(SMOKE);
    for k in 0..MAX_OCCLUDERS {
        vfx.spawn(occluding(system, k as u64)).unwrap();
    }
    assert!(matches!(
        vfx.spawn(occluding(system, 999)),
        Err(VfxError::TooManyOccluders { max: MAX_OCCLUDERS })
    ));
    assert_eq!(vfx.occluders().len(), MAX_OCCLUDERS);
    // One ended makes room for one more.
    let (first, _) = vfx.occluders()[0];
    vfx.stop(first, StopMode::Immediate);
    vfx.spawn(occluding(system, 1000)).unwrap();
}

#[test]
fn a_refused_emitter_is_counted_once_and_spawns_when_a_slot_frees() {
    let (mut vfx, system) = world_with(SMOKE);
    for k in 0..MAX_OCCLUDERS {
        vfx.spawn(occluding(system, k as u64)).unwrap();
    }
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let mut emitter = Emitter::new(system, VfxSeed(4));
    emitter.importance = VfxImportance::Occluding;
    emitter.occluder = Some(sphere(WorldPos::ORIGIN, 1.0, 0.9));
    world.insert(entity, emitter).unwrap();
    for _ in 0..10 {
        assert_eq!(vfx.sync_ecs(&world).spawned, 0);
        world.run_label(ScheduleLabel::Frame);
    }
    assert_eq!(
        vfx.stats().occluder_errors,
        1,
        "ten frames of one refusal count one"
    );

    // A changed emitter is a new refusal, told again once.
    world.get_mut::<Emitter>(entity).unwrap().occluder = Some(sphere(WorldPos::ORIGIN, 2.0, 0.9));
    for _ in 0..3 {
        vfx.sync_ecs(&world);
        world.run_label(ScheduleLabel::Frame);
    }
    assert_eq!(vfx.stats().occluder_errors, 2);

    // A freed slot lets the retry spawn.
    let (first, _) = vfx.occluders()[0];
    vfx.stop(first, StopMode::Immediate);
    assert_eq!(vfx.sync_ecs(&world).spawned, 1);
    assert!(vfx.emitter_instance(entity).is_some());
    assert_eq!(vfx.stats().occluder_errors, 2);

    // An invalid occluder on a new emitter is told once as well.
    let other = world.spawn();
    world
        .insert(other, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let mut bad = Emitter::new(system, VfxSeed(5));
    bad.importance = VfxImportance::Occluding;
    bad.occluder = Some(sphere(WorldPos::ORIGIN, f32::NAN, 0.9));
    world.insert(other, bad).unwrap();
    for _ in 0..5 {
        vfx.sync_ecs(&world);
        world.run_label(ScheduleLabel::Frame);
    }
    assert_eq!(vfx.stats().occluder_errors, 3);
}

#[test]
fn occluding_paint_over_its_cap_drops_and_the_volume_stays() {
    let mut settings = VfxSettings::default();
    // Room for one SMOKE's 2,048 particles, not two.
    assert!(settings.apply("vfx.occluding_particles", &SettingValue::Int(3000)));
    let mut vfx = VfxWorld::new(settings);
    let system = vfx.load_graph(&VfxGraph::from_ron(SMOKE).unwrap()).unwrap();
    let a = vfx.spawn(occluding(system, 1)).unwrap();
    let b = vfx.spawn(occluding(system, 2)).unwrap();
    assert_eq!(vfx.occluders().len(), 2);
    assert_eq!(vfx.stats().unpainted_occluders, 1);
    assert_eq!(vfx.budgets().occluding_particles, 2048);
    // The painted one ended, the unpainted one gets nothing back until a rebuild: the cap
    // holds, and both volumes drew throughout.
    vfx.stop(a, StopMode::Immediate);
    assert_eq!(vfx.occluders().len(), 1);
    assert_eq!(vfx.occluders()[0].0, b);
}

#[test]
fn a_nan_occluder_draws_nothing() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    for (what, bad) in invalid_occluders() {
        let spawn = SpawnVfx::new(s.system, WorldPos::ORIGIN, VfxSeed(7)).occluding(bad);
        assert!(s.rig.vfx.spawn(spawn).is_err(), "{what}");
    }
    s.run_to(0, 40);
    let (alphas, frame) = s.opacity(40, 1.0);
    assert!(alphas.iter().all(|a| a.abs() <= TOL));
    // The frame with the floor at 1 is the frame with no smoke.
    s.set_floor(0.0);
    s.rig.frame(40);
    assert_eq!(frame.hdr(), s.rig.read().hdr());
    assert!(frame.hdr().iter().flatten().all(|c| c.is_finite()));
}

#[test]
fn unpainted_smoke_over_the_cap_keeps_its_opacity() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    let applied = s
        .rig
        .r
        .apply_settings(&|key| (key == "vfx.occluding_particles").then_some(SettingValue::Int(0)));
    assert!(applied.iter().any(|k| k == "vfx.occluding_particles"));
    let occluder = sphere(WorldPos::ORIGIN, 1.5, 0.95);
    let id = s.spawn(occluder, WorldPos::ORIGIN);
    s.run_to(0, 60);
    assert!(s.particles(id).is_empty(), "no paint over the cap");
    assert_eq!(s.rig.vfx.stats().unpainted_occluders, 1);
    let (alphas, frame) = s.opacity(60, 1.0);
    let view = s.rig.view.clone();
    let mut covered = 0;
    for &i in &grid() {
        let expected = twin(&view, &frame, i, &[occluder.volume], 1.0);
        assert!(
            (alphas[i] - expected).abs() <= TOL,
            "pixel {i}: {} against {expected}",
            alphas[i]
        );
        covered += (expected > 0.1) as u32;
    }
    assert!(covered > 10, "{covered} lines through the smoke");
}

#[test]
fn a_dropped_view_frees_its_smoke_buffer() {
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    s.spawn(sphere(WorldPos::ORIGIN, 1.5, 0.95), WorldPos::ORIGIN);
    s.run_to(0, 8);
    assert_eq!(s.rig.vfx.smoke_buffer_views(), vec![ViewId(0)]);
    // The same camera as another view: the first is gone once the renderer's grace
    // (`VIEW_KEEP_FRAMES`) has passed (REND-50), and kept through it.
    let mut other = outside_view();
    other.id = ViewId(1);
    s.rig.view = other;
    let grace = euc_renderer::VIEW_KEEP_FRAMES as u32;
    for k in 9..9 + grace {
        s.rig.frame(k);
    }
    assert_eq!(s.rig.vfx.smoke_buffer_views(), vec![ViewId(0), ViewId(1)]);
    s.rig.frame(9 + grace);
    assert_eq!(s.rig.vfx.smoke_buffer_views(), vec![ViewId(1)]);
}

#[test]
fn a_view_drawn_every_eighth_frame_keeps_its_smoke_buffers() {
    // REND-50: a view drawn round-robin within the renderer's grace keeps its smoke composite
    // and fog-media buffers, where a two-frame grace rebuilt them every cycle.
    let Some(mut s) = Session::new(outside_view(), -4.0, SMOKE) else {
        return;
    };
    s.spawn(sphere(WorldPos::ORIGIN, 1.5, 0.95), WorldPos::ORIGIN);
    let first = outside_view();
    let mut second = outside_view();
    second.id = ViewId(1);
    let grace = euc_renderer::VIEW_KEEP_FRAMES as u32;
    let mut k = 0;
    let mut cycle = |s: &mut Session| {
        for i in 0..grace {
            s.rig.view = if i == 0 {
                second.clone()
            } else {
                first.clone()
            };
            s.rig.frame(k);
            k += 1;
        }
    };
    let created = |s: &Session| {
        let m = s.rig.r.device().memory_report();
        (m.textures_created, m.buffers_created)
    };
    for _ in 0..2 {
        cycle(&mut s);
    }
    let made = created(&s);
    for round in 0..3 {
        cycle(&mut s);
        assert_eq!(
            s.rig.vfx.smoke_buffer_views(),
            vec![ViewId(0), ViewId(1)],
            "round {round}"
        );
        assert_eq!(created(&s), made, "round {round}: nothing new was made");
    }
}
