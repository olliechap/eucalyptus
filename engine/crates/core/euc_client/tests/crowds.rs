//! Baked crowds from game animation (CHAR-07): a character's `CrowdPlayback` is what its graph
//! plays, drawn between ticks as its pose is, at every evaluation rate. The GPU halves return
//! early when there is no adapter.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, walker};
use euc_animation::{
    AnimClip, AnimConfig, AnimGraphInstance, AnimLod, AnimLodPin, AnimationPlugin, BoundGraph,
    ModelFacing, PhaseOnly, Pose, Skeleton,
};
use euc_char_render::{
    CharacterFeature, CharacterId, CharacterLods, CharacterMeshId, CharacterPose, Characters,
    CrowdClips, CrowdPlayback, SkinnedCharacter,
};
use euc_client::{
    install_character_poses, install_crowds, CrowdBake, Crowds, KeepOwnPose, CROWD_PLAYBACKS,
};
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_physics::{
    publish_tick_alpha, PhysicsPlugin, PhysicsWorldDesc, PreviousTransform, SimJobs, TickRecorder,
    WorldTransform,
};
use euc_renderer::{FrameInput, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

const FACING: f32 = 0.7;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A renderer, a hero and a crowd mesh on the biped, and a world with the bridges installed.
struct Scene {
    renderer: Renderer,
    characters: Characters,
    mesh: CharacterMeshId,
    material: MaterialId,
    graph: Arc<BoundGraph>,
    baked: CrowdClips,
    world: World,
    recorder: TickRecorder,
}

impl Scene {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        renderer.add_feature(Box::new(feature)).expect("feature");
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(SimJobs::new(1));
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .unwrap();
        let config = AnimConfig {
            deterministic: true,
            ..AnimConfig::default()
        };
        AnimationPlugin { config }.install(&mut world);
        install_character_poses(&mut world);
        install_crowds(&mut world, characters.clone());
        install_crowds(&mut world, characters.clone());
        let systems = world.system_names().filter(|n| *n == CROWD_PLAYBACKS);
        assert_eq!(systems.count(), 1, "installs once");

        let (graph, _) = walker();
        let foot = graph.skeleton.find("foot_l").unwrap();
        let mut mesh = |half: f32| {
            let mut cube = MeshData::cube(half);
            cube.joints = vec![[foot, 0, 0, 0]; cube.positions.len()];
            cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
            characters
                .add_mesh(&device, renderer.scene_mut(), &cube)
                .unwrap()
        };
        let (hero, crowd) = (mesh(0.3), mesh(0.25));
        let bake = CrowdBake::of_graph(&graph, FACING);
        let baked = bake.bake().unwrap();
        let crowds = world.resource_mut::<Crowds>().unwrap();
        let animation = crowds.add(&device, &bake).unwrap();
        characters
            .set_mesh_lods(
                hero,
                CharacterLods {
                    near: None,
                    crowd: Some(crowd.into()),
                    animation: Some(animation),
                },
            )
            .unwrap();
        let material = renderer
            .scene_mut()
            .add_material(euc_renderer::MaterialParams::default());
        Some(Self {
            renderer,
            characters,
            mesh: hero,
            material,
            graph,
            baked,
            world,
            recorder: TickRecorder::new(),
        })
    }

    fn character(&mut self) -> Entity {
        let e = self.world.spawn();
        let w = &mut self.world;
        w.insert(e, WorldTransform::at(wp(0.0, 0.0, 0.0))).unwrap();
        w.insert(e, ModelFacing(FACING)).unwrap();
        w.insert(e, SkinnedCharacter::new(self.mesh, self.material))
            .unwrap();
        PreviousTransform::track(w, e);
        e
    }

    /// A character walking at `speed`, its graph run at `rate`.
    fn walker(&mut self, speed: f32, rate: AnimLod) -> Entity {
        let e = self.character();
        let mut instance = AnimGraphInstance::new(Arc::clone(&self.graph));
        instance.set_float("speed", speed).unwrap();
        self.world.insert(e, instance).unwrap();
        self.world.insert(e, Pose::default()).unwrap();
        self.world.insert(e, AnimLodPin(rate)).unwrap();
        e
    }

    fn tick(&mut self) {
        self.recorder.record(&mut self.world);
        self.world.run_schedule();
    }

    fn extract(&mut self, alpha: f32) {
        publish_tick_alpha(&mut self.world, alpha, 0, 0);
        self.world.run_label(ScheduleLabel::Extract);
    }

    /// Draws a frame from `z` metres away.
    fn draw(&mut self, z: f64) {
        self.renderer.extract(&self.world);
        let view = View::perspective(ViewId(0), wp(0.0, 1.0, z), 1.0, 32, 32)
            .looking_at(wp(0.0, 1.0, 0.0));
        self.renderer
            .render(&FrameInput {
                views: &[view],
                time: 0.0,
            })
            .unwrap();
        let errors = self.renderer.device().take_validation_errors();
        assert_eq!(errors, Vec::new());
    }

    fn playback(&self, e: Entity) -> Option<CrowdPlayback> {
        self.world.get::<CrowdPlayback>(e).copied()
    }

    /// The furthest any matrix entry of the character's playback is from its own drawn pose.
    fn off(&self, e: Entity) -> f32 {
        let rows = &self.world.get::<CharacterPose>(e).unwrap().rows;
        let playback = self.playback(e).expect("it plays");
        let baked = self.baked.palette(&playback).unwrap();
        assert_eq!(baked.len(), rows.len());
        let pairs = baked.iter().flatten().zip(rows.iter().flatten());
        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }
}

/// At every rate, at every alpha, through a crossfade and at a speed between two clips, a crowd
/// body shows the pose its character would: closely in one clip, roughly between two.
#[test]
fn a_playback_is_the_drawn_pose_at_every_rate() {
    let Some(mut s) = Scene::new() else { return };
    let rates = [AnimLod::Full, AnimLod::Half, AnimLod::Quarter];
    let walkers: Vec<Entity> = rates
        .iter()
        .flat_map(|r| [(1.4, *r), (0.6, *r)])
        .map(|(speed, rate)| s.walker(speed, rate))
        .collect();
    // One clip at each rate, and two clips at any.
    let (mut single, mut blended) = ([0.0f32; 3], 0.0f32);
    let mut moved = 0.0f32;
    let mut last = None;
    for tick in 0..90 {
        if tick == 50 {
            for e in &walkers {
                let i = s.world.get_mut::<AnimGraphInstance>(*e).unwrap();
                i.set_bool("still", true).unwrap();
            }
        }
        s.tick();
        for alpha in [0.0, 0.5, 1.0] {
            s.extract(alpha);
            // Past the first evaluations, which blend from no pose.
            if tick >= 8 {
                for (k, e) in walkers.iter().enumerate() {
                    let one = s.playback(*e).is_some_and(|p| p.blend == 0.0);
                    let worst = if one {
                        &mut single[k / 2]
                    } else {
                        &mut blended
                    };
                    *worst = worst.max(s.off(*e));
                }
            }
        }
        let phase = s.playback(walkers[4]).unwrap().phase;
        if let Some(last) = last.filter(|_| tick > 8 && tick < 50) {
            // A quarter-rate walk moves by one tick's phase every tick, not four at once.
            let step = f32::rem_euclid(phase - last, 1.0);
            assert!((step - 1.0 / 60.0).abs() < 1e-3, "tick {tick}: {step}");
            moved += step;
        }
        last = Some(phase);
    }
    println!("one clip {single:?}, two {blended}");
    assert!(moved > 0.5);
    assert!(single[0] < 0.01, "{single:?}");
    // A slower graph's pose cuts straight between its evaluations; the clip follows its curve.
    assert!(single[1] < 0.03 && single[2] < 0.05, "{single:?}");
    // Two poses a radian apart mix as matrices, which draws a half-bent joint a little in.
    assert!(blended < 0.12, "{blended}");
}

/// A character goes to the shared clips and back by itself: its own pose is not made while it
/// is a crowd body, and is there on the frame it is skinned again.
#[test]
fn a_character_hands_over_to_the_shared_clips_and_back() {
    let Some(mut s) = Scene::new() else { return };
    let e = s.walker(1.4, AnimLod::Full);
    let id = CharacterId(0);
    let step = |s: &mut Scene, z: f64| {
        s.tick();
        s.extract(0.5);
        s.draw(z);
        s.world.get::<CharacterPose>(e).unwrap().rows.clone()
    };
    for _ in 0..12 {
        step(&mut s, 5.0);
    }
    assert_eq!(s.characters.drawn_from(id), Some((s.mesh, false)));
    let there = step(&mut s, 40.0);
    assert!(s.characters.drawn_from(id).unwrap().1, "baked");
    assert!(!s.characters.entity_needs_pose(e));
    assert_eq!(step(&mut s, 40.0), there, "no pose is made for it");
    let coming = step(&mut s, 5.0);
    assert_eq!(coming, there);
    assert!(s.characters.drawn_from(id).unwrap().1, "it asks first");
    let posed = step(&mut s, 5.0);
    assert_ne!(posed, there);
    assert_eq!(s.characters.drawn_from(id), Some((s.mesh, false)));
    assert!(s.off(e) < 0.05);

    // Kept in its own pose, it draws the crowd mesh skinned; its playback is gone.
    s.world.insert(e, KeepOwnPose).unwrap();
    step(&mut s, 40.0);
    assert_eq!(s.playback(e), None);
    assert_eq!(s.characters.drawn_from(id).map(|d| d.1), Some(false));
    assert!(s.characters.entity_needs_pose(e));
    s.world.remove::<KeepOwnPose>(e).unwrap();
    step(&mut s, 40.0);
    assert!(s.playback(e).is_some());
    // One turned another way than the bake would draw facing wrong.
    s.world.insert(e, ModelFacing(0.0)).unwrap();
    step(&mut s, 40.0);
    assert_eq!(s.playback(e), None);
}

/// A crowd member without a graph is drawn from its phase alone, near and far.
#[test]
fn a_phase_only_character_needs_no_pose() {
    let Some(mut s) = Scene::new() else { return };
    let e = s.character();
    let walk = Arc::clone(&s.graph.clips()[1]);
    assert_eq!(walk.name, "walk");
    s.world
        .insert(e, PhaseOnly::new(Arc::clone(&walk), 0.99, 1.0))
        .unwrap();
    let stranger = s.world.spawn();
    let own = CrowdPlayback::new(0, 0.3);
    s.world.insert(stranger, own).unwrap();
    s.tick();
    s.extract(0.5);
    s.draw(5.0);
    // Half a tick back from the phase, round the clip's end.
    let phase = s.world.get::<PhaseOnly>(e).unwrap().phase;
    let p = s.playback(e).unwrap();
    assert_eq!(Some(p.clip), s.baked.clip("walk"));
    let back = (phase - p.phase).rem_euclid(1.0);
    assert!((back - 0.5 / 60.0).abs() < 1e-4, "{phase} {p:?}");
    assert!(s.world.get::<CharacterPose>(e).is_none());
    let id = CharacterId(0);
    assert_eq!(s.characters.drawn_from(id), Some((s.mesh, false)));
    let foot = s.graph.skeleton.find("foot_l").unwrap() as usize;
    let row = s.baked.palette(&p).unwrap()[foot];
    let device = s.renderer.device().clone();
    let v = s.characters.read_skinned(&device, id).unwrap()[0];
    let corner = MeshData::cube(0.3).positions[0];
    let y = row[4] * corner[0] + row[5] * corner[1] + row[6] * corner[2] + row[7];
    assert!((v.position[1] - y).abs() < 1e-4, "{v:?} {y}");
    s.draw(40.0);
    assert!(s.characters.drawn_from(id).unwrap().1);
    assert_eq!(s.playback(stranger), Some(own), "a game's own is left");
    // A clip of the same name that was not baked is not mistaken for the one that was.
    let twin = Arc::new((*walk).clone());
    s.world.insert(e, PhaseOnly::new(twin, 0.5, 1.0)).unwrap();
    s.extract(1.0);
    assert_eq!(s.playback(e), None);
}

/// The bake holds a root-motion clip's root, turns the model and refuses a clip of another rig.
#[test]
fn a_bake_holds_roots_and_turns_the_model() {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let run = AnimClip::from_ir(&biped_cycle("run", 0.5, 0.6, 2.0), &skeleton).unwrap();
    let run = Arc::new(run);
    let bake = CrowdBake::new(Arc::clone(&skeleton), 0.0)
        .clip(Arc::clone(&run), true)
        .clip(Arc::clone(&run), true)
        .clip(Arc::clone(&run), false)
        .at_hz(10.0);
    let clips = bake.bake().unwrap();
    let names: Vec<&str> = clips.clips().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["run (root held)", "run"]);
    assert_eq!(clips.frames(), 2 * 6);
    let root_z = |clip: u16| clips.palette(&CrowdPlayback::new(clip, 1.0)).unwrap()[0][11];
    assert!((root_z(1) - root_z(0) - 2.0).abs() < 1e-4);
    // Turned half round, the run goes the other way.
    let turned = CrowdBake::new(Arc::clone(&skeleton), std::f32::consts::PI)
        .clip(Arc::clone(&run), false)
        .bake()
        .unwrap();
    let end = turned.palette(&CrowdPlayback::new(0, 1.0)).unwrap()[0];
    let start = turned.palette(&CrowdPlayback::new(0, 0.0)).unwrap()[0];
    assert!((end[11] - start[11] + 2.0).abs() < 1e-4);
    // Another clip that was exported under the same name is another clip.
    let mut dash = AnimClip::from_ir(&biped_cycle("dash", 0.5, 0.6, 5.0), &skeleton).unwrap();
    dash.name = "run".into();
    let both = CrowdBake::new(Arc::clone(&skeleton), 0.0)
        .clip(Arc::clone(&run), false)
        .clip(Arc::new(dash), false)
        .bake()
        .unwrap();
    let end_z = |clip: u16| both.palette(&CrowdPlayback::new(clip, 1.0)).unwrap()[0][11];
    assert!((end_z(1) - end_z(0) - 3.0).abs() < 1e-4);
    assert!(bake.clone().at_hz(0.0).bake().is_err());
    let mut other = (*skeleton).clone();
    other.hash ^= 1;
    let foreign = CrowdBake::new(Arc::new(other), 0.0).clip(run, false);
    assert!(foreign.bake().is_err());
}
