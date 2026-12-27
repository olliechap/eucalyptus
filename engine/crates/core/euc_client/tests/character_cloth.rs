//! Garments that animation drives (CHAR-41): a caped figure walks, turns, snaps and leaves the
//! view, and its cape is checked against its pose and its body. A garment's part comes from a
//! mesh on the GPU, so each test returns early when there is no adapter.

mod cape;

use std::sync::Arc;

use cape::{
    at, cape_desc, capsules, skeleton, skin, Figure, Stage, BEHIND, COLUMNS, DT, LENGTH, ROWS,
    SHOULDERS,
};
use euc_animation::fixture::biped_locomotion;
use euc_animation::{
    model_placement_of, AnimClip, AnimGraphInstance, MotionClip, MotionDatabase, MotionDbDesc,
    MotionGoal, MotionMatchConfig, MotionMatcher, Pose, SkinningPalette,
};
use euc_char_render::{
    skin_vertex_rows, CharacterCloth, CharacterMeshId, CharacterPose, Characters, ClothPart,
    ClothPose, ClothUse, CrowdFrame, SkinnedVertex, SkinningMethod,
};
use euc_client::{
    install_character_cloth, wear_garment, CharacterClothStats, ClothBody, ClothCapsule,
    ClothQualityFeed, CHARACTER_CLOTH,
};
use euc_ecs::{Entity, ScheduleLabel, World};
use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_physics::{publish_tick_alpha, ClothQuality, PreviousTransform, WorldTransform};
use euc_reflect::settings::SettingValue;
use euc_renderer::{FrameInput, MaterialId, View, ViewId};
use euc_weather::{WindField, WindProfile};

/// The rows of the entity's pose at the last tick, in model space.
fn tick_rows(world: &World, entity: Entity) -> Vec<[f32; 12]> {
    let mut palette = SkinningPalette::default();
    world.get::<Pose>(entity).unwrap().write_palette(
        &skeleton(),
        model_placement_of(world, entity),
        WorldPos::ORIGIN,
        &mut palette,
    );
    let flat = |m: &euc_animation::Mat3x4| {
        let r = m.rows.concat();
        std::array::from_fn(|i| r[i])
    };
    palette.current.iter().map(flat).collect()
}

/// Where `rows` skins the cape's pins.
fn pins(figure: &Figure, rows: &[[f32; 12]]) -> Vec<Vec3> {
    let first = figure.part.vertices().start as usize;
    (first..first + COLUMNS as usize)
        .map(|i| skin(&figure.data, i, rows))
        .collect()
}

fn pinned(cape: &[Vec3]) -> &[Vec3] {
    &cape[..COLUMNS as usize]
}

/// The farthest any vertex is from its place in the other cape.
fn farthest(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0, f32::max)
}

/// Draws a frame of `world` from in front of `target`, or facing away from it.
fn frame(figure: &mut Figure, world: &World, target: WorldPos, toward: bool) {
    figure.renderer.extract(world);
    let eye = target.offset(Vec3::new(0.0, 1.0, -4.0));
    let at = if toward {
        target.offset(Vec3::new(0.0, 1.0, 0.0))
    } else {
        eye.offset(Vec3::new(0.0, 0.0, -1.0))
    };
    let view = View::perspective(ViewId(0), eye, 1.0, 64, 64).looking_at(at);
    figure
        .renderer
        .render(&FrameInput {
            views: &[view],
            time: 0.0,
        })
        .unwrap();
    assert_eq!(figure.device.take_validation_errors(), Vec::new());
}

#[test]
fn the_cape_follows_the_ticks_pose() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.caped(&figure, WorldPos::ORIGIN);
    stage.set_speed(entity, 1.4);
    let (mut apart, mut drawn): (f32, Option<Vec<Vec3>>) = (0.0, None);
    for tick in 0..120 {
        stage.walk(entity, 1.4 * DT);
        let cape = stage.cape(entity);
        let mine = pins(&figure, &tick_rows(&stage.world, entity));
        assert_eq!(pinned(&cape), mine, "tick {tick}");
        // What the last frame drew, a tick old and between two: a cape stepped from it is off.
        if let Some(drawn) = &drawn {
            apart = apart.max(farthest(drawn, &mine));
        }
        publish_tick_alpha(&mut stage.world, 0.5, 0, 0);
        stage.world.run_label(ScheduleLabel::Extract);
        let pose = stage.world.get::<CharacterPose>(entity).unwrap();
        drawn = Some(pins(&figure, &pose.rows));
    }
    assert!(apart > 1e-3, "the drawn pose is {apart} m from the tick's");
    assert_eq!(stage.counts(), (1, 0, 0), "{:?}", stage.stats());
}

/// The tick skins the pins as the last frame skinned the character (CHAR-48).
#[test]
fn pins_follow_the_characters_method() {
    let Some(mut figure) = Figure::new() else {
        return;
    };
    let method = SkinningMethod::DualQuat;
    let set = figure
        .characters
        .set_mesh_skinning(figure.mesh, Some(method));
    set.unwrap();
    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.caped(&figure, WorldPos::ORIGIN);
    stage.set_speed(entity, 3.0);
    let mut apart = 0.0f32;
    for tick in 0..40 {
        stage.walk(entity, 3.0 * DT);
        let rows = tick_rows(&stage.world, entity);
        let first = figure.part.vertices().start as usize;
        let mine: Vec<Vec3> = (first..first + COLUMNS as usize)
            .map(|i| {
                let (data, p) = (&figure.data, figure.data.positions[i]);
                let bind = SkinnedVertex {
                    position: p,
                    normal: data.normals[i],
                    uv: [0.0; 2],
                    previous: p,
                    tangent: [0.0; 4],
                };
                skin_vertex_rows(&bind, data.joints[i], data.weights[i], &rows, method)[0]
            })
            .collect();
        let cape = stage.cape(entity);
        // Linear until a frame has drawn it.
        let expected = if tick == 0 {
            pins(&figure, &rows)
        } else {
            mine.clone()
        };
        assert_eq!(pinned(&cape), expected, "tick {tick}");
        apart = apart.max(farthest(&mine, &pins(&figure, &rows)));
        if tick == 0 {
            publish_tick_alpha(&mut stage.world, 1.0, 0, 0);
            stage.world.run_label(ScheduleLabel::Extract);
            let at = stage.world.get::<WorldTransform>(entity).unwrap().position;
            frame(&mut figure, &stage.world, at, true);
        }
    }
    assert!(apart > 1e-4, "the two methods differ by {apart} m");
}

/// A wind along z with no gusts: with the figure when positive, in its face when negative.
fn steady_wind(z_m_s: f32) -> WindField {
    WindField::new(WindProfile {
        direction_xz: [0.0, z_m_s.signum()],
        speed_m_s: z_m_s.abs(),
        reference_height_m: 1.0,
        height_profile: vec![[0.0, 1.0]],
        gust_strength: 0.0,
        turbulence_strength: 0.0,
        ..WindProfile::default()
    })
    .unwrap()
}

/// How far the deepest vertex that is neither pinned nor beside a pin is inside the body.
fn depth(world: &World, entity: Entity) -> f32 {
    let skeleton = skeleton();
    let mut model = vec![Transform::IDENTITY; skeleton.len()];
    let pose = world.get::<Pose>(entity).unwrap();
    pose.model_transforms(&skeleton, &mut model);
    let cape = world.get::<CharacterCloth>(entity).unwrap().positions();
    let free = &cape[2 * COLUMNS as usize..];
    let mut deepest = f32::MIN;
    for c in capsules() {
        let joint = &model[c.joint as usize];
        let end = |p: Vec3| joint.translation + joint.rotation.rotate(p);
        let (a, b) = (end(c.from), end(c.to));
        let along = b - a;
        for p in free {
            let t = (*p - a).dot(along) / along.dot(along).max(1e-12);
            let nearest = a + along * t.clamp(0.0, 1.0);
            deepest = deepest.max(c.radius - (*p - nearest).length());
        }
    }
    deepest
}

#[test]
fn the_body_keeps_the_cape_out() {
    let Some(figure) = Figure::new() else { return };
    let deepest = |body: ClothBody, pace: f32, ticks: u32| {
        let mut stage = Stage::new(&figure.characters, Some(1));
        let entity = stage.caped(&figure, WorldPos::ORIGIN);
        stage.world.insert(entity, body).unwrap();
        // The wind at its back presses the cape on it.
        stage.world.insert_resource(steady_wind(5.0));
        stage.set_speed(entity, pace);
        (0..ticks)
            .map(|_| {
                stage.walk(entity, pace * DT);
                depth(&stage.world, entity)
            })
            .fold(f32::MIN, f32::max)
    };
    for (pace, ticks) in [(1.4, 300), (4.0, 120)] {
        let kept = deepest(ClothBody::new(capsules()), pace, ticks);
        assert!(kept < 1e-3, "{kept} m inside the body at {pace} m/s");
    }
    let bare = deepest(ClothBody::new(Vec::new()), 1.4, 300);
    assert!(bare > 0.02, "only {bare} m inside with nothing to stop it");
}

#[test]
fn wind_and_shelter() {
    let Some(figure) = Figure::new() else { return };
    let hang = |wind: Option<f32>| {
        let mut stage = Stage::new(&figure.characters, Some(1));
        let entity = stage.caped(&figure, WorldPos::ORIGIN);
        if let Some(share) = wind {
            stage.world.insert_resource(steady_wind(-8.0));
            let body = stage.world.get_mut::<ClothBody>(entity).unwrap();
            body.wind_share = share;
        }
        for _ in 0..120 {
            stage.tick(|_| ());
        }
        stage.cape(entity)
    };
    let (still, sheltered, blown) = (hang(None), hang(Some(0.0)), hang(Some(1.0)));
    assert_eq!(still, sheltered);
    // The lower edge's mean place along the wind.
    let edge = |cape: &[Vec3]| {
        let edge = &cape[((ROWS - 1) * COLUMNS) as usize..];
        edge.iter().map(|p| -p.z).sum::<f32>() / edge.len() as f32
    };
    let moved = edge(&blown) - edge(&still);
    assert!(moved > 0.1 * LENGTH, "{moved} m downwind");
}

#[test]
fn quality_reaches_the_simulation() {
    let Some(figure) = Figure::new() else { return };
    let run = |name: &str, quality: ClothQuality| {
        let mut stage = Stage::new(&figure.characters, Some(1));
        let entity = stage.caped(&figure, WorldPos::ORIGIN);
        stage
            .world
            .insert(entity, ClothBody::new(Vec::new()))
            .unwrap();
        stage.set_speed(entity, 1.4);
        let feed = stage.quality.clone();
        feed.publish_from(&|key| {
            assert_eq!(key, "physics.cloth_quality");
            Some(SettingValue::Text(name.into()))
        });
        assert_eq!(feed.latest(), quality);
        // The same cape, stepped by hand.
        let mut by_hand = stage.world.get::<CharacterCloth>(entity).unwrap().clone();
        by_hand.sim_mut().set_quality(quality);
        for tick in 0..60 {
            stage.walk(entity, 1.4 * DT);
            let rows = tick_rows(&stage.world, entity);
            let t = stage.world.get::<WorldTransform>(entity).unwrap();
            let pose = ClothPose {
                position: t.position,
                rotation: t.rotation,
                scale: Vec3::ONE,
                rows: &rows,
            };
            if tick == 0 {
                by_hand.teleport(&pose).unwrap();
            }
            by_hand.step(&pose, DT, Vec3::ZERO, &[]).unwrap();
        }
        let cape = stage.cape(entity);
        assert_eq!(cape, by_hand.positions(), "{name}");
        cape
    };
    let low = run("low", ClothQuality::Low);
    assert_ne!(low, run("high", ClothQuality::High));

    let feed = ClothQualityFeed::default();
    assert_eq!(feed.latest(), ClothQuality::High);
    for quality in [
        ClothQuality::Low,
        ClothQuality::Medium,
        ClothQuality::High,
        ClothQuality::Ultra,
    ] {
        feed.clone().publish(quality);
        assert_eq!(feed.latest(), quality);
    }
    feed.publish_from(&|_| None);
    assert_eq!(feed.latest(), ClothQuality::High);
}

/// Turns the figure right round and puts it 10 m away, under the 16 m that carries by itself.
fn jump(world: &mut World, entity: Entity) {
    let t = world.get_mut::<WorldTransform>(entity).unwrap();
    t.position = t.position.offset(Vec3::new(10.0, 0.0, 0.0));
    t.rotation = Quat::from_axis_angle(Vec3::UP, std::f32::consts::PI);
}

#[test]
fn a_snap_carries_the_cape() {
    let Some(figure) = Figure::new() else { return };
    let moved = |snap: bool| {
        let mut stage = Stage::new(&figure.characters, Some(1));
        let entity = stage.caped(&figure, WorldPos::ORIGIN);
        // It hangs still against the body, so all a carried cape does in a tick is settle.
        for _ in 0..240 {
            stage.tick(|_| ());
        }
        let before = stage.cape(entity);
        stage.tick(|world| {
            jump(world, entity);
            if snap {
                PreviousTransform::snap(world, entity);
            }
        });
        assert_eq!(stage.counts(), (1, 0, 0));
        farthest(&before, &stage.cape(entity))
    };
    let carried = moved(true);
    assert!(carried < 1e-3, "{carried} m in the snap's tick");
    let whipped = moved(false);
    assert!(whipped > 0.1, "{whipped} m without a snap");
}

#[test]
fn an_unseen_cape_costs_no_step() {
    let Some(mut figure) = Figure::new() else {
        return;
    };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.caped(&figure, WorldPos::ORIGIN);
    stage.set_speed(entity, 1.4);
    let uses = |figure: &Figure| {
        let mut out = vec![];
        figure.characters.cloth_uses(&mut out);
        out.iter()
            .map(|u: &ClothUse| (u.entity, u.shown))
            .collect::<Vec<_>>()
    };
    let draw = |figure: &mut Figure, stage: &mut Stage, toward| {
        publish_tick_alpha(&mut stage.world, 1.0, 0, 0);
        stage.world.run_label(ScheduleLabel::Extract);
        let at = stage.world.get::<WorldTransform>(entity).unwrap().position;
        frame(figure, &stage.world, at, toward);
    };
    // Never drawn: stepped, so it hangs right the first time it is.
    assert_eq!(uses(&figure), []);
    for _ in 0..30 {
        stage.walk(entity, 1.4 * DT);
        assert_eq!(stage.counts(), (1, 0, 0));
    }
    draw(&mut figure, &mut stage, true);
    assert_eq!(uses(&figure), [(entity, true)]);
    stage.walk(entity, 1.4 * DT);
    assert_eq!(stage.counts(), (1, 0, 0));

    draw(&mut figure, &mut stage, false);
    assert_eq!(uses(&figure), [(entity, false)]);
    for tick in 0..20 {
        stage.walk(entity, 1.4 * DT);
        assert_eq!(stage.counts(), (0, 1, 0));
        let rows = tick_rows(&stage.world, entity);
        let cape = stage.cape(entity);
        assert_eq!(pinned(&cape), pins(&figure, &rows), "tick {tick}");
        draw(&mut figure, &mut stage, false);
    }
    draw(&mut figure, &mut stage, true);
    stage.walk(entity, 1.4 * DT);
    assert_eq!(stage.counts(), (1, 0, 0));
    // Undressed, it is nobody's.
    let _ = stage.world.remove::<CharacterCloth>(entity);
    draw(&mut figure, &mut stage, true);
    assert_eq!(uses(&figure), []);
}

#[test]
fn a_crowd_member_is_left_alone_and_carried_back() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.caped(&figure, WorldPos::ORIGIN);
    for _ in 0..240 {
        stage.tick(|_| ());
    }
    let before = stage.cape(entity);
    let crowd = CrowdFrame {
        clip_key: 0,
        phase: 0.0,
        facing: 0.0,
    };
    stage.world.insert(entity, crowd).unwrap();
    for _ in 0..10 {
        // A metre a tick: never a carry by itself.
        stage.walk(entity, 1.0);
        assert_eq!(stage.counts(), (0, 0, 0));
        assert_eq!(stage.cape(entity), before);
    }
    let _ = stage.world.remove::<CrowdFrame>(entity);
    stage.tick(|_| ());
    assert_eq!(stage.counts(), (1, 0, 0));
    let moved = farthest(&before, &stage.cape(entity));
    assert!(moved < 1e-3, "{moved} m on its way back");
}

#[test]
fn a_refused_garment_does_not_stop_the_others() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let all: Vec<Entity> = (0..4)
        .map(|i| stage.caped(&figure, at(f64::from(i) * 2.0, 0.0, 0.0)))
        .collect();
    let set_scale = |world: &mut World, scale| {
        let c = world.get_mut::<euc_char_render::SkinnedCharacter>(all[1]);
        c.unwrap().scale = scale;
    };
    stage.tick(|_| ());
    let held = [stage.cape(all[1]), stage.cape(all[2])];
    let body = stage.world.get_mut::<ClothBody>(all[2]).unwrap();
    body.capsules[0].joint = 99;
    set_scale(&mut stage.world, Vec3::new(1.0, 2.0, 1.0));
    for _ in 0..5 {
        stage.tick(|_| ());
    }
    let stats = stage.stats();
    assert_eq!((stats.stepped, stats.carried, stats.errors), (2, 0, 2));
    let why = stats.last_error.unwrap();
    assert!(why.contains(&format!("{:?}", all[1])), "{why}");
    assert!(why.contains("scale"), "{why}");
    assert_eq!([stage.cape(all[1]), stage.cape(all[2])], held);
    // Mended, both go on.
    set_scale(&mut stage.world, Vec3::ONE);
    let body = stage.world.get_mut::<ClothBody>(all[2]).unwrap();
    body.capsules[0].joint = 8;
    stage.tick(|_| ());
    assert_eq!(stage.stats().last_error, None);
    assert_eq!(stage.counts(), (4, 0, 0));
}

#[test]
fn a_mended_garment_is_carried_to_its_character() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.caped(&figure, WorldPos::ORIGIN);
    for _ in 0..240 {
        stage.tick(|_| ());
    }
    let before = stage.cape(entity);
    let set_joint = |stage: &mut Stage, joint| {
        let body = stage.world.get_mut::<ClothBody>(entity).unwrap();
        body.capsules[0].joint = joint;
    };
    let mended = capsules()[0].joint;
    set_joint(&mut stage, 99);
    for _ in 0..10 {
        stage.walk(entity, 1.0);
        assert_eq!(stage.counts(), (0, 0, 1));
        assert_eq!(stage.cape(entity), before);
    }
    set_joint(&mut stage, mended);
    stage.tick(|_| ());
    assert_eq!(stage.counts(), (1, 0, 0));
    let moved = farthest(&before, &stage.cape(entity));
    assert!(moved < 1e-3, "{moved} m on the way to its character");
}

#[test]
fn a_garment_that_does_not_fit_is_refused() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    let desc = cape_desc(&figure.part);
    let bare = stage.world.spawn();
    let entity = stage.spawn(figure.mesh, figure.material, WorldPos::ORIGIN);
    let far = ClothCapsule {
        joint: 10,
        from: Vec3::ZERO,
        to: Vec3::ZERO,
        radius: 0.1,
    };
    let mut wear = |entity, capsules| {
        let body = ClothBody::new(capsules);
        wear_garment(&mut stage.world, entity, &figure.part, &desc, body).map_err(|e| e.to_string())
    };
    let why = wear(bare, vec![]).unwrap_err();
    assert!(why.contains("SkinnedCharacter"), "{why}");
    let why = wear(entity, vec![far]).unwrap_err();
    assert!(why.contains("joint 10"), "{why}");
    assert!(stage.world.get::<CharacterCloth>(entity).is_none());
    let mut wear = |capsules| {
        let body = ClothBody::new(capsules);
        wear_garment(&mut stage.world, entity, &figure.part, &desc, body)
    };
    wear(capsules()).unwrap();
    // Not posed yet: it hangs from the skeleton's rest pose.
    let cape = stage.cape(entity);
    assert_eq!(cape[0].y, SHOULDERS);
    assert!((cape[0].z + BEHIND).abs() < 1e-6, "{:?}", cape[0]);
}

#[test]
fn a_matched_character_is_posed() {
    let Some(figure) = Figure::new() else { return };
    let skeleton = skeleton();
    let clip = |ir| MotionClip {
        clip: Arc::new(AnimClip::from_ir(&ir, &skeleton).unwrap()),
        looping: true,
    };
    let clips = [
        clip(biped_locomotion("walk", 1.0, 0.28, 1.4, 1.4, 0.0)),
        clip(biped_locomotion("idle", 2.0, 0.0, 0.0, 0.0, 0.0)),
    ];
    let desc = MotionDbDesc::new("foot_l", "foot_r", "pelvis");
    let database = MotionDatabase::build(Arc::clone(&skeleton), &clips, &desc).unwrap();
    let walk = database.find_clip("walk").unwrap();
    let matcher =
        MotionMatcher::new(Arc::new(database), MotionMatchConfig::default(), walk, 0.0).unwrap();

    let mut stage = Stage::new(&figure.characters, Some(1));
    let entity = stage.spawn(figure.mesh, figure.material, WorldPos::ORIGIN);
    let _ = stage.world.remove::<AnimGraphInstance>(entity);
    stage.world.insert(entity, matcher).unwrap();
    stage
        .world
        .insert(entity, MotionGoal::steady([0.0, 1.4], 0.0))
        .unwrap();
    let (cape, body) = (cape_desc(&figure.part), ClothBody::new(capsules()));
    wear_garment(&mut stage.world, entity, &figure.part, &cape, body).unwrap();
    for _ in 0..30 {
        stage.tick(|_| ());
        assert_eq!(stage.counts(), (1, 0, 0));
    }
    let rows = tick_rows(&stage.world, entity);
    assert_eq!(pinned(&stage.cape(entity)), pins(&figure, &rows));
    publish_tick_alpha(&mut stage.world, 1.0, 0, 0);
    stage.world.run_label(ScheduleLabel::Extract);
    let pose = stage.world.get::<CharacterPose>(entity).unwrap();
    assert_eq!(pose.rows, rows);
}

#[test]
fn workers_do_not_change_a_bit() {
    let Some(figure) = Figure::new() else { return };
    let run = |workers| {
        let mut stage = Stage::new(&figure.characters, workers);
        let all: Vec<Entity> = (0..12)
            .map(|i| stage.caped(&figure, at(f64::from(i) * 2.0, 0.0, 0.0)))
            .collect();
        for (i, &entity) in all.iter().enumerate() {
            stage.set_speed(entity, i as f32 * 0.35);
        }
        for _ in 0..120 {
            stage.tick(|world| {
                for (i, &entity) in all.iter().enumerate() {
                    let t = world.get_mut::<WorldTransform>(entity).unwrap();
                    let step = i as f32 * 0.35 * DT;
                    t.position = t.position.offset(Vec3::new(0.0, 0.0, step));
                }
            });
            assert_eq!(stage.counts(), (12, 0, 0));
        }
        all.iter().map(|&e| stage.cape(e)).collect::<Vec<_>>()
    };
    let alone = run(None);
    for workers in [0, 1, 4] {
        assert!(run(Some(workers)) == alone, "{workers} workers");
    }
}

#[test]
fn installs_once() {
    let Some(figure) = Figure::new() else { return };
    let mut stage = Stage::new(&figure.characters, Some(1));
    install_character_cloth(&mut stage.world, &figure.characters, &stage.quality);
    let ours = |world: &World| {
        let names = world.system_names();
        names.filter(|n| *n == CHARACTER_CLOTH).count()
    };
    assert_eq!(ours(&stage.world), 1);
    // A character without a garment is given nothing.
    let entity = stage.spawn(figure.mesh, figure.material, WorldPos::ORIGIN);
    stage.tick(|_| ());
    assert_eq!(stage.stats(), CharacterClothStats::default());
    assert!(stage.world.get::<CharacterCloth>(entity).is_none());
    assert!(stage.world.get::<ClothBody>(entity).is_none());
}

/// What the figure does at tick `t` of a shot: its animation's speed, how fast it goes the way it
/// faces, the way it faces, and its height.
type Act = fn(i32) -> (f32, f32, f32, f32);

/// The shots of the look check: the ticks between a strip's pictures, and the first of eight ticks
/// in a row to show as well. Tick 0 is a strip's first picture.
const SHOTS: [(&str, i32, Option<i32>, Act); 6] = [
    ("standing", 8, None, |_| (0.0, 0.0, 0.0, 0.0)),
    ("walking", 8, None, |_| (1.4, 1.4, 0.0, 0.0)),
    ("running", 8, Some(8), |_| (4.0, 4.0, 0.0, 0.0)),
    // A quarter turn in a sixth of a second.
    ("turn", 8, Some(8), |t| {
        let turned = ((t - 8) as f32 / 10.0).clamp(0.0, 1.0);
        (4.0, 4.0, turned * std::f32::consts::FRAC_PI_2, 0.0)
    }),
    // From a run to standing in a sixth of a second.
    ("stop", 8, Some(8), |t| {
        let speed = 4.0 * (1.0 - ((t - 8) as f32 / 10.0).clamp(0.0, 1.0));
        (speed, speed, 0.0, 0.0)
    }),
    // It flies forward, falls 1.2 m, lands at tick 24 and stops in a sixth of a second.
    ("landing", 12, Some(22), |t| {
        let left = ((24 - t) as f32 * DT).clamp(0.0, 0.495);
        let speed = 4.0 * (1.0 - ((t - 24) as f32 / 10.0).clamp(0.0, 1.0));
        (0.0, speed, 0.0, 1.2 - 0.5 * 9.81 * (0.495 - left).powi(2))
    }),
];

/// The size of a picture of the look check, and how many a strip holds.
const W: usize = 420;
const H: usize = 420;
const PICTURES: usize = 8;

/// The scene the look check's pictures are of: a floor in the sun, and the meshes and paints.
struct ShotScene {
    client: euc_client::Client,
    characters: Characters,
    mesh: CharacterMeshId,
    /// The body alone, 3 mm fatter.
    over: CharacterMeshId,
    red: MaterialId,
    grey: MaterialId,
    part: Arc<ClothPart>,
}

impl ShotScene {
    fn new() -> Self {
        use euc_renderer::InstanceDesc;

        let mut desc = euc_client::ClientDesc::new("Cape", "cape");
        (desc.width, desc.height) = (W as u32, H as u32);
        let mut client = euc_client::Client::headless_for_test(desc).unwrap();
        let features = client.features.world().unwrap().clone();
        let mut paint = |name: &str, colour: [f32; 3]| {
            let data = euc_materials::PbrMaterialData {
                name: name.into(),
                base_color: [colour[0], colour[1], colour[2], 1.0],
                metallic: 0.0,
                roughness: 0.75,
                double_sided: true,
                ..euc_materials::PbrMaterialData::default()
            };
            let instance = data.to_instance().unwrap();
            let mut runtime = features.materials.lock().unwrap();
            let scene = client.renderer.scene_mut();
            runtime.add_instance(scene, instance).unwrap()
        };
        let red = paint("cape", [0.45, 0.03, 0.03]);
        let (grey, floor) = (paint("body", [0.3; 3]), paint("floor", [0.35; 3]));
        let device = client.renderer.device().clone();
        let characters = features.characters.clone();
        let (figure, body) = (cape::figure(), cape::body_mesh(0.003));
        let scene = client.renderer.scene_mut();
        let mesh = characters.add_mesh(&device, scene, &figure).unwrap();
        let over = characters.add_mesh(&device, scene, &body).unwrap();
        let cube = scene
            .meshes_mut()
            .upload(&device, &euc_renderer::MeshData::cube(0.5))
            .unwrap();
        let mut ground =
            InstanceDesc::new(scene.meshes_mut().single(cube).unwrap(), at(0.0, -0.5, 0.0));
        ground.scale = Vec3::new(200.0, 1.0, 200.0);
        ground.material = floor;
        scene.spawn(ground).unwrap();
        let sun = Vec3::new(0.55, -0.7, 0.5).normalize_or_zero();
        let sun = euc_lighting::LightDesc::directional(sun, 60_000.0);
        features.lighting.set_light(1, sun);
        let part = characters.cloth_part(mesh, &figure, 1).unwrap();
        Self {
            client,
            characters,
            mesh,
            over,
            red,
            grey,
            part,
        }
    }

    /// Draws a frame of `stage` with `entity` in the middle of `camera`'s picture.
    fn draw(
        &mut self,
        stage: &mut Stage,
        entity: Entity,
        shell: Entity,
        camera: &euc_client::Camera,
    ) {
        publish_tick_alpha(&mut stage.world, 1.0, 0, 0);
        stage.world.run_label(ScheduleLabel::Extract);
        let at = *stage.world.get::<WorldTransform>(entity).unwrap();
        let pose = stage.world.get::<CharacterPose>(entity).unwrap().clone();
        stage.world.insert(shell, at).unwrap();
        stage.world.insert(shell, pose).unwrap();
        self.client.renderer.extract(&stage.world);
        self.client.time += DT;
        self.client.render(camera, None).unwrap();
    }

    /// The caped figure at `p`, with its fatter body over it.
    fn cast(&self, stage: &mut Stage, p: WorldPos) -> [Entity; 2] {
        let entity = stage.spawn(self.mesh, self.red, p);
        let worn = ClothBody::new(capsules());
        let desc = cape_desc(&self.part);
        wear_garment(&mut stage.world, entity, &self.part, &desc, worn).unwrap();
        let shell = stage.world.spawn();
        let drawn = euc_char_render::SkinnedCharacter::new(self.over, self.grey);
        stage.world.insert(shell, drawn).unwrap();
        [entity, shell]
    }

    /// Copies the last frame into picture `column` of `strip`.
    fn copy(&self, strip: &mut [u8], column: usize) {
        let (_, _, rgba) = self.client.capture().unwrap();
        for y in 0..H {
            let to = (y * W * PICTURES + column * W) * 4;
            let from = y * W * 4;
            strip[to..to + W * 4].copy_from_slice(&rgba[from..from + W * 4]);
        }
    }

    /// The next shot's world has none of this one's characters.
    fn clear(&mut self) {
        let empty = World::new(euc_ecs::WorldDesc::default());
        self.client.renderer.extract(&empty);
    }
}

/// The folder the look check's pictures go in; `None` when nobody asked for them.
fn shots_folder() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("EUC_CAPE_SHOTS")?);
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

fn write_strip(path: &std::path::Path, strip: &[u8]) {
    let (w, h) = ((W * PICTURES) as u32, H as u32);
    let png = euc_asset_pipeline::encode_png(w, h, strip).unwrap();
    std::fs::write(path, png).unwrap();
}

/// Not a check of its own: with `EUC_CAPE_SHOTS=<dir>` it writes the pictures the look check
/// opens: for each shot a strip of eight frames from behind and one from the side, turned so the
/// cape is not edge-on, and for the lively ones a strip of eight ticks in a row. The body is drawn
/// 3 mm fatter over itself in grey, so a cape that crosses it is cut.
#[test]
fn shots_for_the_look_check() {
    use euc_client::Camera;

    let Some(dir) = shots_folder() else { return };
    let mut scene = ShotScene::new();
    for (name, apart, in_a_row, act) in SHOTS {
        for (side, eye) in [
            ("behind", Vec3::new(-0.7, 2.6, -3.3)),
            ("side", Vec3::new(-2.9, 2.5, -1.9)),
        ] {
            let mut stage = Stage::new(&scene.characters, Some(2));
            let start = at(0.0, f64::from(act(-90).3), 0.0);
            let [entity, shell] = scene.cast(&mut stage, start);
            // The second is of ticks in a row.
            let mut strips = [vec![0u8; W * PICTURES * H * 4], Vec::new()];
            let in_a_row = in_a_row.filter(|_| side == "side");
            if in_a_row.is_some() {
                strips[1] = strips[0].clone();
            }
            for t in -90..=(PICTURES as i32 - 1) * apart {
                let (pace, speed, facing, height) = act(t);
                stage.set_speed(entity, pace);
                stage.tick(|world| {
                    let at = world.get_mut::<WorldTransform>(entity).unwrap();
                    at.rotation = Quat::from_axis_angle(Vec3::UP, facing);
                    let ahead = at.rotation.rotate(Vec3::new(0.0, 0.0, speed * DT));
                    at.position = at.position.offset(ahead);
                    at.position.0.y = f64::from(height);
                });
                // Drawn a while before the first picture, for what the frames accumulate.
                if t < -20 {
                    continue;
                }
                let at = *stage.world.get::<WorldTransform>(entity).unwrap();
                let mut target = at.position.offset(Vec3::new(0.0, 0.95, 0.0));
                target.0.y = 0.95 + 0.6 * f64::from(height);
                let camera = Camera::looking_at(
                    target.offset(eye - Vec3::new(0.0, 0.95, 0.0)),
                    target,
                    0.75,
                );
                scene.draw(&mut stage, entity, shell, &camera);
                let spaced = (t >= 0 && t % apart == 0).then_some(t / apart);
                let row = in_a_row.map(|first| t - first);
                for (strip, picture) in strips.iter_mut().zip([spaced, row]) {
                    let Some(column) = picture
                        .and_then(|p| usize::try_from(p).ok())
                        .filter(|p| *p < PICTURES)
                    else {
                        continue;
                    };
                    scene.copy(strip, column);
                }
            }
            assert_eq!(stage.counts(), (1, 0, 0), "{:?}", stage.stats());
            for (strip, file) in strips.iter().zip([side, "ticks"]) {
                if !strip.is_empty() {
                    write_strip(&dir.join(format!("{name}_{file}.png")), strip);
                }
            }
            scene.clear();
        }
    }
}

/// With `EUC_CAPE_SHOTS=<dir>`, the pictures of CHAR-48's look check: a caped figure runs away from
/// a camera that stands still, through the stretch where its cape eases into the skinned mesh.
/// Eight frames, each 0.1 m farther than the last, the first before it and the last after.
#[test]
fn easing_shots_for_the_look_check() {
    use euc_client::Camera;

    let Some(dir) = shots_folder() else { return };
    let mut scene = ShotScene::new();
    let chain = euc_char_render::CharacterLodChain {
        distances_m: [0.5, 5.0, 200.0],
        ..scene.characters.lod_chain()
    };
    scene.characters.set_lod_chain(chain);
    for (name, eye) in [
        ("behind", Vec3::new(-0.9, 1.9, 0.0)),
        ("side", Vec3::new(-4.6, 1.9, 1.0)),
    ] {
        let mut stage = Stage::new(&scene.characters, Some(2));
        let [entity, shell] = scene.cast(&mut stage, at(0.0, 0.0, 0.0));
        stage.set_speed(entity, 3.0);
        let eye = at(0.0, 0.0, 0.0).offset(eye);
        let (mut strip, mut taken) = (vec![0u8; W * PICTURES * H * 4], 0);
        let mut shares = Vec::new();
        // It is drawn from 2 m before the stretch on, so what the frames accumulate is settled.
        for _ in 0..600 {
            stage.walk(entity, 3.0 * DT);
            let p = stage.world.get::<WorldTransform>(entity).unwrap().position;
            let target = p.offset(Vec3::new(0.0, 0.95, 0.0));
            let camera = Camera::looking_at(eye, target, 0.75);
            scene.draw(&mut stage, entity, shell, &camera);
            let stats = scene.characters.cloth_stats();
            shares.push((stats.drawn, stats.eased, stats.skinned));
            // The stretch is 4 m to 4.5 m, as far as a 60 degree view would show it.
            let wide = 30f32.to_radians().tan();
            let away = target.relative_to(eye).length() * 0.375f32.tan() / wide;
            if away > 3.9 + 0.1 * taken as f32 {
                println!(
                    "{name} picture {taken}: {away:.2} m, {:?}",
                    shares[shares.len() - 1]
                );
                scene.copy(&mut strip, taken);
                taken += 1;
                if taken == PICTURES {
                    break;
                }
            }
        }
        assert_eq!(taken, PICTURES);
        write_strip(&dir.join(format!("easing_{name}.png")), &strip);
        scene.clear();
    }
}

/// What a tick of forty walking capes costs, printed: VER-20 holds it to a budget.
#[test]
#[ignore = "a benchmark"]
fn measure_forty_capes() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(figure) = Figure::new() else { return };
    for (name, quality) in [
        ("medium", ClothQuality::Medium),
        ("high", ClothQuality::High),
    ] {
        for (dressed, threads) in [(false, Some(3)), (true, Some(3)), (true, None)] {
            let mut stage = Stage::new(&figure.characters, threads);
            stage.quality.publish(quality);
            for i in 0..40 {
                let entity = stage.caped(&figure, at(f64::from(i) * 2.0, 0.0, 0.0));
                stage.set_speed(entity, 1.4);
                if !dressed {
                    let _ = stage.world.remove::<CharacterCloth>(entity);
                }
            }
            let mut ms: Vec<f64> = (0..360)
                .map(|_| {
                    let start = std::time::Instant::now();
                    stage.tick(|_| ());
                    start.elapsed().as_secs_f64() * 1e3
                })
                .skip(60)
                .collect();
            ms.sort_by(f64::total_cmp);
            println!(
                "{name}, capes {dressed}, threads {threads:?}: whole tick {:.3} ms median, {:.3} ms p95",
                ms[ms.len() / 2],
                ms[ms.len() * 95 / 100]
            );
        }
    }
}
