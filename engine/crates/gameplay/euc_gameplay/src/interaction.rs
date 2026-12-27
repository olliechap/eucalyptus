//! Interaction and pickups (GAME-10): focus, prompts and use requests for doors, switches and
//! pickups.
//!
//! A pawn with an [`Interactor`] focuses the [`Interactable`] it looks at most directly within
//! reach (ties go to the nearer, then the lower entity id). Pressing use (the `use` action in its
//! [`PawnInput`]) on the focus, or holding it for the interactable's `hold_secs`, sends a
//! [`UseRequest`], so a bot uses things the way a player does. `gameplay.interaction` handles
//! the requests in entity order: a [`InteractAction::Toggle`] flips, a
//! [`InteractAction::Pickup`] moves items into the user's [`Carried`] up to its limits and
//! leaves the rest on the pickup, and [`InteractAction::Use`] is the game's to answer. Every
//! handled request sends an [`Interacted`] event.
//!
//! A pickup fills the user's [`crate::Inventory`] when it has one (slots, stacks and weight,
//! GAME-17), and its [`Carried`] otherwise: `Carried` is the simple item count for games without
//! slots, and weapons draw ammo from it.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Event, Resource, World};
use euc_math::Vec3;
use euc_physics::WorldTransform;
use euc_reflect::LocKey;
use serde::{Deserialize, Serialize};

use crate::{GameplayClock, PawnActions, PawnInput, TagRegistry, TagSet};

/// What using an interactable does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InteractAction {
    /// The game answers the [`Interacted`] event.
    Use,
    /// A door or a switch: flips `on`.
    Toggle { on: bool },
    /// Items to take, by item id and count.
    Pickup { items: Vec<(String, u32)> },
}

/// Something a pawn can focus and use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Interactable {
    /// The prompt's text key; the UI resolves it.
    pub prompt: LocKey,
    /// Hold use this long to use it; 0 uses it on the press.
    #[serde(default)]
    pub hold_secs: f32,
    pub range_m: f32,
    /// Tags the user must have, by name.
    #[serde(default)]
    pub required_tags: Vec<String>,
    pub action: InteractAction,
    /// Off interactables cannot be focused.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Component for Interactable {}

/// Lets a pawn focus and use interactables.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Interactor {
    /// Not read: focus and reach start at the pawn's eye, [`crate::eye_of`] (`PawnEye`, lower
    /// while crouched; GAME-27). Kept so saved and authored interactors still load.
    #[deprecated(note = "interaction looks from `eye_of`: set `PawnEye` on the pawn")]
    pub eye_height_m: f32,
    /// Its own reach; the interactable's range also has to allow it.
    pub reach_m: f32,
    /// Cosine of the widest angle off the view that still focuses.
    pub focus_cos: f32,
    /// What it focuses now.
    #[serde(skip)]
    pub focus: Option<Entity>,
    /// Ticks use has been held on the focus.
    #[serde(skip)]
    pub held_ticks: u32,
    /// Last tick's actions, for the press edge.
    #[serde(skip)]
    pub last: PawnActions,
}

#[allow(deprecated)]
impl Default for Interactor {
    fn default() -> Self {
        Self {
            eye_height_m: 1.6,
            reach_m: 2.5,
            focus_cos: 0.9,
            focus: None,
            held_ticks: 0,
            last: PawnActions::default(),
        }
    }
}

impl Component for Interactor {}

/// Items a pawn carries: a count per item id, with optional limits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Carried {
    pub items: BTreeMap<String, u32>,
    /// The most of an item it can carry; an item not listed has no limit.
    #[serde(default)]
    pub limits: BTreeMap<String, u32>,
}

impl Component for Carried {}

impl Carried {
    pub fn count(&self, item: &str) -> u32 {
        self.items.get(item).copied().unwrap_or(0)
    }

    /// Adds up to `count` of `item` within its limit and returns how many fit.
    pub fn add(&mut self, item: &str, count: u32) -> u32 {
        let have = self.count(item);
        let room = self
            .limits
            .get(item)
            .map_or(u32::MAX - have, |l| l.saturating_sub(have));
        let taken = count.min(room);
        if taken > 0 {
            *self.items.entry(item.to_string()).or_insert(0) += taken;
        }
        taken
    }

    /// Takes up to `count` of `item` and returns how many it had to give.
    pub fn take(&mut self, item: &str, count: u32) -> u32 {
        let have = self.count(item);
        let taken = count.min(have);
        if taken == have {
            self.items.remove(item);
        } else if let Some(n) = self.items.get_mut(item) {
            *n -= taken;
        }
        taken
    }
}

/// A request to use an interactable, from a pawn's use action or sent directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseRequest {
    pub user: Entity,
    pub target: Entity,
}

/// Requests waiting for this tick's interaction pass.
#[derive(Clone, Debug, Default)]
pub struct UseRequests {
    pending: Vec<UseRequest>,
}

impl Resource for UseRequests {}

impl UseRequests {
    pub fn push(&mut self, request: UseRequest) {
        self.pending.push(request);
    }
}

/// What a handled use did.
#[derive(Clone, Debug, PartialEq)]
pub enum InteractOutcome {
    Used,
    Toggled {
        on: bool,
    },
    /// Items moved to the user; `left` stayed on the pickup.
    PickedUp {
        taken: Vec<(String, u32)>,
        left: Vec<(String, u32)>,
    },
    /// Out of range, disabled, missing tags or gone; or an approach that was blocked or
    /// interrupted.
    Refused,
    /// The target has a [`crate::WarpedUse`]: the user plays its approach montage, warped to
    /// stand at the handle (ANIM-24). The use acts on the montage's cue, and a second
    /// `Interacted` says what it did (or `Refused` when the approach was blocked).
    Approaching,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interacted {
    pub user: Entity,
    pub target: Entity,
    pub outcome: InteractOutcome,
}

impl Event for Interacted {}

/// Queues a use of `target` by `user` for this tick's interaction pass.
pub fn request_use(world: &mut World, user: Entity, target: Entity) {
    if world.resource::<UseRequests>().is_none() {
        world.insert_resource(UseRequests::default());
    }
    if let Some(q) = world.resource_mut::<UseRequests>() {
        q.push(UseRequest { user, target });
    }
}

fn view_dir(input: &PawnInput) -> Vec3 {
    crate::look_dir(input.0.look_yaw, input.0.look_pitch)
}

fn in_reach(world: &World, user: Entity, target: Entity) -> bool {
    let (Some(i), Some(it), Some(t)) = (
        world.get::<Interactor>(user),
        world.get::<Interactable>(target),
        world.get::<WorldTransform>(target),
    ) else {
        return false;
    };
    let Some(eye) = crate::eye_of(world, user) else {
        return false;
    };
    let at = crate::riding::seat_near(world, target, eye).unwrap_or(t.position);
    let d = at.relative_to(eye).length();
    d <= i.reach_m.min(it.range_m) + 1e-3
}

/// The interactable `user` focuses now, by view direction and reach.
pub fn find_focus(world: &mut World, user: Entity) -> Option<Entity> {
    let interactor = *world.get::<Interactor>(user)?;
    let eye = crate::eye_of(world, user)?;
    let dir = view_dir(world.get::<PawnInput>(user)?);
    let mut targets: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    targets.retain(|e| world.get::<Interactable>(*e).is_some_and(|i| i.enabled));
    targets.sort_by_key(|e| e.to_bits());
    let mut best: Option<(f32, f32, Entity)> = None;
    for target in targets {
        let Some(t) = world.get::<WorldTransform>(target) else {
            continue;
        };
        let at = crate::riding::seat_near(world, target, eye).unwrap_or(t.position);
        let to = at.relative_to(eye);
        let dist = to.length();
        let range = interactor
            .reach_m
            .min(world.get::<Interactable>(target).map_or(0.0, |i| i.range_m));
        if dist > range || dist < 1e-4 {
            continue;
        }
        let cos = to.dot(dir) / dist;
        if cos < interactor.focus_cos {
            continue;
        }
        let better = best
            .is_none_or(|(bc, bd, _)| cos > bc + 1e-6 || ((cos - bc).abs() <= 1e-6 && dist < bd));
        if better {
            best = Some((cos, dist, target));
        }
    }
    best.map(|(_, _, e)| e)
}

fn has_required(world: &World, user: Entity, it: &Interactable) -> bool {
    if it.required_tags.is_empty() {
        return true;
    }
    let Some(registry) = world.resource::<TagRegistry>() else {
        return false;
    };
    let names: Vec<&str> = it.required_tags.iter().map(String::as_str).collect();
    let Ok(required) = registry.set(&names) else {
        return false;
    };
    world
        .get::<TagSet>(user)
        .is_some_and(|tags| tags.has_all(&required))
}

/// Focus and use for every interactor, then every queued request, in entity order.
pub fn run_interaction(world: &mut World) {
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let mut users: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    users.retain(|e| world.get::<Interactor>(*e).is_some());
    users.sort_by_key(|e| e.to_bits());
    for user in users {
        let focus = if world.get::<crate::Riding>(user).is_some() {
            None
        } else {
            find_focus(world, user)
        };
        let actions = world
            .get::<PawnInput>(user)
            .map(|i| i.0.actions)
            .unwrap_or_default();
        let Some(mut i) = world.get::<Interactor>(user).copied() else {
            continue;
        };
        // A rider focuses and uses nothing: use gets it off its mount (ANIM-25).
        if world.get::<crate::Riding>(user).is_some() {
            i.focus = None;
            i.held_ticks = 0;
            i.last = actions;
            let _ = world.insert(user, i);
            continue;
        }
        if i.focus != focus {
            i.held_ticks = 0;
        }
        i.focus = focus;
        let pressed = actions.pressed_since(&i.last).use_;
        i.last = actions;
        if let Some(target) = focus {
            let hold = world
                .get::<Interactable>(target)
                .map_or(0.0, |it| it.hold_secs);
            if hold <= 0.0 {
                if pressed {
                    request_use(world, user, target);
                }
            } else if actions.use_ {
                i.held_ticks += 1;
                if i.held_ticks == clock.ticks_for(hold) {
                    request_use(world, user, target);
                }
            } else {
                i.held_ticks = 0;
            }
        } else {
            i.held_ticks = 0;
        }
        let _ = world.insert(user, i);
    }
    let mut pending = match world.resource_mut::<UseRequests>() {
        Some(q) => std::mem::take(&mut q.pending),
        None => Vec::new(),
    };
    pending.sort_by_key(|r| (r.target.to_bits(), r.user.to_bits()));
    for UseRequest { user, target } in pending {
        // On a client: its server answers the same press.
        #[cfg(feature = "vehicles")]
        if crate::vehicle_seats::followed(world, target) {
            continue;
        }
        let outcome = handle(world, user, target);
        world.send_event(Interacted {
            user,
            target,
            outcome,
        });
    }
    // Inventory transactions after the uses, in (owner, txn_id) order (GAME-17).
    crate::inventory::apply_queued_txns(world);
}

fn handle(world: &mut World, user: Entity, target: Entity) -> InteractOutcome {
    // A mount (ANIM-25): the user climbs on.
    if world.get::<crate::Mountable>(target).is_some() && usable(world, user, target) {
        return crate::riding::use_mount(world, user, target);
    }
    if let Some(use_) = world.get::<crate::WarpedUse>(target).cloned()
        && world.get::<crate::WarpedMove>(user).is_none()
        && usable(world, user, target)
        && let (Some(t), Some(feet)) = (
            world.get::<WorldTransform>(target).copied(),
            world.get::<WorldTransform>(user).map(|t| t.position),
        )
    {
        let (at, yaw) = crate::use_stand_point(&t, &use_, feet);
        let started = crate::start_warped_move(
            world,
            user,
            crate::WarpedMoveKind::Use { target },
            &use_.approach,
            at,
            yaw,
            Vec3::ZERO,
            Some(use_.cue.clone()),
        );
        if started.is_ok() {
            return InteractOutcome::Approaching;
        }
        // No approach for this user: the use acts at once.
    }
    act(world, user, target)
}

/// Whether `user` may use the interactable on `target` now: enabled, in reach and with the
/// required tags. Interaction and inventory pickups share it (GAME-17).
pub(crate) fn usable(world: &World, user: Entity, target: Entity) -> bool {
    world.get::<Interactable>(target).is_some_and(|it| {
        it.enabled && in_reach(world, user, target) && has_required(world, user, it)
    })
}

/// Uses `target` now: the checks and action of a use without an approach.
pub(crate) fn act(world: &mut World, user: Entity, target: Entity) -> InteractOutcome {
    let Some(mut it) = world.get::<Interactable>(target).cloned() else {
        return InteractOutcome::Refused;
    };
    if !usable(world, user, target) {
        return InteractOutcome::Refused;
    }
    let outcome = match &mut it.action {
        InteractAction::Use => InteractOutcome::Used,
        InteractAction::Toggle { on } => {
            *on = !*on;
            InteractOutcome::Toggled { on: *on }
        }
        InteractAction::Pickup { items } if world.get::<crate::Inventory>(user).is_some() => {
            // A user with slots (GAME-17): into its inventory, within its stacks and weight.
            let taken = crate::inventory::pick_up_into(world, user, items);
            let left = items.clone();
            InteractOutcome::PickedUp { taken, left }
        }
        InteractAction::Pickup { items } => {
            let mut carried = world.get::<Carried>(user).cloned().unwrap_or_default();
            let mut taken = Vec::new();
            for (item, count) in items.iter_mut() {
                let got = carried.add(item, *count);
                *count -= got;
                if got > 0 {
                    taken.push((item.clone(), got));
                }
            }
            items.retain(|(_, c)| *c > 0);
            let left = items.clone();
            let _ = world.insert(user, carried);
            InteractOutcome::PickedUp { taken, left }
        }
    };
    let empty = matches!(&it.action, InteractAction::Pickup { items } if items.is_empty());
    if empty {
        let _ = world.despawn(target);
    } else {
        let _ = world.insert(target, it);
    }
    outcome
}
