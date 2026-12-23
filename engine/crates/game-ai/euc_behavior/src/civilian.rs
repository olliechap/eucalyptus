//! The civilian library (BEH-11): the threat keys a brain's blackboard can declare, the six
//! ambient and panic tasks a neutral civilian is built from (`idle`, `wander`, `notice`, `flee`,
//! `cower` and `call_police`), and the [`CallPolice`] event. Each task writes only
//! [`crate::BrainActions`] and blackboard keys, and reads only the brain's perception memory, its
//! blackboard and its own position, so a civilian reacts only to what it perceived.

use euc_ecs::{Entity, Event};
use euc_math::{det, DVec3, WorldPos};

use crate::{
    ActionResult, Awareness, BbDyn, BbLayout, BbType, BehaviorError, Blackboard, BrainCtx,
    BtStatus, BtTask, BtTaskRegistry, PerceptionMemory, TargetMemory, TaskParams,
};

/// The most threatening remembered target (Entity), written by `think` when the layout declares
/// it; none when the brain remembers nothing.
pub const KEY_THREAT: &str = "threat";
/// That record's awareness, 0 (none or unaware) to 3 (combat) (I32).
pub const KEY_THREAT_LEVEL: &str = "threat_level";
/// That record's last known point (Pos); left as it was when there is no record.
pub const KEY_THREAT_POS: &str = "threat_pos";

/// Sent by `ai.decide` when a think turns [`crate::BrainActions::call_police`] on. It carries
/// only what the caller perceived: `suspect` and `seen_at` come from its own most threatening
/// record. `at` is the caller's position. Population turns it into an incident (POP-07).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CallPolice {
    pub caller: Entity,
    pub at: WorldPos,
    pub suspect: Option<Entity>,
    pub seen_at: Option<WorldPos>,
    pub tick: u64,
}

impl Event for CallPolice {}

/// Refuses a layout that declares a threat key name with another type.
pub(crate) fn check_layout(layout: &BbLayout) -> Result<(), BehaviorError> {
    for (name, ty) in [
        (KEY_THREAT, BbType::Entity),
        (KEY_THREAT_LEVEL, BbType::I32),
        (KEY_THREAT_POS, BbType::Pos),
    ] {
        if let Some(found) = layout.index(name).and_then(|k| layout.ty(k))
            && found != ty
        {
            return Err(BehaviorError::InvalidAsset(format!(
                "blackboard key `{name}` is {found:?}; the threat keys need {ty:?}"
            )));
        }
    }
    Ok(())
}

/// The record the threat keys and the civilian tasks follow.
pub(crate) fn threat(perception: Option<&PerceptionMemory>) -> Option<&TargetMemory> {
    perception.and_then(|p| p.most_threatening(Awareness::Unaware))
}

/// Writes the threat keys the layout declares from the brain's own memory.
pub(crate) fn write_threat_keys(bb: &mut Blackboard, perception: Option<&PerceptionMemory>) {
    let rec = threat(perception);
    let layout = bb.layout().clone();
    if let Some(k) = layout.index(KEY_THREAT) {
        let _ = bb.set_dyn(k, BbDyn::Entity(rec.map(|r| r.target)));
    }
    if let Some(k) = layout.index(KEY_THREAT_LEVEL) {
        let _ = bb.set_dyn(k, BbDyn::I32(rec.map_or(0, |r| r.awareness as i32)));
    }
    if let (Some(k), Some(r)) = (layout.index(KEY_THREAT_POS), rec) {
        let _ = bb.set_dyn(k, BbDyn::Pos(r.last_pos));
    }
}

/// Registers the six civilian tasks.
pub(crate) fn register(r: &mut BtTaskRegistry) {
    r.register("idle", Idle);
    r.register("wander", Wander);
    r.register("notice", Notice);
    r.register("flee", Flee);
    r.register("cower", Cower);
    r.register("call_police", CallPoliceTask);
}

fn stop(ctx: &mut BrainCtx<'_>) {
    ctx.actions.move_to = None;
    ctx.actions.sprint = false;
}

fn ticks(params: &TaskParams, name: &str, default: f64) -> u64 {
    params.num(name).unwrap_or(default).max(0.0) as u64
}

/// The scratch of a timed task: the tick it ends at, plus one so a fresh node reads as unset.
fn until(ctx: &BrainCtx<'_>) -> u64 {
    ctx.scratch.saturating_sub(1)
}

/// `idle { min_ticks, max_ticks }`: stops (no move, no sprint, no crouch) for a number of ticks
/// drawn once in `[min_ticks, max_ticks]`, then succeeds.
struct Idle;

impl BtTask for Idle {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        stop(ctx);
        ctx.actions.crouch = false;
        let lo = ticks(params, "min_ticks", 60.0).min(u64::from(u32::MAX - 1)) as u32;
        let hi = (ticks(params, "max_ticks", 240.0).min(u64::from(u32::MAX - 1)) as u32).max(lo);
        let n = ctx.rng.range_u32(lo..hi + 1);
        ctx.scratch = ctx.tick + u64::from(n) + 1;
        self.tick(ctx, params)
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        if ctx.tick >= until(ctx) {
            BtStatus::Success
        } else {
            BtStatus::Running
        }
    }
}

/// `wander { home: Pos key, radius_m, arrive_m }`: walks (no sprint) to a point drawn uniformly
/// over the disc of `radius_m` around `home`. Succeeds when gameplay reports it arrived, fails
/// when it reports it blocked or `home` is not a position.
struct Wander;

impl Wander {
    fn home(ctx: &BrainCtx<'_>, params: &TaskParams) -> Option<WorldPos> {
        match ctx.bb.get_dyn(params.key("home")?)? {
            BbDyn::Pos(p) => Some(p),
            _ => None,
        }
    }

    /// The goal: `home` plus the offset kept in the scratch as two f32.
    fn goal(home: WorldPos, scratch: u64) -> WorldPos {
        let dx = f32::from_bits(scratch as u32);
        let dz = f32::from_bits((scratch >> 32) as u32);
        WorldPos(DVec3::new(
            home.0.x + f64::from(dx),
            home.0.y,
            home.0.z + f64::from(dz),
        ))
    }
}

impl BtTask for Wander {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let Some(home) = Self::home(ctx, params) else {
            stop(ctx);
            return BtStatus::Failure;
        };
        let radius = params.num("radius_m").unwrap_or(10.0).max(0.0) as f32;
        let r = radius * ctx.rng.f32().sqrt();
        let a = std::f32::consts::TAU * ctx.rng.f32();
        let (dx, dz) = (r * det::cos(a), r * det::sin(a));
        ctx.scratch = u64::from(dx.to_bits()) | (u64::from(dz.to_bits()) << 32);
        ctx.actions.move_to = Some(Self::goal(home, ctx.scratch));
        ctx.actions.arrive_m = params.num("arrive_m").unwrap_or(1.0) as f32;
        ctx.actions.sprint = false;
        ctx.actions.crouch = false;
        BtStatus::Running
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        if ctx.outcomes.contains(&ActionResult::Reached) {
            stop(ctx);
            return BtStatus::Success;
        }
        if ctx.outcomes.contains(&ActionResult::Blocked) {
            stop(ctx);
            return BtStatus::Failure;
        }
        match Self::home(ctx, params) {
            Some(home) => {
                ctx.actions.move_to = Some(Self::goal(home, ctx.scratch));
                BtStatus::Running
            }
            None => {
                stop(ctx);
                BtStatus::Failure
            }
        }
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        stop(ctx);
    }
}

/// `notice { ticks }`: stands and looks at the threat record's last known point for `ticks`,
/// then succeeds. With no record it succeeds at once.
struct Notice;

impl BtTask for Notice {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        ctx.scratch = ctx.tick + ticks(params, "ticks", 90.0) + 1;
        stop(ctx);
        self.tick(ctx, params)
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let Some(at) = threat(ctx.perception).map(|r| r.last_pos) else {
            self.abort(ctx, params);
            return BtStatus::Success;
        };
        if ctx.tick >= until(ctx) {
            self.abort(ctx, params);
            return BtStatus::Success;
        }
        ctx.actions.look_at = Some(at);
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.look_at = None;
    }
}

/// `flee { distance_m, safe_m }`: each think, sprints toward the point `distance_m` along the
/// flat direction away from the threat record's last known point (a direction drawn from the
/// brain's stream when it stands on that point). Succeeds once at least `safe_m` away (flat) or
/// when there is no record; fails when the brain has no position.
struct Flee;

impl BtTask for Flee {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let Some(from) = threat(ctx.perception).map(|r| r.last_pos) else {
            stop(ctx);
            return BtStatus::Success;
        };
        let Some(pos) = ctx.pos else {
            stop(ctx);
            return BtStatus::Failure;
        };
        let (dx, dz) = (pos.0.x - from.0.x, pos.0.z - from.0.z);
        let len = (dx * dx + dz * dz).sqrt();
        if len >= params.num("safe_m").unwrap_or(70.0) {
            stop(ctx);
            return BtStatus::Success;
        }
        let (ux, uz) = if len < 0.1 {
            let a = std::f32::consts::TAU * ctx.rng.f32();
            (f64::from(det::cos(a)), f64::from(det::sin(a)))
        } else {
            (dx / len, dz / len)
        };
        let d = params.num("distance_m").unwrap_or(25.0).max(0.0);
        ctx.actions.move_to = Some(WorldPos(DVec3::new(
            pos.0.x + ux * d,
            pos.0.y,
            pos.0.z + uz * d,
        )));
        ctx.actions.arrive_m = 1.0;
        ctx.actions.sprint = true;
        ctx.actions.crouch = false;
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        stop(ctx);
    }
}

/// `cower { ticks }`: stops, crouches and looks at the threat record's last known point for
/// `ticks`, then succeeds. Finishing or an abort clears crouch and look.
struct Cower;

impl BtTask for Cower {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        ctx.scratch = ctx.tick + ticks(params, "ticks", 180.0) + 1;
        self.tick(ctx, params)
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        if ctx.tick >= until(ctx) {
            self.abort(ctx, params);
            return BtStatus::Success;
        }
        stop(ctx);
        ctx.actions.crouch = true;
        if let Some(r) = threat(ctx.perception) {
            ctx.actions.look_at = Some(r.last_pos);
        }
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.crouch = false;
        ctx.actions.look_at = None;
    }
}

/// `call_police`: stops and sets `call_police` for one think, then clears it and succeeds.
struct CallPoliceTask;

impl BtTask for CallPoliceTask {
    fn start(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        stop(ctx);
        ctx.actions.call_police = true;
        BtStatus::Running
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        ctx.actions.call_police = false;
        BtStatus::Success
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.call_police = false;
    }
}
