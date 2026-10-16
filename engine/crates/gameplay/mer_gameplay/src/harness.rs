//! Scripted-input harness and greybox builder for movement tests.
//!
//! [`GreyboxBuilder`] spawns static blocks, ladder volumes and checkpoints. [`standard_course`]
//! is the traversal course the crate's tests use. [`TraversalHarness`] runs a full ECS world
//! (physics and gameplay plugins) and feeds a [`Script`] of intents to a pawn, one per tick.

use mer_ecs::{Entity, ExecutorMode, World, WorldDesc};
use mer_math::{DVec3, Quat, Vec2, Vec3, WorldPos};
use mer_physics::{
    Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, SimJobs, WorldTransform,
};

use crate::{
    spawn_player, Checkpoint, ControllerInput, ControllerKind, GameplayError, GameplayPlugin,
    MoveIntent, MovementMode, MovementParams, CharacterMovement, PlayerId, RespawnRules,
};

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Yaw that faces +X, the direction every lane of the standard course runs.
pub const FACE_PLUS_X: f32 = -std::f32::consts::FRAC_PI_2;

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Block {
        min: WorldPos,
        max: WorldPos,
        tag: u32,
    },
    Ladder {
        center: WorldPos,
        half: Vec3,
        yaw: f32,
        tag: u32,
    },
    Checkpoint {
        min: WorldPos,
        max: WorldPos,
        checkpoint: Checkpoint,
    },
}

/// Builds greybox geometry as static ECS colliders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GreyboxBuilder {
    pieces: Vec<Piece>,
}

fn mid(min: WorldPos, max: WorldPos) -> (WorldPos, Vec3) {
    let half = max.relative_to(min) * 0.5;
    (min.offset(half), half)
}

impl GreyboxBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A solid box between two corners. `tag` goes on the collider's `user_tag`.
    pub fn block(mut self, min: WorldPos, max: WorldPos, tag: u32) -> Self {
        self.pieces.push(Piece::Block { min, max, tag });
        self
    }

    /// A ladder volume: a sensor box with local half extents `half`, turned by `yaw` about +Y.
    /// The climber stands on the box's local +Z side.
    pub fn ladder(mut self, center: WorldPos, half: Vec3, yaw: f32, tag: u32) -> Self {
        self.pieces.push(Piece::Ladder {
            center,
            half,
            yaw,
            tag,
        });
        self
    }

    /// A checkpoint trigger volume between two corners.
    pub fn checkpoint(mut self, min: WorldPos, max: WorldPos, checkpoint: Checkpoint) -> Self {
        self.pieces.push(Piece::Checkpoint {
            min,
            max,
            checkpoint,
        });
        self
    }

    /// Spawns every piece and returns the entities in build order.
    pub fn spawn(&self, world: &mut World) -> Vec<Entity> {
        let mut out = Vec::new();
        for piece in &self.pieces {
            let e = world.spawn();
            let (transform, collider) = match piece {
                Piece::Block { min, max, tag } => {
                    let (c, half) = mid(*min, *max);
                    (
                        WorldTransform::at(c),
                        Collider {
                            user_tag: *tag,
                            ..Collider::new(ShapeRef::cuboid(half))
                        },
                    )
                }
                Piece::Ladder {
                    center,
                    half,
                    yaw,
                    tag,
                } => (
                    WorldTransform {
                        position: *center,
                        rotation: Quat::from_axis_angle(Vec3::UP, *yaw),
                    },
                    Collider {
                        user_tag: *tag,
                        ..Collider::sensor(ShapeRef::cuboid(*half))
                    },
                ),
                Piece::Checkpoint {
                    min,
                    max,
                    checkpoint,
                } => {
                    let (c, half) = mid(*min, *max);
                    let _ = world.insert(e, *checkpoint);
                    (
                        WorldTransform::at(c),
                        Collider::sensor(ShapeRef::cuboid(half)),
                    )
                }
            };
            let _ = world.insert(e, transform);
            let _ = world.insert(e, collider);
            out.push(e);
        }
        out
    }
}

/// Start points and features of [`standard_course`]. Every lane starts at x = 0 and runs
/// toward +X; the feature is near x = 10.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Course {
    /// Lane A: a vault box 0.9 m high and 0.6 m deep, from x 9.7 to 10.3.
    pub vault: WorldPos,
    /// Lane B: a climbable wall 20 m tall from x = 10.
    pub tall_wall: WorldPos,
    /// Lane C: a ladder at x 10.5 to 11.0 up the side of a 3 m platform from x = 11.
    pub ladder: WorldPos,
    /// Lane D: a floor gap from x 10 to 12, a checkpoint at x 4.5 to 5.5 and the kill height.
    pub gap: WorldPos,
    /// Lane E: a climbable wall 3 m tall and 1 m deep from x = 10.
    pub short_wall: WorldPos,
    pub checkpoint_id: u32,
    pub checkpoint_respawn: WorldPos,
    pub platform_top: f64,
    pub short_wall_top: f64,
    pub kill_height: f64,
}

/// The standard traversal greybox: floor, vault box, tall climb wall, ladder and platform,
/// floor gap with a checkpoint, and a short wall to climb over.
pub fn standard_course(params: &MovementParams) -> (GreyboxBuilder, Course) {
    let climb = params.climbable_tag;
    let course = Course {
        vault: wp(0.0, 0.0, 0.0),
        tall_wall: wp(0.0, 0.0, 6.0),
        ladder: wp(0.0, 0.0, 12.0),
        gap: wp(0.0, 0.0, -6.0),
        short_wall: wp(0.0, 0.0, 18.0),
        checkpoint_id: 1,
        checkpoint_respawn: wp(5.0, 0.0, -6.0),
        platform_top: 3.0,
        short_wall_top: 3.0,
        kill_height: -10.0,
    };
    let builder = GreyboxBuilder::new()
        // Floor for lanes A, B, C and E.
        .block(wp(-20.0, -1.0, -3.0), wp(40.0, 0.0, 21.0), 0)
        // Floor for lane D, with a gap from x 10 to 12.
        .block(wp(-20.0, -1.0, -9.0), wp(10.0, 0.0, -3.0), 0)
        .block(wp(12.0, -1.0, -9.0), wp(40.0, 0.0, -3.0), 0)
        // Lane A: vault box.
        .block(wp(9.7, 0.0, -2.0), wp(10.3, 0.9, 2.0), 0)
        // Lane B: tall climbable wall.
        .block(wp(10.0, 0.0, 4.0), wp(11.0, 20.0, 8.0), climb)
        // Lane C: platform and ladder; the ladder's +Z side faces -X.
        .block(wp(11.0, 0.0, 10.0), wp(15.0, 3.0, 14.0), 0)
        .ladder(
            wp(10.75, 1.5, 12.0),
            Vec3::new(0.4, 1.5, 0.25),
            FACE_PLUS_X,
            params.ladder_tag,
        )
        // Lane D: checkpoint before the gap.
        .checkpoint(
            wp(4.5, 0.0, -9.0),
            wp(5.5, 2.0, -3.0),
            Checkpoint {
                id: course.checkpoint_id,
                respawn: course.checkpoint_respawn,
                respawn_yaw: FACE_PLUS_X,
            },
        )
        // Lane E: short climbable wall.
        .block(wp(10.0, 0.0, 16.0), wp(11.0, 3.0, 20.0), climb);
    (builder, course)
}

/// Intent helpers for scripts.
impl MoveIntent {
    /// Full forward along `yaw`.
    pub fn forward_at(yaw: f32) -> Self {
        Self {
            move_axis: Vec2::new(0.0, 1.0),
            look_yaw: yaw,
            ..Self::default()
        }
    }

    /// No stick, looking along `yaw`.
    pub fn idle_at(yaw: f32) -> Self {
        Self {
            look_yaw: yaw,
            ..Self::default()
        }
    }

    pub fn with_jump(mut self) -> Self {
        self.jump = true;
        self
    }

    pub fn with_crouch(mut self) -> Self {
        self.crouch = true;
        self
    }

    pub fn with_sprint(mut self) -> Self {
        self.sprint = true;
        self
    }

    /// Stick back: down on ladders and walls.
    pub fn back(mut self) -> Self {
        self.move_axis = Vec2::new(0.0, -1.0);
        self
    }
}

/// A list of intents, each held for some ticks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub steps: Vec<(u32, MoveIntent)>,
}

impl Script {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn hold(mut self, ticks: u32, intent: MoveIntent) -> Self {
        self.steps.push((ticks, intent));
        self
    }

    pub fn ticks(&self) -> u32 {
        self.steps.iter().map(|s| s.0).sum()
    }
}

/// One pawn's state after a tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceSample {
    pub tick: u64,
    pub position: WorldPos,
    pub mode: MovementMode,
    pub velocity: Vec3,
    pub stamina: f32,
    pub hanging: bool,
    pub grounded: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub samples: Vec<TraceSample>,
}

impl Trace {
    pub fn last(&self) -> Option<&TraceSample> {
        self.samples.last()
    }

    /// First tick in a mode.
    pub fn first_in(&self, mode: MovementMode) -> Option<&TraceSample> {
        self.samples.iter().find(|s| s.mode == mode)
    }

    pub fn max_y(&self) -> f64 {
        self.samples
            .iter()
            .map(|s| s.position.0.y)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// FNV-1a over every sample's bits.
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        let mut eat = |bits: u64| {
            for b in bits.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for s in &self.samples {
            eat(s.tick);
            eat(s.position.0.x.to_bits());
            eat(s.position.0.y.to_bits());
            eat(s.position.0.z.to_bits());
            eat(s.mode as u64);
            eat(u64::from(s.velocity.x.to_bits()));
            eat(u64::from(s.velocity.y.to_bits()));
            eat(u64::from(s.velocity.z.to_bits()));
            eat(u64::from(s.stamina.to_bits()));
            eat(u64::from(s.hanging));
        }
        h
    }
}

/// A headless world with physics, gameplay, a greybox and one player.
pub struct TraversalHarness {
    pub world: World,
    pub controller: Entity,
    pub pawn: Entity,
    pub tick: u64,
}

impl TraversalHarness {
    /// Builds the world with `workers` job threads (0 runs jobs inline), spawns `greybox` and a
    /// pawn standing at `feet` facing `yaw`.
    pub fn new(
        workers: usize,
        params: MovementParams,
        greybox: &GreyboxBuilder,
        rules: RespawnRules,
        feet: WorldPos,
        yaw: f32,
    ) -> Result<Self, GameplayError> {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(SimJobs::new(workers));
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .map_err(|e| GameplayError::Physics(e.to_string()))?;
        GameplayPlugin { respawn: rules }.install(&mut world)?;
        greybox.spawn(&mut world);
        let (controller, pawn) = spawn_player(
            &mut world,
            PlayerId(1),
            ControllerKind::Bot,
            params,
            feet,
            yaw,
        )?;
        Ok(Self {
            world,
            controller,
            pawn,
            tick: 0,
        })
    }

    /// The standard course with the pawn at the start of one of its lanes.
    pub fn on_course(
        workers: usize,
        params: MovementParams,
        lane: impl Fn(&Course) -> WorldPos,
    ) -> Result<(Self, Course), GameplayError> {
        let (builder, course) = standard_course(&params);
        let rules = RespawnRules {
            kill_height: course.kill_height,
        };
        let start = lane(&course);
        let harness = Self::new(workers, params, &builder, rules, start, FACE_PLUS_X)?;
        Ok((harness, course))
    }

    /// Adds another player and pawn. Returns `(controller, pawn)`.
    pub fn add_player(
        &mut self,
        player: u64,
        params: MovementParams,
        feet: WorldPos,
        yaw: f32,
    ) -> Result<(Entity, Entity), GameplayError> {
        spawn_player(
            &mut self.world,
            PlayerId(player),
            ControllerKind::Bot,
            params,
            feet,
            yaw,
        )
    }

    pub fn set_input(&mut self, controller: Entity, intent: MoveIntent) {
        let _ = self.world.insert(controller, ControllerInput(intent));
    }

    /// Runs one tick with `intent` on the main controller.
    pub fn step(&mut self, intent: MoveIntent) -> TraceSample {
        self.set_input(self.controller, intent);
        self.world.run_schedule();
        self.tick += 1;
        self.sample(self.pawn)
    }

    pub fn run(&mut self, script: &Script) -> Trace {
        let mut trace = Trace::default();
        for (ticks, intent) in &script.steps {
            for _ in 0..*ticks {
                trace.samples.push(self.step(*intent));
            }
        }
        trace
    }

    pub fn sample(&self, pawn: Entity) -> TraceSample {
        let m = self.world.get::<CharacterMovement>(pawn);
        TraceSample {
            tick: self.tick,
            position: self.position_of(pawn),
            mode: m.map_or(MovementMode::Falling, |m| m.mode),
            velocity: m.map_or(Vec3::ZERO, |m| m.velocity),
            stamina: m.map_or(0.0, |m| m.stamina),
            hanging: m.is_some_and(|m| m.hanging),
            grounded: m.is_some_and(|m| m.grounded),
        }
    }

    pub fn position_of(&self, pawn: Entity) -> WorldPos {
        self.world
            .get::<WorldTransform>(pawn)
            .map_or(WorldPos::ORIGIN, |t| t.position)
    }

    pub fn position(&self) -> WorldPos {
        self.position_of(self.pawn)
    }

    pub fn movement(&self) -> Option<&CharacterMovement> {
        self.world.get::<CharacterMovement>(self.pawn)
    }
}
