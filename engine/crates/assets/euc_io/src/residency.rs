//! Residency: per-category budgets over the streaming pool, scores, eviction and reports.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use euc_asset_db::AssetId;
use euc_memory::PressureLevel;

use crate::sched::IoPriority;

/// What kind of memory a streamed asset uses. Each has a budget.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum StreamCategory {
    Textures,
    Geometry,
    Audio,
    Animation,
    Collision,
    World,
    Misc,
}

impl StreamCategory {
    pub const ALL: [StreamCategory; 7] = [
        StreamCategory::Textures,
        StreamCategory::Geometry,
        StreamCategory::Audio,
        StreamCategory::Animation,
        StreamCategory::Collision,
        StreamCategory::World,
        StreamCategory::Misc,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StreamCategory::Textures => "textures",
            StreamCategory::Geometry => "geometry",
            StreamCategory::Audio => "audio",
            StreamCategory::Animation => "animation",
            StreamCategory::Collision => "collision",
            StreamCategory::World => "world",
            StreamCategory::Misc => "misc",
        }
    }

    /// The share of the streaming pool a category gets when its budget setting is 0.
    pub fn default_share_pct(self) -> u64 {
        match self {
            StreamCategory::Textures => 45,
            StreamCategory::Geometry => 25,
            StreamCategory::Audio => 8,
            StreamCategory::Animation => 6,
            StreamCategory::Collision => 6,
            StreamCategory::World => 5,
            StreamCategory::Misc => 5,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// One category's budget and use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryUsage {
    pub category: StreamCategory,
    pub budget: u64,
    pub used: u64,
    pub items: usize,
    pub pinned_bytes: u64,
    /// Bytes that could not be evicted because they are pinned or in use.
    pub over_budget: u64,
}

/// One resident asset, for tools and agents (`io_residency`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentInfo {
    pub id: AssetId,
    pub category: StreamCategory,
    /// The finest level resident.
    pub level: u8,
    pub bytes: u64,
    /// Eviction score: lower goes first.
    pub score: u64,
    pub pinned: bool,
}

/// Something the manager evicted. The owner frees the memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eviction {
    pub id: AssetId,
    /// The finest level dropped; `None` when the whole asset went.
    pub level: Option<u8>,
    pub bytes: u64,
}

/// A residency report for tools, the overlay and agents (`io.residency`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResidencyReport {
    pub categories: Vec<CategoryUsage>,
    pub used: u64,
    pub budget: u64,
    pub evictions: u64,
    pub evicted_bytes: u64,
}

impl ResidencyReport {
    /// Categories using more than their budget.
    pub fn over_budget(&self) -> Vec<StreamCategory> {
        self.categories
            .iter()
            .filter(|usage| usage.used > usage.budget)
            .map(|usage| usage.category)
            .collect()
    }

    /// One line per category: `textures 12.0 / 4608.0 MB (3 assets)`.
    pub fn lines(&self) -> Vec<String> {
        let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        self.categories
            .iter()
            .map(|usage| {
                let over = if usage.used > usage.budget {
                    " OVER BUDGET"
                } else {
                    ""
                };
                format!(
                    "{} {:.1} / {:.1} MB ({} assets){over}",
                    usage.category.name(),
                    mb(usage.used),
                    mb(usage.budget),
                    usage.items
                )
            })
            .collect()
    }
}

struct Resident {
    category: StreamCategory,
    /// Bytes of each resident level, coarse first.
    levels: Vec<(u8, u64)>,
    refs: u32,
    pinned: bool,
    priority: IoPriority,
    /// The last two use ticks, newest first (LRU-2).
    uses: [u64; 2],
}

impl Resident {
    fn bytes(&self) -> u64 {
        self.levels.iter().map(|(_, bytes)| bytes).sum()
    }

    fn evictable(&self) -> bool {
        self.refs == 0 && !self.pinned
    }
}

/// The highest need: an asset at a source, or one no streamer has placed.
const NEED_MAX: u16 = u16::MAX;

/// The need of an asset `metres` from its nearest streaming source: the spec's distance term,
/// `1 / (1 + d / 64)`, on a 16-bit scale. Negative or non-finite distances count as 0 m.
pub fn distance_need(metres: f32) -> u16 {
    let d = if metres.is_finite() {
        metres.max(0.0)
    } else {
        0.0
    };
    (f32::from(NEED_MAX) / (1.0 + d / 64.0)).round() as u16
}

#[derive(Default)]
struct Inner {
    budgets: [u64; 7],
    items: BTreeMap<AssetId, Resident>,
    /// How much a streamer needs each asset, from its distance (IO-06): 0 to `NEED_MAX`.
    /// An asset with none counts as needed most.
    needs: BTreeMap<AssetId, u16>,
    /// Levels a streamer keeps resident whatever the budget: an asset never loses its level 0
    /// (its mip tail or coarsest LOD) while its floor is 1 (IO-06).
    floors: BTreeMap<AssetId, u8>,
    tick: u64,
    evictions: u64,
    evicted_bytes: u64,
    pending: Vec<Eviction>,
}

/// Tracks what is resident per category and keeps each category within its budget.
///
/// An asset is evictable while nothing holds it ([`ResidencyManager::acquire`]) and it is not
/// pinned. Eviction drops the lowest-scoring evictable asset first; an asset with several
/// levels loses its finest level before it goes entirely. The score is the priority it was
/// loaded at, then how far it is from the nearest streaming source when a streamer says
/// ([`ResidencyManager::set_distance`], IO-06), then how recently it was used twice (LRU-2).
/// A streamer's floor ([`ResidencyManager::set_floor`]) keeps an asset's coarsest levels.
#[derive(Default)]
pub struct ResidencyManager {
    inner: Mutex<Inner>,
}

impl ResidencyManager {
    /// Budgets in bytes, one per category in [`StreamCategory::ALL`] order.
    pub fn new(budgets: [u64; 7]) -> Self {
        Self {
            inner: Mutex::new(Inner {
                budgets,
                ..Inner::default()
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn set_budget(&self, category: StreamCategory, bytes: u64) {
        let mut inner = self.lock();
        inner.budgets[category.index()] = bytes;
        Self::enforce(&mut inner, category, bytes, None);
    }

    pub fn budget(&self, category: StreamCategory) -> u64 {
        self.lock().budgets[category.index()]
    }

    /// Records that `level` of `id` is resident, then evicts within its category if that put
    /// the category over budget. Returns what was evicted.
    pub fn admit(
        &self,
        id: AssetId,
        category: StreamCategory,
        level: u8,
        bytes: u64,
        priority: IoPriority,
    ) -> Vec<Eviction> {
        let mut inner = self.lock();
        inner.tick += 1;
        let tick = inner.tick;
        let item = inner.items.entry(id).or_insert_with(|| Resident {
            category,
            levels: Vec::new(),
            refs: 0,
            pinned: false,
            priority,
            uses: [tick, 0],
        });
        item.levels.retain(|(l, _)| *l != level);
        item.levels.push((level, bytes));
        item.levels.sort();
        item.priority = item.priority.max(priority);
        item.uses = [tick, item.uses[0]];
        let budget = inner.budgets[category.index()];
        Self::enforce(&mut inner, category, budget, Some(id))
    }

    /// Marks a use, for recency.
    pub fn touch(&self, id: AssetId) {
        let mut inner = self.lock();
        inner.tick += 1;
        let tick = inner.tick;
        if let Some(item) = inner.items.get_mut(&id) {
            item.uses = [tick, item.uses[0]];
        }
    }

    /// Holds `id` resident until the matching [`ResidencyManager::release`].
    pub fn acquire(&self, id: AssetId) -> bool {
        match self.lock().items.get_mut(&id) {
            Some(item) => {
                item.refs += 1;
                true
            }
            None => false,
        }
    }

    pub fn release(&self, id: AssetId) {
        if let Some(item) = self.lock().items.get_mut(&id) {
            item.refs = item.refs.saturating_sub(1);
        }
    }

    /// Pinned assets are never evicted (gameplay-critical data).
    pub fn pin(&self, id: AssetId, pinned: bool) {
        if let Some(item) = self.lock().items.get_mut(&id) {
            item.pinned = pinned;
        }
    }

    /// Sets how far `id` is from its nearest streaming source, for its eviction score: of two
    /// assets loaded at the same priority, the farther loses levels first (IO-06). `None`
    /// forgets it, and the asset counts as needed most again.
    pub fn set_distance(&self, id: AssetId, metres: Option<f32>) {
        let mut inner = self.lock();
        match metres {
            Some(metres) => {
                inner.needs.insert(id, distance_need(metres));
            }
            None => {
                inner.needs.remove(&id);
            }
        }
    }

    /// Keeps the coarsest `levels` levels of `id` resident whatever the budget, as a pin keeps
    /// a whole asset; finer levels stay evictable. 0 removes the floor. It holds before the
    /// asset is admitted, so a streamer sets it before it asks for the level.
    pub fn set_floor(&self, id: AssetId, levels: u8) {
        let mut inner = self.lock();
        if levels == 0 {
            inner.floors.remove(&id);
        } else {
            inner.floors.insert(id, levels);
        }
    }

    /// Forgets `level` and every finer level of `id` (its owner dropped them), and the asset
    /// when no level is left. Returns the bytes forgotten.
    pub fn remove_level(&self, id: AssetId, level: u8) -> u64 {
        let mut inner = self.lock();
        let Some(item) = inner.items.get_mut(&id) else {
            return 0;
        };
        let before = item.bytes();
        item.levels.retain(|(l, _)| *l < level);
        let freed = before - item.bytes();
        if item.levels.is_empty() {
            inner.items.remove(&id);
        }
        freed
    }

    /// Forgets `id` (its owner freed it).
    pub fn remove(&self, id: AssetId) -> u64 {
        self.lock()
            .items
            .remove(&id)
            .map(|item| item.bytes())
            .unwrap_or(0)
    }

    pub fn is_resident(&self, id: AssetId) -> bool {
        self.lock().items.contains_key(&id)
    }

    /// The finest resident level of `id`.
    pub fn resident_level(&self, id: AssetId) -> Option<u8> {
        self.lock()
            .items
            .get(&id)
            .and_then(|item| item.levels.last().map(|(level, _)| *level))
    }

    /// Evicts down to 75% of each budget on `Soft` pressure and everything evictable on
    /// `Hard` or `Critical`. Returns the bytes freed.
    pub fn on_memory_pressure(&self, level: PressureLevel) -> u64 {
        let mut inner = self.lock();
        let mut freed = 0;
        for category in StreamCategory::ALL {
            let budget = inner.budgets[category.index()];
            let target = match level {
                PressureLevel::Ok => continue,
                PressureLevel::Soft => budget / 4 * 3,
                PressureLevel::Hard | PressureLevel::Critical => 0,
            };
            freed += Self::enforce(&mut inner, category, target, None)
                .iter()
                .map(|eviction| eviction.bytes)
                .sum::<u64>();
        }
        freed
    }

    /// Evictions since the last call, for owners that free memory lazily.
    pub fn take_evictions(&self) -> Vec<Eviction> {
        std::mem::take(&mut self.lock().pending)
    }

    /// The evictions since the last call of the assets in `mine`, leaving the rest for their
    /// owners: a streamer takes its own this way (IO-06).
    pub fn take_evictions_of(&self, mine: &BTreeSet<AssetId>) -> Vec<Eviction> {
        let mut inner = self.lock();
        let (taken, kept) = std::mem::take(&mut inner.pending)
            .into_iter()
            .partition(|eviction| mine.contains(&eviction.id));
        inner.pending = kept;
        taken
    }

    pub fn usage(&self) -> Vec<CategoryUsage> {
        let inner = self.lock();
        StreamCategory::ALL
            .iter()
            .map(|category| {
                let mut usage = CategoryUsage {
                    category: *category,
                    budget: inner.budgets[category.index()],
                    used: 0,
                    items: 0,
                    pinned_bytes: 0,
                    over_budget: 0,
                };
                for item in inner.items.values().filter(|i| i.category == *category) {
                    usage.used += item.bytes();
                    usage.items += 1;
                    if item.pinned {
                        usage.pinned_bytes += item.bytes();
                    }
                }
                usage.over_budget = usage.used.saturating_sub(usage.budget);
                usage
            })
            .collect()
    }

    /// Resident assets, optionally of one category, largest first (then by id), at most `top`.
    pub fn residents(&self, category: Option<StreamCategory>, top: usize) -> Vec<ResidentInfo> {
        let inner = self.lock();
        let mut out: Vec<ResidentInfo> = inner
            .items
            .iter()
            .filter(|(_, item)| category.is_none_or(|c| item.category == c))
            .map(|(id, item)| ResidentInfo {
                id: *id,
                category: item.category,
                level: item.levels.last().map_or(0, |(level, _)| *level),
                bytes: item.bytes(),
                score: Self::score(item, Self::need(&inner, *id), inner.tick),
                pinned: item.pinned,
            })
            .collect();
        out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.id.cmp(&b.id)));
        out.truncate(top);
        out
    }

    pub fn report(&self) -> ResidencyReport {
        let categories = self.usage();
        let inner = self.lock();
        ResidencyReport {
            used: categories.iter().map(|usage| usage.used).sum(),
            budget: categories.iter().map(|usage| usage.budget).sum(),
            categories,
            evictions: inner.evictions,
            evicted_bytes: inner.evicted_bytes,
        }
    }

    fn need(inner: &Inner, id: AssetId) -> u16 {
        inner.needs.get(&id).copied().unwrap_or(NEED_MAX)
    }

    fn score(item: &Resident, need: u16, tick: u64) -> u64 {
        // Priority dominates; within a priority the farther asset (lower need) goes first,
        // then the older second-last use.
        let priority = item.priority as u64;
        let age = tick.saturating_sub(item.uses[1]).min(u64::from(u32::MAX));
        (priority << 48) | (u64::from(need) << 32) | (u64::from(u32::MAX) - age)
    }

    /// Whether the manager may take a level of `item`: nothing holds or pins it, and it has a
    /// level above its floor.
    fn can_evict(inner: &Inner, id: AssetId, item: &Resident) -> bool {
        let floor = inner.floors.get(&id).copied().unwrap_or(0);
        item.evictable() && item.levels.len() > usize::from(floor)
    }

    fn enforce(
        inner: &mut Inner,
        category: StreamCategory,
        target: u64,
        keep: Option<AssetId>,
    ) -> Vec<Eviction> {
        let mut out = Vec::new();
        loop {
            let used: u64 = inner
                .items
                .values()
                .filter(|item| item.category == category)
                .map(Resident::bytes)
                .sum();
            if used <= target {
                break;
            }
            let tick = inner.tick;
            let victim = inner
                .items
                .iter()
                .filter(|(id, item)| {
                    item.category == category
                        && Self::can_evict(inner, **id, item)
                        && Some(**id) != keep
                })
                .min_by_key(|(id, item)| (Self::score(item, Self::need(inner, **id), tick), **id))
                .map(|(id, _)| *id);
            let Some(id) = victim else {
                break;
            };
            let item = inner.items.get_mut(&id).expect("victim");
            let eviction = if item.levels.len() > 1 {
                let (level, bytes) = item.levels.pop().expect("level");
                Eviction {
                    id,
                    level: Some(level),
                    bytes,
                }
            } else {
                let bytes = item.bytes();
                inner.items.remove(&id);
                Eviction {
                    id,
                    level: None,
                    bytes,
                }
            };
            inner.evictions += 1;
            inner.evicted_bytes += eviction.bytes;
            inner.pending.push(eviction);
            out.push(eviction);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budgets(textures: u64) -> [u64; 7] {
        let mut out = [1000; 7];
        out[0] = textures;
        out
    }

    #[test]
    fn budgets_evict_lowest_score_and_finest_level_first() {
        let manager = ResidencyManager::new(budgets(100));
        let t = StreamCategory::Textures;
        assert!(manager
            .admit(AssetId(1), t, 0, 30, IoPriority::Background)
            .is_empty());
        assert!(manager
            .admit(AssetId(2), t, 0, 30, IoPriority::Visible)
            .is_empty());
        manager.admit(AssetId(2), t, 1, 30, IoPriority::Visible);
        // 90 used. 40 more: the background asset goes first.
        let evicted = manager.admit(AssetId(3), t, 0, 40, IoPriority::Near);
        assert_eq!(
            evicted,
            [Eviction {
                id: AssetId(1),
                level: None,
                bytes: 30
            }]
        );
        // Pinned and held assets stay; the visible asset loses its finest level.
        manager.pin(AssetId(3), true);
        let evicted = manager.admit(AssetId(4), t, 0, 30, IoPriority::Critical);
        assert_eq!(evicted[0].id, AssetId(2));
        assert_eq!(evicted[0].level, Some(1));
        assert_eq!(manager.resident_level(AssetId(2)), Some(0));
        let usage = &manager.usage()[0];
        assert!(usage.used <= usage.budget, "{usage:?}");
        assert_eq!(usage.pinned_bytes, 40);
        assert_eq!(manager.take_evictions().len(), 2);
    }

    #[test]
    fn held_assets_report_over_budget_instead_of_vanishing() {
        let manager = ResidencyManager::new(budgets(50));
        let t = StreamCategory::Textures;
        manager.admit(AssetId(1), t, 0, 40, IoPriority::Near);
        assert!(manager.acquire(AssetId(1)));
        manager.admit(AssetId(2), t, 0, 40, IoPriority::Near);
        assert!(manager.acquire(AssetId(2)));
        let report = manager.report();
        assert_eq!(report.over_budget(), [StreamCategory::Textures]);
        assert!(
            report.lines()[0].contains("OVER BUDGET"),
            "{:?}",
            report.lines()
        );
        manager.release(AssetId(1));
        manager.set_budget(t, 50);
        assert!(manager.report().over_budget().is_empty());
        assert!(!manager.is_resident(AssetId(1)));
    }

    #[test]
    fn floors_distance_and_levels_steer_eviction() {
        let manager = ResidencyManager::new(budgets(100));
        let t = StreamCategory::Textures;
        // A floor set before the asset arrives holds its level 0 from the start.
        manager.set_floor(AssetId(1), 1);
        manager.admit(AssetId(1), t, 0, 20, IoPriority::Near);
        manager.admit(AssetId(1), t, 1, 20, IoPriority::Near);
        manager.admit(AssetId(2), t, 0, 20, IoPriority::Near);
        manager.admit(AssetId(2), t, 1, 20, IoPriority::Near);
        // Asset 2 was used last, but asset 1 is nearer: 2 loses its finest level first.
        manager.set_distance(AssetId(1), Some(10.0));
        manager.set_distance(AssetId(2), Some(5000.0));
        let evicted = manager.admit(AssetId(3), t, 0, 30, IoPriority::Near);
        assert_eq!(
            evicted,
            [Eviction {
                id: AssetId(2),
                level: Some(1),
                bytes: 20
            }]
        );
        // Under hard pressure everything evictable goes, but asset 1 keeps its floor.
        manager.on_memory_pressure(PressureLevel::Hard);
        assert_eq!(manager.resident_level(AssetId(1)), Some(0));
        assert!(!manager.is_resident(AssetId(2)));
        // An owner takes only its own evictions.
        let mine = manager.take_evictions_of(&BTreeSet::from([AssetId(2)]));
        assert!(mine.iter().all(|e| e.id == AssetId(2)) && !mine.is_empty());
        assert!(manager.take_evictions().iter().all(|e| e.id != AssetId(2)));
        // Dropping a level forgets it and every finer one; the last level takes the asset.
        manager.admit(AssetId(1), t, 1, 20, IoPriority::Near);
        manager.admit(AssetId(1), t, 2, 20, IoPriority::Near);
        assert_eq!(manager.remove_level(AssetId(1), 1), 40);
        assert_eq!(manager.remove_level(AssetId(1), 0), 20);
        assert!(!manager.is_resident(AssetId(1)));
        assert_eq!(manager.remove_level(AssetId(9), 0), 0);
        // Need falls with distance on the spec's 1 / (1 + d / 64) curve.
        assert_eq!(distance_need(0.0), u16::MAX);
        assert_eq!(distance_need(64.0), u16::MAX / 2 + 1);
        assert_eq!(distance_need(f32::NAN), u16::MAX);
        assert!(distance_need(1.0e9) < 10);
    }

    #[test]
    fn memory_pressure_frees_evictable_memory() {
        let manager = ResidencyManager::new(budgets(100));
        let t = StreamCategory::Textures;
        manager.admit(AssetId(1), t, 0, 50, IoPriority::Near);
        manager.admit(AssetId(2), t, 0, 40, IoPriority::Near);
        manager.admit(AssetId(3), StreamCategory::Audio, 0, 10, IoPriority::Near);
        manager.pin(AssetId(3), true);
        assert_eq!(manager.on_memory_pressure(PressureLevel::Ok), 0);
        assert_eq!(manager.on_memory_pressure(PressureLevel::Soft), 50);
        assert_eq!(manager.on_memory_pressure(PressureLevel::Hard), 40);
        assert!(manager.is_resident(AssetId(3)), "pinned survives");
        assert_eq!(manager.report().evicted_bytes, 90);
    }
}
