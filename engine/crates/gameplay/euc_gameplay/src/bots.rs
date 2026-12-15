//! Bots and NPC brains through the player path (BEH-04): a brain's [`BrainActions`] on a pawn
//! become the same [`ControllerInput`] a player's device makes, so a bot moves and fires exactly
//! as a player does. Damage to a perceiving pawn becomes a perception stimulus.
//!
//! Brains live on the pawn. `gameplay.bot_controllers` runs before `gameplay.controllers` and
//! acts on the actions the brain wrote last tick; behaviour's perceive and decide run later in
//! the tick, so outcomes and new actions reach the next one.

use euc_behavior::{
    ActionOutcome, ActionResult, BehaviorPlugin, BrainActions, BrainLibrary, Perception, Stimulus,
    StimulusKind,
};
use euc_ecs::{Component, Entity, SystemDesc, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::WorldTransform;

use crate::{
    ControllerInput, ControllerKind, Damaged, MoveIntent, PawnActions, PawnCommand,
    PlayerController, CONTROLLERS, GAMEPLAY_ACCESS,
};

/// The bot controller system.
pub const BOT_CONTROLLERS: &str = "gameplay.bot_controllers";

/// Keeps each bot pawn's perception eye at the pawn's eye before behaviour perceives (GAME-27).
pub const BOT_EYES: &str = "gameplay.bot_eyes";

/// Ticks without progress before a move request reports [`ActionResult::Blocked`].
pub const BLOCKED_TICKS: u32 = 45;

/// A brain-driven pawn's steering state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BotSteering {
    /// The goal a `Reached` was last reported for, so it is reported once.
    pub reached: Option<WorldPos>,
    pub last_pos: Option<WorldPos>,
    pub stuck_ticks: u32,
}

impl Component for BotSteering {}

/// How far the held weapon's recoil has turned shots off the view, in degrees, written each tick
/// by the weapon. A player's hand pulls against it; a bot's controller pulls against the share
/// its brain asks for (`BrainActions::recoil_comp`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewKick {
    /// Up from the view.
    pub pitch_deg: f32,
    /// To the left of the view.
    pub yaw_deg: f32,
}

impl Component for ViewKick {}

/// `v` turned by `radians` about the unit `axis`.
fn rotate(v: Vec3, axis: Vec3, radians: f32) -> Vec3 {
    let (s, c) = (euc_math::det::sin(radians), euc_math::det::cos(radians));
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

/// The view to hold so shots kicked by `kick` (scaled by `share`) land along `want`.
pub fn pull_against(want: Vec3, kick: ViewKick, share: f32) -> Vec3 {
    let want = want.normalize_or_zero();
    if want == Vec3::ZERO || share <= 0.0 {
        return want;
    }
    let up = if want.y.abs() > 0.999 {
        Vec3::new(0.0, 0.0, -1.0)
    } else {
        Vec3::UP
    };
    let right = want.cross(up).normalize_or_zero();
    let true_up = right.cross(want).normalize_or_zero();
    let s = share.min(1.0);
    let yawed = rotate(want, true_up, (kick.yaw_deg * s).to_radians());
    rotate(yawed, right, -(kick.pitch_deg * s).to_radians()).normalize_or_zero()
}

/// Installs behaviour (if it is not yet) and `gameplay.bot_controllers`.
#[derive(Clone, Copy, Debug, Default)]
pub struct BotsPlugin;

impl BotsPlugin {
    pub fn install(&self, world: &mut World) {
        if world.resource::<BrainLibrary>().is_none() {
            BehaviorPlugin.install(world);
        }
        world.add_system_before(
            CONTROLLERS,
            SystemDesc {
                name: BOT_CONTROLLERS,
                reads: &[],
                writes: &[GAMEPLAY_ACCESS],
            },
            run_bot_controllers,
        );
        world.add_system_before(
            euc_behavior::PERCEIVE,
            SystemDesc {
                name: BOT_EYES,
                reads: &[],
                writes: &[GAMEPLAY_ACCESS],
            },
            sync_bot_eyes,
        );
        // Smoke for perception (GAME-32), when `GameplayPlugin` has not added it.
        if !world
            .system_names()
            .any(|n| n == crate::sight::SIGHT_BLOCKERS)
        {
            world.add_system_before(
                euc_behavior::PERCEIVE,
                SystemDesc {
                    name: crate::sight::SIGHT_BLOCKERS,
                    reads: &[],
                    writes: &[GAMEPLAY_ACCESS],
                },
                crate::sight::sight_blockers,
            );
        }
        // Bots steer from last tick's decisions before the controllers; their eyes follow the
        // tick's moves before perception, and brains decide after it (ECS-12e; the order is
        // `crate::plugin`'s).
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[crate::anim::ROOT_MOTION, BOT_CONTROLLERS, CONTROLLERS],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                BOT_CONTROLLERS,
                crate::sight::SIGHT_BLOCKERS,
                BOT_EYES,
                euc_behavior::PERCEIVE,
            ],
        );
    }
}

/// Behaviour sits below gameplay and cannot read `PawnEye`, so each perceiving pawn's
/// `Perception::eye_height_m` follows [`crate::eye_of`]: a crouched bot sees from its crouched
/// eye. Perceivers that are not pawns keep their own height.
pub fn sync_bot_eyes(world: &mut World) {
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, (euc_ecs::With<Perception>, euc_ecs::With<crate::Pawn>)>()
        .iter(world)
        .collect();
    pawns.sort_by_key(|e| e.to_bits());
    for pawn in pawns {
        let (Some(eye), Some(feet)) = (
            crate::eye_of(world, pawn),
            world.get::<WorldTransform>(pawn).map(|t| t.position),
        ) else {
            continue;
        };
        let height = eye.relative_to(feet).y;
        if let Some(p) = world.get_mut::<Perception>(pawn) {
            p.eye_height_m = height;
        }
    }
}

/// The view direction of an intent.
pub fn view_dir(i: &MoveIntent) -> Vec3 {
    let (sy, cy) = (
        euc_math::det::sin(i.look_yaw),
        euc_math::det::cos(i.look_yaw),
    );
    let (sp, cp) = (
        euc_math::det::sin(i.look_pitch),
        euc_math::det::cos(i.look_pitch),
    );
    Vec3::new(-sy * cp, sp, -cy * cp)
}

/// Every bot and NPC controller writes its pawn's brain actions as controller input.
pub fn run_bot_controllers(world: &mut World) {
    let mut controllers: Vec<(Entity, Entity)> = world
        .query::<Entity>()
        .iter(world)
        .filter_map(|c| {
            let pc = world.get::<PlayerController>(c)?;
            matches!(pc.kind, ControllerKind::Bot | ControllerKind::NpcBrain)
                .then_some((c, pc.pawn?))
        })
        .collect();
    controllers.sort_by_key(|(c, _)| c.to_bits());
    for (controller, pawn) in controllers {
        let Some(actions) = world.get::<BrainActions>(pawn).copied() else {
            continue;
        };
        let Some(pos) = world.get::<WorldTransform>(pawn).map(|t| t.position) else {
            continue;
        };
        // Aim from the pawn's one eye, the one its shots leave (GAME-26). Perception's sight eye
        // is its own (GAME-27).
        let eye = crate::eye_of(world, pawn).unwrap_or(pos);
        let mut steer = world.get::<BotSteering>(pawn).copied().unwrap_or_default();
        let mut move_dir = Vec3::ZERO;
        if let Some(goal) = actions.move_to {
            let to = goal.relative_to(pos);
            let flat = Vec3::new(to.x, 0.0, to.z);
            if flat.length() <= actions.arrive_m.max(0.05) {
                if steer.reached != Some(goal) {
                    steer.reached = Some(goal);
                    world.send_event(ActionOutcome {
                        entity: pawn,
                        result: ActionResult::Reached,
                    });
                }
                steer.stuck_ticks = 0;
            } else {
                steer.reached = None;
                move_dir = flat.normalize_or_zero();
                let moved = steer.last_pos.map_or(1.0, |l| pos.relative_to(l).length());
                steer.stuck_ticks = if moved < 0.01 {
                    steer.stuck_ticks + 1
                } else {
                    0
                };
                if steer.stuck_ticks == BLOCKED_TICKS {
                    world.send_event(ActionOutcome {
                        entity: pawn,
                        result: ActionResult::Blocked,
                    });
                }
            }
        } else {
            steer.reached = None;
            steer.stuck_ticks = 0;
        }
        steer.last_pos = Some(pos);
        // Look where the brain asks, else where it walks.
        let kick = world.get::<ViewKick>(pawn).copied().unwrap_or_default();
        let look_at = match actions.look_at {
            // Look so the aim line passes through the point: from the shoulder for a pawn
            // with an aim rig, so its converged shot lands there too.
            Some(p) => {
                let (yaw, pitch) = crate::look_angles_to(world, pawn, eye, p);
                Some(pull_against(
                    crate::look_dir(yaw, pitch),
                    kick,
                    actions.recoil_comp,
                ))
            }
            None if move_dir != Vec3::ZERO => Some(move_dir),
            None => None,
        };
        let current = world
            .get::<ControllerInput>(controller)
            .map(|c| c.0)
            .unwrap_or_default();
        let intent = PawnCommand {
            move_dir,
            look_at,
            jump: actions.jump,
            crouch: actions.crouch,
            sprint: actions.sprint,
            actions: PawnActions {
                fire: actions.fire,
                aim: actions.aim,
                reload: actions.reload,
                use_: actions.use_,
                melee: false,
            },
        }
        .to_intent(&current);
        let _ = world.insert(controller, ControllerInput(intent));
        let _ = world.insert(pawn, steer);
        if let Some(p) = world.get_mut::<Perception>(pawn) {
            p.look_dir = view_dir(&intent);
        }
    }
    // Hurt perceivers notice who hurt them, from last tick's damage.
    for d in world.read_events::<Damaged>() {
        if world.get::<Perception>(d.target).is_none() {
            continue;
        }
        let Some(by) = d.instigator else {
            continue;
        };
        let Some(at) = world.get::<WorldTransform>(by).map(|t| t.position) else {
            continue;
        };
        world.send_event(Stimulus {
            kind: StimulusKind::Damage,
            pos: at.offset(Vec3::new(0.0, 1.5, 0.0)),
            radius_m: 0.0,
            instigator: Some(by),
            target: Some(d.target),
        });
    }
}
