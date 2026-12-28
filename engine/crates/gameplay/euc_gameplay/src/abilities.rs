//! Abilities (GAME-18): data assets an owner is granted and activates, with tag conditions, a
//! cost, a cooldown and a list of resumable tasks.
//!
//! An [`AbilityDef`] is an asset (`.ability.ron`). [`AbilityLibrary::build`] checks every one
//! against the [`TagRegistry`] and the [`EffectLibrary`], sorts them by id and gives each an
//! [`AbilityId`] (runtime only: saves and messages name abilities by their string id). An owner
//! with an [`AttributeSet`] is granted abilities ([`grant_ability`]) into its [`AbilitySystem`]
//! and activates them with [`try_activate`], which checks, in this order: granted, not already
//! active, under [`MAX_ACTIVE_ABILITIES`], the owner's required and blocked tags, the cooldown
//! tags and the cost. Then it cancels the owner's abilities that the new one's
//! `cancel_abilities_with_tags` match, commits (pays the cost as a direct base change, never
//! through the damage pipeline, and applies the cooldown and the while-active tags) and runs the
//! tasks up to the first wait, all at once.
//!
//! Tasks are a linear list of plain data ([`AbilityTask`]): waits ([`AbilityTask::WaitSecs`],
//! [`AbilityTask::WaitSignal`]) resume in `gameplay.abilities`, which runs after
//! `gameplay.effects` and before `gameplay.damage`; effects are applied to the owner or the
//! activation's target and can be removed by a later task or at the end.
//! [`AbilityTask::TraceTarget`] makes what the owner aims at the target (GAME-66). An active ability is a
//! [`ActiveAbility`], plain `Copy` data in the owner's component, so a rollback or a test restores
//! it by restoring the components. Custom Rust logic ([`AbilityLogic`]) is registered per ability
//! in [`AbilityLogicRegistry`] and keeps no state of its own.
//!
//! Prediction is not built here: [`ActivationKey`] (the activation's tick and the ability's slot
//! in the granted list) is what the network work (GAME-65) maps to a prediction key, and
//! `net_policy` is stored but read by nothing yet. Ruling: `reviews/p5/game18-ruling.md`.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Component, Entity, Event, QueryState, Resource, With, World};
use euc_physics::LayerMask;
use serde::{Deserialize, Serialize};

use crate::ability_trace::{trace, ResolvedTrace, TargetTrace, TraceMiss};
use crate::{
    apply_effect, remove_effect, ActiveEffectHandle, AttributeSet, EffectContext, EffectDuration,
    EffectId, EffectLibrary, GameplayClock, GameplayEffect, GameplayError, ModOp, StackingPolicy,
    TagId, TagRegistry, TagSet,
};

/// The file extension of ability assets.
pub const ABILITY_EXTENSION: &str = ".ability.ron";
/// The most abilities one owner is granted (format constant, not a setting).
pub const MAX_GRANTED_ABILITIES: usize = 32;
/// The most abilities active on one owner at once (format constant, not a setting).
pub const MAX_ACTIVE_ABILITIES: usize = 8;
/// The most tasks one ability lists.
pub const MAX_ABILITY_TASKS: usize = 64;
/// The most lasting effects one activation applies; an ability with more is refused at load.
pub const MAX_ABILITY_EFFECTS: usize = 8;
/// The most abilities in a library ([`AbilityId`] is a `u16`).
pub const MAX_ABILITIES: usize = u16::MAX as usize;

/// How an ability is to run over the network. Stored and checked; nothing reads it until the
/// network work (GAME-65).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AbilityNetPolicy {
    #[default]
    LocalPredicted,
    ServerInitiated,
    ServerOnly,
    LocalOnly,
}

/// Who an [`AbilityTask::ApplyEffect`] lands on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectTarget {
    /// The ability's owner.
    #[default]
    Owner,
    /// The entity the activation named; the ability is interrupted if there is none or it is gone.
    Target,
}

/// One step of an ability, as authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AbilityTask {
    /// Waits this long, in whole gameplay ticks (at least one).
    WaitSecs { secs: f32 },
    /// Waits until the game sends an [`AbilitySignal`] whose tag is this tag or under it, or
    /// until the timeout, after which the next task runs anyway.
    WaitSignal {
        tag: String,
        #[serde(default)]
        timeout_secs: Option<f32>,
    },
    /// Applies an effect. With `until_end`, a lasting effect is removed when the ability ends.
    ApplyEffect {
        effect: String,
        #[serde(default)]
        to: EffectTarget,
        #[serde(default)]
        until_end: bool,
    },
    /// Removes what an earlier `ApplyEffect` of this lasting effect applied in this activation.
    RemoveEffect { effect: String },
    /// Looks along the owner's aim, as its weapon does, and makes what it meets the activation's
    /// target. The first thing met decides: a wall, or a character that the tags refuse, blocks
    /// what is behind it. The owner and its own mount are looked through. It does not wait.
    TraceTarget {
        /// Metres from the eye. Above 0, at most [`MAX_TRACE_REACH_M`](crate::MAX_TRACE_REACH_M).
        reach_m: f32,
        /// How far beside the line a target may be, metres, when the line itself finds none. 0,
        /// the default, is the line alone; at most [`MAX_TRACE_RADIUS_M`](crate::MAX_TRACE_RADIUS_M).
        #[serde(default)]
        radius_m: f32,
        /// The collision layers the trace meets, as bits; it looks through the others. Every
        /// layer by default.
        #[serde(default)]
        layers: LayerMask,
        /// A target has all of these.
        #[serde(default)]
        required_tags: Vec<String>,
        /// A target has none of these.
        #[serde(default)]
        blocked_by_tags: Vec<String>,
        #[serde(default)]
        on_miss: TraceMiss,
    },
    /// Ends the ability as completed.
    End,
}

/// An ability asset (`.ability.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AbilityDef {
    /// Non-empty, `[a-z0-9_.:-]` only, unique in the library.
    pub id: String,
    /// Tags describing the ability, which other abilities' `cancel_abilities_with_tags` match.
    #[serde(default)]
    pub ability_tags: Vec<String>,
    /// The owner must have all of these to activate it.
    #[serde(default)]
    pub required_tags: Vec<String>,
    /// The owner must have none of these.
    #[serde(default)]
    pub blocked_by_tags: Vec<String>,
    /// An `Instant` effect of `Add` modifiers only, paid at activation.
    #[serde(default)]
    pub cost: Option<String>,
    /// A `Duration` effect granting at least one tag; the ability is on cooldown while the owner
    /// holds any tag it grants.
    #[serde(default)]
    pub cooldown: Option<String>,
    /// Tags the owner holds while the ability is active.
    #[serde(default)]
    pub granted_tags_while_active: Vec<String>,
    /// Activating it cancels the owner's active abilities with any of these `ability_tags`.
    #[serde(default)]
    pub cancel_abilities_with_tags: Vec<String>,
    #[serde(default)]
    pub net_policy: AbilityNetPolicy,
    #[serde(default)]
    pub tasks: Vec<AbilityTask>,
}

impl AbilityDef {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let def: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidAsset(format!("ability: {e}")))?;
        def.validate()?;
        Ok(def)
    }

    /// The checks that need no other asset: the id, the task count, wait times, a trace's
    /// numbers and the `RemoveEffect` order.
    pub fn validate(&self) -> Result<(), GameplayError> {
        crate::inventory::check_id("ability", &self.id)?;
        let bad = |why: String| {
            Err(GameplayError::InvalidAsset(format!(
                "ability `{}`: {why}",
                self.id
            )))
        };
        if self.tasks.len() > MAX_ABILITY_TASKS {
            return bad(format!(
                "{} tasks, at most {MAX_ABILITY_TASKS}",
                self.tasks.len()
            ));
        }
        let positive = |v: f32| v.is_finite() && v > 0.0;
        for (i, task) in self.tasks.iter().enumerate() {
            match task {
                AbilityTask::WaitSecs { secs } if !positive(*secs) => {
                    return bad(format!("task {i} waits {secs} s; it must be above 0"));
                }
                AbilityTask::WaitSignal {
                    timeout_secs: Some(t),
                    ..
                } if !positive(*t) => {
                    return bad(format!(
                        "task {i} times out after {t} s; it must be above 0"
                    ));
                }
                AbilityTask::TraceTarget {
                    reach_m,
                    radius_m,
                    layers,
                    ..
                } => {
                    if let Some(why) = crate::ability_trace::problem(*reach_m, *radius_m, *layers) {
                        return bad(format!("task {i} {why}"));
                    }
                }
                AbilityTask::RemoveEffect { effect } => {
                    let applied_before = self.tasks[..i].iter().any(
                        |t| matches!(t, AbilityTask::ApplyEffect { effect: e, .. } if e == effect),
                    );
                    if !applied_before {
                        return bad(format!(
                            "task {i} removes `{effect}`, which no earlier task applies"
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// An ability in an [`AbilityLibrary`]: its index in id order. Runtime only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AbilityId(pub u16);

/// Which activation of an ability this is: the gameplay tick it started on and the ability's
/// slot in the owner's granted list. The network work maps it to a prediction key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActivationKey {
    pub tick: u64,
    pub slot: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ResolvedTask {
    WaitSecs {
        secs: f32,
    },
    WaitSignal {
        tag: TagId,
        timeout_secs: Option<f32>,
    },
    ApplyEffect {
        effect: EffectId,
        to: EffectTarget,
        until_end: bool,
        lasting: bool,
    },
    RemoveEffect {
        effect: EffectId,
    },
    /// An index into [`ResolvedAbility::traces`].
    TraceTarget(u8),
    End,
}

#[derive(Clone, Debug)]
struct ResolvedAbility {
    def: AbilityDef,
    ability_tags: TagSet,
    required: TagSet,
    blocked: TagSet,
    cancel_with: TagSet,
    cost: Option<ResolvedCost>,
    cooldown: Option<EffectId>,
    cooldown_tags: TagSet,
    while_active: Option<EffectId>,
    tasks: Vec<ResolvedTask>,
    traces: Vec<ResolvedTrace>,
}

#[derive(Clone, Debug)]
struct ResolvedCost {
    required: TagSet,
    blocked: TagSet,
    /// `(attribute name, amount)` for each `Add` modifier.
    adds: Vec<(String, f32)>,
}

#[derive(Debug, Default)]
struct LibraryInner {
    abilities: Vec<ResolvedAbility>,
    by_id: BTreeMap<String, AbilityId>,
}

/// Every ability a game uses, checked against its tags and effects. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct AbilityLibrary {
    inner: Arc<LibraryInner>,
}

impl Resource for AbilityLibrary {}

fn tag_set(names: &[String], tags: &TagRegistry) -> Result<TagSet, GameplayError> {
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    tags.set(&refs)
}

impl AbilityLibrary {
    /// Checks `defs`, sorts them by id and adds to `effects` one synthesized `Infinite` effect,
    /// `ability:<id>:active`, for each ability that grants tags while active.
    pub fn build(
        mut defs: Vec<AbilityDef>,
        tags: &TagRegistry,
        effects: &mut EffectLibrary,
    ) -> Result<Self, GameplayError> {
        if defs.len() > MAX_ABILITIES {
            return Err(GameplayError::InvalidAsset(format!(
                "{} abilities, at most {MAX_ABILITIES}",
                defs.len()
            )));
        }
        defs.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(w) = defs.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(GameplayError::InvalidAsset(format!(
                "ability `{}` is defined twice",
                w[0].id
            )));
        }
        let mut inner = LibraryInner::default();
        for def in defs {
            let resolved = resolve(def, tags, effects)?;
            let id = AbilityId(inner.abilities.len() as u16);
            inner.by_id.insert(resolved.def.id.clone(), id);
            inner.abilities.push(resolved);
        }
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Checks one ability against the tags and effects without adding anything: what
    /// [`AbilityLibrary::build`] would refuse it for.
    pub fn check(
        def: &AbilityDef,
        tags: &TagRegistry,
        effects: &EffectLibrary,
    ) -> Result<(), GameplayError> {
        let mut scratch = effects.clone();
        resolve(def.clone(), tags, &mut scratch).map(|_| ())
    }

    pub fn id(&self, name: &str) -> Option<AbilityId> {
        self.inner.by_id.get(name).copied()
    }

    pub fn get(&self, id: AbilityId) -> Option<&AbilityDef> {
        self.inner.abilities.get(id.0 as usize).map(|r| &r.def)
    }

    pub fn len(&self) -> usize {
        self.inner.abilities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.abilities.is_empty()
    }

    /// The first trace among an ability's tasks.
    pub(crate) fn first_trace(&self, id: AbilityId) -> Option<&ResolvedTrace> {
        self.resolved(id)?.traces.first()
    }

    fn resolved(&self, id: AbilityId) -> Option<&ResolvedAbility> {
        self.inner.abilities.get(id.0 as usize)
    }
}

fn resolve(
    def: AbilityDef,
    tags: &TagRegistry,
    effects: &mut EffectLibrary,
) -> Result<ResolvedAbility, GameplayError> {
    def.validate()?;
    let bad = |why: String| GameplayError::InvalidAsset(format!("ability `{}`: {why}", def.id));
    let effect_named = |name: &str, effects: &EffectLibrary| {
        effects.id(name).ok_or_else(|| {
            bad(format!(
                "names effect `{name}`, which is not in the library"
            ))
        })
    };
    let cost = match &def.cost {
        None => None,
        Some(name) => {
            let id = effect_named(name, effects)?;
            let e = effects
                .get(id)
                .cloned()
                .unwrap_or_else(|| unreachable_effect(name));
            if !matches!(e.duration, EffectDuration::Instant) {
                return Err(bad(format!("its cost `{name}` must be an Instant effect")));
            }
            if e.modifiers.iter().any(|m| m.op != ModOp::Add) {
                return Err(bad(format!(
                    "its cost `{name}` must use Add modifiers only"
                )));
            }
            Some(ResolvedCost {
                required: tag_set(&e.required_tags, tags)?,
                blocked: tag_set(&e.blocked_by_tags, tags)?,
                adds: e
                    .modifiers
                    .iter()
                    .map(|m| (m.attribute.clone(), m.magnitude))
                    .collect(),
            })
        }
    };
    let (cooldown, cooldown_tags) = match &def.cooldown {
        None => (None, TagSet::new()),
        Some(name) => {
            let id = effect_named(name, effects)?;
            let e = effects
                .get(id)
                .cloned()
                .unwrap_or_else(|| unreachable_effect(name));
            if !matches!(e.duration, EffectDuration::Duration { .. }) {
                return Err(bad(format!(
                    "its cooldown `{name}` must be a Duration effect"
                )));
            }
            if e.granted_tags.is_empty() {
                return Err(bad(format!("its cooldown `{name}` must grant a tag")));
            }
            (Some(id), tag_set(&e.granted_tags, tags)?)
        }
    };
    let mut tasks = Vec::with_capacity(def.tasks.len());
    let mut traces = Vec::new();
    let mut lasting_applies = 0usize;
    for task in &def.tasks {
        tasks.push(match task {
            AbilityTask::WaitSecs { secs } => ResolvedTask::WaitSecs { secs: *secs },
            AbilityTask::WaitSignal { tag, timeout_secs } => ResolvedTask::WaitSignal {
                tag: tags
                    .get(tag)
                    .ok_or_else(|| bad(format!("waits for `{tag}`, which is not a tag")))?,
                timeout_secs: *timeout_secs,
            },
            AbilityTask::ApplyEffect {
                effect,
                to,
                until_end,
            } => {
                let id = effect_named(effect, effects)?;
                let lasting = effects
                    .get(id)
                    .is_some_and(|e| !matches!(e.duration, EffectDuration::Instant));
                if lasting {
                    lasting_applies += 1;
                }
                ResolvedTask::ApplyEffect {
                    effect: id,
                    to: *to,
                    until_end: *until_end,
                    lasting,
                }
            }
            AbilityTask::RemoveEffect { effect } => {
                let id = effect_named(effect, effects)?;
                if effects
                    .get(id)
                    .is_some_and(|e| matches!(e.duration, EffectDuration::Instant))
                {
                    return Err(bad(format!(
                        "removes `{effect}`, an Instant effect, which leaves nothing to remove"
                    )));
                }
                ResolvedTask::RemoveEffect { effect: id }
            }
            AbilityTask::TraceTarget {
                reach_m,
                radius_m,
                layers,
                required_tags,
                blocked_by_tags,
                on_miss,
            } => {
                let filter = |names: &[String]| {
                    if let Some(name) = names.iter().find(|name| tags.get(name).is_none()) {
                        return Err(bad(format!("traces for `{name}`, which is not a tag")));
                    }
                    tag_set(names, tags)
                };
                traces.push(ResolvedTrace {
                    reach_m: *reach_m,
                    radius_m: *radius_m,
                    layers: *layers,
                    required: filter(required_tags)?,
                    blocked: filter(blocked_by_tags)?,
                    on_miss: *on_miss,
                });
                // At most `MAX_ABILITY_TASKS`.
                ResolvedTask::TraceTarget((traces.len() - 1) as u8)
            }
            AbilityTask::End => ResolvedTask::End,
        });
    }
    if lasting_applies > MAX_ABILITY_EFFECTS {
        return Err(bad(format!(
            "applies {lasting_applies} lasting effects, at most {MAX_ABILITY_EFFECTS}"
        )));
    }
    let ability_tags = tag_set(&def.ability_tags, tags)?;
    let required = tag_set(&def.required_tags, tags)?;
    let blocked = tag_set(&def.blocked_by_tags, tags)?;
    let cancel_with = tag_set(&def.cancel_abilities_with_tags, tags)?;
    tag_set(&def.granted_tags_while_active, tags)?;
    let while_active = if def.granted_tags_while_active.is_empty() {
        None
    } else {
        Some(effects.add(
            GameplayEffect {
                name: format!("ability:{}:active", def.id),
                duration: EffectDuration::Infinite,
                modifiers: Vec::new(),
                granted_tags: def.granted_tags_while_active.clone(),
                required_tags: Vec::new(),
                blocked_by_tags: Vec::new(),
                stacking: StackingPolicy::Refresh,
                damage_type: None,
            },
            tags,
        )?)
    };
    Ok(ResolvedAbility {
        ability_tags,
        required,
        blocked,
        cancel_with,
        cost,
        cooldown,
        cooldown_tags,
        while_active,
        tasks,
        traces,
        def,
    })
}

fn unreachable_effect(name: &str) -> GameplayEffect {
    // `EffectLibrary::id` returned an id, so `get` finds it.
    panic!("effect `{name}` has an id but no entry")
}

/// What an active ability is waiting for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AbilityWait {
    /// Not waiting: the next task runs.
    #[default]
    None,
    /// Gameplay ticks left.
    Ticks(u32),
    /// A signal under `tag`, with ticks left before it times out, if it does.
    Signal { tag: TagId, left: Option<u32> },
}

/// A lasting effect an activation applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedEffect {
    pub effect: EffectId,
    pub target: Entity,
    pub handle: ActiveEffectHandle,
    pub until_end: bool,
}

/// One active ability on an owner: plain `Copy` data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveAbility {
    pub ability: AbilityId,
    pub key: ActivationKey,
    pub target: Option<Entity>,
    /// The next task to run.
    pub task: u16,
    pub wait: AbilityWait,
    /// The while-active tags' effect on the owner.
    pub while_active: Option<ActiveEffectHandle>,
    pub applied: [Option<AppliedEffect>; MAX_ABILITY_EFFECTS],
}

/// The abilities an owner is granted and the ones active on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilitySystem {
    granted: Vec<AbilityId>,
    active: Vec<ActiveAbility>,
}

impl Component for AbilitySystem {}

impl Default for AbilitySystem {
    fn default() -> Self {
        Self {
            granted: Vec::with_capacity(MAX_GRANTED_ABILITIES),
            active: Vec::with_capacity(MAX_ACTIVE_ABILITIES),
        }
    }
}

impl AbilitySystem {
    /// Granted abilities, in grant order; an ability's slot is its index here.
    pub fn granted(&self) -> &[AbilityId] {
        &self.granted
    }

    /// Active abilities, in activation order.
    pub fn active(&self) -> &[ActiveAbility] {
        &self.active
    }

    pub fn is_granted(&self, ability: AbilityId) -> bool {
        self.granted.contains(&ability)
    }

    pub fn is_active(&self, ability: AbilityId) -> bool {
        self.instance(ability).is_some()
    }

    pub fn instance(&self, ability: AbilityId) -> Option<&ActiveAbility> {
        self.active.iter().find(|a| a.ability == ability)
    }

    fn instance_mut(&mut self, ability: AbilityId) -> Option<&mut ActiveAbility> {
        self.active.iter_mut().find(|a| a.ability == ability)
    }
}

/// Why an activation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ActivationFailure {
    #[error("the owner is not granted the ability")]
    NotGranted,
    #[error("the ability is already active")]
    AlreadyActive,
    #[error("the owner has 8 abilities active")]
    TooManyActive,
    #[error("the owner is missing a required tag")]
    MissingTags,
    #[error("the owner has a blocking tag")]
    BlockedByTags,
    #[error("the ability is on cooldown")]
    OnCooldown,
    #[error("the owner cannot pay the cost")]
    CannotAfford,
}

/// Why an ability ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbilityEndReason {
    /// Its `End` task ran or its tasks ran out.
    Completed,
    /// [`cancel_ability`], [`revoke_ability`], or another ability's cancel tags.
    Cancelled,
    /// Its target was gone when a task needed it, or its owner lost its [`AbilitySystem`].
    Interrupted,
}

/// Sent when an ability activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbilityActivated {
    pub owner: Entity,
    pub ability: AbilityId,
    pub key: ActivationKey,
}

impl Event for AbilityActivated {}

/// Sent when an ability ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbilityEnded {
    pub owner: Entity,
    pub ability: AbilityId,
    pub key: ActivationKey,
    pub reason: AbilityEndReason,
}

impl Event for AbilityEnded {}

/// Sent by the game (input released, an animation notify) to an owner's abilities that wait on
/// `tag` or a tag above it. Read by the next `gameplay.abilities`; a signal nothing waits for is
/// dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbilitySignal {
    pub owner: Entity,
    pub tag: TagId,
}

impl Event for AbilitySignal {}

/// What happened to a task, for [`AbilityLogic::on_task_event`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AbilityTaskEvent {
    /// A `WaitSecs` ran out.
    Waited,
    /// A `WaitSignal` got this signal.
    Signalled(TagId),
    /// A `WaitSignal` for this tag timed out.
    TimedOut(TagId),
    /// An `ApplyEffect` applied; `handle` is `None` for an instant effect.
    EffectApplied {
        effect: EffectId,
        target: Entity,
        handle: Option<ActiveEffectHandle>,
    },
    /// An `ApplyEffect` was refused by the target (its tags or stacking limit).
    EffectRefused { effect: EffectId, target: Entity },
    /// A `TraceTarget` looked, and this is what it found. [`AbilityCtx::target`] is already what
    /// the find, or the task's `on_miss`, made it.
    Traced(TargetTrace),
}

enum Request {
    End,
    Cancel,
    Activate {
        owner: Entity,
        ability: AbilityId,
        target: Option<Entity>,
    },
    CancelOther {
        owner: Entity,
        ability: AbilityId,
    },
}

/// What custom logic sees: the world, the activation, and ways to end it or start others.
/// Requests made here run after the callback returns, in the order they were made.
pub struct AbilityCtx<'w> {
    pub world: &'w mut World,
    pub owner: Entity,
    pub ability: AbilityId,
    pub target: Option<Entity>,
    pub key: ActivationKey,
    requests: Vec<Request>,
}

impl AbilityCtx<'_> {
    /// Ends this activation as completed.
    pub fn end(&mut self) {
        self.requests.push(Request::End);
    }

    /// Ends this activation as cancelled.
    pub fn cancel(&mut self) {
        self.requests.push(Request::Cancel);
    }

    /// Activates an ability (on any owner) after the callback; a refusal is ignored.
    pub fn activate(&mut self, owner: Entity, ability: AbilityId, target: Option<Entity>) {
        self.requests.push(Request::Activate {
            owner,
            ability,
            target,
        });
    }

    /// Cancels an ability (on any owner) after the callback.
    pub fn cancel_ability(&mut self, owner: Entity, ability: AbilityId) {
        self.requests.push(Request::CancelOther { owner, ability });
    }
}

/// Custom Rust logic for one ability. It keeps no state of its own: what it must remember goes
/// on components, so a snapshot covers it. Predicted abilities' logic must be deterministic.
pub trait AbilityLogic: Send + Sync + 'static {
    /// After the commit, before the first task.
    fn on_activate(&self, _ctx: &mut AbilityCtx) {}
    /// After a wait finishes, or an effect task or a trace runs.
    fn on_task_event(&self, _ctx: &mut AbilityCtx, _event: AbilityTaskEvent) {}
    /// After the ability's effects are removed and before [`AbilityEnded`] is sent.
    fn on_end(&self, _ctx: &mut AbilityCtx, _reason: AbilityEndReason) {}
}

/// Custom logic by ability.
#[derive(Clone, Default)]
pub struct AbilityLogicRegistry {
    logic: BTreeMap<AbilityId, Arc<dyn AbilityLogic>>,
}

impl Resource for AbilityLogicRegistry {}

impl std::fmt::Debug for AbilityLogicRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbilityLogicRegistry")
            .field("abilities", &self.logic.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl AbilityLogicRegistry {
    /// Registers `logic` for the ability `id`; an id the library does not have is an error.
    pub fn register(
        &mut self,
        library: &AbilityLibrary,
        id: &str,
        logic: impl AbilityLogic,
    ) -> Result<(), GameplayError> {
        let ability = library.id(id).ok_or_else(|| {
            GameplayError::InvalidAsset(format!("logic for unknown ability `{id}`"))
        })?;
        self.logic.insert(ability, Arc::new(logic));
        Ok(())
    }

    fn get(&self, ability: AbilityId) -> Option<Arc<dyn AbilityLogic>> {
        self.logic.get(&ability).cloned()
    }
}

/// Builds the library from `defs` with the world's [`TagRegistry`] and [`EffectLibrary`]
/// (adding the while-active effects to it) and inserts it.
pub fn install_abilities(world: &mut World, defs: Vec<AbilityDef>) -> Result<(), GameplayError> {
    let tags = world.resource::<TagRegistry>().cloned().unwrap_or_default();
    let mut effects = world
        .resource::<EffectLibrary>()
        .cloned()
        .unwrap_or_default();
    let library = AbilityLibrary::build(defs, &tags, &mut effects)?;
    world.insert_resource(effects);
    world.insert_resource(library);
    if world.resource::<AbilityLogicRegistry>().is_none() {
        world.insert_resource(AbilityLogicRegistry::default());
    }
    Ok(())
}

/// Grants `ability` to `owner`, which must have an [`AttributeSet`]. Returns its slot.
pub fn grant_ability(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
) -> Result<u8, GameplayError> {
    let known = world
        .resource::<AbilityLibrary>()
        .is_some_and(|l| l.resolved(ability).is_some());
    if !known {
        return Err(GameplayError::InvalidAsset(format!(
            "no ability {} in the library",
            ability.0
        )));
    }
    if world.get::<AttributeSet>(owner).is_none() {
        return Err(GameplayError::NoAttributes(owner));
    }
    if world.get::<AbilitySystem>(owner).is_none() {
        world
            .insert(owner, AbilitySystem::default())
            .map_err(|_| GameplayError::NoEntity(owner))?;
    }
    let sys = world
        .get_mut::<AbilitySystem>(owner)
        .ok_or(GameplayError::NoEntity(owner))?;
    if let Some(slot) = sys.granted.iter().position(|a| *a == ability) {
        return Ok(slot as u8);
    }
    if sys.granted.len() >= MAX_GRANTED_ABILITIES {
        return Err(GameplayError::InvalidAsset(format!(
            "an owner holds at most {MAX_GRANTED_ABILITIES} abilities"
        )));
    }
    sys.granted.push(ability);
    Ok((sys.granted.len() - 1) as u8)
}

/// Takes `ability` from `owner`, cancelling it first if it is active. False if it was not granted.
pub fn revoke_ability(world: &mut World, owner: Entity, ability: AbilityId) -> bool {
    cancel_ability(world, owner, ability);
    let Some(sys) = world.get_mut::<AbilitySystem>(owner) else {
        return false;
    };
    let Some(i) = sys.granted.iter().position(|a| *a == ability) else {
        return false;
    };
    sys.granted.remove(i);
    true
}

/// Cancels `ability` on `owner`. False if it was not active.
pub fn cancel_ability(world: &mut World, owner: Entity, ability: AbilityId) -> bool {
    let Some(key) = world
        .get::<AbilitySystem>(owner)
        .and_then(|s| s.instance(ability))
        .map(|a| a.key)
    else {
        return false;
    };
    end_instance(world, owner, ability, key, AbilityEndReason::Cancelled);
    true
}

/// Whether [`try_activate`] would activate `ability` on `owner` now, without changing anything.
pub fn can_activate(
    world: &World,
    owner: Entity,
    ability: AbilityId,
) -> Result<(), ActivationFailure> {
    let library = world
        .resource::<AbilityLibrary>()
        .ok_or(ActivationFailure::NotGranted)?;
    check(world, library, owner, ability).map(|_| ())
}

fn check(
    world: &World,
    library: &AbilityLibrary,
    owner: Entity,
    ability: AbilityId,
) -> Result<u8, ActivationFailure> {
    let r = library
        .resolved(ability)
        .ok_or(ActivationFailure::NotGranted)?;
    let sys = world
        .get::<AbilitySystem>(owner)
        .ok_or(ActivationFailure::NotGranted)?;
    let slot = sys
        .granted
        .iter()
        .position(|a| *a == ability)
        .ok_or(ActivationFailure::NotGranted)?;
    if sys.is_active(ability) {
        return Err(ActivationFailure::AlreadyActive);
    }
    if sys.active.len() >= MAX_ACTIVE_ABILITIES {
        return Err(ActivationFailure::TooManyActive);
    }
    let empty = TagSet::new();
    let tags = world.get::<TagSet>(owner).unwrap_or(&empty);
    if !tags.has_all(&r.required) {
        return Err(ActivationFailure::MissingTags);
    }
    if !r.blocked.is_empty() && tags.has_any(&r.blocked) {
        return Err(ActivationFailure::BlockedByTags);
    }
    if !r.cooldown_tags.is_empty() && tags.has_any(&r.cooldown_tags) {
        return Err(ActivationFailure::OnCooldown);
    }
    if let Some(cost) = &r.cost {
        if !tags.has_all(&cost.required)
            || (!cost.blocked.is_empty() && tags.has_any(&cost.blocked))
        {
            return Err(ActivationFailure::CannotAfford);
        }
        let set = world
            .get::<AttributeSet>(owner)
            .ok_or(ActivationFailure::CannotAfford)?;
        for (name, _) in &cost.adds {
            let current = set.current(name).ok_or(ActivationFailure::CannotAfford)?;
            let total: f32 = cost
                .adds
                .iter()
                .filter(|(n, _)| n == name)
                .map(|(_, m)| *m)
                .sum();
            if total < 0.0 && current + total < 0.0 {
                return Err(ActivationFailure::CannotAfford);
            }
        }
    }
    Ok(slot as u8)
}

/// Activates `ability` on `owner`, aimed at `target` if it has one: checks, cancels what its
/// cancel tags match, commits and runs its tasks up to the first wait. Authority code.
pub fn try_activate(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
    target: Option<Entity>,
) -> Result<ActivationKey, ActivationFailure> {
    let library = world
        .resource::<AbilityLibrary>()
        .cloned()
        .ok_or(ActivationFailure::NotGranted)?;
    let slot = check(world, &library, owner, ability)?;
    let r = library
        .resolved(ability)
        .ok_or(ActivationFailure::NotGranted)?;

    // Cancel what the new ability's cancel tags match, in activation order.
    if !r.cancel_with.is_empty() {
        let mut victims = [None; MAX_ACTIVE_ABILITIES];
        if let Some(sys) = world.get::<AbilitySystem>(owner) {
            for (i, a) in sys.active.iter().enumerate() {
                let hit = a.ability != ability
                    && library
                        .resolved(a.ability)
                        .is_some_and(|o| o.ability_tags.has_any(&r.cancel_with));
                if hit {
                    victims[i] = Some((a.ability, a.key));
                }
            }
        }
        for (other, key) in victims.into_iter().flatten() {
            end_instance(world, owner, other, key, AbilityEndReason::Cancelled);
        }
        // Their end logic may have changed what the check saw.
        check(world, &library, owner, ability)?;
    }

    // Commit: the cost as a direct base change, then the cooldown and the while-active tags.
    if let Some(cost) = &r.cost
        && let Some(set) = world.get_mut::<AttributeSet>(owner)
    {
        for (name, amount) in &cost.adds {
            if let Some(id) = set.id(name)
                && let Some(value) = set.get(id)
            {
                let _ = set.set_base(id, value.base + amount);
            }
        }
    }
    let context = EffectContext {
        instigator: Some(owner),
        scale: 1.0,
    };
    if let Some(cd) = r.cooldown {
        // A cooldown its own tags refuse is skipped; the ability still runs.
        let _ = apply_effect(world, owner, cd, context);
    }
    let while_active = r
        .while_active
        .and_then(|e| apply_effect(world, owner, e, context).ok().flatten());
    let tick = world.resource::<GameplayClock>().map_or(0, |c| c.tick);
    let key = ActivationKey { tick, slot };
    let instance = ActiveAbility {
        ability,
        key,
        target,
        task: 0,
        wait: AbilityWait::None,
        while_active,
        applied: [None; MAX_ABILITY_EFFECTS],
    };
    if let Some(sys) = world.get_mut::<AbilitySystem>(owner) {
        sys.active.push(instance);
    }
    world.send_event(AbilityActivated {
        owner,
        ability,
        key,
    });
    call_logic(world, owner, ability, key, |logic, ctx| {
        logic.on_activate(ctx)
    });
    run_tasks(world, &library, owner, ability, key);
    Ok(key)
}

fn instance_of(
    world: &World,
    owner: Entity,
    ability: AbilityId,
    key: ActivationKey,
) -> Option<ActiveAbility> {
    world
        .get::<AbilitySystem>(owner)
        .and_then(|s| s.instance(ability))
        .filter(|a| a.key == key)
        .copied()
}

fn write_back(world: &mut World, owner: Entity, instance: ActiveAbility) {
    if let Some(slot) = world
        .get_mut::<AbilitySystem>(owner)
        .and_then(|s| s.instance_mut(instance.ability))
        .filter(|a| a.key == instance.key)
    {
        *slot = instance;
    }
}

/// Runs tasks until a wait, the end, or the instance is gone.
fn run_tasks(
    world: &mut World,
    library: &AbilityLibrary,
    owner: Entity,
    ability: AbilityId,
    key: ActivationKey,
) {
    let Some(r) = library.resolved(ability) else {
        return;
    };
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    // Each pass runs one task; a list of n tasks ends within n + 1 passes.
    for _ in 0..=r.tasks.len() {
        let Some(mut inst) = instance_of(world, owner, ability, key) else {
            return;
        };
        if inst.wait != AbilityWait::None {
            return;
        }
        let Some(task) = r.tasks.get(inst.task as usize).copied() else {
            end_instance(world, owner, ability, key, AbilityEndReason::Completed);
            return;
        };
        inst.task += 1;
        match task {
            ResolvedTask::WaitSecs { secs } => {
                inst.wait = AbilityWait::Ticks(clock.ticks_for(secs));
                write_back(world, owner, inst);
                return;
            }
            ResolvedTask::WaitSignal { tag, timeout_secs } => {
                inst.wait = AbilityWait::Signal {
                    tag,
                    left: timeout_secs.map(|s| clock.ticks_for(s)),
                };
                write_back(world, owner, inst);
                return;
            }
            ResolvedTask::End => {
                write_back(world, owner, inst);
                end_instance(world, owner, ability, key, AbilityEndReason::Completed);
                return;
            }
            ResolvedTask::ApplyEffect {
                effect,
                to,
                until_end,
                lasting,
            } => {
                let target = match to {
                    EffectTarget::Owner => Some(owner),
                    EffectTarget::Target => inst.target.filter(|t| world.is_alive(*t)),
                };
                let Some(target) = target else {
                    write_back(world, owner, inst);
                    end_instance(world, owner, ability, key, AbilityEndReason::Interrupted);
                    return;
                };
                write_back(world, owner, inst);
                let context = EffectContext {
                    instigator: Some(owner),
                    scale: 1.0,
                };
                let event = match apply_effect(world, target, effect, context) {
                    Ok(handle) => {
                        if lasting && let Some(handle) = handle {
                            record_applied(
                                world,
                                owner,
                                ability,
                                key,
                                AppliedEffect {
                                    effect,
                                    target,
                                    handle,
                                    until_end,
                                },
                            );
                        }
                        AbilityTaskEvent::EffectApplied {
                            effect,
                            target,
                            handle,
                        }
                    }
                    Err(_) => AbilityTaskEvent::EffectRefused { effect, target },
                };
                call_logic(world, owner, ability, key, |logic, ctx| {
                    logic.on_task_event(ctx, event)
                });
            }
            ResolvedTask::RemoveEffect { effect } => {
                for slot in inst.applied.iter_mut() {
                    if let Some(a) = *slot
                        && a.effect == effect
                    {
                        *slot = None;
                        remove_effect(world, a.target, a.handle);
                    }
                }
                write_back(world, owner, inst);
            }
            ResolvedTask::TraceTarget(index) => {
                let look = &r.traces[usize::from(index)];
                let found = trace(world, owner, look);
                match (found.target, look.on_miss) {
                    (Some(target), _) => inst.target = Some(target),
                    // Past the last task, so that the next pass ends it. Ending it here, after
                    // the logic, could end an instance that the logic has just started: one of
                    // the same tick has the same key.
                    (None, TraceMiss::End) => inst.task = r.tasks.len() as u16,
                    (None, TraceMiss::Keep) => {}
                    (None, TraceMiss::Clear) => inst.target = None,
                    (None, TraceMiss::Owner) => inst.target = Some(owner),
                }
                write_back(world, owner, inst);
                call_logic(world, owner, ability, key, |logic, ctx| {
                    logic.on_task_event(ctx, AbilityTaskEvent::Traced(found))
                });
            }
        }
    }
}

fn record_applied(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
    key: ActivationKey,
    applied: AppliedEffect,
) {
    let Some(inst) = world
        .get_mut::<AbilitySystem>(owner)
        .and_then(|s| s.instance_mut(ability))
        .filter(|a| a.key == key)
    else {
        return;
    };
    // The same effect stacked onto the same instance is recorded once.
    if inst
        .applied
        .iter()
        .flatten()
        .any(|a| a.target == applied.target && a.handle == applied.handle)
    {
        return;
    }
    if let Some(free) = inst.applied.iter_mut().find(|s| s.is_none()) {
        *free = Some(applied);
    }
}

/// Ends an instance: takes it off its owner, removes its while-active and `until_end` effects,
/// calls its logic's `on_end` and sends [`AbilityEnded`].
fn end_instance(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
    key: ActivationKey,
    reason: AbilityEndReason,
) {
    let Some(inst) = instance_of(world, owner, ability, key) else {
        return;
    };
    if let Some(sys) = world.get_mut::<AbilitySystem>(owner) {
        sys.active
            .retain(|a| !(a.ability == ability && a.key == key));
    }
    finish(world, owner, inst, reason);
}

/// The part of an end that does not need the instance on its owner any more.
fn finish(world: &mut World, owner: Entity, inst: ActiveAbility, reason: AbilityEndReason) {
    if let Some(handle) = inst.while_active
        && world.is_alive(owner)
    {
        remove_effect(world, owner, handle);
    }
    for a in inst.applied.iter().flatten() {
        if a.until_end && world.is_alive(a.target) {
            remove_effect(world, a.target, a.handle);
        }
    }
    call_logic_on(world, owner, inst, |logic, ctx| logic.on_end(ctx, reason));
    world.send_event(AbilityEnded {
        owner,
        ability: inst.ability,
        key: inst.key,
        reason,
    });
}

fn call_logic(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
    key: ActivationKey,
    f: impl FnOnce(&dyn AbilityLogic, &mut AbilityCtx),
) {
    if let Some(inst) = instance_of(world, owner, ability, key) {
        call_logic_on(world, owner, inst, f);
    }
}

fn call_logic_on(
    world: &mut World,
    owner: Entity,
    inst: ActiveAbility,
    f: impl FnOnce(&dyn AbilityLogic, &mut AbilityCtx),
) {
    let Some(logic) = world
        .resource::<AbilityLogicRegistry>()
        .and_then(|r| r.get(inst.ability))
    else {
        return;
    };
    let mut ctx = AbilityCtx {
        world,
        owner,
        ability: inst.ability,
        target: inst.target,
        key: inst.key,
        requests: Vec::new(),
    };
    f(logic.as_ref(), &mut ctx);
    let requests = std::mem::take(&mut ctx.requests);
    for request in requests {
        match request {
            Request::End => end_instance(
                world,
                owner,
                inst.ability,
                inst.key,
                AbilityEndReason::Completed,
            ),
            Request::Cancel => end_instance(
                world,
                owner,
                inst.ability,
                inst.key,
                AbilityEndReason::Cancelled,
            ),
            Request::Activate {
                owner,
                ability,
                target,
            } => {
                let _ = try_activate(world, owner, ability, target);
            }
            Request::CancelOther { owner, ability } => {
                cancel_ability(world, owner, ability);
            }
        }
    }
}

/// `gameplay.abilities`: delivers last run's [`AbilitySignal`]s, counts waits down, then runs
/// the abilities whose waits finished: signals in the order sent, then waits by owner id and
/// activation order. Allocates nothing while abilities only wait.
pub struct AbilityRunner {
    owners: Option<QueryState<Entity, With<AbilitySystem>>>,
    found: Vec<Entity>,
    signals: Vec<AbilitySignal>,
    finished: Vec<(Entity, AbilityId, ActivationKey, AbilityTaskEvent)>,
    tracked: Vec<(Entity, ActiveAbility)>,
}

impl Default for AbilityRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl AbilityRunner {
    pub fn new() -> Self {
        Self {
            owners: None,
            found: Vec::new(),
            signals: Vec::new(),
            finished: Vec::new(),
            tracked: Vec::new(),
        }
    }

    pub fn run(&mut self, world: &mut World) {
        // Owners that lost their AbilitySystem since the last run: their abilities are
        // interrupted.
        let mut i = 0;
        while i < self.tracked.len() {
            let (owner, inst) = self.tracked[i];
            i += 1;
            let still = world.get::<AbilitySystem>(owner).is_some();
            if !still {
                finish(world, owner, inst, AbilityEndReason::Interrupted);
            }
        }
        self.tracked.clear();

        let Some(library) = world.resource::<AbilityLibrary>().cloned() else {
            return;
        };
        let owners = self.owners.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(owners.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());

        // Signals, in the order they were sent.
        self.signals.clear();
        self.signals
            .extend(world.events::<AbilitySignal>().copied());
        self.finished.clear();
        if !self.signals.is_empty()
            && let Some(registry) = world.resource::<TagRegistry>()
        {
            for sig in &self.signals {
                let Some(sys) = world.get::<AbilitySystem>(sig.owner) else {
                    continue;
                };
                for a in &sys.active {
                    if let AbilityWait::Signal { tag, .. } = a.wait
                        && registry.is_a(sig.tag, tag)
                        && !self
                            .finished
                            .iter()
                            .any(|f| f.0 == sig.owner && f.1 == a.ability && f.2 == a.key)
                    {
                        self.finished.push((
                            sig.owner,
                            a.ability,
                            a.key,
                            AbilityTaskEvent::Signalled(sig.tag),
                        ));
                    }
                }
            }
        }
        for f in &self.finished {
            if let Some(a) = world
                .get_mut::<AbilitySystem>(f.0)
                .and_then(|s| s.instance_mut(f.1))
            {
                a.wait = AbilityWait::None;
            }
        }

        // Count down.
        for &owner in &self.found {
            let Some(sys) = world.get_mut::<AbilitySystem>(owner) else {
                continue;
            };
            for a in sys.active.iter_mut() {
                let event = match &mut a.wait {
                    AbilityWait::None => None,
                    AbilityWait::Ticks(n) => {
                        *n = n.saturating_sub(1);
                        (*n == 0).then_some(AbilityTaskEvent::Waited)
                    }
                    AbilityWait::Signal { tag, left } => match left {
                        Some(n) => {
                            *n = n.saturating_sub(1);
                            (*n == 0).then_some(AbilityTaskEvent::TimedOut(*tag))
                        }
                        None => None,
                    },
                };
                if let Some(event) = event {
                    a.wait = AbilityWait::None;
                    self.finished.push((owner, a.ability, a.key, event));
                }
            }
        }

        // Resume.
        let mut i = 0;
        while i < self.finished.len() {
            let (owner, ability, key, event) = self.finished[i];
            i += 1;
            call_logic(world, owner, ability, key, |logic, ctx| {
                logic.on_task_event(ctx, event)
            });
            run_tasks(world, &library, owner, ability, key);
        }

        // Remember what is active, to notice an owner losing its AbilitySystem.
        for &owner in &self.found {
            if let Some(sys) = world.get::<AbilitySystem>(owner) {
                self.tracked.extend(sys.active.iter().map(|a| (owner, *a)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_must_follow_apply() {
        let def = AbilityDef {
            id: "a".into(),
            ability_tags: vec![],
            required_tags: vec![],
            blocked_by_tags: vec![],
            cost: None,
            cooldown: None,
            granted_tags_while_active: vec![],
            cancel_abilities_with_tags: vec![],
            net_policy: AbilityNetPolicy::default(),
            tasks: vec![AbilityTask::RemoveEffect {
                effect: "haste".into(),
            }],
        };
        assert!(def.validate().is_err());
        let mut ok = def.clone();
        ok.tasks.insert(
            0,
            AbilityTask::ApplyEffect {
                effect: "haste".into(),
                to: EffectTarget::Owner,
                until_end: false,
            },
        );
        assert!(ok.validate().is_ok());
        let mut bad_id = ok;
        bad_id.id = "Bad Id".into();
        assert!(bad_id.validate().is_err());
    }
}
