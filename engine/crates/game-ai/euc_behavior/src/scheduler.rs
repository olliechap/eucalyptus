//! Brains and the brain scheduler (BEH-01): which brains decide this tick.
//!
//! Each brain decides every `interval` ticks, at a phase derived from its entity index so load
//! spreads evenly, or at once when something wakes it. A decide budget caps the work per tick in
//! estimated microseconds (a fixed cost model, not the wall clock, so the order is the same on
//! every machine); brains that miss their slot go first next tick, and brains in combat or just
//! woken are never skipped.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

/// Settings keys this module reads, from `behavior.settings.ron`.
pub const SETTING_KEYS: [&str; 3] = [
    "ai.decide_budget_ms",
    "ai.reduced_interval",
    "ai.minimal_interval",
];

/// A brain asset in the game's brain library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrainAssetId(pub u32);

/// A faction, for perception and squads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactionId(pub u16);

/// How much a brain thinks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AiLod {
    /// Every tick.
    #[default]
    Full,
    /// Every `ai.reduced_interval` ticks.
    Reduced,
    /// Every `ai.minimal_interval` ticks.
    Minimal,
    /// Handed to population; never decides here.
    Virtual,
}

/// Brain flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BrainFlags(pub u8);

impl BrainFlags {
    pub const PAUSED: Self = Self(1);
    pub const DEBUG_TRACE: Self = Self(2);
    /// A bot standing in for a player.
    pub const BOT: Self = Self(4);
    /// Engaged in combat: never skipped by the budget.
    pub const COMBAT: Self = Self(8);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn set(&mut self, other: Self, on: bool) {
        if on {
            self.0 |= other.0;
        } else {
            self.0 &= !other.0;
        }
    }
}

/// The brain component: one per AI-controlled entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brain {
    pub asset: BrainAssetId,
    pub lod: AiLod,
    /// Ticks between decides; `None` follows the LOD.
    pub interval: Option<u32>,
    pub faction: FactionId,
    pub squad: Option<Entity>,
    pub flags: BrainFlags,
    /// The tick of the next decide. `None` until the scheduler first sees the brain.
    pub next_think: Option<u64>,
    pub last_think: Option<u64>,
}

impl Component for Brain {}

impl Brain {
    pub fn new(asset: BrainAssetId) -> Self {
        Self {
            asset,
            lod: AiLod::Full,
            interval: None,
            faction: FactionId::default(),
            squad: None,
            flags: BrainFlags::default(),
            next_think: None,
            last_think: None,
        }
    }

    pub fn with_lod(mut self, lod: AiLod) -> Self {
        self.lod = lod;
        self
    }
}

/// Why a brain was woken out of its interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WakeReason {
    Damaged,
    NewHostile,
    SquadOrder,
    /// A blackboard key a tree observes changed.
    Blackboard,
    Custom(u16),
}

/// Why a brain decides this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThinkReason {
    Woken(WakeReason),
    /// Engaged in combat and due.
    Combat,
    /// Missed an earlier slot to the budget.
    Overdue,
    /// Its slot.
    Due,
}

/// Counters from the last [`BrainScheduler::select`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SchedulerStats {
    pub tick: u64,
    pub selected: u32,
    pub deferred: u32,
    /// Estimated decide time of the selected brains.
    pub spent_us: f32,
}

/// Picks the brains that decide each tick.
#[derive(Clone, Debug)]
pub struct BrainScheduler {
    /// `ai.decide_budget_ms`, in microseconds.
    pub decide_budget_us: f32,
    /// The cost model: estimated microseconds one decide takes, per brain asset.
    pub think_cost_us: BTreeMap<BrainAssetId, f32>,
    /// The estimate for an asset with none of its own.
    pub default_think_cost_us: f32,
    pub reduced_interval: u32,
    pub minimal_interval: u32,
    /// Pending wakes, sorted by entity bits: a `Vec` that keeps its capacity, so waking a brain
    /// from perception allocates nothing once warm (BEH-20).
    wakes: Vec<(u64, WakeReason)>,
    pub stats: SchedulerStats,
}

impl Resource for BrainScheduler {}

impl Default for BrainScheduler {
    fn default() -> Self {
        Self {
            decide_budget_us: 1000.0,
            think_cost_us: BTreeMap::new(),
            default_think_cost_us: 2.0,
            reduced_interval: 4,
            minimal_interval: 15,
            wakes: Vec::new(),
            stats: SchedulerStats::default(),
        }
    }
}

/// A brain the scheduler is choosing between, as the caller read it.
#[derive(Clone, Copy, Debug)]
pub struct BrainSlot {
    pub entity: Entity,
    pub brain: Brain,
}

impl BrainScheduler {
    /// The defaults with every live behaviour setting applied.
    pub fn from_settings(values: &Resolved) -> Self {
        let mut s = Self::default();
        s.apply_with(|k| values.get(k).cloned());
        s
    }

    /// Applies cvars with the same names as the settings.
    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_with(|key| cvars.get::<SettingValue>(key).ok());
    }

    fn apply_with(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        let num = |key: &str| get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(ms) = num("ai.decide_budget_ms") {
            self.decide_budget_us = (ms.max(0.0) * 1000.0) as f32;
        }
        if let Some(n) = num("ai.reduced_interval") {
            self.reduced_interval = n.clamp(1.0, 600.0) as u32;
        }
        if let Some(n) = num("ai.minimal_interval") {
            self.minimal_interval = n.clamp(1.0, 600.0) as u32;
        }
    }

    /// Ticks between a brain's decides.
    pub fn interval(&self, brain: &Brain) -> u32 {
        brain
            .interval
            .unwrap_or(match brain.lod {
                AiLod::Full | AiLod::Virtual => 1,
                AiLod::Reduced => self.reduced_interval,
                AiLod::Minimal => self.minimal_interval,
            })
            .max(1)
    }

    /// The phase of `entity` within an interval: a mix of its index, so neighbours spread.
    pub fn phase(entity: Entity, interval: u32) -> u32 {
        let mut x = u64::from(entity.index()).wrapping_add(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        (x % u64::from(interval.max(1))) as u32
    }

    /// The first tick at or after `tick` in `entity`'s phase.
    pub fn first_slot(entity: Entity, interval: u32, tick: u64) -> u64 {
        let i = u64::from(interval.max(1));
        let phase = u64::from(Self::phase(entity, interval));
        tick + (phase + i - tick % i) % i
    }

    /// Wakes `entity` next tick, whatever its interval. The most urgent reason is kept.
    pub fn wake(&mut self, entity: Entity, reason: WakeReason) {
        let key = entity.to_bits();
        match self.wakes.binary_search_by_key(&key, |w| w.0) {
            Ok(i) => self.wakes[i].1 = self.wakes[i].1.min(reason),
            Err(i) => self.wakes.insert(i, (key, reason)),
        }
    }

    /// Makes room for `n` pending wakes in all, so as many [`Self::wake`] calls allocate
    /// nothing.
    pub fn reserve_wakes(&mut self, n: usize) {
        self.wakes.reserve(n.saturating_sub(self.wakes.len()));
    }

    /// Whether `entity` has a wake waiting.
    pub fn is_woken(&self, entity: Entity) -> bool {
        self.wakes
            .binary_search_by_key(&entity.to_bits(), |w| w.0)
            .is_ok()
    }

    fn cost(&self, brain: &Brain) -> f32 {
        self.think_cost_us
            .get(&brain.asset)
            .copied()
            .unwrap_or(self.default_think_cost_us)
    }

    /// The brains that decide at `tick`, in the order they should, and updates each chosen
    /// brain's `next_think` and `last_think` in `brains`. Wakes, then combat, then the most
    /// overdue, then the rest in entity order, until the budget is spent; wakes and combat
    /// brains are never skipped. Unscheduled brains get their first slot. The same input gives
    /// the same order.
    pub fn select(&mut self, tick: u64, brains: &mut [BrainSlot]) -> Vec<(Entity, ThinkReason)> {
        brains.sort_by_key(|b| b.entity.to_bits());
        let mut candidates: Vec<(ThinkReason, u64, usize)> = Vec::new();
        for (i, slot) in brains.iter_mut().enumerate() {
            let b = &mut slot.brain;
            let woken = self
                .wakes
                .binary_search_by_key(&slot.entity.to_bits(), |w| w.0)
                .ok()
                .map(|i| self.wakes.remove(i).1);
            if b.flags.contains(BrainFlags::PAUSED) || b.lod == AiLod::Virtual {
                continue;
            }
            let interval = self.interval(b);
            let next = *b
                .next_think
                .get_or_insert_with(|| Self::first_slot(slot.entity, interval, tick));
            let reason = match woken {
                Some(r) => ThinkReason::Woken(r),
                None if next > tick => continue,
                None if b.flags.contains(BrainFlags::COMBAT) => ThinkReason::Combat,
                None if next < tick => ThinkReason::Overdue,
                None => ThinkReason::Due,
            };
            // Earlier missed slots sort first among the overdue.
            candidates.push((reason, next, i));
        }
        candidates.sort_by_key(|&(r, next, i)| {
            let rank = match r {
                ThinkReason::Woken(_) => 0,
                ThinkReason::Combat => 1,
                ThinkReason::Overdue => 2,
                ThinkReason::Due => 3,
            };
            (rank, if rank == 2 { next } else { 0 }, i)
        });
        let mut spent = 0.0f32;
        let mut out = Vec::new();
        let mut deferred = 0;
        for (reason, _, i) in candidates {
            let must = matches!(reason, ThinkReason::Woken(_) | ThinkReason::Combat);
            let cost = self.cost(&brains[i].brain);
            if !must && spent + cost > self.decide_budget_us {
                deferred += 1;
                continue;
            }
            spent += cost;
            let interval = self.interval(&brains[i].brain);
            let b = &mut brains[i].brain;
            b.last_think = Some(tick);
            // Back to its phase after a late or woken decide.
            b.next_think = Some(Self::first_slot(brains[i].entity, interval, tick + 1));
            out.push((brains[i].entity, reason));
        }
        self.stats = SchedulerStats {
            tick,
            selected: out.len() as u32,
            deferred,
            spent_us: spent,
        };
        out
    }

    /// Pending wakes, in entity order, for debug views.
    pub fn pending_wakes(&self) -> impl Iterator<Item = (Entity, WakeReason)> + '_ {
        self.wakes
            .iter()
            .filter_map(|&(e, r)| Entity::from_bits(e).map(|e| (e, r)))
    }
}
