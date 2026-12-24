//! Crowd bodies from animation's phases (CHAR-07): the bake's rows are animation's own poses at
//! each frame, and `client.crowd_frames` keeps a `CrowdFrame` on a crowd entity exactly while
//! animation runs it as a `PhaseOnly`. The GPU half returns early when there is no adapter.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::{
    AnimClip, AnimConfig, AnimGraphInstance, AnimLodViewer, AnimationPlugin, CrowdAnim,
    ModelFacing, ParamValue, PhaseOnly, Placement, Pose, Skeleton, SkinningPalette, PALETTE,
};
use euc_char_render::{
    AnimTexture, CharacterFeature, CharacterPose, CrowdCharacter, CrowdFrame, CrowdMeshId,
    SkinnedCharacter, CROWD_BAKE_HZ,
};
use euc_client::{
    bake_crowd_atlas, install_character_poses, install_crowd_frames, write_crowd_frames,
    CrowdBakeError, CrowdFrameScratch, CROWD_FRAMES,
};
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Quat, WorldPos};
use euc_physics::{publish_tick_alpha, TickAlpha, WorldTransform};
use euc_renderer::{MaterialId, MeshData, Renderer, RendererDesc};
use euc_rhi::Device;

fn skeleton() -> Arc<Skeleton> {
    Arc::new(Skeleton::from_ir(&biped()).unwrap())
}

fn cycle(skeleton: &Skeleton, name: &str, duration: f32, swing: f32) -> Arc<AnimClip> {
    Arc::new(AnimClip::from_ir(&biped_cycle(name, duration, swing, 0.0), skeleton).unwrap())
}

fn flat(palette: &SkinningPalette) -> Vec<[f32; 12]> {
    palette
        .current
        .iter()
        .map(|m| {
            let [a, b, c] = m.rows;
            [
                a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3],
            ]
        })
        .collect()
}

/// Animation's reference rows for `clip` at `phase`: `PhaseOnly::sample_pose` written at the
/// origin with no facing.
fn reference(skeleton: &Skeleton, clip: &Arc<AnimClip>, phase: f32) -> Vec<[f32; 12]> {
    let mut pose = Pose::default();
    PhaseOnly::new(Arc::clone(clip), phase, 1.0)
        .sample_pose(skeleton, &mut pose)
        .unwrap();
    let mut palette = SkinningPalette::default();
    pose.write_palette(
        skeleton,
        Placement::new(WorldPos::ORIGIN, Quat::IDENTITY),
        WorldPos::ORIGIN,
        &mut palette,
    );
    flat(&palette)
}

/// The largest joint translation difference between two row sets, metres.
fn worst_translation(a: &[[f32; 12]], b: &[[f32; 12]]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let d = [x[3] - y[3], x[7] - y[7], x[11] - y[11]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        })
        .fold(0.0, f32::max)
}

/// Between frames, the twin's linear mix of palette rows strays from animation's own pose at
/// most this far, in metres: 1.3 times the worst measured here (printed by the test).
const BETWEEN_FRAMES_M: f32 = 1.3 * MEASURED_BETWEEN_FRAMES_M;
const MEASURED_BETWEEN_FRAMES_M: f32 = 0.0193;

#[test]
fn baked_rows_are_the_clip_at_each_frame() {
    let skeleton = skeleton();
    let clips = [
        cycle(&skeleton, "walk", 1.0, 0.5),
        cycle(&skeleton, "run", 0.7, 0.9),
    ];
    let atlas = bake_crowd_atlas(&skeleton, &clips, CROWD_BAKE_HZ).unwrap();
    assert_eq!(usize::from(atlas.joints()), skeleton.len());
    assert_eq!(atlas.clips().len(), 2);
    let mut rows = Vec::new();
    let mut worst = 0.0f32;
    for clip in &clips {
        let key = PhaseOnly::new(Arc::clone(clip), 0.0, 1.0).clip_key();
        let index = atlas.clip(key).expect("the clip's key is PhaseOnly's");
        let info = atlas.clips()[usize::from(index.0)];
        assert_eq!(info.key, key);
        assert_eq!(
            u32::from(info.frames),
            (clip.duration_s * CROWD_BAKE_HZ).round() as u32
        );
        for f in 0..info.frames {
            let phase = f32::from(f) / f32::from(info.frames);
            atlas.sample_rows(Some(index), phase, &mut rows);
            let want = reference(&skeleton, clip, phase);
            assert_eq!(rows.len(), want.len());
            for (j, (got, want)) in rows.iter().zip(&want).enumerate() {
                for k in 0..12 {
                    assert_eq!(
                        got[k].to_bits(),
                        want[k].to_bits(),
                        "clip {:?} frame {f} joint {j} float {k}",
                        clip.name
                    );
                }
            }
            for s in 1..4 {
                let between = (f32::from(f) + s as f32 / 4.0) / f32::from(info.frames);
                atlas.sample_rows(Some(index), between, &mut rows);
                worst = worst.max(worst_translation(
                    &rows,
                    &reference(&skeleton, clip, between),
                ));
            }
        }
    }
    println!("worst joint translation between frames: {worst} m");
    assert!(
        worst <= BETWEEN_FRAMES_M,
        "{worst} m between frames, bound {BETWEEN_FRAMES_M} m"
    );
    let again = bake_crowd_atlas(&skeleton, &clips, CROWD_BAKE_HZ).unwrap();
    assert_eq!(again.to_bytes(), atlas.to_bytes());
    assert_eq!(AnimTexture::from_bytes(&atlas.to_bytes()).unwrap(), atlas);
}

#[test]
fn bad_bakes_are_refused() {
    let skeleton = skeleton();
    let walk = cycle(&skeleton, "walk", 1.0, 0.5);
    let other = Skeleton::from_ir(&euc_animation::fixture::two_bone()).unwrap();
    let foreign = Arc::new(
        AnimClip::from_ir(
            &euc_animation::fixture::biped_cycle("walk", 1.0, 0.5, 0.0),
            &skeleton,
        )
        .unwrap(),
    );
    assert!(matches!(
        bake_crowd_atlas(&other, &[Arc::clone(&foreign)], CROWD_BAKE_HZ),
        Err(CrowdBakeError::Anim(_))
    ));
    for hz in [0.0, 121.0, f32::NAN] {
        assert!(matches!(
            bake_crowd_atlas(&skeleton, &[Arc::clone(&walk)], hz),
            Err(CrowdBakeError::Texture(_))
        ));
    }
    // 8,192 rows at most: five 59 s clips at 30 Hz are 8,850 frames.
    let long: Vec<_> = (0..5)
        .map(|k| cycle(&skeleton, &format!("long{k}"), 59.0, 0.5))
        .collect();
    assert!(matches!(
        bake_crowd_atlas(&skeleton, &long, CROWD_BAKE_HZ),
        Err(CrowdBakeError::Texture(_))
    ));
    // The same clip twice is one key twice.
    assert!(matches!(
        bake_crowd_atlas(&skeleton, &[Arc::clone(&walk), walk], CROWD_BAKE_HZ),
        Err(CrowdBakeError::Texture(_))
    ));
}

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    AnimationPlugin {
        config: AnimConfig {
            deterministic: true,
            ..AnimConfig::default()
        },
    }
    .install(&mut world);
    install_character_poses(&mut world);
    install_crowd_frames(&mut world);
    world
}

fn archetype() -> CrowdAnim {
    let (graph, _) = walker();
    let clip = cycle(&graph.skeleton, "walk", 1.0, 0.5);
    CrowdAnim::new(graph, "moves", clip, 1.0)
        .unwrap()
        .with_param("speed", ParamValue::Float(1.4))
        .unwrap()
}

fn crowd_entity(world: &mut World, crowd: &CrowdAnim, x: f64) -> Entity {
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(WorldPos(DVec3::new(x, 0.0, 0.0))))
        .unwrap();
    world.insert(e, crowd.clone()).unwrap();
    world.insert(e, crowd.phase_only(0.3)).unwrap();
    world
        .insert(e, CrowdCharacter::new(CrowdMeshId(0), MaterialId(0)))
        .unwrap();
    e
}

#[test]
fn crowd_frames_follow_phase_only() {
    let mut world = world();
    let crowd = archetype();
    let e = crowd_entity(&mut world, &crowd, 0.0);
    world.insert(e, ModelFacing(std::f32::consts::PI)).unwrap();
    // A crowd entity with no `PhaseOnly` has no frame, and one is taken away.
    let plain = world.spawn();
    world
        .insert(plain, CrowdCharacter::new(CrowdMeshId(0), MaterialId(0)))
        .unwrap();
    world
        .insert(
            plain,
            CrowdFrame {
                clip_key: 1,
                phase: 0.5,
                facing: 0.0,
                fade: None,
            },
        )
        .unwrap();
    for _ in 0..5 {
        world.run_schedule();
    }
    for alpha in [0.25, 0.75, 1.0] {
        publish_tick_alpha(&mut world, alpha, 0, 0);
        world.run_label(ScheduleLabel::Extract);
        let phase = world
            .get::<PhaseOnly>(e)
            .expect("no viewer: it stays a phase");
        let want = CrowdFrame {
            clip_key: phase.clip_key(),
            phase: phase.drawn_phase(alpha),
            facing: std::f32::consts::PI,
            fade: None,
        };
        assert_eq!(world.get::<CrowdFrame>(e), Some(&want), "alpha {alpha}");
        assert!(world.get::<CrowdFrame>(plain).is_none());
    }
    // The phase moved between ticks: alpha 0.25 and 1 draw different phases.
    publish_tick_alpha(&mut world, 0.25, 0, 0);
    world.run_label(ScheduleLabel::Extract);
    let early = world.get::<CrowdFrame>(e).unwrap().phase;
    publish_tick_alpha(&mut world, 1.0, 0, 0);
    world.run_label(ScheduleLabel::Extract);
    assert_ne!(early, world.get::<CrowdFrame>(e).unwrap().phase);
}

/// ANIM-27: a fade between clips reaches the crowd frame, between ticks too, and leaves it.
#[test]
fn crowd_frames_carry_the_fade() {
    let mut world = world();
    let crowd = archetype();
    let e = crowd_entity(&mut world, &crowd, 0.0);
    let old = world.get::<PhaseOnly>(e).unwrap().clip_key();
    let idle = cycle(&crowd.graph().skeleton, "idle", 2.0, 0.05);
    world
        .get_mut::<PhaseOnly>(e)
        .unwrap()
        .fade_to(idle, 0.0, 0.1);
    let mut last = 1.0;
    for tick in 0..6 {
        world.run_schedule();
        for alpha in [0.0, 0.5] {
            publish_tick_alpha(&mut world, alpha, 0, 0);
            world.run_label(ScheduleLabel::Extract);
            let frame = *world.get::<CrowdFrame>(e).unwrap();
            let fade = frame.fade.expect("fading");
            assert_eq!(fade.clip_key, old);
            assert_ne!(frame.clip_key, old);
            assert!(
                fade.weight <= last,
                "tick {tick}: {} after {last}",
                fade.weight
            );
            last = fade.weight;
        }
    }
    world.run_schedule();
    world.run_label(ScheduleLabel::Extract);
    assert_eq!(world.get::<CrowdFrame>(e).unwrap().fade, None);
}

#[test]
fn the_frame_alpha_follows_animations_rule() {
    let mut world = world();
    let crowd = archetype();
    let e = crowd_entity(&mut world, &crowd, 0.0);
    for _ in 0..3 {
        world.run_schedule();
    }
    let mut scratch = CrowdFrameScratch::default();
    let drawn = |world: &World| world.get::<CrowdFrame>(e).unwrap().phase;
    let at = |world: &World, alpha: f32| world.get::<PhaseOnly>(e).unwrap().drawn_phase(alpha);
    // No TickAlpha: alpha 1.
    world.remove_resource::<TickAlpha>();
    assert_eq!(write_crowd_frames(&mut world, &mut scratch), 1);
    assert_eq!(drawn(&world), at(&world, 1.0));
    for (alpha, want) in [(f32::NAN, 1.0), (-0.5, 0.0), (0.25, 0.25), (1.5, 1.0)] {
        world.insert_resource(TickAlpha(alpha));
        assert_eq!(write_crowd_frames(&mut world, &mut scratch), 1);
        assert_eq!(drawn(&world), at(&world, want), "alpha {alpha}");
    }
}

#[test]
fn installs_once() {
    let mut world = world();
    install_crowd_frames(&mut world);
    install_crowd_frames(&mut world);
    assert_eq!(
        world.system_names().filter(|n| *n == CROWD_FRAMES).count(),
        1
    );
    let _ = PALETTE;
}

/// A renderer with the character feature and a cube skinned to joint 0, both as a character
/// mesh and as a crowd mesh on a baked atlas of the walker's skeleton.
struct Gpu {
    renderer: Renderer,
    characters: euc_char_render::Characters,
    crowds: euc_char_render::Crowds,
    character_mesh: euc_char_render::CharacterMeshId,
    crowd_mesh: CrowdMeshId,
    material: MaterialId,
}

impl Gpu {
    fn new(skeleton: &Skeleton, clip: &Arc<AnimClip>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        let crowds = feature.crowds();
        renderer.add_feature(Box::new(feature)).expect("feature");
        let mut cube = MeshData::cube(0.3);
        cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
        cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
        let character_mesh = characters
            .add_mesh(&device, renderer.scene_mut(), &cube)
            .unwrap();
        let atlas = bake_crowd_atlas(skeleton, &[Arc::clone(clip)], CROWD_BAKE_HZ).unwrap();
        let atlas = crowds.add_atlas(&device, atlas).unwrap();
        let crowd_mesh = crowds
            .add_mesh(&device, renderer.scene_mut(), &cube, atlas)
            .unwrap();
        let material = renderer.scene_mut().add_material(
            euc_char_render::SkinProfile::with_albedo([0.6, 0.5, 0.4]).standard_material(),
        );
        Some(Self {
            renderer,
            characters,
            crowds,
            character_mesh,
            crowd_mesh,
            material,
        })
    }
}

#[test]
fn promotion_and_demotion_swap_the_draw() {
    let mut world = world();
    let crowd = archetype();
    let e = crowd_entity(&mut world, &crowd, 0.0);
    world.insert(e, ModelFacing(0.5)).unwrap();
    let skeleton = Arc::clone(&crowd.graph().skeleton);
    let clip = Arc::clone(world.get::<PhaseOnly>(e).unwrap().clip());
    let mut gpu = Gpu::new(&skeleton, &clip);
    if let Some(gpu) = &gpu {
        let mut character = SkinnedCharacter::new(gpu.character_mesh, gpu.material);
        character.cast_shadow = false;
        world.insert(e, character).unwrap();
        world
            .insert(e, CrowdCharacter::new(gpu.crowd_mesh, gpu.material))
            .unwrap();
    } else {
        world
            .insert(
                e,
                SkinnedCharacter::new(euc_char_render::CharacterMeshId(0), MaterialId(0)),
            )
            .unwrap();
    }
    // The viewer walks in to 10 m, stays, and walks out past 100 m, then back.
    let path: Vec<f64> = (0..=60)
        .map(|i| 130.0 - 2.0 * f64::from(i))
        .chain(std::iter::repeat_n(10.0, 30))
        .chain((0..=60).map(|i| 10.0 + 2.0 * f64::from(i)))
        .chain(std::iter::repeat_n(130.0, 30))
        .chain((0..=60).map(|i| 130.0 - 2.0 * f64::from(i)))
        .collect();
    let (mut phase_frames, mut graph_frames, mut swaps) = (0, 0, 0);
    let mut was_phase = None;
    for x in path {
        world.insert_resource(AnimLodViewer(WorldPos(DVec3::new(x, 0.0, 0.0))));
        world.run_schedule();
        publish_tick_alpha(&mut world, 0.5, 0, 0);
        world.run_label(ScheduleLabel::Extract);
        let is_phase = world.get::<PhaseOnly>(e).is_some();
        assert_eq!(
            world.get::<CrowdFrame>(e).is_some(),
            is_phase,
            "a CrowdFrame exactly while it is a phase (viewer at {x} m)"
        );
        assert_eq!(is_phase, world.get::<AnimGraphInstance>(e).is_none());
        if is_phase {
            phase_frames += 1;
        } else {
            graph_frames += 1;
            assert!(world.get::<CharacterPose>(e).is_some());
        }
        if was_phase.is_some_and(|w| w != is_phase) {
            swaps += 1;
        }
        was_phase = Some(is_phase);
        if let Some(gpu) = &mut gpu {
            gpu.renderer.extract(&world);
            let view = euc_renderer::View::perspective(
                euc_renderer::ViewId(0),
                WorldPos(DVec3::new(0.0, 1.0, 3.0)),
                1.0,
                32,
                32,
            )
            .looking_at(WorldPos::ORIGIN);
            gpu.renderer
                .render_and_capture(&[view], euc_renderer::ViewId(0))
                .unwrap();
            assert_eq!(
                gpu.characters.len() + gpu.crowds.len(),
                1,
                "one path on every frame (viewer at {x} m)"
            );
            assert_eq!(gpu.crowds.len() == 1, is_phase);
        }
    }
    assert!(
        phase_frames > 0 && graph_frames > 0,
        "{phase_frames} {graph_frames}"
    );
    assert!(swaps >= 3, "{swaps} swaps");
}
