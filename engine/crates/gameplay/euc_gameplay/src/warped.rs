//! Warped moves (ANIM-24): vaults, mantles and door approaches played as root-motion montages
//! bent onto a target by `euc_animation`'s [`MotionWarp`] (ANIM-09), so the body's motion and
//! the capsule's agree.
//!
//! A warped move owns its pawn the way [`MovementMode::External`] says: while it runs the pawn
//! is `External`, and [`WARPED_MOVES`] moves it by its root motion each tick, collision-checked
//! at the free settings (no gravity, no ground snap), so the montage's arc is the pawn's path.
//! The move ends when its montage stops playing, when the motion is blocked (the montage is
//! stopped), or when something else takes the pawn (a respawn changes its mode); it hands the
//! pawn back `Falling`, with a vault's exit velocity, and sends [`WarpedMoveEnded`].
//!
//! - **Vaults and mantles.** A pawn with [`TraversalMontages`] whose movement step has just
//!   planned a vault or mantle ([`crate::Mantle`]) gets a warped move to the plan's landing point
//!   ([`WARPED_STARTS`], straight after `gameplay.movement`). When the warp cannot be placed
//!   ([`WarpRefusal`]) the pawn keeps the planned path, as a pawn without montages does.
//! - **Uses.** An `Interactable` with a [`WarpedUse`] is approached first: the use starts a
//!   warped move to a point in front of its handle, facing it, and acts on the montage's cue
//!   (see [`crate::InteractOutcome::Approaching`]).
//!
//! A game can start its own with [`start_warped_move`]. Predicted pawns are refused: warps on
//! them are ANIM-26. Everything here runs on the fixed tick in entity order; angles go through
//! `euc_math::det`.

use euc_animation::{
    AnimExternalStep, AnimGraphInstance, AnimNotifies, AnimNotify, MotionWarp, WarpTarget,
};
use euc_ecs::{Component, Entity, Event, World};
use euc_math::{det, Vec3, WorldPos};
use euc_physics::{move_and_slide, serde_math, PhysicsWorld, QueryFilter, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::{
    CharacterMovement, ExternalStep, InteractOutcome, Interacted, MovementMode, MovementParams,
    RootMotion,
};

/// Moves warped pawns by their root motion and ends their moves. After `gameplay.root_motion`,
/// before `gameplay.movement`.
pub const WARPED_MOVES: &str = "gameplay.warped_moves";
/// Turns a vault or mantle the movement step has just planned into a warped move. After
/// `gameplay.movement`, before `physics.pose_colliders`.
pub const WARPED_STARTS: &str = "gameplay.warped_starts";

/// A root-motion montage on the pawn's graph, and the window of its clip a warp bends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpedMontage {
    /// The montage's name in the pawn's graph. It must have root motion.
    pub montage: String,
    /// Clip seconds: the warp starts at the first and lands on its target at the second.
    pub window_s: [f32; 2],
    /// Most the window's level motion is stretched to reach the target, and `1 / max_scale`
    /// most it is shrunk. A target outside that is refused. 4 by default, as `MotionWarp`'s.
    #[serde(default = "default_max_scale")]
    pub max_scale: f32,
    /// A move that loses more than this (metres, summed over its ticks) of its root motion to
    /// collision is blocked: the montage stops and the move ends. 0.02 by default.
    #[serde(default = "default_block_tolerance")]
    pub block_tolerance_m: f32,
}

fn default_max_scale() -> f32 {
    4.0
}

fn default_block_tolerance() -> f32 {
    0.02
}

impl WarpedMontage {
    pub fn new(montage: impl Into<String>, window_s: [f32; 2]) -> Self {
        Self {
            montage: montage.into(),
            window_s,
            max_scale: default_max_scale(),
            block_tolerance_m: default_block_tolerance(),
        }
    }
}

/// The montages a pawn vaults and mantles with. Without one (or without the matching entry)
/// the pawn follows the planned path. The warp lands the window's end on the path's landing
/// point ([`crate::Mantle::to`]), facing the way the pawn vaulted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TraversalMontages {
    /// Over an obstacle ([`crate::Mantle::vault`]).
    #[serde(default)]
    pub vault: Option<WarpedMontage>,
    /// Onto a ledge, over the top of a climb wall or off the top of a ladder.
    #[serde(default)]
    pub mantle: Option<WarpedMontage>,
}

impl Component for TraversalMontages {}

/// On an `Interactable`: a use is an approach montage first. The pawn is warped to stand
/// `stand_off_m` in front of `handle`, facing it, on the side of the target it came from, and
/// the use acts on the montage's `cue` notify ([`AnimNotify::cue_id`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpedUse {
    pub approach: WarpedMontage,
    /// The handle, in the target's frame. The target's ±Z is its front and back.
    #[serde(with = "serde_math::vec3")]
    pub handle: Vec3,
    /// How far in front of the handle the pawn's feet stop, metres.
    pub stand_off_m: f32,
    pub cue: String,
}

impl Component for WarpedUse {}

/// What a warped move is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WarpedMoveKind {
    Vault,
    Mantle,
    /// An approach to use `target`.
    Use {
        target: Entity,
    },
    /// Started by the game through [`start_warped_move`].
    Other,
    /// Onto a seat of `mount` (ANIM-25, [`crate::start_mount`]). The mount's body is left out of
    /// the move's collision.
    Mount {
        mount: Entity,
    },
    /// Off `mount`, to a free point beside it ([`crate::request_dismount`]). The mount's body is
    /// left out of the move's collision.
    Dismount {
        mount: Entity,
    },
}

/// A warped move in progress, on its pawn. Saved with the pawn: a world loaded mid-move has no
/// montage playing, so the move ends on the first tick and hands the pawn back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpedMove {
    pub kind: WarpedMoveKind,
    pub montage: WarpedMontage,
    /// Where the window's end puts the feet.
    #[serde(with = "serde_math::world_pos")]
    pub target: WorldPos,
    /// The facing it ends with, as `CharacterMovement::facing_yaw`.
    pub yaw: f32,
    /// The velocity the pawn falls on with when the move finishes.
    #[serde(with = "serde_math::vec3")]
    pub exit_velocity: Vec3,
    /// The cue a use acts on.
    #[serde(default)]
    pub cue: Option<String>,
    /// The use has acted.
    #[serde(default)]
    pub cue_fired: bool,
    /// Root motion lost to collision so far, metres.
    #[serde(default)]
    pub lost_m: f32,
}

impl Component for WarpedMove {}

/// How a warped move ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarpedMoveEnd {
    /// Its montage finished.
    Finished,
    /// Something was in the way: the montage was stopped where the pawn stood.
    Blocked,
    /// Something else took the pawn (its mode is no longer `External`).
    Interrupted,
}

/// A warped move ended, with the feet at `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpedMoveEnded {
    pub pawn: Entity,
    pub kind: WarpedMoveKind,
    pub end: WarpedMoveEnd,
    pub at: WorldPos,
}

impl Event for WarpedMoveEnded {}

/// Why [`start_warped_move`] did not start a move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarpRefusal {
    /// No `CharacterMovement` or transform, or a warped move already runs.
    NoPawn,
    /// Stepped by prediction (`ExternalStep` or `AnimExternalStep`): warps on predicted pawns
    /// are ANIM-26.
    Predicted,
    /// No `AnimGraphInstance`.
    NoGraph,
    /// The graph has no such montage, or it has no root motion.
    NoMontage,
    /// The window is empty or outside the clip.
    BadWindow,
    /// The target is beyond what the window's motion can be stretched or shrunk to.
    OutOfScale,
}

/// Where a pawn stands to use `target` by `use_`: the handle, `stand_off_m` out along the
/// target's ±Z on the side of `user_feet`, at the user's feet height; and the facing toward
/// the handle, as a `facing_yaw`.
pub fn use_stand_point(
    target: &WorldTransform,
    use_: &WarpedUse,
    user_feet: WorldPos,
) -> (WorldPos, f32) {
    let handle = target.position.offset(target.rotation.rotate(use_.handle));
    let z = target.rotation.rotate(Vec3::Z);
    let mut out = Vec3::new(z.x, 0.0, z.z).normalize_or_zero();
    if out.length() < 0.5 {
        out = Vec3::Z;
    }
    if user_feet.relative_to(handle).dot(out) < 0.0 {
        out = -out;
    }
    let mut at = handle.offset(out * use_.stand_off_m);
    at.0.y = user_feet.0.y;
    // Facing -out: a pawn faces -Z at yaw 0, so its facing `d` has yaw atan2(-d.x, -d.z).
    (at, det::atan2(out.x, out.z))
}

/// Starts a warped move: plays `montage` on the pawn's graph with a [`MotionWarp`] that lands
/// the window's end on `target` facing `yaw`, and hands the pawn to the warped-move systems
/// (`MovementMode::External`). `exit_velocity` is the pawn's velocity when the move finishes,
/// and `cue` the notify a use acts on.
#[allow(clippy::too_many_arguments)]
pub fn start_warped_move(
    world: &mut World,
    pawn: Entity,
    kind: WarpedMoveKind,
    montage: &WarpedMontage,
    target: WorldPos,
    yaw: f32,
    exit_velocity: Vec3,
    cue: Option<String>,
) -> Result<(), WarpRefusal> {
    if world.get::<WarpedMove>(pawn).is_some() {
        return Err(WarpRefusal::NoPawn);
    }
    let (Some(_), Some(t)) = (
        world.get::<CharacterMovement>(pawn),
        world.get::<WorldTransform>(pawn).copied(),
    ) else {
        return Err(WarpRefusal::NoPawn);
    };
    if world.get::<ExternalStep>(pawn).is_some() || world.get::<AnimExternalStep>(pawn).is_some() {
        return Err(WarpRefusal::Predicted);
    }
    let Some(instance) = world.get::<AnimGraphInstance>(pawn) else {
        return Err(WarpRefusal::NoGraph);
    };
    if instance.is_driven() || instance.is_predicted() {
        return Err(WarpRefusal::Predicted);
    }
    let graph = instance.graph();
    let [w0, w1] = montage.window_s;
    let duration = graph
        .montage_duration(&montage.montage)
        .ok_or(WarpRefusal::NoMontage)?;
    if !(w0.is_finite() && w1.is_finite() && w0 >= 0.0 && w1 > w0 && w1 <= duration + 1e-4) {
        return Err(WarpRefusal::BadWindow);
    }
    let authored = graph
        .montage_root_delta(&montage.montage, w0, w1)
        .ok_or(WarpRefusal::NoMontage)?;
    // The level reach the window's motion can be bent to.
    let need = target.relative_to(t.position);
    let need = (need.x * need.x + need.z * need.z).sqrt();
    let a = authored.translation();
    let have = (a.x * a.x + a.z * a.z).sqrt();
    let max = if montage.max_scale.is_finite() && montage.max_scale >= 1.0 {
        montage.max_scale
    } else {
        1.0
    };
    let fits = if have < 1e-2 {
        need < 1e-2
    } else {
        need <= have * max && need >= have / max
    };
    if !fits {
        return Err(WarpRefusal::OutOfScale);
    }
    let Some(instance) = world.get_mut::<AnimGraphInstance>(pawn) else {
        return Err(WarpRefusal::NoGraph);
    };
    instance
        .play_montage(&montage.montage)
        .map_err(|_| WarpRefusal::NoMontage)?;
    let mut warp = MotionWarp::new(
        montage.montage.clone(),
        montage.window_s,
        WarpTarget {
            position: target,
            yaw: Some(yaw),
        },
    );
    warp.max_scale = max;
    let _ = world.insert(pawn, warp);
    if let Some(m) = world.get_mut::<CharacterMovement>(pawn) {
        m.mode = MovementMode::External;
        m.mode_time = 0.0;
        m.velocity = Vec3::ZERO;
        m.grounded = false;
        m.ground_body = None;
        m.mantle = None;
        m.wall = None;
        m.ladder = None;
        m.hanging = false;
        m.crouched = false;
    }
    if let Some(r) = world.get_mut::<RootMotion>(pawn) {
        *r = RootMotion::default();
    }
    let _ = world.insert(
        pawn,
        WarpedMove {
            kind,
            montage: montage.clone(),
            target,
            yaw,
            exit_velocity,
            cue,
            cue_fired: false,
            lost_m: 0.0,
        },
    );
    Ok(())
}

fn sorted_with<T: Component>(world: &mut World) -> Vec<Entity> {
    let mut ids: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    ids.retain(|e| world.get::<T>(*e).is_some());
    ids.sort_by_key(|e| e.to_bits());
    ids
}

/// `gameplay.warped_starts`: a vault or mantle planned this tick becomes a warped move when the
/// pawn has the montage for it.
pub(crate) fn warped_starts(world: &mut World) {
    for pawn in sorted_with::<TraversalMontages>(world) {
        let Some(m) = world.get::<CharacterMovement>(pawn) else {
            continue;
        };
        let (MovementMode::Mantling, Some(plan)) = (m.mode, m.mantle) else {
            continue;
        };
        // The step that planned it reset the mode's time: only that tick starts a warp.
        if m.mode_time != 0.0 {
            continue;
        }
        let facing = m.facing_yaw;
        let Some(montages) = world.get::<TraversalMontages>(pawn) else {
            continue;
        };
        let (kind, montage) = if plan.vault {
            (WarpedMoveKind::Vault, montages.vault.clone())
        } else {
            (WarpedMoveKind::Mantle, montages.mantle.clone())
        };
        let Some(montage) = montage else {
            continue;
        };
        let Some(t) = world.get::<WorldTransform>(pawn).copied() else {
            continue;
        };
        // Back to where the plan starts: the path's first tick has not been read yet.
        let _ = world.insert(
            pawn,
            WorldTransform {
                position: plan.from,
                ..t
            },
        );
        let started = start_warped_move(
            world,
            pawn,
            kind,
            &montage,
            plan.to,
            facing,
            plan.exit_velocity,
            None,
        );
        if started.is_err() {
            // The path it is: put the pawn back on it.
            let _ = world.insert(pawn, t);
        }
    }
}

fn cue_crossed(world: &World, pawn: Entity, cue: &str) -> bool {
    let id = AnimNotify::cue_id(cue);
    world.get::<AnimNotifies>(pawn).is_some_and(|n| {
        n.0.iter()
            .any(|n| matches!(n, AnimNotify::Generic { id: i } if *i == id))
    })
}

fn stop_montage(world: &mut World, pawn: Entity, montage: &str) {
    if let Some(instance) = world.get_mut::<AnimGraphInstance>(pawn) {
        let slot = instance.graph().montage_slot(montage).map(str::to_string);
        if let Some(slot) = slot {
            let blend = 0.1;
            let _ = instance.stop_montage(&slot, blend);
        }
    }
}

/// `gameplay.warped_moves`: each warped pawn follows its root motion, acts on its cue and ends
/// its move.
pub(crate) fn warped_moves(world: &mut World) {
    let Some(query) = world.resource::<PhysicsWorld>().map(PhysicsWorld::query) else {
        return;
    };
    for pawn in sorted_with::<WarpedMove>(world) {
        let Some(mv) = world.get::<WarpedMove>(pawn).cloned() else {
            continue;
        };
        let (Some(m), Some(t)) = (
            world.get::<CharacterMovement>(pawn).cloned(),
            world.get::<WorldTransform>(pawn).copied(),
        ) else {
            let _ = world.remove::<WarpedMove>(pawn);
            let _ = world.remove::<MotionWarp>(pawn);
            continue;
        };
        if m.mode != MovementMode::External {
            stop_montage(world, pawn, &mv.montage.montage);
            end(
                world,
                pawn,
                &mv,
                WarpedMoveEnd::Interrupted,
                t.position,
                None,
            );
            continue;
        }
        let params = world
            .get::<MovementParams>(pawn)
            .cloned()
            .unwrap_or_default();
        let wanted = world
            .get::<RootMotion>(pawn)
            .map_or(Vec3::ZERO, |r| r.displacement);
        let wanted = if wanted.x.is_finite() && wanted.y.is_finite() && wanted.z.is_finite() {
            wanted
        } else {
            Vec3::ZERO
        };
        if let Some(r) = world.get_mut::<RootMotion>(pawn) {
            // The yaw stays: `gameplay.movement` turns an `External` pawn by it.
            r.displacement = Vec3::ZERO;
        }
        let mut filter = QueryFilter::default();
        if let Some(body) = world
            .resource::<PhysicsWorld>()
            .and_then(|p| p.body_of(pawn))
        {
            filter = filter.exclude_body(body);
        }
        // A rider climbs onto and off its mount through the mount's own collider.
        if let WarpedMoveKind::Mount { mount } | WarpedMoveKind::Dismount { mount } = mv.kind
            && let Some(body) = world
                .resource::<PhysicsWorld>()
                .and_then(|p| p.body_of(mount))
        {
            filter = filter.exclude_body(body);
        }
        let r = move_and_slide(
            &query,
            &params.shape(false),
            t.position,
            wanted,
            &params.free_settings(),
            &filter,
        );
        let _ = world.insert(
            pawn,
            WorldTransform {
                position: r.position,
                ..t
            },
        );
        // A use acts on its cue.
        let mut mv = mv;
        if let (WarpedMoveKind::Use { target }, Some(cue), false) =
            (mv.kind, mv.cue.as_deref(), mv.cue_fired)
            && cue_crossed(world, pawn, cue)
        {
            mv.cue_fired = true;
            let _ = world.insert(pawn, mv.clone());
            let outcome = crate::interaction::act(world, pawn, target);
            world.send_event(Interacted {
                user: pawn,
                target,
                outcome,
            });
        }
        mv.lost_m += (r.displacement - wanted).length();
        let blocked = mv.lost_m > mv.montage.block_tolerance_m.max(0.0);
        let playing = world
            .get::<AnimGraphInstance>(pawn)
            .is_some_and(|i| i.montage_time(&mv.montage.montage).is_some());
        if blocked {
            stop_montage(world, pawn, &mv.montage.montage);
            end(world, pawn, &mv, WarpedMoveEnd::Blocked, r.position, None);
        } else if playing {
            let _ = world.insert(pawn, mv);
        } else {
            end(
                world,
                pawn,
                &mv,
                WarpedMoveEnd::Finished,
                r.position,
                Some(mv.exit_velocity),
            );
        }
    }
}

/// Ends a move: hands the pawn back falling (with `exit` when it finished) and answers a use
/// that has not acted.
fn end(
    world: &mut World,
    pawn: Entity,
    mv: &WarpedMove,
    how: WarpedMoveEnd,
    at: WorldPos,
    exit: Option<Vec3>,
) {
    let _ = world.remove::<WarpedMove>(pawn);
    let _ = world.remove::<MotionWarp>(pawn);
    if let Some(m) = world.get_mut::<CharacterMovement>(pawn)
        && m.mode == MovementMode::External
    {
        m.mode = MovementMode::Falling;
        m.mode_time = 0.0;
        m.velocity = exit.unwrap_or(Vec3::ZERO);
        m.facing_yaw = crate::movement::wrap_angle(m.facing_yaw);
    }
    if let (WarpedMoveKind::Use { target }, false) = (mv.kind, mv.cue_fired) {
        // A finished approach whose montage had no cue still uses; a stopped one does not.
        let outcome = if how == WarpedMoveEnd::Finished {
            crate::interaction::act(world, pawn, target)
        } else {
            InteractOutcome::Refused
        };
        world.send_event(Interacted {
            user: pawn,
            target,
            outcome,
        });
    }
    // A mount seats the rider; a dismount puts its capsule back (ANIM-25).
    if let WarpedMoveKind::Mount { .. } | WarpedMoveKind::Dismount { .. } = mv.kind {
        crate::riding::warped_move_ended(world, pawn, mv.kind, how, at);
    }
    world.send_event(WarpedMoveEnded {
        pawn,
        kind: mv.kind,
        end: how,
        at,
    });
}
