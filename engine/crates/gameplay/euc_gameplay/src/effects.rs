//! Gameplay effects (GAME-05): data that changes attributes and grants tags, instantly, for a
//! while, for ever or every period, stacking by rule and expiring on the fixed tick.
//!
//! A [`GameplayEffect`] is an asset (`.effect.ron`). [`EffectLibrary::add`] checks it against the
//! [`TagRegistry`] and gives it an [`EffectId`]. [`apply_effect`] puts one on an entity with an
//! [`AttributeSet`]: an instant effect changes attribute bases once; any other becomes an
//! [`ActiveEffect`] in the entity's [`ActiveEffects`], whose modifiers sit on the set (with the
//! effect's handle as their source) and whose tags sit on the entity's [`TagSet`] until it
//! expires or is removed. A periodic effect changes the bases every period instead.
//!
//! Damage goes through the damage pipeline (GAME-46): when an instant effect or a period lowers,
//! with an `Add` modifier, the health attribute of a target with a [`DamageTaker`], the effect
//! sends a [`DamageRequest`] with [`DamageSource::Effect`] for that amount instead of changing the
//! base, so resistances (by the effect's `damage_type`), armour, [`crate::Damaged`],
//! [`crate::Killed`] and the [`crate::DamageLog`] apply. A period's damage lands in the same
//! tick's `gameplay.damage`; an instant effect applied outside the tick lands in the next one.
//! Heals, other ops and other attributes still change the base directly.
//!
//! Durations are counted in whole ticks of the [`GameplayClock`], so an effect lasts the same
//! number of ticks on every machine.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Event, Resource, World};
use serde::{Deserialize, Serialize};

use crate::{
    send_damage, AttributeModifier, AttributeSet, DamageRequest, DamageSource, DamageTaker,
    GameplayError, HitZone, ModOp, TagId, TagRegistry, TagSet,
};

/// Modifier sources at or above this bit belong to effects; the low bits are the
/// [`ActiveEffectHandle`]. Items, buffs and other sources use the values below it.
pub const EFFECT_SOURCE_BIT: u32 = 1 << 31;

/// The fixed-tick clock combat systems count in. [`crate::CombatPlugin`] inserts it and the
/// effects system moves it on once per tick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameplayClock {
    /// Ticks run so far.
    pub tick: u64,
    /// Seconds per tick.
    pub tick_dt: f32,
}

impl Default for GameplayClock {
    fn default() -> Self {
        Self {
            tick: 0,
            tick_dt: 1.0 / 60.0,
        }
    }
}

impl GameplayClock {
    /// Whole ticks for `secs`, at least one.
    pub fn ticks_for(&self, secs: f32) -> u32 {
        let ticks = (secs / self.tick_dt).round();
        if ticks.is_finite() && ticks >= 1.0 {
            ticks.min(u32::MAX as f32) as u32
        } else {
            1
        }
    }
}

impl Resource for GameplayClock {}

/// How long an effect lasts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum EffectDuration {
    /// Changes attribute bases once and is gone.
    Instant,
    /// Holds its modifiers and tags for this long.
    Duration { secs: f32 },
    /// Holds them until removed.
    Infinite,
    /// Changes attribute bases every `period_secs`, for `duration_secs` or until removed.
    Periodic {
        period_secs: f32,
        #[serde(default)]
        duration_secs: Option<f32>,
    },
}

/// What applying an effect that is already on the target does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StackingPolicy {
    /// One instance whose stack count goes up to `max_stacks`; each application also restarts
    /// its duration. Add modifiers scale with the count, multiply modifiers compound.
    Aggregate { max_stacks: u32 },
    /// One instance; applying again restarts its duration.
    #[default]
    Refresh,
    /// Separate instances, up to `max`; past that, applying is refused.
    Independent { max: u32 },
}

/// One attribute change in an effect asset, by attribute name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectModifier {
    pub attribute: String,
    pub op: ModOp,
    pub magnitude: f32,
    #[serde(default)]
    pub priority: i32,
}

/// An effect asset (`.effect.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameplayEffect {
    pub name: String,
    pub duration: EffectDuration,
    #[serde(default)]
    pub modifiers: Vec<EffectModifier>,
    /// Tags the target holds while the effect is on it (not for instant effects).
    #[serde(default)]
    pub granted_tags: Vec<String>,
    /// The target must have all of these for the effect to apply.
    #[serde(default)]
    pub required_tags: Vec<String>,
    /// The effect does not apply to a target with any of these.
    #[serde(default)]
    pub blocked_by_tags: Vec<String>,
    #[serde(default)]
    pub stacking: StackingPolicy,
    /// The damage type (a tag such as `Damage.Fire`) of the damage this effect deals to a target
    /// with a [`DamageTaker`]; resistances match it. `None` is untyped ([`TagId::NONE`]): no
    /// resistance applies.
    #[serde(default)]
    pub damage_type: Option<String>,
}

impl GameplayEffect {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let effect: Self =
            euc_reflect::from_ron(text).map_err(|e| GameplayError::Effect(format!("{e}")))?;
        effect.validate()?;
        Ok(effect)
    }

    pub fn validate(&self) -> Result<(), GameplayError> {
        let bad = |why: String| Err(GameplayError::Effect(format!("`{}`: {why}", self.name)));
        if self.name.is_empty() {
            return bad("has no name".into());
        }
        let positive = |v: f32| v.is_finite() && v > 0.0;
        match self.duration {
            EffectDuration::Duration { secs } if !positive(secs) => {
                return bad(format!("duration {secs} must be above 0"));
            }
            EffectDuration::Periodic {
                period_secs,
                duration_secs,
            } => {
                if !positive(period_secs) {
                    return bad(format!("period {period_secs} must be above 0"));
                }
                if let Some(d) = duration_secs.filter(|d| !positive(*d)) {
                    return bad(format!("duration {d} must be above 0"));
                }
            }
            _ => {}
        }
        if matches!(self.duration, EffectDuration::Instant) && !self.granted_tags.is_empty() {
            return bad("an instant effect cannot grant tags".into());
        }
        for m in &self.modifiers {
            if !m.magnitude.is_finite() {
                return bad(format!("modifier on `{}` is {}", m.attribute, m.magnitude));
            }
        }
        match self.stacking {
            StackingPolicy::Aggregate { max_stacks: 0 }
            | StackingPolicy::Independent { max: 0 } => {
                bad("a stacking limit must be at least 1".into())
            }
            _ => Ok(()),
        }
    }
}

/// An effect in an [`EffectLibrary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EffectId(pub u32);

/// One application of a lasting effect on one entity, unique on that entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ActiveEffectHandle(pub u32);

impl ActiveEffectHandle {
    /// The modifier source this application's modifiers carry.
    pub fn source(self) -> u32 {
        EFFECT_SOURCE_BIT | self.0
    }
}

#[derive(Clone, Debug)]
struct ResolvedEffect {
    def: GameplayEffect,
    granted: TagSet,
    required: TagSet,
    blocked: TagSet,
    damage_type: TagId,
}

/// Every effect a game uses, checked against its tags.
#[derive(Clone, Debug, Default)]
pub struct EffectLibrary {
    effects: Vec<ResolvedEffect>,
    by_name: BTreeMap<String, EffectId>,
}

impl Resource for EffectLibrary {}

impl EffectLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an effect. Its tags must be in `tags`; a name already in the library is refused.
    pub fn add(
        &mut self,
        effect: GameplayEffect,
        tags: &TagRegistry,
    ) -> Result<EffectId, GameplayError> {
        effect.validate()?;
        if self.by_name.contains_key(&effect.name) {
            return Err(GameplayError::Effect(format!(
                "`{}` is already in the library",
                effect.name
            )));
        }
        let set = |names: &[String]| {
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            tags.set(&refs)
        };
        let damage_type = match effect.damage_type.as_deref() {
            None => TagId::NONE,
            Some(name) => tags.get(name).ok_or_else(|| {
                GameplayError::Effect(format!(
                    "`{}` deals damage of type `{name}`, which is not a tag",
                    effect.name
                ))
            })?,
        };
        let resolved = ResolvedEffect {
            granted: set(&effect.granted_tags)?,
            required: set(&effect.required_tags)?,
            blocked: set(&effect.blocked_by_tags)?,
            damage_type,
            def: effect,
        };
        let id = EffectId(self.effects.len() as u32);
        self.by_name.insert(resolved.def.name.clone(), id);
        self.effects.push(resolved);
        Ok(id)
    }

    pub fn id(&self, name: &str) -> Option<EffectId> {
        self.by_name.get(name).copied()
    }

    pub fn get(&self, id: EffectId) -> Option<&GameplayEffect> {
        self.effects.get(id.0 as usize).map(|r| &r.def)
    }

    fn resolved(&self, id: EffectId) -> Result<&ResolvedEffect, GameplayError> {
        self.effects
            .get(id.0 as usize)
            .ok_or_else(|| GameplayError::Effect(format!("no effect {}", id.0)))
    }
}

/// Who applied an effect and how strongly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectContext {
    pub instigator: Option<Entity>,
    /// Multiplies every modifier's magnitude (Add and Override directly; Multiply as
    /// `1 + (m - 1) * scale`). 1 for the asset's numbers.
    pub scale: f32,
}

impl Default for EffectContext {
    fn default() -> Self {
        Self {
            instigator: None,
            scale: 1.0,
        }
    }
}

/// A lasting effect on an entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveEffect {
    pub handle: ActiveEffectHandle,
    pub effect: EffectId,
    pub stacks: u32,
    /// Ticks left, or `None` for an infinite effect.
    pub remaining: Option<u32>,
    /// Ticks to the next period, for a periodic effect.
    pub next_period: Option<u32>,
    pub context: EffectContext,
}

/// The lasting effects on an entity, in the order they were applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActiveEffects {
    effects: Vec<ActiveEffect>,
    next_handle: u32,
}

impl Component for ActiveEffects {}

impl ActiveEffects {
    pub fn iter(&self) -> impl Iterator<Item = &ActiveEffect> {
        self.effects.iter()
    }

    pub fn len(&self) -> usize {
        self.effects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    pub fn get(&self, handle: ActiveEffectHandle) -> Option<&ActiveEffect> {
        self.effects.iter().find(|e| e.handle == handle)
    }

    /// How many instances of `effect` are on the entity.
    pub fn count(&self, effect: EffectId) -> usize {
        self.effects.iter().filter(|e| e.effect == effect).count()
    }
}

/// Sent when an effect applies, stacks, ticks a period or ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectEvent {
    Applied {
        target: Entity,
        effect: EffectId,
        handle: Option<ActiveEffectHandle>,
    },
    Stacked {
        target: Entity,
        handle: ActiveEffectHandle,
        stacks: u32,
    },
    Period {
        target: Entity,
        handle: ActiveEffectHandle,
    },
    Ended {
        target: Entity,
        handle: ActiveEffectHandle,
        expired: bool,
    },
}

impl Event for EffectEvent {}

fn scaled(op: ModOp, magnitude: f32, scale: f32) -> f32 {
    match op {
        ModOp::Add | ModOp::Override => magnitude * scale,
        ModOp::Multiply => 1.0 + (magnitude - 1.0) * scale,
    }
}

fn modifiers_of(
    effect: &GameplayEffect,
    set: &AttributeSet,
    scale: f32,
) -> Result<Vec<(crate::AttributeId, ModOp, f32, i32)>, GameplayError> {
    effect
        .modifiers
        .iter()
        .map(|m| {
            let id = set.id(&m.attribute).ok_or_else(|| {
                GameplayError::Effect(format!(
                    "`{}` changes `{}`, which `{}` does not have",
                    effect.name, m.attribute, set.set
                ))
            })?;
            Ok((id, m.op, scaled(m.op, m.magnitude, scale), m.priority))
        })
        .collect()
}

/// The health attribute damage comes off when `target` takes damage, or `None` when it has no
/// [`DamageTaker`] whose health is in `set`.
fn damageable_health(
    world: &World,
    target: Entity,
    set: &AttributeSet,
) -> Option<crate::AttributeId> {
    world
        .get::<DamageTaker>(target)
        .and_then(|t| set.id(&t.health))
}

/// Changes attribute bases once, as an instant effect or one period of a periodic one. An `Add`
/// that would lower `health` (the target's damageable health) changes nothing; its amounts are
/// returned, in modifier order, for the damage pipeline.
fn execute(
    effect: &GameplayEffect,
    set: &mut AttributeSet,
    scale: f32,
    health: Option<crate::AttributeId>,
) -> Result<Vec<f32>, GameplayError> {
    let mut damage = Vec::new();
    for (id, op, magnitude, _) in modifiers_of(effect, set, scale)? {
        if op == ModOp::Add && magnitude < 0.0 && Some(id) == health {
            damage.push(-magnitude);
            continue;
        }
        let base = set.get(id).map_or(0.0, |a| a.base);
        let value = match op {
            ModOp::Add => base + magnitude,
            ModOp::Multiply => base * magnitude,
            ModOp::Override => magnitude,
        };
        set.set_base(id, value)?;
    }
    Ok(damage)
}

/// Queues the damage an effect dealt to `target`, one request per amount.
fn send_effect_damage(
    world: &mut World,
    target: Entity,
    resolved: &ResolvedEffect,
    instigator: Option<Entity>,
    amounts: Vec<f32>,
) {
    for amount in amounts {
        send_damage(
            world,
            DamageRequest {
                instigator,
                target,
                amount,
                damage_type: resolved.damage_type,
                hit_zone: HitZone::Body,
                impulse: euc_math::Vec3::ZERO,
                source: DamageSource::Effect,
            },
        );
    }
}

fn attach(
    effect: &GameplayEffect,
    set: &mut AttributeSet,
    active: &ActiveEffect,
) -> Result<(), GameplayError> {
    if matches!(effect.duration, EffectDuration::Periodic { .. }) {
        return Ok(());
    }
    let stacks = active.stacks as f32;
    for (attribute, op, magnitude, priority) in modifiers_of(effect, set, active.context.scale)? {
        let magnitude = match op {
            ModOp::Add => magnitude * stacks,
            ModOp::Multiply => euc_math::det::pow(magnitude, stacks),
            ModOp::Override => magnitude,
        };
        set.add_modifier(AttributeModifier {
            attribute,
            op,
            magnitude,
            priority,
            source: active.handle.source(),
        })?;
    }
    Ok(())
}

fn durations(effect: &GameplayEffect, clock: &GameplayClock) -> (Option<u32>, Option<u32>) {
    match effect.duration {
        EffectDuration::Instant => (Some(0), None),
        EffectDuration::Duration { secs } => (Some(clock.ticks_for(secs)), None),
        EffectDuration::Infinite => (None, None),
        EffectDuration::Periodic {
            period_secs,
            duration_secs,
        } => (
            duration_secs.map(|d| clock.ticks_for(d)),
            Some(clock.ticks_for(period_secs)),
        ),
    }
}

/// Applies `effect` to `target`. Returns the handle of the lasting instance it made or stacked
/// onto, `None` for an instant effect, or an error when the target's tags refuse it, the
/// stacking limit is reached or the target has no [`AttributeSet`] the effect can change.
pub fn apply_effect(
    world: &mut World,
    target: Entity,
    effect: EffectId,
    context: EffectContext,
) -> Result<Option<ActiveEffectHandle>, GameplayError> {
    let library = world
        .resource::<EffectLibrary>()
        .ok_or_else(|| GameplayError::Effect("no EffectLibrary resource".into()))?;
    let resolved = library.resolved(effect)?.clone();
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let tags = world.get::<TagSet>(target).cloned().unwrap_or_default();
    if !tags.has_all(&resolved.required) {
        return Err(GameplayError::EffectRefused {
            effect: resolved.def.name.clone(),
            why: "missing a required tag",
        });
    }
    if !resolved.blocked.is_empty() && tags.has_any(&resolved.blocked) {
        return Err(GameplayError::EffectRefused {
            effect: resolved.def.name.clone(),
            why: "blocked by a tag",
        });
    }
    let def = &resolved.def;
    let mut set = world
        .get::<AttributeSet>(target)
        .cloned()
        .ok_or(GameplayError::NoAttributes(target))?;
    if matches!(def.duration, EffectDuration::Instant) {
        let health = damageable_health(world, target, &set);
        let damage = execute(def, &mut set, context.scale, health)?;
        world
            .insert(target, set)
            .map_err(|_| GameplayError::Dead(target))?;
        send_effect_damage(world, target, &resolved, context.instigator, damage);
        world.send_event(EffectEvent::Applied {
            target,
            effect,
            handle: None,
        });
        return Ok(None);
    }
    let mut active = world
        .get::<ActiveEffects>(target)
        .cloned()
        .unwrap_or_default();
    let (remaining, next_period) = durations(def, &clock);
    let existing = active.effects.iter().position(|e| e.effect == effect);
    let handle = match (def.stacking, existing) {
        (StackingPolicy::Refresh, Some(i)) => {
            active.effects[i].remaining = remaining;
            active.effects[i].handle
        }
        (StackingPolicy::Aggregate { max_stacks }, Some(i)) => {
            let e = &mut active.effects[i];
            e.remaining = remaining;
            if e.stacks < max_stacks {
                e.stacks += 1;
                set.remove_source(e.handle.source());
                let e = *e;
                attach(def, &mut set, &e)?;
                world.send_event(EffectEvent::Stacked {
                    target,
                    handle: e.handle,
                    stacks: e.stacks,
                });
            }
            active.effects[i].handle
        }
        (StackingPolicy::Independent { max }, Some(_)) if active.count(effect) >= max as usize => {
            return Err(GameplayError::EffectRefused {
                effect: def.name.clone(),
                why: "at its stacking limit",
            });
        }
        _ => {
            let handle = ActiveEffectHandle(active.next_handle);
            active.next_handle = (active.next_handle + 1) & !EFFECT_SOURCE_BIT;
            let instance = ActiveEffect {
                handle,
                effect,
                stacks: 1,
                remaining,
                next_period,
                context,
            };
            attach(def, &mut set, &instance)?;
            active.effects.push(instance);
            let mut target_tags = tags;
            if !resolved.granted.is_empty() {
                let registry = world.resource::<TagRegistry>().cloned().unwrap_or_default();
                for tag in resolved.granted.iter() {
                    target_tags.insert(tag, &registry);
                }
                world
                    .insert(target, target_tags)
                    .map_err(|_| GameplayError::Dead(target))?;
            }
            world.send_event(EffectEvent::Applied {
                target,
                effect,
                handle: Some(handle),
            });
            handle
        }
    };
    world
        .insert(target, set)
        .map_err(|_| GameplayError::Dead(target))?;
    world
        .insert(target, active)
        .map_err(|_| GameplayError::Dead(target))?;
    Ok(Some(handle))
}

/// Takes a lasting effect off `target`: its modifiers, and its tags unless another effect on the
/// target still grants them. Returns false when the handle is not on the target.
pub fn remove_effect(world: &mut World, target: Entity, handle: ActiveEffectHandle) -> bool {
    end_effect(world, target, handle, false)
}

fn end_effect(
    world: &mut World,
    target: Entity,
    handle: ActiveEffectHandle,
    expired: bool,
) -> bool {
    let Some(mut active) = world.get::<ActiveEffects>(target).cloned() else {
        return false;
    };
    let Some(i) = active.effects.iter().position(|e| e.handle == handle) else {
        return false;
    };
    let ended = active.effects.remove(i);
    if let Some(set) = world.get_mut::<AttributeSet>(target) {
        set.remove_source(handle.source());
    }
    let granted = world
        .resource::<EffectLibrary>()
        .and_then(|l| l.resolved(ended.effect).ok())
        .map(|r| r.granted.clone())
        .unwrap_or_default();
    if !granted.is_empty() {
        let registry = world.resource::<TagRegistry>().cloned().unwrap_or_default();
        let library = world
            .resource::<EffectLibrary>()
            .cloned()
            .unwrap_or_default();
        let still: TagSet = {
            let mut s = TagSet::new();
            for e in &active.effects {
                if let Ok(r) = library.resolved(e.effect) {
                    for tag in r.granted.iter() {
                        s.insert(tag, &registry);
                    }
                }
            }
            s
        };
        if let Some(tags) = world.get_mut::<TagSet>(target) {
            for tag in granted.iter() {
                if granted.has_exact(tag) && !still.has_exact(tag) {
                    tags.remove(tag, &registry);
                }
            }
        }
    }
    let _ = world.insert(target, active);
    world.send_event(EffectEvent::Ended {
        target,
        handle,
        expired,
    });
    true
}

/// One tick of every lasting effect, entities in id order: periods fire, then durations count
/// down and the ones at zero end.
pub fn tick_effects(world: &mut World) {
    let mut targets: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    targets.retain(|e| {
        world
            .get::<ActiveEffects>(*e)
            .is_some_and(|a| !a.is_empty())
    });
    targets.sort_by_key(|e| e.to_bits());
    let library = world
        .resource::<EffectLibrary>()
        .cloned()
        .unwrap_or_default();
    for target in targets {
        let Some(mut active) = world.get::<ActiveEffects>(target).cloned() else {
            continue;
        };
        let mut expired = Vec::new();
        let mut periods = Vec::new();
        let clock = world
            .resource::<GameplayClock>()
            .copied()
            .unwrap_or_default();
        for e in &mut active.effects {
            if let Some(next) = e.next_period {
                let next = next.saturating_sub(1);
                e.next_period = Some(next);
                if next == 0 {
                    periods.push(*e);
                    if let Ok(r) = library.resolved(e.effect)
                        && let EffectDuration::Periodic { period_secs, .. } = r.def.duration
                    {
                        e.next_period = Some(clock.ticks_for(period_secs));
                    }
                }
            }
            if let Some(left) = e.remaining {
                let left = left.saturating_sub(1);
                e.remaining = Some(left);
                if left == 0 {
                    expired.push(e.handle);
                }
            }
        }
        let _ = world.insert(target, active);
        for e in periods {
            let Ok(r) = library.resolved(e.effect) else {
                continue;
            };
            if let Some(mut set) = world.get::<AttributeSet>(target).cloned() {
                let scale = e.context.scale * e.stacks as f32;
                let health = damageable_health(world, target, &set);
                if let Ok(damage) = execute(&r.def, &mut set, scale, health) {
                    let _ = world.insert(target, set);
                    send_effect_damage(world, target, r, e.context.instigator, damage);
                    world.send_event(EffectEvent::Period {
                        target,
                        handle: e.handle,
                    });
                }
            }
        }
        for handle in expired {
            end_effect(world, target, handle, true);
        }
    }
}
