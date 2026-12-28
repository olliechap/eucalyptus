//! Items and inventories (GAME-17): item definitions, slot layouts, and atomic transactions.
//!
//! Items are data (`.item.ron`, [`ItemDef`]) gathered into an [`ItemCatalog`] resource, which
//! interns their string ids to [`ItemId`]s in sorted order. An `ItemId` is a runtime index: it is
//! never saved or sent, so saves and the wire carry the string id. An [`Inventory`] is a
//! component over an [`InventoryLayout`] (`.inventory.ron`): an ordered list of general and
//! equipment slots and an optional weight capacity. Each slot holds at most one [`Stack`].
//!
//! Every change goes through an [`InventoryTxn`]: a list of [`InventoryOp`]s that is checked on
//! a copy and committed all at once or not at all, so items are never duplicated or lost
//! (invariant 5). [`apply_txn`] runs one now; [`submit_txn`] queues one for
//! `gameplay.interaction`, which applies the queue in `(owner, txn_id)` order after its use
//! requests and sends an [`InventoryTxnResult`] for each. [`give`] and [`take`] are for authority
//! code (quest grants, shops). All of this is authority-side code, like damage: client
//! prediction and replication are a later networked WP, which gates it on a dedicated server.
//!
//! All quantities are integers: weights are whole grams, converted once when the catalog is
//! built, so a capacity check is exact on every machine.
//!
//! Not built: grid layouts with item footprints, containers that stream with world cells, an
//! item's `use_ability` (GAME-18): [`InventoryOp::Consume`] removes items and sends
//! [`ItemConsumed`] for the game to answer. [`crate::Carried`] stays the simple counter for games
//! without slots, and weapons draw ammo from it.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Component, Entity, Event, Resource, World};
use euc_physics::WorldTransform;
use euc_reflect::LocKey;
use serde::{Deserialize, Serialize};

use crate::interaction::{InteractAction, Interactable};
use crate::GameplayError;

/// An item definition file's extension.
pub const ITEM_EXTENSION: &str = ".item.ron";
/// An inventory layout file's extension.
pub const INVENTORY_LAYOUT_EXTENSION: &str = ".inventory.ron";
/// How near a dropped pickup can be used from, in metres.
pub const DROP_RANGE_M: f32 = 2.5;
/// The prompt a dropped pickup shows.
pub const DROP_PROMPT: LocKey = LocKey::from_id("gameplay.pickup");

/// One kind of item, as authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemDef {
    /// The item's id: non-empty, `[a-z0-9_.:-]` only, unique in the catalog. Saves and pickups
    /// name items by it.
    pub id: String,
    /// The item's name for the UI.
    pub name: LocKey,
    /// A gameplay tag naming its category, if it has one.
    #[serde(default)]
    pub category: Option<String>,
    /// The most one slot holds; at least 1.
    pub max_stack: u32,
    /// Weight of one, in kilograms; converted to whole grams when the catalog is built.
    #[serde(default)]
    pub weight_kg: f32,
    /// The equipment slot tag it can be equipped in, if any.
    #[serde(default)]
    pub equip: Option<String>,
    /// The ability (by id) that [`InventoryOp::Use`] activates, using up one (GAME-18).
    #[serde(default)]
    pub use_ability: Option<String>,
}

impl ItemDef {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let def: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidAsset(format!("item: {e}")))?;
        def.validate()?;
        Ok(def)
    }

    pub fn validate(&self) -> Result<(), GameplayError> {
        check_id("item", &self.id)?;
        let bad = |why: &str| {
            Err(GameplayError::InvalidAsset(format!(
                "item `{}`: {why}",
                self.id
            )))
        };
        if self.max_stack == 0 {
            return bad("max_stack is 0");
        }
        if !(self.weight_kg.is_finite() && self.weight_kg >= 0.0) {
            return bad("weight_kg is not finite and non-negative");
        }
        if grams(self.weight_kg).is_none() {
            return bad("weight_kg is over 4,000 t");
        }
        if self.equip.as_deref().is_some_and(str::is_empty) {
            return bad("equip names an empty slot tag");
        }
        if let Some(ability) = &self.use_ability {
            check_id("use_ability", ability)?;
        }
        Ok(())
    }
}

/// Checks an item or loot table id: non-empty and `[a-z0-9_.:-]` only.
pub(crate) fn check_id(what: &str, id: &str) -> Result<(), GameplayError> {
    let ok = !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b':' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(GameplayError::InvalidAsset(format!(
            "{what} id {id:?} must be 1 to 128 of a-z, 0-9, _ . : -"
        )))
    }
}

/// Kilograms to whole grams, rounded; `None` past `u32::MAX` grams.
fn grams(kg: f32) -> Option<u32> {
    let g = (f64::from(kg) * 1000.0).round();
    (g >= 0.0 && g <= f64::from(u32::MAX)).then_some(g as u32)
}

/// An item kind's index in its [`ItemCatalog`]. Runtime only: never saved or sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u32);

/// Every item kind a game knows, sorted by id. A resource.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemCatalog {
    items: Vec<ItemDef>,
    weight_g: Vec<u32>,
    by_id: BTreeMap<String, ItemId>,
    hash: u64,
}

impl Resource for ItemCatalog {}

impl ItemCatalog {
    /// A catalog of `defs`, each validated; a duplicate id is refused.
    pub fn new(mut defs: Vec<ItemDef>) -> Result<Self, GameplayError> {
        for def in &defs {
            def.validate()?;
        }
        defs.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(pair) = defs.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(GameplayError::InvalidAsset(format!(
                "item id `{}` is defined twice",
                pair[0].id
            )));
        }
        if defs.len() > u32::MAX as usize {
            return Err(GameplayError::InvalidAsset("too many items".into()));
        }
        let weight_g = defs
            .iter()
            .map(|d| grams(d.weight_kg).unwrap_or(0))
            .collect();
        let by_id = defs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), ItemId(i as u32)))
            .collect();
        let canonical = serde_json::to_vec(&defs)
            .map_err(|e| GameplayError::InvalidAsset(format!("item catalog: {e}")))?;
        let digest = blake3::hash(&canonical);
        let mut word = [0u8; 8];
        word.copy_from_slice(&digest.as_bytes()[..8]);
        Ok(Self {
            items: defs,
            weight_g,
            by_id,
            hash: u64::from_le_bytes(word),
        })
    }

    /// The item with this string id.
    pub fn id(&self, id: &str) -> Option<ItemId> {
        self.by_id.get(id).copied()
    }

    /// An item's definition.
    pub fn def(&self, item: ItemId) -> Option<&ItemDef> {
        self.items.get(item.0 as usize)
    }

    /// One item's weight in whole grams.
    pub fn weight_g(&self, item: ItemId) -> u32 {
        self.weight_g.get(item.0 as usize).copied().unwrap_or(0)
    }

    /// Every definition, sorted by id.
    pub fn defs(&self) -> &[ItemDef] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// A hash of every definition, so two machines can check they hold the same catalog.
    pub fn content_hash(&self) -> u64 {
        self.hash
    }
}

/// What a slot accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotKind {
    /// Any item.
    General,
    /// Only items whose `equip` tag is this one.
    Equipment(String),
}

/// An inventory's slots, as authored (`.inventory.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InventoryLayout {
    pub name: String,
    /// The slots in order; at least one.
    pub slots: Vec<SlotKind>,
    /// The most the whole inventory may weigh, in kilograms.
    #[serde(default)]
    pub max_weight_kg: Option<f32>,
}

impl InventoryLayout {
    /// The most slots a layout has.
    pub const MAX_SLOTS: usize = 1024;

    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let layout: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidAsset(format!("inventory layout: {e}")))?;
        layout.validate()?;
        Ok(layout)
    }

    pub fn validate(&self) -> Result<(), GameplayError> {
        let bad = |why: &str| {
            Err(GameplayError::InvalidAsset(format!(
                "inventory layout `{}`: {why}",
                self.name
            )))
        };
        if self.slots.is_empty() {
            return bad("has no slots");
        }
        if self.slots.len() > Self::MAX_SLOTS {
            return bad("has more than 1,024 slots");
        }
        if self
            .slots
            .iter()
            .any(|s| matches!(s, SlotKind::Equipment(t) if t.is_empty()))
        {
            return bad("an equipment slot has an empty tag");
        }
        if let Some(w) = self.max_weight_kg
            && !(w.is_finite() && w >= 0.0 && grams(w).is_some())
        {
            return bad("max_weight_kg is not a finite weight");
        }
        Ok(())
    }

    /// The capacity in whole grams, if it has one.
    pub fn max_weight_g(&self) -> Option<u32> {
        self.max_weight_kg.and_then(grams)
    }
}

/// Some of one item in a slot; `count` is at least 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stack {
    pub item: ItemId,
    pub count: u32,
}

/// The items an entity holds, slot by slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Inventory {
    layout: Arc<InventoryLayout>,
    slots: Vec<Option<Stack>>,
}

impl Component for Inventory {}

impl Inventory {
    /// An empty inventory over `layout`.
    pub fn new(layout: Arc<InventoryLayout>) -> Self {
        let slots = vec![None; layout.slots.len()];
        Self { layout, slots }
    }

    pub fn layout(&self) -> &InventoryLayout {
        &self.layout
    }

    pub fn slots(&self) -> &[Option<Stack>] {
        &self.slots
    }

    pub fn slot(&self, slot: u16) -> Option<Stack> {
        self.slots.get(slot as usize).copied().flatten()
    }

    /// How many of `item` it holds in all slots.
    pub fn count(&self, item: ItemId) -> u64 {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.item == item)
            .map(|s| u64::from(s.count))
            .sum()
    }

    /// The whole inventory's weight in grams.
    pub fn weight_g(&self, catalog: &ItemCatalog) -> u64 {
        self.slots
            .iter()
            .flatten()
            .map(|s| u64::from(s.count) * u64::from(catalog.weight_g(s.item)))
            .sum()
    }

    /// True when `item` may sit in `slot`.
    fn accepts(&self, catalog: &ItemCatalog, slot: usize, item: ItemId) -> bool {
        match &self.layout.slots[slot] {
            SlotKind::General => true,
            SlotKind::Equipment(tag) => catalog
                .def(item)
                .and_then(|d| d.equip.as_deref())
                .is_some_and(|e| e == tag),
        }
    }

    /// How many of `item` the weight capacity has room for.
    fn room_by_weight(&self, catalog: &ItemCatalog, item: ItemId) -> u32 {
        let unit = u64::from(catalog.weight_g(item));
        match (self.layout.max_weight_g(), unit) {
            (Some(cap), u) if u > 0 => (u64::from(cap).saturating_sub(self.weight_g(catalog)) / u)
                .min(u64::from(u32::MAX)) as u32,
            _ => u32::MAX,
        }
    }

    /// An empty inventory over the same layout.
    pub(crate) fn emptied(&self) -> Self {
        Self::new(Arc::clone(&self.layout))
    }

    /// Puts up to `count` of `item` in one empty slot, within its kind, the stack limit and the
    /// weight capacity. Returns how many fit: none when the slot is filled or does not exist.
    pub(crate) fn fill_slot(
        &mut self,
        catalog: &ItemCatalog,
        slot: u16,
        item: ItemId,
        count: u32,
    ) -> u32 {
        let i = slot as usize;
        let Some(def) = catalog.def(item) else {
            return 0;
        };
        if !matches!(self.slots.get(i), Some(None)) || !self.accepts(catalog, i, item) {
            return 0;
        }
        let n = count
            .min(def.max_stack)
            .min(self.room_by_weight(catalog, item));
        if n > 0 {
            self.slots[i] = Some(Stack { item, count: n });
        }
        n
    }

    /// Adds up to `count` of `item`: onto its own stacks first, then into empty slots, in slot
    /// order, general slots only, within the weight capacity. Returns how many fit.
    pub(crate) fn add(&mut self, catalog: &ItemCatalog, item: ItemId, count: u32) -> u32 {
        let Some(def) = catalog.def(item) else {
            return 0;
        };
        let mut left = count.min(self.room_by_weight(catalog, item));
        let wanted = left;
        for slot in self.slots.iter_mut().flatten() {
            if left == 0 {
                break;
            }
            if slot.item == item && slot.count < def.max_stack {
                let n = left.min(def.max_stack - slot.count);
                slot.count += n;
                left -= n;
            }
        }
        for i in 0..self.slots.len() {
            if left == 0 {
                break;
            }
            if self.slots[i].is_none() && self.layout.slots[i] == SlotKind::General {
                let n = left.min(def.max_stack);
                self.slots[i] = Some(Stack { item, count: n });
                left -= n;
            }
        }
        wanted - left
    }

    /// Removes up to `count` of `item`, from the last slots first. Returns how many it removed.
    fn remove(&mut self, item: ItemId, count: u32) -> u32 {
        let mut left = count;
        for slot in self.slots.iter_mut().rev() {
            if left == 0 {
                break;
            }
            if let Some(s) = slot
                && s.item == item
            {
                let n = left.min(s.count);
                s.count -= n;
                left -= n;
                if s.count == 0 {
                    *slot = None;
                }
            }
        }
        count - left
    }
}

/// One change in a transaction. Slots are indices into the owner's layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InventoryOp {
    /// Moves `count` from one slot to another: into an empty slot, onto the same item (all of it
    /// must fit), or, when `count` is the whole stack, swapping with a different item.
    Move { from: u16, to: u16, count: u32 },
    /// Moves `count`, less than the whole stack, into an empty slot.
    Split { from: u16, to: u16, count: u32 },
    /// Moves a whole stack into an equipment slot whose tag the item's `equip` names, swapping
    /// with what is there. Sends [`ItemEquipped`].
    Equip { from: u16, to: u16 },
    /// Drops `count` from a slot as a pickup at the owner's feet.
    Drop { slot: u16, count: u32 },
    /// Uses up `count` from a slot. Sends [`ItemConsumed`] for the game to answer.
    Consume { slot: u16, count: u32 },
    /// Uses one item from a slot by activating its `use_ability` on the owner. The whole
    /// transaction is refused if the item has none or the activation would be refused; at most
    /// one per transaction. Sends [`ItemUsed`].
    Use { slot: u16 },
    /// Takes what fits from a pickup in reach (interaction's reach and required tags).
    Pickup { source: Entity },
}

/// A list of ops applied together or not at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryTxn {
    pub txn_id: u32,
    pub ops: Vec<InventoryOp>,
}

impl InventoryTxn {
    /// The most ops one transaction holds.
    pub const MAX_OPS: usize = 16;
}

/// Why a transaction was refused; `op` is the index of the op that failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InventoryError {
    #[error("entity has no inventory")]
    NoInventory,
    #[error("the world has no item catalog")]
    NoCatalog,
    #[error("a transaction holds {0} ops, at most 16")]
    TooManyOps(usize),
    #[error("op {op}: slot {slot} is out of range")]
    BadSlot { op: usize, slot: u16 },
    #[error("op {op}: slot {slot} is empty")]
    EmptySlot { op: usize, slot: u16 },
    #[error("op {op}: a count of {count} is not in the slot")]
    BadCount { op: usize, count: u32 },
    #[error("op {op}: the destination cannot take it")]
    NoRoom { op: usize },
    #[error("op {op}: the item does not fit that slot")]
    WrongSlot { op: usize },
    #[error("op {op}: the pickup is out of reach or not usable")]
    OutOfReach { op: usize },
    #[error("op {op}: nothing from the pickup fits")]
    NothingTaken { op: usize },
    #[error("unknown item `{0}`")]
    UnknownItem(String),
    #[error("the owner has no transform to drop at")]
    NoPlace,
    #[error("op {op}: the item has no use_ability")]
    NotUsable { op: usize },
    #[error("op {op}: a transaction uses at most one item")]
    OneUsePerTxn { op: usize },
    #[error("unknown ability `{0}`")]
    UnknownAbility(String),
    #[error("op {op}: the ability refused: {failure}")]
    Activation {
        op: usize,
        failure: crate::ActivationFailure,
    },
}

/// What a committed transaction did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TxnApplied {
    /// Pickups the drops spawned.
    pub dropped: Vec<Entity>,
    /// Items taken from pickups, by item.
    pub picked_up: Vec<(ItemId, u32)>,
    /// Items consumed, by item.
    pub consumed: Vec<(ItemId, u32)>,
    /// The item a `Use` used and the activation it started.
    pub used: Option<(ItemId, crate::ActivationKey)>,
}

/// A transaction's outcome, sent by `gameplay.interaction` for each queued one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryTxnResult {
    pub owner: Entity,
    pub txn_id: u32,
    pub result: Result<TxnApplied, InventoryError>,
}

impl Event for InventoryTxnResult {}

/// An item went into an equipment slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemEquipped {
    pub owner: Entity,
    pub slot: u16,
    pub item: ItemId,
}

impl Event for ItemEquipped {}

/// Items were used up; the game decides what they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemConsumed {
    pub owner: Entity,
    pub item: ItemId,
    pub count: u32,
}

impl Event for ItemConsumed {}

/// An item was used: one of it is gone and its `use_ability` activated with `key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemUsed {
    pub owner: Entity,
    pub item: ItemId,
    pub key: crate::ActivationKey,
}

impl Event for ItemUsed {}

/// Transactions waiting for `gameplay.interaction`.
#[derive(Clone, Debug, Default)]
pub struct InventoryTxns {
    pending: Vec<(Entity, InventoryTxn)>,
}

impl Resource for InventoryTxns {}

/// Queues `txn` for `owner`; `gameplay.interaction` applies it this tick.
pub fn submit_txn(world: &mut World, owner: Entity, txn: InventoryTxn) {
    if world.resource::<InventoryTxns>().is_none() {
        world.insert_resource(InventoryTxns::default());
    }
    if let Some(q) = world.resource_mut::<InventoryTxns>() {
        q.pending.push((owner, txn));
    }
}

/// Applies the queued transactions in `(owner, txn_id)` order (queue order breaks ties) and
/// sends an [`InventoryTxnResult`] for each. Run by `gameplay.interaction`.
pub fn apply_queued_txns(world: &mut World) {
    let mut pending = match world.resource_mut::<InventoryTxns>() {
        Some(q) if !q.pending.is_empty() => std::mem::take(&mut q.pending),
        _ => return,
    };
    pending.sort_by_key(|(owner, txn)| (owner.to_bits(), txn.txn_id));
    for (owner, txn) in pending {
        let result = apply_txn(world, owner, &txn);
        world.send_event(InventoryTxnResult {
            owner,
            txn_id: txn.txn_id,
            result,
        });
    }
}

/// A pickup's items as the transaction sees them.
struct PickupDraft {
    source: Entity,
    interactable: Interactable,
}

/// Checks every op of `txn` on a copy of `owner`'s inventory and the pickups it touches, then
/// commits them all, or returns the first op's error and changes nothing.
pub fn apply_txn(
    world: &mut World,
    owner: Entity,
    txn: &InventoryTxn,
) -> Result<TxnApplied, InventoryError> {
    if txn.ops.len() > InventoryTxn::MAX_OPS {
        return Err(InventoryError::TooManyOps(txn.ops.len()));
    }
    let catalog = world
        .resource::<ItemCatalog>()
        .ok_or(InventoryError::NoCatalog)?
        .clone();
    let mut inv = world
        .get::<Inventory>(owner)
        .cloned()
        .ok_or(InventoryError::NoInventory)?;
    let mut drafts: Vec<PickupDraft> = Vec::new();
    let mut drops: Vec<(ItemId, u32)> = Vec::new();
    let mut applied = TxnApplied::default();
    let mut equipped: Vec<(u16, ItemId)> = Vec::new();
    let mut use_pending: Option<(ItemId, crate::AbilityId)> = None;
    let cap = inv.layout.max_weight_g().map(u64::from);
    for (op_index, op) in txn.ops.iter().enumerate() {
        let n = inv.slots.len();
        let slot_ok = |slot: u16| {
            if (slot as usize) < n {
                Ok(slot as usize)
            } else {
                Err(InventoryError::BadSlot { op: op_index, slot })
            }
        };
        match *op {
            InventoryOp::Move { from, to, count } | InventoryOp::Split { from, to, count } => {
                let split = matches!(op, InventoryOp::Split { .. });
                let (f, t) = (slot_ok(from)?, slot_ok(to)?);
                let src = inv.slots[f].ok_or(InventoryError::EmptySlot {
                    op: op_index,
                    slot: from,
                })?;
                let whole = count == src.count;
                if count == 0 || count > src.count || f == t || (split && whole) {
                    return Err(InventoryError::BadCount {
                        op: op_index,
                        count,
                    });
                }
                if !inv.accepts(&catalog, t, src.item) {
                    return Err(InventoryError::WrongSlot { op: op_index });
                }
                let max = catalog.def(src.item).map_or(0, |d| d.max_stack);
                match inv.slots[t] {
                    None => {
                        inv.slots[t] = Some(Stack {
                            item: src.item,
                            count,
                        });
                    }
                    Some(dst) if !split && dst.item == src.item => {
                        if dst.count + count > max {
                            return Err(InventoryError::NoRoom { op: op_index });
                        }
                        inv.slots[t] = Some(Stack {
                            item: dst.item,
                            count: dst.count + count,
                        });
                    }
                    Some(dst) if !split && whole => {
                        if !inv.accepts(&catalog, f, dst.item) {
                            return Err(InventoryError::WrongSlot { op: op_index });
                        }
                        inv.slots[t] = Some(src);
                        inv.slots[f] = Some(dst);
                        continue;
                    }
                    Some(_) => return Err(InventoryError::NoRoom { op: op_index }),
                }
                inv.slots[f] = (!whole).then_some(Stack {
                    item: src.item,
                    count: src.count - count,
                });
            }
            InventoryOp::Equip { from, to } => {
                let (f, t) = (slot_ok(from)?, slot_ok(to)?);
                let src = inv.slots[f].ok_or(InventoryError::EmptySlot {
                    op: op_index,
                    slot: from,
                })?;
                if f == t
                    || !matches!(inv.layout.slots[t], SlotKind::Equipment(_))
                    || !inv.accepts(&catalog, t, src.item)
                {
                    return Err(InventoryError::WrongSlot { op: op_index });
                }
                let back = inv.slots[t];
                if let Some(b) = back
                    && !inv.accepts(&catalog, f, b.item)
                {
                    return Err(InventoryError::WrongSlot { op: op_index });
                }
                inv.slots[t] = Some(src);
                inv.slots[f] = back;
                equipped.push((to, src.item));
            }
            InventoryOp::Drop { slot, count } | InventoryOp::Consume { slot, count } => {
                let s = slot_ok(slot)?;
                let src = inv.slots[s].ok_or(InventoryError::EmptySlot { op: op_index, slot })?;
                if count == 0 || count > src.count {
                    return Err(InventoryError::BadCount {
                        op: op_index,
                        count,
                    });
                }
                inv.slots[s] = (count < src.count).then_some(Stack {
                    item: src.item,
                    count: src.count - count,
                });
                if matches!(op, InventoryOp::Drop { .. }) {
                    drops.push((src.item, count));
                } else {
                    applied.consumed.push((src.item, count));
                }
            }
            InventoryOp::Use { slot } => {
                if use_pending.is_some() {
                    return Err(InventoryError::OneUsePerTxn { op: op_index });
                }
                let s = slot_ok(slot)?;
                let src = inv.slots[s].ok_or(InventoryError::EmptySlot { op: op_index, slot })?;
                let name = catalog
                    .def(src.item)
                    .and_then(|d| d.use_ability.clone())
                    .ok_or(InventoryError::NotUsable { op: op_index })?;
                let ability = world
                    .resource::<crate::AbilityLibrary>()
                    .and_then(|l| l.id(&name))
                    .ok_or(InventoryError::UnknownAbility(name))?;
                crate::can_activate(world, owner, ability).map_err(|failure| {
                    InventoryError::Activation {
                        op: op_index,
                        failure,
                    }
                })?;
                inv.slots[s] = (src.count > 1).then_some(Stack {
                    item: src.item,
                    count: src.count - 1,
                });
                use_pending = Some((src.item, ability));
            }
            InventoryOp::Pickup { source } => {
                if !crate::interaction::usable(world, owner, source) {
                    return Err(InventoryError::OutOfReach { op: op_index });
                }
                let at = match drafts.iter().position(|d| d.source == source) {
                    Some(i) => i,
                    None => {
                        let interactable = world
                            .get::<Interactable>(source)
                            .cloned()
                            .ok_or(InventoryError::OutOfReach { op: op_index })?;
                        drafts.push(PickupDraft {
                            source,
                            interactable,
                        });
                        drafts.len() - 1
                    }
                };
                let InteractAction::Pickup { items } = &mut drafts[at].interactable.action else {
                    return Err(InventoryError::OutOfReach { op: op_index });
                };
                let mut took = 0u64;
                for (name, count) in items.iter_mut() {
                    let item = catalog
                        .id(name)
                        .ok_or_else(|| InventoryError::UnknownItem(name.clone()))?;
                    let got = inv.add(&catalog, item, *count);
                    *count -= got;
                    took += u64::from(got);
                    if got > 0 {
                        applied.picked_up.push((item, got));
                    }
                }
                items.retain(|(_, c)| *c > 0);
                if took == 0 {
                    return Err(InventoryError::NothingTaken { op: op_index });
                }
            }
        }
        if let Some(cap) = cap
            && inv.weight_g(&catalog) > cap
        {
            return Err(InventoryError::NoRoom { op: op_index });
        }
    }
    let place = if drops.is_empty() {
        None
    } else {
        Some(
            world
                .get::<WorldTransform>(owner)
                .copied()
                .ok_or(InventoryError::NoPlace)?,
        )
    };
    // Commit: nothing below can fail.
    let _ = world.insert(owner, inv);
    for draft in drafts {
        let empty = matches!(&draft.interactable.action, InteractAction::Pickup { items } if items.is_empty());
        if empty {
            let _ = world.despawn(draft.source);
        } else {
            let _ = world.insert(draft.source, draft.interactable);
        }
    }
    if let Some(place) = place {
        for (item, count) in drops {
            let name = catalog.def(item).map(|d| d.id.clone()).unwrap_or_default();
            let e = world.spawn();
            let _ = world.insert(e, WorldTransform::at(place.position));
            let _ = world.insert(
                e,
                Interactable {
                    prompt: DROP_PROMPT,
                    hold_secs: 0.0,
                    range_m: DROP_RANGE_M,
                    required_tags: Vec::new(),
                    action: InteractAction::Pickup {
                        items: vec![(name, count)],
                    },
                    enabled: true,
                },
            );
            applied.dropped.push(e);
        }
    }
    for (slot, item) in equipped {
        world.send_event(ItemEquipped { owner, slot, item });
    }
    for &(item, count) in &applied.consumed {
        world.send_event(ItemConsumed { owner, item, count });
    }
    if let Some((item, ability)) = use_pending {
        // Checked above against the same tags and attributes: the other ops change neither.
        match crate::try_activate(world, owner, ability, Some(owner)) {
            Ok(key) => {
                applied.used = Some((item, key));
                world.send_event(ItemUsed { owner, item, key });
            }
            Err(_) => {
                // Not reached; if it were, the item goes back rather than being lost.
                if let Some(mut inv) = world.get::<Inventory>(owner).cloned() {
                    inv.add(&catalog, item, 1);
                    let _ = world.insert(owner, inv);
                }
            }
        }
    }
    Ok(applied)
}

/// Adds up to `count` of the item `id` to `owner`'s inventory (authority code: quest grants,
/// shops, loot). Returns how many fit.
pub fn give(world: &mut World, owner: Entity, id: &str, count: u32) -> Result<u32, InventoryError> {
    let catalog = world
        .resource::<ItemCatalog>()
        .ok_or(InventoryError::NoCatalog)?
        .clone();
    let item = catalog
        .id(id)
        .ok_or_else(|| InventoryError::UnknownItem(id.into()))?;
    let mut inv = world
        .get::<Inventory>(owner)
        .cloned()
        .ok_or(InventoryError::NoInventory)?;
    let got = inv.add(&catalog, item, count);
    let _ = world.insert(owner, inv);
    Ok(got)
}

/// Removes up to `count` of the item `id` from `owner`'s inventory. Returns how many it removed.
pub fn take(world: &mut World, owner: Entity, id: &str, count: u32) -> Result<u32, InventoryError> {
    let item = world
        .resource::<ItemCatalog>()
        .ok_or(InventoryError::NoCatalog)?
        .id(id)
        .ok_or_else(|| InventoryError::UnknownItem(id.into()))?;
    let mut inv = world
        .get::<Inventory>(owner)
        .cloned()
        .ok_or(InventoryError::NoInventory)?;
    let removed = inv.remove(item, count);
    let _ = world.insert(owner, inv);
    Ok(removed)
}

/// Moves what fits of a pickup's items into `user`'s inventory: interaction's `Pickup` action
/// for a user with an [`Inventory`]. Items the catalog does not know stay on the pickup.
pub(crate) fn pick_up_into(
    world: &mut World,
    user: Entity,
    items: &mut Vec<(String, u32)>,
) -> Vec<(String, u32)> {
    let Some(catalog) = world.resource::<ItemCatalog>().cloned() else {
        return Vec::new();
    };
    let Some(mut inv) = world.get::<Inventory>(user).cloned() else {
        return Vec::new();
    };
    let mut taken = Vec::new();
    for (name, count) in items.iter_mut() {
        let Some(item) = catalog.id(name) else {
            continue;
        };
        let got = inv.add(&catalog, item, *count);
        *count -= got;
        if got > 0 {
            taken.push((name.clone(), got));
        }
    }
    items.retain(|(_, c)| *c > 0);
    let _ = world.insert(user, inv);
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, max_stack: u32, weight_kg: f32, equip: Option<&str>) -> ItemDef {
        ItemDef {
            id: id.into(),
            name: LocKey::from_id(id),
            category: None,
            max_stack,
            weight_kg,
            equip: equip.map(Into::into),
            use_ability: None,
        }
    }

    #[test]
    fn a_catalog_sorts_interns_and_refuses_bad_ids() {
        let catalog = ItemCatalog::new(vec![
            item("ration", 10, 0.25, None),
            item("arrow", 50, 0.02, None),
        ])
        .unwrap();
        assert_eq!(catalog.id("arrow"), Some(ItemId(0)));
        assert_eq!(catalog.id("ration"), Some(ItemId(1)));
        assert_eq!(catalog.weight_g(ItemId(1)), 250);
        let again = ItemCatalog::new(vec![
            item("arrow", 50, 0.02, None),
            item("ration", 10, 0.25, None),
        ])
        .unwrap();
        assert_eq!(catalog.content_hash(), again.content_hash());
        for bad in [
            vec![item("Arrow", 1, 0.0, None)],
            vec![item("", 1, 0.0, None)],
            vec![item("a b", 1, 0.0, None)],
            vec![item("a", 0, 0.0, None)],
            vec![item("a", 1, f32::NAN, None)],
            vec![item("a", 1, 0.0, None), item("a", 2, 0.0, None)],
        ] {
            assert!(ItemCatalog::new(bad).is_err());
        }
    }

    #[test]
    fn items_and_layouts_load_from_ron() {
        let def = ItemDef::from_ron(
            r#"(id: "lamp", name: 7, max_stack: 1, weight_kg: 1.5, equip: Some("hand"))"#,
        )
        .unwrap();
        assert_eq!(def.equip.as_deref(), Some("hand"));
        let layout = InventoryLayout::from_ron(
            r#"(name: "pack", slots: [General, General, Equipment("hand")], max_weight_kg: Some(20.0))"#,
        )
        .unwrap();
        assert_eq!(layout.max_weight_g(), Some(20_000));
        assert!(InventoryLayout::from_ron(r#"(name: "none", slots: [])"#).is_err());
    }
}
