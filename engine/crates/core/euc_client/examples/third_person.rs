//! A small 3D third-person game: a character that walks, runs and jumps about a greybox yard, a
//! camera that follows it, and an enemy that finds its way round the walls and sends the player
//! back to the start when it catches them. `docs/guide/start-3d.md` walks through it.
//!
//! ```text
//! cargo run --release -p euc_client --example third_person
//! cargo run --release -p euc_client --example third_person -- --shot yard.png
//! ```
//!
//! WASD or the left stick moves, the mouse or the right stick looks, Shift or the left stick's
//! button sprints, Space or A jumps, and Esc or Start quits.
//!
//! The file has two halves. [`Yard`] is the simulation: an ECS world stepped at a fixed rate,
//! which needs no window or GPU, so its tests run anywhere. [`ThirdPerson`] is the client: it
//! reads input, steps the yard and draws it. The bodies are boxes on the engine's test skeleton,
//! because the engine ships no art; `docs/guide/characters.md` says how to load a model instead.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use euc_animation::fixture::biped_with_arms;
use euc_animation::{
    AnimClip, AnimConfig, AnimGraph, AnimGraphInstance, AnimationPlugin, BoundGraph, ModelFacing,
    Pose, Skeleton,
};
use euc_asset_pipeline::ir::{AnimChannelIr, AnimPath, AnimationIr, Interpolation, SkeletonIr};
use euc_char_render::{CharacterMeshId, SkinProfile, SkinnedCharacter};
use euc_client::{
    install_character_poses, Camera, Client, ClientArgs, ClientDesc, Game, InputDesc, CLIENT_USAGE,
    PLAYER,
};
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay::{
    intent_from_actions, spawn_player, CameraPresentation, ControllerInput, ControllerKind,
    FramePresenter, GameplayPlugin, IntentBindings, MoveIntent, MovementParams, PlayerId,
    PresentationRecorder, RespawnRequest, RespawnRules,
};
use euc_input::{
    Binding, Control, InputAction, InputContext, LookLatch, Modifier, Trigger, ViewAngles,
};
use euc_kernel::TickClock;
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{Aabb, Quat, Vec2, Vec3, WorldPos};
use euc_nav::{AgentProfile, CorridorEvent, NavLayer, NavMesh, PathCorridor, QueryFilter};
use euc_nav_build::{bake_level, NavBuildConfig, NavInput, PhysicsSource};
use euc_physics::{
    publish_tick_alpha, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, SimJobs, TickRecorder,
    WorldTransform,
};
use euc_platform::{now_ns, KeyCode, PadButton, Side};
use euc_renderer::{InstanceDesc, MaterialId, MeshData};

/// Simulation ticks a second.
const TICK_HZ: u32 = 60;
/// Where the player and the enemy start, and the way each faces: yaw 0 looks along -Z.
const PLAYER_START: (f64, f64) = (0.0, 14.0);
const ENEMY_START: (f64, f64) = (0.0, -14.0);
/// The enemy walks slower than the player, so a player who keeps moving gets away.
const ENEMY_SPEED: f32 = 3.2;
/// How near the enemy has to come to catch the player, in metres between their feet.
const CATCH_M: f32 = 1.0;
/// How often the enemy plans a new path to the player, in ticks.
const REPLAN_TICKS: u64 = 15;

/// What a block of the yard is painted.
#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Ground,
    Wall,
    Step,
}

/// The yard: solid boxes from a lowest corner to a highest one, in metres. Collision, the
/// picture and the navmesh are all made from this one list, so they cannot disagree.
const BLOCKS: &[([f32; 3], [f32; 3], Paint)] = &[
    ([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], Paint::Ground),
    // The four outer walls.
    ([-20.5, 0.0, -20.5], [20.5, 2.5, -20.0], Paint::Wall),
    ([-20.5, 0.0, 20.0], [20.5, 2.5, 20.5], Paint::Wall),
    ([-20.5, 0.0, -20.0], [-20.0, 2.5, 20.0], Paint::Wall),
    ([20.0, 0.0, -20.0], [20.5, 2.5, 20.0], Paint::Wall),
    // A long wall between the two starts, so the enemy has to go round it.
    ([-8.0, 0.0, -4.5], [8.0, 3.0, -4.0], Paint::Wall),
    ([-8.0, 0.0, -4.0], [-7.5, 3.0, 3.0], Paint::Wall),
    // Steps to walk up and a block to jump onto.
    ([9.0, 0.0, 6.0], [13.0, 0.3, 10.0], Paint::Step),
    ([10.0, 0.3, 7.0], [13.0, 0.6, 10.0], Paint::Step),
    ([-12.0, 0.0, 7.0], [-9.0, 0.9, 10.0], Paint::Step),
];

fn vec3([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

const MOVE: InputAction = InputAction::axis2d("move").required();
const LOOK: InputAction = InputAction::axis2d("look");
const JUMP: InputAction = InputAction::button("jump").required();
const SPRINT: InputAction = InputAction::button("sprint").holdable();
const QUIT: InputAction = InputAction::button("yard.quit").local();

/// The actions and what they are bound to. Mouse look is not an action: [`LookLatch`] reads the
/// mouse itself, as late as it can before each frame is drawn.
fn input() -> InputDesc {
    let key = |key| Box::new(Control::Key(key));
    let wasd = Control::Composite2D {
        up: key(KeyCode::W),
        down: key(KeyCode::S),
        left: key(KeyCode::A),
        right: key(KeyCode::D),
    };
    let bind = |action: InputAction, control| Binding::new(action.id, control, Trigger::Down);
    let play = InputContext::new("yard", 10)
        .bind(bind(MOVE, wasd))
        .bind(bind(MOVE, Control::PadStick(Side::Left)).with(Modifier::PlayerStick))
        .bind(
            bind(LOOK, Control::PadStick(Side::Right))
                .with(Modifier::PlayerStick)
                .with(Modifier::PlayerInvert)
                .with(Modifier::PlayerLookSpeed),
        )
        .bind(bind(JUMP, Control::Key(KeyCode::Space)))
        .bind(bind(JUMP, Control::Gamepad(PadButton::South)))
        .bind(bind(SPRINT, Control::Key(KeyCode::ShiftLeft)))
        .bind(bind(SPRINT, Control::Gamepad(PadButton::LeftStick)))
        .bind(bind(QUIT, Control::Key(KeyCode::Escape)))
        .bind(bind(QUIT, Control::Gamepad(PadButton::Start)));
    InputDesc {
        actions: vec![MOVE, LOOK, JUMP, SPRINT, QUIT],
        contexts: vec![play],
    }
}

/// The animation graph: idle, jog and run blended by speed, and a held pose in the air.
/// Gameplay sets `speed` and `falling` on every pawn whose graph names them.
const GRAPH: &str = r#"(
    version: 1,
    name: "yard_body",
    parameters: [(name: "speed", kind: Float(0.0)), (name: "falling", kind: Bool(false))],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "jog", node: Clip((clip: "jog"))),
        (name: "run", node: Clip((clip: "run"))),
        (name: "air", node: Clip((clip: "air"))),
        (name: "ground", node: BlendSpace1D(
            param: "speed",
            points: [(0.0, "idle"), (4.0, "jog"), (6.5, "run")],
            speed_sync: true,
        )),
        (name: "main", node: Machine("main")),
    ],
    machines: [(
        name: "main",
        default: "ground",
        states: [(name: "ground", node: "ground"), (name: "air", node: "air")],
        transitions: [
            (from: "ground", to: "air", duration: 0.12, when: [IsTrue("falling")]),
            (from: "air", to: "ground", duration: 0.12, when: [IsFalse("falling")]),
        ],
    )],
    root: "main",
)"#;

/// A looping clip for the test skeleton: legs that swing `legs` radians each way, knees that
/// bend `knees` as a leg comes forward, and arms that hang and swing against the legs. `spread`
/// moves the legs apart front to back and holds them there, for the pose in the air.
fn clip(
    skeleton: &SkeletonIr,
    name: &str,
    secs: f32,
    legs: f32,
    knees: f32,
    spread: f32,
) -> AnimationIr {
    const KEYS: usize = 17;
    let times: Vec<f32> = (0..KEYS)
        .map(|i| secs * i as f32 / (KEYS - 1) as f32)
        .collect();
    let about_x = |angle: f32| Quat::from_axis_angle(Vec3::X, angle);
    let mut channels = Vec::new();
    for (side, out) in [("l", 1.0f32), ("r", -1.0)] {
        // How far forward the leg is, and how fast it is coming forward, over the cycle. The
        // model faces +Z, where a leg turned by a negative angle about X points forward.
        let forward = |i: usize| {
            let phase = std::f32::consts::TAU * i as f32 / (KEYS - 1) as f32;
            (out * phase.sin() * legs + out * spread, out * phase.cos())
        };
        let hang = Quat::from_axis_angle(Vec3::Z, -out * 80f32.to_radians());
        let mut turn = |joint: &str, pose: &dyn Fn(usize) -> Quat| {
            let joint = format!("{joint}_{side}");
            let Some(joint) = skeleton.joints.iter().find(|j| j.name == joint) else {
                return;
            };
            channels.push(AnimChannelIr {
                node: joint.node,
                path: AnimPath::Rotation,
                interpolation: Interpolation::Linear,
                times: times.clone(),
                components: 4,
                values: (0..KEYS)
                    .map(pose)
                    .flat_map(|q| [q.x, q.y, q.z, q.w])
                    .collect(),
            });
        };
        turn("thigh", &|i| about_x(-forward(i).0));
        turn("calf", &|i| {
            about_x(knees * (0.25 + 0.75 * forward(i).1.max(0.0)))
        });
        turn("upperarm", &|i| about_x(forward(i).0 * 0.8) * hang);
        // Along the hanging arm, the elbow bends about the bone's own Y.
        turn("lowerarm", &|_| {
            Quat::from_axis_angle(Vec3::UP, -out * knees * 0.6)
        });
    }
    AnimationIr {
        name: name.into(),
        duration: secs,
        channels,
    }
}

/// The graph bound to the skeleton and its clips, shared by every body.
fn body_graph() -> Result<Arc<BoundGraph>, String> {
    let ir = biped_with_arms();
    let skeleton = Arc::new(Skeleton::from_ir(&ir).map_err(|e| e.to_string())?);
    let clips = [
        clip(&ir, "idle", 2.0, 0.0, 0.0, 0.0),
        clip(&ir, "jog", 0.6, 0.55, 0.9, 0.0),
        clip(&ir, "run", 0.5, 0.85, 1.4, 0.0),
        clip(&ir, "air", 1.0, 0.0, 0.8, 0.5),
    ]
    .iter()
    .map(|c| AnimClip::from_ir(c, &skeleton).map(Arc::new))
    .collect::<Result<Vec<_>, _>>()
    .map_err(|e| e.to_string())?;
    AnimGraph::from_ron(GRAPH)
        .and_then(|graph| {
            graph.bind(skeleton, |name| {
                clips.iter().find(|c| c.name == name).cloned()
            })
        })
        .map_err(|e| e.to_string())
}

/// Someone who moves about the yard: who steers, and the body that is steered.
#[derive(Clone, Copy)]
struct Walker {
    controller: Entity,
    pawn: Entity,
}

/// The simulation: the world, its two walkers, and the enemy's way to the player.
struct Yard {
    world: World,
    player: Walker,
    enemy: Walker,
    navmesh: NavMesh,
    path: Option<PathCorridor>,
    /// Each tick's poses before it ran, which the drawing blends from.
    poses: TickRecorder,
    aims: PresentationRecorder,
    ticks: u64,
    /// How many times the enemy has caught the player.
    caught: u32,
}

impl Yard {
    fn new(jobs: SimJobs) -> Result<Self, String> {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(jobs);
        // Physics first, then gameplay, then animation: each reads what the one before writes.
        PhysicsPlugin::new(PhysicsWorldDesc {
            tick_hz: TICK_HZ,
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .map_err(|e| e.to_string())?;
        GameplayPlugin {
            respawn: RespawnRules { kill_height: -10.0 },
        }
        .install(&mut world)
        .map_err(|e| e.to_string())?;
        AnimationPlugin {
            config: AnimConfig::default(),
        }
        .install(&mut world);
        install_character_poses(&mut world);

        let corner = |c: [f32; 3]| wp(c[0].into(), c[1].into(), c[2].into());
        let mut blocks = GreyboxBuilder::new();
        for (min, max, _) in BLOCKS {
            blocks = blocks.block(corner(*min), corner(*max), 0);
        }
        blocks.spawn(&mut world);
        // One tick, so physics holds the blocks for the navmesh bake to read, before anyone
        // stands on them: a bake takes every solid there is.
        world.run_schedule();
        let navmesh = bake_navmesh(&world)?;

        let graph = body_graph()?;
        let mut walker = |player, kind, params, (x, z): (f64, f64), yaw| {
            let (controller, pawn) =
                spawn_player(&mut world, player, kind, params, wp(x, 0.0, z), yaw)
                    .map_err(|e| e.to_string())?;
            let body = AnimGraphInstance::new(Arc::clone(&graph));
            world.insert(pawn, body).map_err(|e| e.to_string())?;
            world
                .insert(pawn, Pose::default())
                .map_err(|e| e.to_string())?;
            // The model faces +Z, as glTF models do, and a pawn faces -Z.
            world
                .insert(pawn, ModelFacing(std::f32::consts::PI))
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(Walker { controller, pawn })
        };
        let player = walker(
            PlayerId(1),
            ControllerKind::LocalHuman,
            MovementParams::default(),
            PLAYER_START,
            0.0,
        )?;
        let enemy = walker(
            PlayerId(2),
            ControllerKind::NpcBrain,
            MovementParams {
                walk_speed: ENEMY_SPEED,
                ..MovementParams::default()
            },
            ENEMY_START,
            std::f32::consts::PI,
        )?;
        world
            .insert(player.controller, CameraRig::default())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            world,
            player,
            enemy,
            navmesh,
            path: None,
            poses: TickRecorder::new(),
            aims: PresentationRecorder::new(),
            ticks: 0,
            caught: 0,
        })
    }

    /// Where `walker`'s feet are.
    fn feet(&self, walker: Walker) -> WorldPos {
        self.world
            .get::<WorldTransform>(walker.pawn)
            .map_or(WorldPos::ORIGIN, |t| t.position)
    }

    /// One tick of the simulation, with the player doing `intent`. Returns whether the enemy
    /// caught the player in it.
    fn tick(&mut self, intent: MoveIntent) -> Result<bool, String> {
        self.poses.record(&mut self.world);
        self.aims.record(&mut self.world);
        let hunt = self.hunt();
        for (walker, intent) in [(self.player, intent), (self.enemy, hunt)] {
            self.world
                .insert(walker.controller, ControllerInput(intent))
                .map_err(|e| e.to_string())?;
        }
        let gap = self.feet(self.player).relative_to(self.feet(self.enemy));
        let caught = gap.length() < CATCH_M;
        if caught {
            // Both go back to where they started, at the end of this tick.
            for walker in [self.player, self.enemy] {
                self.world
                    .insert(walker.pawn, RespawnRequest)
                    .map_err(|e| e.to_string())?;
            }
            self.path = None;
            self.caught += 1;
        }
        self.world.run_schedule();
        self.ticks += 1;
        Ok(caught)
    }

    /// What the enemy does this tick: walks to the next corner on its path to the player. The
    /// path is planned again a few times a second, as the player moves.
    fn hunt(&mut self) -> MoveIntent {
        let (me, player) = (self.feet(self.enemy), self.feet(self.player));
        let filter = QueryFilter::default();
        if let Some(path) = &mut self.path
            && path.advance(&self.navmesh, me, &filter) == CorridorEvent::Invalidated
        {
            self.path = None;
        }
        if self.path.is_none() || self.ticks.is_multiple_of(REPLAN_TICKS) {
            // How far off the navmesh either end may be: far enough for a player in the air.
            let reach = Vec3::new(1.0, 3.0, 1.0);
            if let Ok(path) = self
                .navmesh
                .find_path(NavLayer(0), me, player, reach, &filter)
            {
                self.path = Some(path);
            }
        }
        let corner = self
            .path
            .as_ref()
            .and_then(|path| path.corners(&self.navmesh, 1).first().map(|c| c.pos));
        let Some(corner) = corner else {
            return MoveIntent::default();
        };
        let to = corner.relative_to(me);
        if Vec2::new(to.x, to.z).length() < 0.05 {
            return MoveIntent::default();
        }
        // Forward on the stick, with the look turned towards the corner.
        MoveIntent::forward_at(yaw_to(to))
    }
}

/// The yaw that looks along `to`: 0 is along -Z, and it grows to the left.
fn yaw_to(to: Vec3) -> f32 {
    (-to.x).atan2(-to.z)
}

/// The navmesh of everything solid in `world`, for a person-sized walker.
fn bake_navmesh(world: &World) -> Result<NavMesh, String> {
    let physics = world.resource::<PhysicsWorld>().ok_or("no physics world")?;
    let query = physics.query();
    let source = PhysicsSource::new(&query, WorldPos::ORIGIN);
    let bounds = Aabb::from_min_max(Vec3::new(-21.0, -2.0, -21.0), Vec3::new(21.0, 6.0, 21.0));
    let input = NavInput::gather(&[&source], bounds);
    bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::human(),
        &NavBuildConfig::default(),
    )
    .and_then(|level| level.into_mesh())
    .map_err(|e| e.to_string())
}

/// A box body for the skeleton: each box is skinned wholly to one joint. A model from a file
/// comes with its joints and weights and needs none of this.
fn body_mesh(skeleton: &SkeletonIr) -> MeshData {
    // The joint, and the box's middle and half size from that joint, in metres.
    const PARTS: &[(&str, [f32; 3], [f32; 3])] = &[
        ("pelvis", [0.0, 0.03, 0.0], [0.16, 0.10, 0.10]),
        ("spine", [0.0, 0.18, 0.0], [0.19, 0.24, 0.11]),
        ("head", [0.0, 0.10, 0.0], [0.10, 0.13, 0.11]),
        // A peak, so it is plain which way the head faces.
        ("head", [0.0, 0.14, 0.15], [0.09, 0.02, 0.06]),
        ("thigh_l", [0.0, -0.19, 0.0], [0.08, 0.21, 0.08]),
        ("thigh_r", [0.0, -0.19, 0.0], [0.08, 0.21, 0.08]),
        ("calf_l", [0.0, -0.19, 0.0], [0.06, 0.20, 0.06]),
        ("calf_r", [0.0, -0.19, 0.0], [0.06, 0.20, 0.06]),
        ("foot_l", [0.0, -0.01, 0.06], [0.06, 0.04, 0.13]),
        ("foot_r", [0.0, -0.01, 0.06], [0.06, 0.04, 0.13]),
        ("upperarm_l", [0.14, 0.0, 0.0], [0.17, 0.055, 0.055]),
        ("upperarm_r", [-0.14, 0.0, 0.0], [0.17, 0.055, 0.055]),
        ("lowerarm_l", [0.17, 0.0, 0.0], [0.19, 0.045, 0.045]),
        ("lowerarm_r", [-0.17, 0.0, 0.0], [0.19, 0.045, 0.045]),
    ];
    let mut body = MeshData::default();
    let cube = MeshData::cube(1.0);
    for (name, middle, half) in PARTS {
        let Some(joint) = skeleton.joints.iter().position(|j| j.name == *name) else {
            continue;
        };
        // Where the joint is in the rest pose: its own offset and those of every joint above it.
        let mut at = vec3(*middle);
        let mut up = Some(joint);
        while let Some(i) = up {
            at += vec3(skeleton.joints[i].rest.translation);
            up = skeleton.joints[i].parent.map(|p| p as usize);
        }
        let first = body.positions.len() as u32;
        for p in &cube.positions {
            body.positions.push([
                at.x + p[0] * half[0],
                at.y + p[1] * half[1],
                at.z + p[2] * half[2],
            ]);
            body.joints.push([joint as u16, 0, 0, 0]);
            body.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        body.normals.extend(&cube.normals);
        body.uvs.extend(&cube.uvs);
        body.indices.extend(cube.indices.iter().map(|i| first + i));
    }
    body
}

/// The game on a client.
struct ThirdPerson {
    yard: Yard,
    clock: TickClock,
    presenter: FramePresenter,
    shot: Option<PathBuf>,
}

impl ThirdPerson {
    fn new(client: &mut Client, shot: Option<PathBuf>) -> Result<Self, String> {
        let mut yard = Yard::new(SimJobs(client.jobs().clone()))?;
        // The camera moves every frame drawn, not only every tick.
        yard.world.insert_resource(CameraPresentation::Frame);
        paint(client)?;
        let mesh = add_body(client)?;
        for (walker, color) in [
            (yard.player, [0.75, 0.35, 0.08]),
            (yard.enemy, [0.30, 0.04, 0.10]),
        ] {
            let look = SkinProfile::with_albedo(color).standard_material();
            let material = client.renderer.scene_mut().add_material(look);
            yard.world
                .insert(walker.pawn, SkinnedCharacter::new(mesh, material))
                .map_err(|e| e.to_string())?;
        }
        // Mouse look, in radians a count; the player's sensitivity setting replaces the rate.
        client.input.runtime.look = Some(LookLatch::new(PLAYER, 0.0022));
        Ok(Self {
            yard,
            clock: TickClock::new(TICK_HZ).map_err(|e| e.to_string())?,
            presenter: FramePresenter::new(),
            shot,
        })
    }

    /// Runs `due` ticks on this frame's input.
    fn tick(&mut self, client: &mut Client, due: u32) -> Result<(), String> {
        let bindings = IntentBindings {
            move_axis: Some(MOVE.id),
            ..IntentBindings::default()
        };
        for _ in 0..due {
            let view = match &mut client.input.runtime.look {
                Some(look) => look.cut(),
                None => ViewAngles::default(),
            };
            let map = client.input.map();
            let intent = intent_from_actions(map, PLAYER, &bindings, view.yaw, view.pitch);
            if self.yard.tick(intent)?
                && let Some(look) = &mut client.input.runtime.look
            {
                // Back at the start, facing the yard.
                look.set_view(ViewAngles::default());
            }
        }
        Ok(())
    }

    /// Draws the yard as it is `self.clock.alpha()` of the way to its next tick.
    fn draw(
        &mut self,
        client: &mut Client,
        dt: f32,
        ticks: u32,
        capture: Option<&std::path::Path>,
    ) -> Result<(), String> {
        let world = &mut self.yard.world;
        publish_tick_alpha(world, self.clock.alpha(), ticks, ticks);
        // The mouse once more, as late as it can be, then the camera.
        let input = &mut client.input;
        let look = input.runtime.late_latch(&mut input.raw, now_ns());
        self.presenter
            .present(world, dt, look.map(|view| (PLAYER, view)));
        world.run_label(ScheduleLabel::Extract);
        client.renderer.extract(world);
        let view = *world
            .get::<CameraView>(self.yard.player.controller)
            .ok_or("the player has no camera")?;
        let camera = Camera::new(view.position, view.rotation, view.fov_deg.to_radians());
        client.render(&camera, capture)
    }
}

impl Game for ThirdPerson {
    fn start(&mut self, client: &mut Client) -> Result<(), String> {
        // The mouse belongs to the game while its window has focus.
        client.capture_cursor(true);
        Ok(())
    }

    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            // The player jogs in circles until the enemy is near, then the camera looks its way.
            let mut to_enemy = Vec3::ZERO;
            for tick in 0..20 * TICK_HZ {
                self.yard.tick(MoveIntent::forward_at(tick as f32 * 0.02))?;
                let (player, enemy) = (self.yard.player, self.yard.enemy);
                to_enemy = self.yard.feet(enemy).relative_to(self.yard.feet(player));
                if to_enemy.length() < 5.0 {
                    break;
                }
            }
            if let Some(look) = &mut client.input.runtime.look {
                look.set_view(ViewAngles {
                    yaw: yaw_to(to_enemy) + 0.1,
                    pitch: -0.2,
                });
            }
            let dt = 1.0 / TICK_HZ as f32;
            client.shot(&path, 20, dt, |client, capture| {
                self.draw(client, dt, 0, capture)
            })?;
            return Ok(false);
        }
        let dt = client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        // The right stick turns the view at the player's stick speed, in degrees a second.
        let stick = client.input.map().axis2d(PLAYER, LOOK.id);
        if let Some(look) = &mut client.input.runtime.look {
            look.add_turn(stick.x.to_radians() * dt, stick.y.to_radians() * dt);
        }
        let due = self.clock.advance(f64::from(dt));
        let ticks = client.play_ticks(due);
        self.tick(client, ticks)?;
        self.draw(client, dt, ticks, None)?;
        Ok(true)
    }

    fn focus(&mut self, client: &mut Client, focused: bool) {
        client.capture_cursor(focused);
    }
}

/// Draws the blocks and lights them: one cube, placed and stretched for each block, and a sun.
fn paint(client: &mut Client) -> Result<(), String> {
    let features = client.features.world()?.clone();
    let device = client.renderer.device().clone();
    let scene = client.renderer.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .map_err(|e| e.to_string())?;
    let cube = scene.meshes_mut().single(mesh).map_err(|e| e.to_string())?;
    let mut material = |name: &str, [r, g, b]: [f32; 3]| -> Result<MaterialId, String> {
        let instance = PbrMaterialData {
            name: format!("yard.{name}"),
            base_color: [r, g, b, 1.0],
            // The default is bare metal.
            metallic: 0.0,
            roughness: 0.9,
            ..PbrMaterialData::default()
        }
        .to_instance()
        .map_err(|e| e.to_string())?;
        let mut materials = features.materials.lock().map_err(|e| e.to_string())?;
        materials
            .add_instance(scene, instance)
            .map_err(|e| e.to_string())
    };
    let ground = material("ground", [0.20, 0.24, 0.16])?;
    let wall = material("wall", [0.50, 0.47, 0.42])?;
    let step = material("step", [0.22, 0.36, 0.48])?;
    for (min, max, paint) in BLOCKS {
        let (min, max) = (vec3(*min), vec3(*max));
        let middle = WorldPos::ORIGIN.offset((min + max) * 0.5);
        let mut block = InstanceDesc::new(cube, middle);
        block.scale = max - min;
        block.material = match paint {
            Paint::Ground => ground,
            Paint::Wall => wall,
            Paint::Step => step,
        };
        scene.spawn(block).map_err(|e| e.to_string())?;
    }
    // The way the light travels, and how bright it is in lux: a clear mid-morning.
    let sun = LightDesc::directional(Vec3::new(-0.55, -0.65, -0.5), 80_000.0);
    features
        .lighting
        .set_light(1, sun.with_color([1.0, 0.96, 0.9]));
    Ok(())
}

/// Uploads the body once; every walker draws the same mesh in its own pose and colour.
fn add_body(client: &mut Client) -> Result<CharacterMeshId, String> {
    let characters = client.features.world()?.characters.clone();
    let device = client.renderer.device().clone();
    characters
        .add_mesh(
            &device,
            client.renderer.scene_mut(),
            &body_mesh(&biped_with_arms()),
        )
        .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let args = match ClientArgs::take(std::env::args().skip(1)) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("third_person: unknown arguments {rest:?}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("third_person: {e}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let mut desc = ClientDesc::new("Third person", "third-person");
    desc.input = input();
    args.apply(&mut desc);
    let shot = args.shot.clone();
    match euc_client::run(desc, |client| ThirdPerson::new(client, shot)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("third_person: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_client::{frame, start_game};
    use euc_platform::{DeviceId, RawInputEvent, RawInputKind};

    fn yard() -> Yard {
        Yard::new(SimJobs::new(0)).unwrap()
    }

    #[test]
    fn the_player_walks_where_the_view_looks_and_the_legs_move() {
        let mut yard = yard();
        let start = yard.feet(yard.player);
        let still = yard.world.get::<Pose>(yard.player.pawn).cloned().unwrap();
        for _ in 0..60 {
            yard.tick(MoveIntent::forward_at(0.0)).unwrap();
        }
        let moved = yard.feet(yard.player).relative_to(start);
        // A second at 4 m/s, less the time to get going, along -Z.
        assert!((-4.0..-3.0).contains(&moved.z), "{moved:?}");
        assert!(moved.x.abs() < 1e-3 && moved.y.abs() < 0.05, "{moved:?}");
        let walking = yard.world.get::<Pose>(yard.player.pawn).cloned().unwrap();
        assert_ne!(still, walking);
    }

    #[test]
    fn the_enemy_goes_round_the_wall_and_catches_a_player_who_stands_still() {
        let mut yard = yard();
        let (home, lair) = (yard.feet(yard.player), yard.feet(yard.enemy));
        let mut widest = 0.0f64;
        let mut caught_at = None;
        for tick in 0..20 * TICK_HZ {
            if yard.tick(MoveIntent::default()).unwrap() {
                caught_at = Some(tick);
                break;
            }
            widest = widest.max(yard.feet(yard.enemy).0.x.abs());
        }
        let secs = caught_at.expect("the enemy never came") / TICK_HZ;
        assert!((8..15).contains(&secs), "caught after {secs} s");
        // The wall ends 8 m to each side, and the straight way is through it.
        assert!(widest > 8.0, "the enemy got no wider than {widest} m");
        // Both are back where they started.
        assert!(yard.feet(yard.player).distance(home) < 0.05);
        assert!(yard.feet(yard.enemy).distance(lair) < 0.1);
        assert_eq!(yard.caught, 1);
    }

    #[test]
    fn the_same_input_gives_the_same_yard() {
        let run = || {
            let mut yard = yard();
            for tick in 0..300 {
                let mut intent = MoveIntent::forward_at(tick as f32 * 0.01);
                intent.jump = tick % 90 == 40;
                yard.tick(intent).unwrap();
            }
            yard.world.state_hash().unwrap()
        };
        assert_eq!(run(), run());
    }

    /// The game drawn offscreen, driven by a held key and the mouse. Needs a GPU device, which
    /// is lavapipe on a machine with none.
    #[test]
    fn a_key_walks_the_player_and_the_mouse_turns_the_camera() {
        let mut desc = ClientDesc::new("Third person", "third-person-test");
        (desc.width, desc.height) = (320, 180);
        desc.input = input();
        desc.silent = true;
        let client = Client::headless_for_test(desc).unwrap();
        let (mut client, mut game) =
            start_game(client, |client| ThirdPerson::new(client, None)).unwrap();
        let start = game.yard.feet(game.yard.player);
        let view = |game: &ThirdPerson| {
            *game
                .yard
                .world
                .get::<CameraView>(game.yard.player.controller)
                .unwrap()
        };
        assert!(frame(&mut client, &mut game).unwrap());
        let before = view(&game);
        let push = |client: &mut Client, device, kind| {
            client.push_input(RawInputEvent {
                device,
                t_ns: now_ns(),
                kind,
            });
        };
        push(
            &mut client,
            DeviceId::KEYBOARD,
            RawInputKind::Key {
                key: KeyCode::W,
                pressed: true,
                repeat: false,
            },
        );
        push(
            &mut client,
            DeviceId::MOUSE,
            RawInputKind::MouseMove { dx: 200.0, dy: 0.0 },
        );
        // Until the clock has run enough ticks, however fast this machine draws.
        for _ in 0..600 {
            assert!(frame(&mut client, &mut game).unwrap());
            if game.yard.ticks > 30 {
                break;
            }
        }
        let after = view(&game);
        // The mouse went right, so the view did: from -Z towards +X.
        let looks = |view: CameraView| view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        assert!(looks(before).x.abs() < 1e-3, "{:?}", looks(before));
        assert!(looks(after).x > 0.1, "{:?}", looks(after));
        // Behind the player, looking at them, wherever they went.
        let feet = game.yard.feet(game.yard.player);
        assert!(feet.distance(start) > 0.5, "the player did not walk");
        let back = after.position.relative_to(feet);
        assert!((1.0..5.0).contains(&back.length()), "{back:?}");
        let (width, height, rgba) = client.capture().unwrap();
        assert_eq!((width, height), (320, 180));
        let first = &rgba[..4];
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|p| p != first),
            "a flat picture"
        );
    }
}
