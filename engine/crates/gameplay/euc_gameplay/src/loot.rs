//! Loot tables (GAME-17): weighted, nested, seeded rolls of items.
//!
//! A table (`.loot.ron`, [`LootTableDef`]) rolls a number of times; each roll picks one entry by
//! weight among those whose required tags the roller has: some of an item, another table, or
//! nothing. [`LootTables`] checks every table at load against the [`ItemCatalog`]: unknown items
//! and tables, cycles and nesting past [`MAX_LOOT_DEPTH`] are errors. Weights and counts are
//! integers and a pick multiplies a random `u64` by the total in 128 bits, so a roll is the same
//! on every machine and has no modulo bias.
//!
//! Rolls happen only on the authority. [`loot_rng`] keys the stream by `(world_seed, container,
//! roll_index)`, the container being its `EntityGuid` bits, so a replay rolls the same loot.

use std::collections::BTreeMap;

use euc_ecs::EntityGuid;
use euc_math::{HashRng, Rng, StreamId};
use serde::{Deserialize, Serialize};

use crate::inventory::{check_id, ItemCatalog, ItemId};
use crate::{GameplayError, TagRegistry, TagSet};

/// A loot table file's extension.
pub const LOOT_EXTENSION: &str = ".loot.ron";
/// The deepest a table may nest other tables: a format constant, not a setting.
pub const MAX_LOOT_DEPTH: usize = 8;
/// The most rolls one table makes.
pub const MAX_LOOT_ROLLS: u32 = 64;

/// What one entry gives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LootKind {
    /// `min..=max` of an item.
    Item { id: String, min: u32, max: u32 },
    /// One roll of another table.
    Table(String),
    /// Nothing.
    Nothing,
}

/// One weighted entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootEntryDef {
    pub weight: u32,
    pub kind: LootKind,
    /// The rarity tier the game shows for what it gives (0 common).
    #[serde(default)]
    pub rarity: u8,
    /// Tags the roller must have for this entry to be in the pick.
    #[serde(default)]
    pub required_tags: Vec<String>,
}

/// A loot table, as authored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootTableDef {
    pub id: String,
    /// Rolls made: `rolls.0..=rolls.1`.
    pub rolls: (u32, u32),
    pub entries: Vec<LootEntryDef>,
}

impl LootTableDef {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let def: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidAsset(format!("loot table: {e}")))?;
        def.validate_alone()?;
        Ok(def)
    }

    /// The checks that need no other table or catalog.
    pub fn validate_alone(&self) -> Result<(), GameplayError> {
        check_id("loot table", &self.id)?;
        let bad = |why: String| {
            Err(GameplayError::InvalidAsset(format!(
                "loot table `{}`: {why}",
                self.id
            )))
        };
        let (lo, hi) = self.rolls;
        if lo > hi || hi > MAX_LOOT_ROLLS {
            return bad(format!("rolls ({lo}, {hi}) must rise and be at most 64"));
        }
        if self.entries.is_empty() {
            return bad("has no entries".into());
        }
        for (i, e) in self.entries.iter().enumerate() {
            if e.weight == 0 {
                return bad(format!("entry {i} has weight 0"));
            }
            if let LootKind::Item { min, max, .. } = e.kind
                && (min > max || max == 0)
            {
                return bad(format!("entry {i}: count {min}..={max} is empty"));
            }
        }
        Ok(())
    }
}

/// An item a roll gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LootDrop {
    pub item: ItemId,
    pub count: u32,
    pub rarity: u8,
}

/// Who rolls: their tags pick which entries are in play.
#[derive(Clone, Copy, Default)]
pub struct LootCtx<'a> {
    pub tags: Option<&'a TagSet>,
    pub registry: Option<&'a TagRegistry>,
}

#[derive(Clone, Debug, PartialEq)]
enum Resolved {
    Item { item: ItemId, min: u32, max: u32 },
    Table(usize),
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
struct Table {
    rolls: (u32, u32),
    entries: Vec<(u32, Resolved, u8, Vec<String>)>,
}

/// Every loot table a game knows, checked against its items. A resource.
#[derive(Clone, Debug, PartialEq)]
pub struct LootTables {
    tables: Vec<Table>,
    by_id: BTreeMap<String, usize>,
}

impl euc_ecs::Resource for LootTables {}

impl LootTables {
    pub fn new(mut defs: Vec<LootTableDef>, catalog: &ItemCatalog) -> Result<Self, GameplayError> {
        for def in &defs {
            def.validate_alone()?;
        }
        defs.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(pair) = defs.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(GameplayError::InvalidAsset(format!(
                "loot table `{}` is defined twice",
                pair[0].id
            )));
        }
        let by_id: BTreeMap<String, usize> = defs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), i))
            .collect();
        let mut tables = Vec::with_capacity(defs.len());
        for def in &defs {
            let mut entries = Vec::with_capacity(def.entries.len());
            for e in &def.entries {
                let resolved = match &e.kind {
                    LootKind::Item { id, min, max } => Resolved::Item {
                        item: catalog.id(id).ok_or_else(|| {
                            GameplayError::InvalidAsset(format!(
                                "loot table `{}`: unknown item `{id}`",
                                def.id
                            ))
                        })?,
                        min: *min,
                        max: *max,
                    },
                    LootKind::Table(t) => Resolved::Table(*by_id.get(t).ok_or_else(|| {
                        GameplayError::InvalidAsset(format!(
                            "loot table `{}`: unknown table `{t}`",
                            def.id
                        ))
                    })?),
                    LootKind::Nothing => Resolved::Nothing,
                };
                entries.push((e.weight, resolved, e.rarity, e.required_tags.clone()));
            }
            tables.push(Table {
                rolls: def.rolls,
                entries,
            });
        }
        let this = Self { tables, by_id };
        // Depth and cycles: the longest chain below each table, depth-first.
        for (i, def) in defs.iter().enumerate() {
            let depth = this.depth(i, &mut Vec::new()).map_err(|chain| {
                GameplayError::InvalidAsset(format!("loot table `{}`: {chain}", def.id))
            })?;
            if depth > MAX_LOOT_DEPTH {
                return Err(GameplayError::InvalidAsset(format!(
                    "loot table `{}` nests {depth} deep, at most {MAX_LOOT_DEPTH}",
                    def.id
                )));
            }
        }
        Ok(this)
    }

    /// How deep `table` nests (1 for a table of items only), or the cycle it is in.
    fn depth(&self, table: usize, path: &mut Vec<usize>) -> Result<usize, String> {
        if path.contains(&table) {
            return Err("its tables nest in a cycle".into());
        }
        if path.len() > MAX_LOOT_DEPTH {
            return Ok(path.len() + 1);
        }
        path.push(table);
        let mut deepest = 0;
        for (_, r, _, _) in &self.tables[table].entries {
            if let Resolved::Table(t) = r {
                deepest = deepest.max(self.depth(*t, path)?);
            }
        }
        path.pop();
        Ok(deepest + 1)
    }

    /// A table's index, for [`LootTables::roll`].
    pub fn table(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// Rolls `table` and appends what it gives to `out`, in roll order.
    pub fn roll(&self, table: usize, ctx: &LootCtx, rng: &mut Rng, out: &mut Vec<LootDrop>) {
        let Some(t) = self.tables.get(table) else {
            return;
        };
        let rolls = pick_range(rng, t.rolls.0, t.rolls.1);
        for _ in 0..rolls {
            self.roll_once(table, ctx, rng, out);
        }
    }

    fn roll_once(&self, table: usize, ctx: &LootCtx, rng: &mut Rng, out: &mut Vec<LootDrop>) {
        let t = &self.tables[table];
        let eligible = |tags: &Vec<String>| tags.is_empty() || has_tags(ctx, tags);
        let total: u64 = t
            .entries
            .iter()
            .filter(|e| eligible(&e.3))
            .map(|e| u64::from(e.0))
            .sum();
        if total == 0 {
            return;
        }
        let mut at = ((u128::from(rng.next_u64()) * u128::from(total)) >> 64) as u64;
        for (weight, resolved, rarity, tags) in &t.entries {
            if !eligible(tags) {
                continue;
            }
            if at >= u64::from(*weight) {
                at -= u64::from(*weight);
                continue;
            }
            match *resolved {
                Resolved::Item { item, min, max } => out.push(LootDrop {
                    item,
                    count: pick_range(rng, min, max),
                    rarity: *rarity,
                }),
                Resolved::Table(next) => self.roll_once(next, ctx, rng, out),
                Resolved::Nothing => {}
            }
            return;
        }
    }
}

fn has_tags(ctx: &LootCtx, names: &[String]) -> bool {
    let (Some(tags), Some(registry)) = (ctx.tags, ctx.registry) else {
        return false;
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    registry
        .set(&names)
        .is_ok_and(|required| tags.has_all(&required))
}

/// A uniform integer in `lo..=hi`, by a 128-bit multiply.
fn pick_range(rng: &mut Rng, lo: u32, hi: u32) -> u32 {
    let span = u128::from(hi - lo) + 1;
    lo + ((u128::from(rng.next_u64()) * span) >> 64) as u32
}

/// The stream a container's `roll_index`-th roll draws from.
pub fn loot_rng(world_seed: u64, container: EntityGuid, roll_index: u64) -> Rng {
    let seed = HashRng::new(world_seed).u64(container.0, roll_index, StreamId::from_name("loot"));
    Rng::stream(seed, StreamId::from_name("loot"))
}

/// A loot table run many times: how many of each item, sorted by item id string. For the
/// `gameplay_simulate_loot` tool and tests.
pub fn simulate_loot(
    tables: &LootTables,
    catalog: &ItemCatalog,
    table: usize,
    rolls: u32,
    seed: u64,
) -> BTreeMap<String, u64> {
    let mut histogram = BTreeMap::new();
    let mut out = Vec::new();
    let ctx = LootCtx::default();
    for i in 0..rolls {
        let mut rng = loot_rng(seed, EntityGuid(1), u64::from(i));
        out.clear();
        tables.roll(table, &ctx, &mut rng, &mut out);
        for drop in &out {
            let name = catalog
                .def(drop.item)
                .map(|d| d.id.clone())
                .unwrap_or_default();
            *histogram.entry(name).or_insert(0) += u64::from(drop.count);
        }
    }
    histogram
}
