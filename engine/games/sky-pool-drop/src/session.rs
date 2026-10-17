//! A play session: the ECS world with physics and gameplay, Skeleton Row, Troy, the rounds and
//! everything that runs on each fixed tick. Headless: the renderer, audio output and UI read
//! its state, events and view model.

use std::sync::Arc;

use mer_animation::{
    placement_of, AnimError, AnimGraphInstance, AnimationPlugin, BoundGraph, FootIk, ModelFacing,
    Pose,
};
use mer_ecs::{Component, Entity, ExecutorMode, SystemDesc, World, WorldDesc};
use mer_gameplay::camera::quat_mul;
use mer_gameplay::{
    spawn_player, CameraParams, CameraRig, CameraView, CharacterMovement, ControllerInput,
    ControllerKind, GameplayError, GameplayPlugin, MoveIntent, MovementMode, MovementParams,
    PlayerId, RespawnPoint, RespawnRequest, RespawnRules, RootMotion, SaveError, SaveKind,
    SaveStorage, Saves,
};
use mer_math::{Quat, Vec3, WorldPos};
use mer_physics::{
    BodyHandle, LayerMask, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, Ray,
    SceneQuery, ShapeRef, SimJobs, WorldTransform,
};
use mer_weather::WindField;

use crate::camera::{self, Framing, GameCamera, LatticeLine, JUMP_HEADROOM_M};
use crate::crowd::{bake_deck, Crowd};
use crate::lattice;
use crate::progress::{Progress, ProgressSave, PROFILE_SLOT};
use crate::round::{Phase, Round};
use crate::scene::{
    build_physics, piece_index, pos, yaw_rad, LoadedScene, SceneError, SceneFile, Surface,
    LATTICE_LAYER, SKELETON_ROW,
};
use crate::score::{score_landing, PoolLine, ScoreCard};
use crate::scripts::{ScriptCommand, Scripts, LANDED, ROUND_LANDED, ROUND_START};
use crate::troy::{
    beam_push, beam_stick, curve_stick, fall_step, FallOutcome, FallState, FallStep, SpdInput,
};
use crate::troy_anim::{ease_pace, foot_rig, stage, Feet, RoundParams};
use crate::tuning::{Tuning, TuningError};
use crate::wind::{round_field, wind_at, Gusts};

/// Lachie's one line, as Troy surfaces on the night run.
/// Lachie's line after Troy's first landing, as string table ids (speaker, line).
pub const LACHIE_LINE: (&str, &str) = ("speaker.lachie", "line.lachie.walls_tuesday");
const UP: Vec3 = Vec3::UP;
/// Distance walked per footstep event, metres.
const STRIDE_M: f32 = 0.75;
/// Distance climbed per rung event, metres.
const RUNG_M: f32 = 0.35;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error(transparent)]
    Tuning(#[from] TuningError),
    #[error(transparent)]
    Gameplay(#[from] GameplayError),
    #[error("physics: {0}")]
    Physics(String),
    #[error(transparent)]
    Script(#[from] mer_script::ScriptError),
    #[error(transparent)]
    Nav(#[from] mer_nav::NavError),
    #[error(transparent)]
    Narrative(#[from] mer_narrative::NarrativeError),
    #[error(transparent)]
    Weather(#[from] mer_weather::EnvError),
    #[error(transparent)]
    Save(#[from] SaveError),
    #[error("{0:?} is locked")]
    Locked(Round),
    #[error(transparent)]
    Animation(#[from] AnimError),
}

/// Where a round starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// In the hoist cage at the crane's base.
    Hoist,
    /// At the round's checkpoint, as after a slab.
    Checkpoint,
}

/// A slab: where, how hard and how far from the water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Miss {
    pub at: WorldPos,
    /// Horizontal distance from the water's edge.
    pub distance_m: f32,
    pub speed_m_s: f32,
    pub surface: Option<Surface>,
}

/// Something that happened this tick. Sound, the HUD and tests read these.
#[derive(Clone, Debug, PartialEq)]
pub enum GameEvent {
    RoundStarted(Round),
    HoistStarted,
    HoistStopped,
    CheckpointReached(u32),
    CameraBeatStarted,
    CameraBeatEnded,
    OnBeam,
    OffBeam,
    Footstep(Surface),
    LadderRung,
    Hanging,
    Jumped,
    FellOffBeam,
    FallStarted,
    GustWarning,
    GustStarted,
    Splash(ScoreCard),
    Cards(Vec<(String, i32)>),
    NewBest(Round, f32),
    Slab(Miss),
    Respawned {
        checkpoint: Option<u32>,
        after_s: f32,
    },
    CrowdCheer,
    CallTen,
    Subtitle {
        speaker: String,
        line: String,
    },
    Unlocked(Round),
    Finished,
    Paused,
    Resumed,
    RoundOver(RoundResult),
}

/// A finished round.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundResult {
    pub round: Round,
    pub card: ScoreCard,
    pub cards: Vec<(String, i32)>,
    pub slabs: u32,
    pub misses: Vec<Miss>,
    /// From the start to the water, game seconds.
    pub time_s: f32,
    pub new_best: bool,
}

/// What happened in the round so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundStats {
    pub start_tick: u64,
    pub checkpoint_tick: Option<u64>,
    pub slabs: u32,
    pub misses: Vec<Miss>,
    pub falls: u32,
    pub hangs: u32,
}

/// How a session is built.
pub struct SessionDesc {
    /// Job threads for movement and physics; 0 runs them inline.
    pub workers: usize,
    pub seed: u64,
    pub tuning: Tuning,
    pub scene: SceneFile,
}

impl SessionDesc {
    /// The shipped scene and tuning.
    pub fn shipped(workers: usize, seed: u64) -> Result<Self, SessionError> {
        Ok(Self {
            workers,
            seed,
            tuning: Tuning::shipped()?,
            scene: SceneFile::from_ron(SKELETON_ROW)?,
        })
    }
}

/// One player's game.
pub struct Session {
    pub world: World,
    pub tuning: Tuning,
    pub scene: SceneFile,
    pub loaded: LoadedScene,
    pub pool: PoolLine,
    pub controller: Entity,
    pub troy: Entity,
    /// Simulation ticks run (paused ticks do not count).
    pub tick: u64,
    pub dt: f32,
    pub round: Option<Round>,
    pub phase: Phase,
    pub paused: bool,
    /// The game's fall, while the game moves Troy.
    pub fall: Option<FallState>,
    /// The beam piece Troy is walking on.
    pub beam: Option<usize>,
    /// Height of the hoist cage's floor.
    pub cage_y: f64,
    cage_target: f64,
    pub wind: WindField,
    pub gusts: Gusts,
    pub scripts: Scripts,
    pub crowd: Crowd,
    pub camera: GameCamera,
    /// This tick's events.
    pub events: Vec<GameEvent>,
    pub stats: RoundStats,
    /// The last water landing's card and the judges' cards.
    pub card: Option<ScoreCard>,
    pub cards: Vec<(String, i32)>,
    /// The subtitle on screen as string table ids (speaker, line) and its seconds left.
    pub subtitle: Option<(String, String, f32)>,
    pub results: Vec<RoundResult>,
    /// Script faults, for the log.
    pub faults: Vec<String>,
    /// Wind at Troy this tick.
    pub troy_wind: Vec3,
    pub checkpoint_reached: bool,
    prev_input: SpdInput,
    stride: f32,
    rung: f32,
    assist: Option<(WorldPos, Vec3, f32)>,
    slab_tick: Option<u64>,
    respawning: bool,
    new_best: bool,
    seed: u64,
}

fn hit_surface(tag: u32) -> Option<Surface> {
    Surface::from_tag(tag)
}

/// The system that hands the round's parameters to Troy's graph, after the gameplay
/// framework's and before `anim.evaluate`.
pub const ROUND_ANIM: &str = "spd.round_anim";

/// The round's parameters for Troy's graph, set by the session before each tick, and the
/// eased pace carried between ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoundAnim {
    pub params: RoundParams,
    pub pace: f32,
    /// The fixed tick, seconds.
    pub dt: f32,
}

impl Component for RoundAnim {}

fn round_anim(world: &mut World) {
    for e in world.entities_with::<RoundAnim>() {
        let Some(mut round) = world.get::<RoundAnim>(e).copied() else {
            continue;
        };
        let params = round.params;
        if let Some(graph) = world.get_mut::<AnimGraphInstance>(e) {
            params.write(graph);
            // `gameplay.anim_params` has just written his speed.
            if let Some(mer_animation::ParamValue::Float(speed)) = graph.param("speed") {
                round.pace = ease_pace(round.pace, speed, round.dt);
            }
            let _ = graph.set_float("pace", round.pace);
        }
        let _ = world.insert(e, round);
        if params.feet_on_floor() {
            if let Some(ik) = world.get_mut::<FootIk>(e) {
                ik.weight = 1.0;
            }
        }
    }
}

impl Session {
    pub fn new(desc: SessionDesc, storage: impl SaveStorage) -> Result<Self, SessionError> {
        desc.tuning.validate()?;
        desc.scene.validate()?;
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(SimJobs::new(desc.workers));
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .map_err(|e| SessionError::Physics(e.to_string()))?;
        GameplayPlugin {
            respawn: RespawnRules { kill_height: -20.0 },
        }
        .install(&mut world)?;
        // Animation evaluates after gameplay; it has nothing to do until a client gives Troy
        // his graph (`Session::animate`).
        AnimationPlugin::default().install(&mut world);
        world.add_system_before(
            mer_animation::EVALUATE,
            SystemDesc {
                name: ROUND_ANIM,
                reads: &[],
                writes: &[mer_animation::ANIM_ACCESS],
            },
            round_anim,
        );
        let loaded = build_physics(&mut world, &desc.scene.pieces);
        let cage = desc.scene.marker("hoist.cage")?.clone();
        let (controller, troy) = spawn_player(
            &mut world,
            PlayerId(1),
            ControllerKind::LocalHuman,
            desc.tuning.movement_params(),
            pos(cage.pos),
            yaw_rad(cage.yaw_deg),
        )?;
        let mut rig = CameraRig::default();
        // The camera sees through the mast's lattice instead of pinning against its outline.
        rig.params.collision_layers = LayerMask::ALL.without(LATTICE_LAYER);
        let _ = world.insert(controller, rig);
        let mut saves = Saves::new(storage);
        saves.participants.push(Arc::new(ProgressSave));
        saves.autosave_interval_secs = 0.0;
        saves.checkpoint_saves = false;
        saves.game_version = format!("sky-pool-drop {}", env!("CARGO_PKG_VERSION"));
        world.insert_resource(saves);
        world.insert_resource(Progress::default());
        let pool = PoolLine::from_piece(desc.scene.piece("pool.water")?)
            .ok_or_else(|| SceneError::MissingPiece("pool.water (a box)".into()))?;
        let mesh = Arc::new(bake_deck(&desc.scene)?);
        let crowd = Crowd::new(mesh, &desc.scene, desc.seed);
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        let mut s = Self {
            world,
            wind: WindField::calm(),
            gusts: Gusts::default(),
            scripts: Scripts::new(desc.seed)?,
            crowd,
            camera: GameCamera::new()?,
            tuning: desc.tuning,
            scene: desc.scene,
            loaded,
            pool,
            controller,
            troy,
            tick: 0,
            dt,
            round: None,
            phase: Phase::Over,
            paused: false,
            fall: None,
            beam: None,
            cage_y: 0.0,
            cage_target: 0.0,
            events: Vec::new(),
            stats: RoundStats::default(),
            card: None,
            cards: Vec::new(),
            subtitle: None,
            results: Vec::new(),
            faults: Vec::new(),
            troy_wind: Vec3::ZERO,
            checkpoint_reached: false,
            prev_input: SpdInput::default(),
            stride: 0.0,
            rung: 0.0,
            assist: None,
            slab_tick: None,
            respawning: false,
            new_best: false,
            seed: desc.seed,
        };
        s.hold(pos(cage.pos), Vec3::ZERO);
        Ok(s)
    }

    /// Game time in seconds.
    pub fn time_s(&self) -> f64 {
        self.tick as f64 * f64::from(self.dt)
    }

    /// Gives Troy his animation graph, bound to his model: from the next tick the engine's
    /// animation plugin evaluates it after physics, with foot IK, into his [`Pose`], and the
    /// session then keeps his feet on the beam and out of the ground ([`Feet`]). Headless
    /// sessions leave it out.
    pub fn animate(&mut self, graph: Arc<BoundGraph>) -> Result<(), SessionError> {
        let foot = foot_rig(&graph.skeleton)?;
        let feet = Feet::new(&graph.skeleton)?;
        let pose = Pose::rest(&graph.skeleton);
        let mut instance = AnimGraphInstance::new(graph);
        let params = self.round_anim();
        params.write(&mut instance);
        let troy = self.troy;
        let world = &mut self.world;
        let _ = world.insert(troy, instance);
        let _ = world.insert(troy, pose);
        let _ = world.insert(troy, foot);
        let _ = world.insert(troy, feet);
        // The glTF rig faces +Z; entities face -Z.
        let _ = world.insert(troy, ModelFacing(std::f32::consts::PI));
        let _ = world.insert(
            troy,
            RoundAnim {
                params,
                pace: 0.0,
                dt: self.dt,
            },
        );
        Ok(())
    }

    /// Troy's pose from the last tick, when he is animated.
    pub fn troy_pose(&self) -> Option<&Pose> {
        self.world.get::<Pose>(self.troy)
    }

    /// Troy's graph instance, when he is animated.
    pub fn troy_anim(&self) -> Option<&AnimGraphInstance> {
        self.world.get::<AnimGraphInstance>(self.troy)
    }

    /// What the round tells Troy's graph this tick.
    pub fn round_anim(&self) -> RoundParams {
        RoundParams {
            stage: stage(self.phase),
            tuck: self.fall.is_some_and(|f| f.tuck),
            spread: self.fall.is_some_and(|f| f.spread),
            on_beam: self.beam.is_some(),
        }
    }

    /// Troy's feet after the engine's foot IK, on the beam he walks and out of the ground.
    fn plant_feet(&mut self) {
        let troy = self.troy;
        let world = &self.world;
        let (Some(mut feet), Some(mut pose), Some(ik), Some(anim)) = (
            world.get::<Feet>(troy).cloned(),
            world.get::<Pose>(troy).cloned(),
            world.get::<FootIk>(troy),
            world.get::<AnimGraphInstance>(troy),
        ) else {
            return;
        };
        let skeleton = Arc::clone(&anim.graph().skeleton);
        let beam = self.beam.and_then(|i| self.scene.pieces[i].beam_top());
        let placement = placement_of(world, troy);
        if feet
            .apply(&mut pose, &skeleton, ik, placement, beam, self.dt)
            .is_ok()
        {
            let _ = self.world.insert(troy, pose);
        }
        let _ = self.world.insert(troy, feet);
    }

    fn write_round_anim(&mut self) {
        let params = self.round_anim();
        if let Some(round) = self.world.get_mut::<RoundAnim>(self.troy) {
            round.params = params;
        }
    }

    pub fn progress(&self) -> Progress {
        self.world
            .resource::<Progress>()
            .cloned()
            .unwrap_or_default()
    }

    fn progress_mut(&mut self) -> Option<&mut Progress> {
        self.world.resource_mut::<Progress>()
    }

    pub fn movement(&self) -> Option<&CharacterMovement> {
        self.world.get::<CharacterMovement>(self.troy)
    }

    pub fn params(&self) -> MovementParams {
        self.world
            .get::<MovementParams>(self.troy)
            .cloned()
            .unwrap_or_default()
    }

    pub fn feet(&self) -> WorldPos {
        self.world
            .get::<WorldTransform>(self.troy)
            .map_or(WorldPos::ORIGIN, |t| t.position)
    }

    /// The camera this tick: the beat while it plays, else the rig's view.
    pub fn camera_view(&self) -> Option<CameraView> {
        self.camera
            .beat_view()
            .or_else(|| self.world.get::<CameraView>(self.controller).copied())
    }

    /// Whether Troy stands at the round's jump spot: past the checkpoint, on foot, and within
    /// the round's jump zone of its jump marker.
    pub fn at_jump_spot(&self) -> bool {
        let Some(round) = self.round else {
            return false;
        };
        if self.phase != Phase::Walking || !self.checkpoint_reached {
            return false;
        }
        let spec = round.spec();
        let Ok(marker) = self.scene.marker(spec.jump_marker) else {
            return false;
        };
        let feet = self.feet().0;
        let (dx, dy, dz) = (
            feet.x - marker.pos[0],
            feet.y - marker.pos[1],
            feet.z - marker.pos[2],
        );
        (dx * dx + dz * dz).sqrt() <= spec.jump_zone_m && dy.abs() <= 2.0
    }

    /// The round's jump lattice (the jib) as a line the camera keeps beside, if the jump spot
    /// is in one.
    fn jump_lattice(&self) -> Option<LatticeLine> {
        let top = self
            .round
            .and_then(|r| r.spec().jump_lattice)
            .and_then(|name| self.scene.piece(name).ok())
            .and_then(|p| p.beam_top())?;
        let (from, to) = (v3(top.from), v3(top.to));
        Some(LatticeLine {
            from,
            dir: to - from,
        })
    }

    /// The side of `line` the camera prefers, as a sign across it: upwind, where a jump that
    /// the wind carries back over the pool goes. None in a wind along the line.
    fn upwind_side(&self, line: &LatticeLine) -> f32 {
        let (Some(round), Some(across)) = (self.round, line.across()) else {
            return 0.0;
        };
        let toward = self.tuning.rounds_wind()[round.index()]
            .toward_deg
            .to_radians();
        let up = -(toward.cos() * across.x + toward.sin() * across.z);
        if up.abs() < 0.3 {
            0.0
        } else {
            up.signum()
        }
    }

    /// How far the jump or fall framing shifts the camera's pivot sideways this tick, looking
    /// along `yaw`. Where the jump spot is inside a lattice (the jib, right above the pool), the
    /// camera keeps to one side of the lattice's line so it sees Troy, the pool and the slab
    /// past the truss: at the jump spot on the upwind side, and in the fall on the side it is
    /// already on, until the camera would sit clear below the lattice.
    fn lattice_side(&self, framing: Framing, yaw: f32) -> Vec3 {
        let Some(line) = self.jump_lattice() else {
            return Vec3::ZERO;
        };
        let c = &self.tuning.camera;
        let feet = v3(self.feet());
        // Only along the lattice's run.
        let run = Vec3::new(line.dir.x, 0.0, line.dir.z);
        let along = (feet - line.from).dot(run.normalize_or_zero());
        if along < -1.0 || along > run.length() + 1.0 {
            return Vec3::ZERO;
        }
        let (pitch_deg, distance, shoulder, lead) = match framing {
            Framing::Jump => (
                c.jump_pitch_deg,
                c.jump_distance_m,
                c.shoulder_m,
                Vec3::ZERO,
            ),
            Framing::Fall => {
                let up = CameraParams::default().pivot_height
                    + c.fall_distance_m * c.fall_pitch_deg.to_radians().sin();
                let clear = lattice::jib_bottom(&self.scene)
                    .is_none_or(|bottom| feet.y + up + camera::FALL_CLEAR_M < bottom);
                if clear {
                    return Vec3::ZERO;
                }
                let drift = self.fall.map_or(Vec3::ZERO, |f| f.velocity);
                let lead = Vec3::new(drift.x, 0.0, drift.z) * c.fall_lead_s;
                (c.fall_pitch_deg, c.fall_distance_m, 0.0, lead)
            }
            Framing::Follow | Framing::Beam => return Vec3::ZERO,
        };
        let rotation = quat_mul(
            Quat::from_axis_angle(UP, yaw),
            Quat::from_axis_angle(Vec3::X, -pitch_deg.to_radians()),
        );
        let (back, right) = (rotation.rotate(Vec3::Z), rotation.rotate(Vec3::X));
        let boom = right * shoulder + back * distance + lead;
        let upwind = self.upwind_side(&line);
        // In the fall the camera stays on the side it is on, so it never crosses the lattice.
        let prefer = match (framing, self.camera_view()) {
            (Framing::Fall, Some(view)) => {
                let now = line.offset(v3(view.position));
                if now.abs() >= 0.5 * c.jump_side_m {
                    now.signum()
                } else {
                    upwind
                }
            }
            _ => upwind,
        };
        camera::lattice_side(
            feet,
            Vec3::new(boom.x, 0.0, boom.z),
            line,
            c.jump_side_m,
            prefer,
        )
    }

    /// How far the jump framing lifts the camera's pivot this tick, looking along `yaw` with the
    /// pivot shifted by `side`: enough that the camera sits the tuned height above Troy even
    /// where a wall right behind him stops its boom, and never into anything overhead.
    fn jump_rise(&self, yaw: f32, side: Vec3) -> f32 {
        let (Some(query), Some(rig)) = (self.query(), self.world.get::<CameraRig>(self.controller))
        else {
            return 0.0;
        };
        let c = &self.tuning.camera;
        let mut filter = QueryFilter::default().layers(rig.params.collision_layers);
        if let Some(body) = self.body_of(self.troy) {
            filter = filter.exclude_body(body);
        }
        let rotation = quat_mul(
            Quat::from_axis_angle(UP, yaw),
            Quat::from_axis_angle(Vec3::X, -c.jump_pitch_deg.to_radians()),
        );
        let (back, right) = (rotation.rotate(Vec3::Z), rotation.rotate(Vec3::X));
        let ball = ShapeRef::sphere(rig.params.collision_radius);
        let reach = |from: WorldPos, dir: Vec3, dist: f32| {
            query
                .sweep(&ball, from, Quat::IDENTITY, dir, dist, &filter)
                .map_or(dist, |h| h.distance.clamp(0.0, dist))
        };
        // Where Troy will be when the rig runs, after this tick's movement.
        let step = self.movement().map_or(Vec3::ZERO, |m| {
            Vec3::new(m.velocity.x, 0.0, m.velocity.z) * self.dt
        });
        let pivot = self
            .feet()
            .offset(step + side + UP * CameraParams::default().pivot_height);
        let shoulder = pivot.offset(right * reach(pivot, right, c.shoulder_m));
        let boom = reach(shoulder, back, c.jump_distance_m);
        let headroom = reach(pivot, UP, c.jump_height_m + JUMP_HEADROOM_M);
        camera::jump_rise(c.jump_height_m, boom, back.y, headroom)
    }

    fn query(&self) -> Option<Arc<SceneQuery>> {
        self.world.resource::<PhysicsWorld>().map(|p| p.query())
    }

    fn body_of(&self, e: Entity) -> Option<BodyHandle> {
        self.world.resource::<PhysicsWorld>()?.body_of(e)
    }

    fn solid_filter(&self) -> QueryFilter {
        let mut f = QueryFilter::default();
        if let Some(b) = self.body_of(self.troy) {
            f = f.exclude_body(b);
        }
        f
    }

    fn set_feet(&mut self, feet: WorldPos) {
        let rotation = self
            .world
            .get::<WorldTransform>(self.troy)
            .map_or(Quat::IDENTITY, |t| t.rotation);
        let _ = self.world.insert(
            self.troy,
            WorldTransform {
                position: feet,
                rotation,
            },
        );
    }

    /// The game moves Troy: the engine's movement leaves him be.
    fn hold(&mut self, feet: WorldPos, velocity: Vec3) {
        if let Some(m) = self.world.get_mut::<CharacterMovement>(self.troy) {
            m.mode = MovementMode::External;
            m.velocity = velocity;
            m.grounded = false;
            m.ladder = None;
            m.wall = None;
            m.mantle = None;
            m.hanging = false;
        }
        self.set_feet(feet);
    }

    /// Hands Troy back to the engine, falling with `velocity` (he lands next tick on ground).
    fn release(&mut self, feet: WorldPos, velocity: Vec3) {
        if let Some(m) = self.world.get_mut::<CharacterMovement>(self.troy) {
            m.mode = MovementMode::Falling;
            m.velocity = velocity;
        }
        self.set_feet(feet);
    }

    /// Teleports Troy, standing, facing `yaw`.
    fn place(&mut self, feet: WorldPos, yaw: f32) {
        let params = self.params();
        if let Some(m) = self.world.get_mut::<CharacterMovement>(self.troy) {
            m.reset(&params, yaw);
        }
        let _ = self.world.insert(
            self.troy,
            WorldTransform {
                position: feet,
                rotation: Quat::from_axis_angle(UP, yaw),
            },
        );
    }

    /// Where Troy stands in the hoist cage: the cage marker at the cage floor's height.
    pub fn cage_feet(&self) -> WorldPos {
        let c = self
            .scene
            .marker("hoist.cage")
            .map_or([0.0, 0.0, 2.1], |m| m.pos);
        pos([c[0], self.cage_y + 0.01, c[2]])
    }

    fn checkpoint_point(&self, id: u32) -> Option<(WorldPos, f32)> {
        self.scene
            .pieces
            .iter()
            .filter_map(|p| p.checkpoint)
            .find(|c| c.id == id)
            .map(|c| (pos(c.respawn), yaw_rad(c.yaw_deg)))
    }

    /// Requests a save of progress through the saves service.
    pub fn save_progress(&mut self) {
        if let Some(saves) = self.world.resource_mut::<Saves>() {
            saves.request_save(PROFILE_SLOT, SaveKind::Manual);
        }
    }

    /// Writes progress now.
    pub fn save_progress_now(&self) -> Result<(), SessionError> {
        Saves::save_now(&self.world, PROFILE_SLOT, SaveKind::Manual)?;
        Ok(())
    }

    /// Reads progress from the profile save.
    pub fn load_progress(&mut self) -> Result<(), SessionError> {
        Saves::load_now(&mut self.world, PROFILE_SLOT)?;
        Ok(())
    }

    /// Starts `round` from the hoist or from its checkpoint.
    pub fn start_round(&mut self, round: Round, start: Start) -> Result<(), SessionError> {
        if !self.progress().is_unlocked(round) {
            return Err(SessionError::Locked(round));
        }
        let spec = round.spec();
        self.round = Some(round);
        self.paused = false;
        self.wind = round_field(&self.tuning, round, self.seed)?;
        self.gusts.clear();
        let rw = self.tuning.rounds_wind()[round.index()].clone();
        let ctx = &mut self.scripts.ctx;
        ctx.round = Some(round);
        ctx.gust_max = rw.gust_max;
        ctx.gust_every_min_s = rw.gust_every_min_s;
        ctx.gust_every_max_s = rw.gust_every_max_s;
        ctx.ten_at = self.tuning.score.ten_at;
        self.scripts.raise(ROUND_START);
        self.loaded.place_mover(
            &mut self.world,
            "trolley",
            Vec3::new(spec.trolley_offset_x as f32, 0.0, 0.0),
        );
        self.crowd.populate(round, &self.tuning);
        self.card = None;
        self.cards.clear();
        self.stats = RoundStats {
            start_tick: self.tick,
            ..RoundStats::default()
        };
        self.fall = None;
        self.beam = None;
        self.assist = None;
        self.slab_tick = None;
        self.respawning = false;
        self.new_best = false;
        let landing = self.scene.marker(spec.landing_marker)?.clone();
        self.cage_target = landing.pos[1];
        match start {
            Start::Hoist => {
                self.cage_y = 0.0;
                self.checkpoint_reached = false;
                let _ = self.world.insert(
                    self.troy,
                    RespawnPoint {
                        position: pos(landing.pos),
                        yaw: yaw_rad(landing.yaw_deg),
                        checkpoint: None,
                    },
                );
                let cage = self.scene.marker("hoist.cage")?.clone();
                self.place(self.cage_feet(), yaw_rad(cage.yaw_deg));
                self.hold(self.cage_feet(), Vec3::ZERO);
                self.phase = Phase::InCage;
            }
            Start::Checkpoint => {
                self.cage_y = self.cage_target;
                let (at, yaw) = self.checkpoint_point(spec.checkpoint).ok_or_else(|| {
                    SceneError::MissingPiece(format!("checkpoint {}", spec.checkpoint))
                })?;
                let _ = self.world.insert(
                    self.troy,
                    RespawnPoint {
                        position: at,
                        yaw,
                        checkpoint: Some(spec.checkpoint),
                    },
                );
                self.place(at.offset(UP * 0.02), yaw);
                self.checkpoint_reached = true;
                self.stats.checkpoint_tick = Some(self.tick);
                self.phase = Phase::Walking;
            }
        }
        self.loaded.place_mover(
            &mut self.world,
            "hoist",
            Vec3::new(0.0, self.cage_y as f32, 0.0),
        );
        self.events.push(GameEvent::RoundStarted(round));
        Ok(())
    }

    /// Leaves the round for round select.
    pub fn quit_round(&mut self) {
        self.round = None;
        self.phase = Phase::Over;
        self.paused = false;
        self.fall = None;
        self.gusts.clear();
        self.scripts.ctx.round = None;
    }

    fn apply_command(&mut self, cmd: ScriptCommand, now: f64) {
        match cmd {
            ScriptCommand::Gust { strength } => {
                let live = self.round.is_some()
                    && !matches!(self.phase, Phase::Over | Phase::Landed { .. });
                if live {
                    self.gusts.raise(now, strength, &self.tuning);
                }
            }
            ScriptCommand::Unlock(r) => {
                let was = self.progress().is_unlocked(r);
                if let Some(p) = self.progress_mut() {
                    p.unlock(r);
                }
                if !was {
                    self.events.push(GameEvent::Unlocked(r));
                }
                self.save_progress();
            }
            ScriptCommand::Finish => {
                if let Some(p) = self.progress_mut() {
                    p.finished = true;
                }
                self.events.push(GameEvent::Finished);
                self.save_progress();
            }
            ScriptCommand::CallTen => self.events.push(GameEvent::CallTen),
            ScriptCommand::CrowdCheer => self.events.push(GameEvent::CrowdCheer),
            ScriptCommand::LachieLine => {
                self.subtitle = Some((LACHIE_LINE.0.into(), LACHIE_LINE.1.into(), 4.0));
                self.events.push(GameEvent::Subtitle {
                    speaker: LACHIE_LINE.0.into(),
                    line: LACHIE_LINE.1.into(),
                });
            }
        }
    }

    /// The surface under Troy's centre, within `reach` below the feet.
    fn ground_under(&self, query: &SceneQuery, feet: WorldPos, reach: f32) -> Option<(f32, u32)> {
        let start = feet.offset(UP * 0.3);
        query
            .raycast(
                &Ray::new(start, Vec3::new(0.0, -1.0, 0.0), reach + 0.3),
                &self.solid_filter(),
            )
            .map(|h| (h.distance - 0.3, h.user_tag))
    }

    /// Ladder anchors and mast faces within reach, for Interact.
    fn grab_target(&self, feet: WorldPos) -> Option<(WorldPos, Vec3)> {
        let reach = f64::from(self.tuning.moves.grab_reach_m);
        let p = self.params();
        let mut best: Option<(f64, WorldPos, Vec3)> = None;
        for piece in &self.scene.pieces {
            let Some((min, max)) = piece.box_bounds() else {
                continue;
            };
            match piece.surface {
                Surface::Ladder => {
                    if (feet.0.y - min.0.y).abs() > 1.0 {
                        continue;
                    }
                    let rot = Quat::from_axis_angle(UP, yaw_rad(piece.yaw_deg));
                    let out = rot.rotate(Vec3::Z);
                    let half_z = (max.0.z - min.0.z) * 0.5;
                    let c = pos([
                        (min.0.x + max.0.x) * 0.5,
                        feet.0.y,
                        (min.0.z + max.0.z) * 0.5,
                    ]);
                    let anchor = c.offset(out * (half_z as f32 + p.radius + p.skin));
                    let d = anchor.distance(feet);
                    if d <= reach + f64::from(p.radius) && best.is_none_or(|b| d < b.0) {
                        best = Some((d, anchor, out * -1.0));
                    }
                }
                Surface::Mast => {
                    if feet.0.y < min.0.y || feet.0.y > max.0.y {
                        continue;
                    }
                    let cx = feet.0.x.clamp(min.0.x, max.0.x);
                    let cz = feet.0.z.clamp(min.0.z, max.0.z);
                    let near = pos([cx, feet.0.y, cz]);
                    let d = near.distance(feet) - f64::from(p.radius);
                    if d <= reach && best.is_none_or(|b| d < b.0) {
                        let dir = near.relative_to(feet).normalize_or_zero();
                        best = Some((d, feet, dir));
                    }
                }
                _ => {}
            }
        }
        best.map(|(_, at, into)| (at, into))
    }

    /// Runs one fixed tick with this input.
    pub fn step(&mut self, input: SpdInput) {
        self.events.clear();
        let prev = self.prev_input;
        self.prev_input = input;
        let in_round = self.round.is_some() && !matches!(self.phase, Phase::Over);
        if input.pause && !prev.pause && in_round {
            self.paused = !self.paused;
            self.events.push(if self.paused {
                GameEvent::Paused
            } else {
                GameEvent::Resumed
            });
        }
        if self.paused {
            return;
        }
        let dt = self.dt;
        let now = self.time_s();
        let (cmds, faults) = self.scripts.tick(self.tick, f64::from(dt), &self.wind);
        self.faults.extend(faults);
        for c in cmds {
            self.apply_command(c, now);
        }
        let news = self
            .gusts
            .update(now, now - f64::from(dt), &mut self.wind, &self.tuning);
        if news.warned {
            self.events.push(GameEvent::GustWarning);
        }
        if news.started {
            self.events.push(GameEvent::GustStarted);
        }
        let feet = self.feet();
        let wind = wind_at(&self.wind, feet.offset(UP), now);
        self.troy_wind = wind;
        let mut intent = MoveIntent {
            look_yaw: input.look_yaw,
            look_pitch: input.look_pitch,
            ..MoveIntent::default()
        };
        let mut root = Vec3::ZERO;
        let jump_pressed = input.jump && !prev.jump;
        let interact_pressed = input.interact && !prev.interact;
        match self.phase {
            Phase::InCage => {
                self.hold(self.cage_feet(), Vec3::ZERO);
                if interact_pressed {
                    self.phase = Phase::Riding;
                    self.events.push(GameEvent::HoistStarted);
                }
            }
            Phase::Riding => {
                let fast =
                    input.interact && self.round.is_some_and(|r| self.progress().landed_once(r));
                let speed = self.tuning.hoist.speed_m_s
                    * if fast {
                        self.tuning.hoist.fast_scale
                    } else {
                        1.0
                    };
                self.cage_y = (self.cage_y + f64::from(speed * dt)).min(self.cage_target);
                self.loaded.place_mover(
                    &mut self.world,
                    "hoist",
                    Vec3::new(0.0, self.cage_y as f32, 0.0),
                );
                if self.cage_y >= self.cage_target {
                    self.events.push(GameEvent::HoistStopped);
                    self.phase = Phase::Climbing;
                    self.release(self.cage_feet(), Vec3::ZERO);
                } else {
                    self.hold(self.cage_feet(), Vec3::new(0.0, speed, 0.0));
                }
            }
            Phase::Climbing | Phase::Walking => {
                let t = &self.tuning;
                let mut stick = curve_stick(input.stick, t.stick_exponent());
                intent.sprint = input.sprint;
                intent.crouch = input.crouch;
                intent.jump = input.jump;
                if let Some(b) = self.beam.and_then(|i| self.scene.pieces[i].beam_top()) {
                    let crouched = self.movement().is_some_and(|m| m.crouched);
                    // The cap is a speed, so a crouched stick reaches it later.
                    let top = if crouched || input.crouch {
                        t.moves.crouch_m_s
                    } else {
                        t.moves.run_m_s
                    };
                    stick = beam_stick(stick, top, &t.beam);
                    intent.sprint = false;
                    root = beam_push(&b, wind, crouched, &t.beam) * dt;
                }
                if interact_pressed && self.movement().is_some_and(|m| m.mode.is_grounded()) {
                    self.assist = self.grab_target(feet).map(|(at, into)| (at, into, 1.0));
                }
                if let Some((at, into, left)) = self.assist {
                    // Walk to the grab point, then push into the ladder or the mast.
                    let to = at.relative_to(feet);
                    let flat = Vec3::new(to.x, 0.0, to.z);
                    let dir = if flat.length() > 0.08 {
                        flat.normalize_or_zero()
                    } else {
                        into
                    };
                    let (s, c) = input.look_yaw.sin_cos();
                    let forward = Vec3::new(-s, 0.0, -c);
                    let right = Vec3::new(c, 0.0, -s);
                    stick = mer_math::Vec2::new(dir.dot(right), dir.dot(forward));
                    let grabbed = self.movement().is_some_and(|m| {
                        matches!(m.mode, MovementMode::Ladder | MovementMode::Climbing)
                    });
                    self.assist = (left > dt && !grabbed).then_some((at, into, left - dt));
                }
                intent.move_axis = stick;
            }
            Phase::CameraBeat => {
                if jump_pressed {
                    self.camera.skip_beat();
                }
                if !self.camera.tick_beat(dt) {
                    self.events.push(GameEvent::CameraBeatEnded);
                    self.phase = if self.checkpoint_reached {
                        Phase::Walking
                    } else {
                        Phase::Climbing
                    };
                }
            }
            Phase::Falling => self.fall_tick(&input, feet, wind),
            Phase::Slabbed { left_s } => {
                let left = left_s - dt;
                if left <= 0.0 {
                    let _ = self.world.insert(self.troy, RespawnRequest);
                    self.respawning = true;
                }
                self.phase = Phase::Slabbed { left_s: left };
            }
            Phase::Landed { left_s } => {
                let left = left_s - dt;
                if left <= 0.0 {
                    self.end_round();
                } else {
                    self.phase = Phase::Landed { left_s: left };
                }
            }
            Phase::Over => {}
        }
        // Camera framing for the rig.
        let framing = match self.phase {
            Phase::Falling => Framing::Fall,
            _ if self.at_jump_spot() => Framing::Jump,
            Phase::Walking | Phase::Climbing if self.beam.is_some() => Framing::Beam,
            _ => Framing::Follow,
        };
        let side = self.lattice_side(framing, input.look_yaw);
        let rise = if framing == Framing::Jump {
            self.jump_rise(input.look_yaw, side)
        } else {
            0.0
        };
        let drift = self.fall.map_or(Vec3::ZERO, |f| f.velocity);
        if let Some(mut rig) = self.world.get::<CameraRig>(self.controller).cloned() {
            if let Some(pitch) =
                self.camera
                    .apply(&mut rig, framing, wind, drift, rise, side, dt, &self.tuning)
            {
                intent.look_pitch = pitch;
            }
            let _ = self.world.insert(self.controller, rig);
        }
        let _ = self.world.insert(self.controller, ControllerInput(intent));
        let _ = self
            .world
            .insert(self.troy, RootMotion { displacement: root });
        let before = self.movement().cloned();
        let before_cp = self
            .world
            .get::<RespawnPoint>(self.troy)
            .and_then(|r| r.checkpoint);
        self.write_round_anim();
        self.world.run_schedule();
        self.after_physics(before, before_cp, jump_pressed);
        self.plant_feet();
        self.crowd.tick(dt, &self.tuning);
        if let Some((_, _, left)) = &mut self.subtitle {
            *left -= dt;
            if *left <= 0.0 {
                self.subtitle = None;
            }
        }
        self.tick += 1;
    }

    fn fall_tick(&mut self, input: &SpdInput, feet: WorldPos, wind: Vec3) {
        let Some(mut state) = self.fall else {
            return;
        };
        let Some(query) = self.query() else {
            return;
        };
        let steer = input.world_stick();
        if steer.length() > 0.3 && self.round == Some(Round::TierOne) {
            if let Some(p) = self.progress_mut() {
                p.taught[2] = true;
            }
        }
        let params = self.params();
        let step = FallStep {
            query: &query,
            params: &params,
            fall: &self.tuning.fall,
            slab_speed: self.tuning.landing.slab_speed_m_s,
            filter: self.solid_filter(),
            dt: self.dt,
        };
        let (at, outcome) = fall_step(
            &step,
            &mut state,
            feet,
            steer,
            input.jump,
            input.crouch,
            wind,
        );
        self.fall = Some(state);
        match outcome {
            FallOutcome::Falling => self.hold(at, state.velocity),
            FallOutcome::Water {
                at,
                velocity,
                tilt_deg,
            } => self.splash(at, velocity, tilt_deg),
            FallOutcome::Slab { at, speed, surface } => self.slab(at, speed, surface),
            FallOutcome::Footing { at } => {
                self.fall = None;
                let v = Vec3::new(state.velocity.x, 0.0, state.velocity.z);
                self.release(at.offset(UP * 0.01), v);
                self.phase = if self.checkpoint_reached {
                    Phase::Walking
                } else {
                    Phase::Climbing
                };
            }
        }
    }

    /// Horizontal distance from `p` to the water's edge (0 inside).
    pub fn miss_distance(&self, p: WorldPos) -> f32 {
        let Ok(Some((min, max))) = self.scene.piece("pool.water").map(|w| w.box_bounds()) else {
            return f32::INFINITY;
        };
        let dx = (min.0.x - p.0.x).max(p.0.x - max.0.x).max(0.0);
        let dz = (min.0.z - p.0.z).max(p.0.z - max.0.z).max(0.0);
        (dx * dx + dz * dz).sqrt() as f32
    }

    fn splash(&mut self, at: WorldPos, velocity: Vec3, tilt_deg: f32) {
        let Some(round) = self.round else { return };
        let card = score_landing(at, velocity, tilt_deg, &self.pool, &self.tuning.score);
        self.fall = None;
        self.hold(at.offset(UP * -1.0), Vec3::ZERO);
        self.card = Some(card);
        self.new_best = self
            .progress_mut()
            .is_some_and(|p| p.record(round, card.score));
        self.cards = self.crowd.judge(&card);
        self.scripts.ctx.score = card.score;
        self.scripts.raise(LANDED);
        self.scripts.raise(ROUND_LANDED);
        self.events.push(GameEvent::Splash(card));
        self.events.push(GameEvent::Cards(self.cards.clone()));
        if self.new_best {
            self.events.push(GameEvent::NewBest(round, card.score));
        }
        self.phase = Phase::Landed {
            left_s: self.tuning.landing.card_s,
        };
        self.save_progress();
    }

    fn slab(&mut self, at: WorldPos, speed: f32, surface: Option<Surface>) {
        self.fall = None;
        self.hold(at, Vec3::ZERO);
        let miss = Miss {
            at,
            distance_m: self.miss_distance(at),
            speed_m_s: speed,
            surface,
        };
        self.stats.slabs += 1;
        self.stats.misses.push(miss);
        self.slab_tick = Some(self.tick);
        self.events.push(GameEvent::Slab(miss));
        self.phase = Phase::Slabbed {
            left_s: self.tuning.landing.slab_hold_s + self.tuning.landing.fade_s,
        };
    }

    fn end_round(&mut self) {
        let Some(round) = self.round else { return };
        let Some(card) = self.card else { return };
        let result = RoundResult {
            round,
            card,
            cards: self.cards.clone(),
            slabs: self.stats.slabs,
            misses: self.stats.misses.clone(),
            time_s: (self.tick - self.stats.start_tick) as f32 * self.dt,
            new_best: self.new_best,
        };
        self.results.push(result.clone());
        self.crowd.relax();
        self.phase = Phase::Over;
        self.events.push(GameEvent::RoundOver(result));
    }

    fn start_fall(&mut self, velocity: Vec3, ignore: Option<BodyHandle>) {
        let mut state = FallState::new(velocity);
        if ignore.is_some() {
            state.ignore = ignore;
            state.ignore_left = self.tuning.beam.slip_grace_s;
        }
        self.fall = Some(state);
        self.beam = None;
        self.assist = None;
        let feet = self.feet();
        self.hold(feet, velocity);
        self.phase = Phase::Falling;
        self.stats.falls += 1;
        self.crowd.watch();
        self.events.push(GameEvent::FallStarted);
    }

    fn after_physics(
        &mut self,
        before: Option<CharacterMovement>,
        before_cp: Option<u32>,
        jump_pressed: bool,
    ) {
        if self.respawning {
            self.respawning = false;
            let checkpoint = self
                .world
                .get::<RespawnPoint>(self.troy)
                .and_then(|r| r.checkpoint);
            let after_s = self
                .slab_tick
                .map_or(0.0, |t| (self.tick + 1 - t) as f32 * self.dt);
            self.phase = if self.checkpoint_reached {
                Phase::Walking
            } else {
                Phase::Climbing
            };
            self.events.push(GameEvent::Respawned {
                checkpoint,
                after_s,
            });
            return;
        }
        let Some(round) = self.round else { return };
        if !matches!(
            self.phase,
            Phase::Climbing | Phase::Walking | Phase::CameraBeat
        ) {
            return;
        }
        let Some(m) = self.movement().cloned() else {
            return;
        };
        let feet = self.feet();
        let spec = round.spec();
        // The round's checkpoint.
        let cp = self
            .world
            .get::<RespawnPoint>(self.troy)
            .and_then(|r| r.checkpoint);
        if cp != before_cp && cp == Some(spec.checkpoint) && !self.checkpoint_reached {
            self.checkpoint_reached = true;
            self.stats.checkpoint_tick = Some(self.tick);
            self.events
                .push(GameEvent::CheckpointReached(spec.checkpoint));
            if self.phase == Phase::Climbing {
                self.phase = Phase::Walking;
            }
        }
        // The camera beat at the top of tier three's ladder.
        if spec.camera_beat
            && self.phase != Phase::CameraBeat
            && m.mode.is_grounded()
            && feet.0.y > 167.9
            && !self.camera.beat_played
            && self.camera.start_beat()
        {
            self.phase = Phase::CameraBeat;
            self.events.push(GameEvent::CameraBeatStarted);
        }
        let was = before.as_ref();
        let grabbed =
            m.mode == MovementMode::Ladder && was.is_some_and(|b| b.mode != MovementMode::Ladder);
        if grabbed && round == Round::TierOne {
            if let Some(p) = self.progress_mut() {
                p.taught[0] = true;
            }
        }
        if m.hanging && !was.is_some_and(|b| b.hanging) {
            self.stats.hangs += 1;
            self.events.push(GameEvent::Hanging);
        }
        let was_grounded = was.is_some_and(|b| b.mode.is_grounded());
        if was_grounded && m.mode == MovementMode::Falling && m.velocity.y > 0.5 && jump_pressed {
            self.events.push(GameEvent::Jumped);
            if let Some(p) = self.progress_mut() {
                p.taught[1] = true;
            }
        }
        let Some(query) = self.query() else { return };
        // Footsteps and rungs.
        let moved = before
            .as_ref()
            .map_or(0.0, |_| m.velocity.length() * self.dt);
        if m.mode.is_grounded() {
            self.stride += Vec3::new(m.velocity.x, 0.0, m.velocity.z).length() * self.dt;
            if self.stride >= STRIDE_M {
                self.stride = 0.0;
                let surface = self
                    .ground_under(&query, feet, 0.5)
                    .and_then(|(_, tag)| hit_surface(tag))
                    .unwrap_or(Surface::Slab);
                self.events.push(GameEvent::Footstep(surface));
            }
        } else if matches!(m.mode, MovementMode::Ladder | MovementMode::Climbing) {
            self.rung += moved;
            if self.rung >= RUNG_M {
                self.rung = 0.0;
                self.events.push(GameEvent::LadderRung);
            }
        }
        // The beam walk.
        if m.mode.is_grounded() {
            let under = self.ground_under(&query, feet, 0.6);
            let under_index = under.and_then(|(_, tag)| piece_index(tag));
            let under_beam = under_index.filter(|i| {
                self.scene.pieces.get(*i).is_some_and(|p| {
                    p.surface == Surface::Beam
                        && p.beam_top().is_some_and(|b| {
                            let s = b.station(feet);
                            s >= 0.0 && s <= b.length()
                        })
                })
            });
            match self.beam {
                Some(i) => {
                    let Some(top) = self.scene.pieces[i].beam_top() else {
                        self.beam = None;
                        return;
                    };
                    let s = top.station(feet);
                    let on_span = s >= 0.0 && s <= top.length();
                    if on_span && top.offset(feet).abs() > top.half_width {
                        let push = beam_push(&top, self.troy_wind, m.crouched, &self.tuning.beam);
                        let body = self.loaded.entities.get(i).and_then(|e| self.body_of(*e));
                        self.events.push(GameEvent::FellOffBeam);
                        self.start_fall(m.velocity + push, body);
                        return;
                    }
                    if !on_span && under_beam != Some(i) {
                        self.beam = under_beam;
                        if self.beam.is_none() {
                            self.events.push(GameEvent::OffBeam);
                        }
                    }
                }
                None => {
                    if let Some(i) = under_beam {
                        self.beam = Some(i);
                        self.events.push(GameEvent::OnBeam);
                    }
                }
            }
        } else if m.mode != MovementMode::Falling && self.beam.is_some() {
            self.beam = None;
            self.events.push(GameEvent::OffBeam);
        }
        // A real fall: the game takes over once the ground is far below.
        if m.mode == MovementMode::Falling && self.phase != Phase::CameraBeat {
            let reach = self.tuning.fall.takeover_height_m;
            if self.ground_under(&query, feet, reach).is_none() {
                self.start_fall(m.velocity, None);
            }
        }
    }
}

/// A world position as a render-space vector.
fn v3(p: WorldPos) -> Vec3 {
    Vec3::new(p.0.x as f32, p.0.y as f32, p.0.z as f32)
}
