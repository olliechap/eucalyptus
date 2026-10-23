//! The engine's built-in action tasks: move, attack, engage, suppress, reload and find a threat. They write
//! [`crate::BrainActions`] and read perception memory and action outcomes, nothing else, so a
//! brain acts the way a player's input does and knows only what it perceived.

use euc_math::{Vec3, WorldPos};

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

fn holds_token(ctx: &BrainCtx<'_>, params: &TaskParams) -> bool {
    params
        .key("token")
        .is_none_or(|k| matches!(ctx.bb.get_dyn(k), Some(BbDyn::Bool(true))))
}

/// `engage { min_awareness, token: Bool key, tick_hz }`: aims at the most threatening perceived
/// target with the difficulty's aim error, and fires once the reaction time since it came into
/// sight has passed, while it stays in sight and, when `token` is given, while the brain holds an
/// attack token. Succeeds when there is no target.
pub(crate) struct Engage;

impl BtTask for Engage {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let target = ctx
            .perception
            .and_then(|p| p.most_threatening(level(params)).copied());
        let Some(t) = target else {
            self.abort(ctx, params);
            return BtStatus::Success;
        };
        let hz = params.num("tick_hz").unwrap_or(60.0) as f32;
        let now = ctx.tick as u32;
        // Scratch: the tick the brain may first fire, and the tick it lined up, each plus one.
        let mut ready = (ctx.scratch & 0xffff_ffff) as u32;
        let mut since = (ctx.scratch >> 32) as u32;
        if t.visible {
            if ready == 0 {
                let r = ctx.tier.map_or(0, |tier| tier.reaction_ticks(hz, ctx.rng));
                ready = now + 1 + r;
            }
            if since == 0 {
                since = now + 1;
            }
        } else {
            ready = 0;
            since = 0;
        }
        ctx.scratch = u64::from(ready) | (u64::from(since) << 32);
        let look = match (ctx.pos, ctx.tier) {
            (Some(eye), Some(tier)) => {
                let on_s = if since == 0 {
                    0.0
                } else {
                    (now + 1 - since) as f32 / hz
                };
                let d = t.aim_point.relative_to(eye);
                let range = d.length().max(0.5);
                let dir = d * (1.0 / range);
                let across = t.last_vel - dir * t.last_vel.dot(dir);
                let err = tier.aim_error_deg(on_s, across.length() / range);
                crate::aim_with_error(eye, t.aim_point, err, ctx.rng)
            }
            _ => t.aim_point,
        };
        ctx.actions.look_at = Some(look);
        ctx.actions.aim = true;
        ctx.actions.recoil_comp = ctx.tier.map_or(0.0, |tier| tier.recoil_comp);
        ctx.actions.fire = t.visible
            && ready != 0
            && now + 1 >= ready
            && holds_token(ctx, params)
            && !ctx.outcomes.contains(&ActionResult::OutOfAmmo);
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        stop_engaging(ctx);
    }
}

/// Engage's abort also stops pulling against recoil.
fn stop_engaging(ctx: &mut BrainCtx<'_>) {
    ctx.actions.fire = false;
    ctx.actions.aim = false;
    ctx.actions.look_at = None;
    ctx.actions.recoil_comp = 0.0;
}

/// `suppress { min_awareness, cone_deg, burst, pause }`: fires bursts of `burst` thinks every
/// `burst + pause` at the target's last known point while it is out of sight, to keep it behind
/// cover; holds aim without firing while it is in sight, since shooting a seen target is for
/// token holders. Succeeds when there is no target.
pub(crate) struct Suppress;

impl BtTask for Suppress {
    fn start(&self, ctx: &mut BrainCtx<'_>, params: &TaskParams) -> BtStatus {
        let target = ctx
            .perception
            .and_then(|p| p.most_threatening(level(params)).copied());
        let Some(t) = target else {
            self.abort(ctx, params);
            return BtStatus::Success;
        };
        let burst = params.num("burst").unwrap_or(12.0).max(1.0) as u64;
        let pause = params.num("pause").unwrap_or(36.0).max(0.0) as u64;
        let cone = params.num("cone_deg").unwrap_or(6.0) as f32;
        let at = t.last_pos.offset(Vec3::new(0.0, 1.0, 0.0));
        ctx.actions.look_at = Some(match ctx.pos {
            Some(eye) if !t.visible => crate::aim_with_error(eye, at, cone, ctx.rng),
            _ => at,
        });
        ctx.actions.aim = true;
        ctx.actions.fire = !t.visible
            && ctx.scratch % (burst + pause) < burst
            && !ctx.outcomes.contains(&ActionResult::OutOfAmmo);
        ctx.scratch += 1;
        BtStatus::Running
    }

    fn abort(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) {
        ctx.actions.fire = false;
        ctx.actions.aim = false;
        ctx.actions.look_at = None;
    }
}
