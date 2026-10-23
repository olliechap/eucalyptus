//! The engine's built-in action tasks: move, attack, reload and find a threat. They write
//! [`crate::BrainActions`] and read perception memory and action outcomes, nothing else, so a
//! brain acts the way a player's input does and knows only what it perceived.

use euc_math::WorldPos;

use crate::{ActionResult, Awareness, BbDyn, BrainCtx, BtStatus, BtTask, TaskParams};

fn level(params: &TaskParams) -> Awareness {
    match params.num("min_awareness").unwrap_or(3.0) as i32 {
        i32::MIN..=0 => Awareness::Unaware,
        1 => Awareness::Suspicious,
        2 => Awareness::Alerted,
        _ => Awareness::Combat,
    }
}

/// `move_to { key: Pos key, arrive_m }`: walks to the position in `key`; succeeds when gameplay
/// reports the pawn arrived, fails when it reports it blocked.
pub(crate) struct MoveTo;

impl MoveTo {
    fn goal(ctx: &BrainCtx<'_>, params: &TaskParams) -> Option<WorldPos> {
        match ctx.bb.get_dyn(params.key("key")?)? {
            BbDyn::Pos(p) => Some(p),
            _ => None,
        }
    }
}

impl BtTask for MoveTo {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let Some(goal) = Self::goal(ctx, params) else {
            return BtStatus::Failure;
        };
        ctx.actions.move_to = Some(goal);
        ctx.actions.arrive_m = params.num("arrive_m").unwrap_or(1.0) as f32;
        BtStatus::Running
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        if ctx.outcomes.contains(&ActionResult::Reached) {
            ctx.actions.move_to = None;
            return BtStatus::Success;
        }
        if ctx.outcomes.contains(&ActionResult::Blocked) {
            ctx.actions.move_to = None;
            return BtStatus::Failure;
        }
        // Follow the key if it moved.
        ctx.actions.move_to = Self::goal(ctx, params).or(ctx.actions.move_to);
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.move_to = None;
    }
}

/// `attack { min_awareness }`: aims at the most threatening perceived target and fires while it
/// is in sight; holds aim on its last known point while not; succeeds when there is none.
pub(crate) struct Attack;

impl BtTask for Attack {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let target = ctx
            .perception
            .and_then(|p| p.most_threatening(level(params)).copied());
        match target {
            None => {
                self.abort(ctx, params);
                BtStatus::Success
            }
            Some(t) => {
                ctx.actions.look_at = Some(t.aim_point);
                ctx.actions.aim = true;
                ctx.actions.fire = t.visible && !ctx.outcomes.contains(&ActionResult::OutOfAmmo);
                BtStatus::Running
            }
        }
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.fire = false;
        ctx.actions.aim = false;
        ctx.actions.look_at = None;
    }
}

/// `reload`: presses reload for one think.
pub(crate) struct Reload;

impl BtTask for Reload {
    fn start(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        ctx.actions.fire = false;
        ctx.actions.reload = true;
        BtStatus::Running
    }

    fn tick(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
        ctx.actions.reload = false;
        BtStatus::Success
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.reload = false;
    }
}

/// `find_threat { min_awareness, entity: Entity key, pos: Pos key }`: writes the most
/// threatening perceived target and its last known point; fails when there is none.
pub(crate) struct FindThreat;

impl BtTask for FindThreat {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let t = ctx
            .perception
            .and_then(|p| p.most_threatening(level(params)).copied());
        if let Some(k) = params.key("entity") {
            let _ = ctx.bb.set_dyn(k, BbDyn::Entity(t.map(|t| t.target)));
        }
        match t {
            Some(t) => {
                if let Some(k) = params.key("pos") {
                    let _ = ctx.bb.set_dyn(k, BbDyn::Pos(t.last_pos));
                }
                BtStatus::Success
            }
            None => BtStatus::Failure,
        }
    }
}
