//! Items in saves (GAME-63): how an [`Inventory`] is written, and how a load puts it back.
//!
//! A save names items by their string id and the slot they were in, never by [`ItemId`]. A load
//! puts them into the bag the live game gives the entity, whatever the bag was when it was saved:
//! first each item into its old slot, then the rest wherever it fits. A bag after a load is one a
//! transaction could have made, so slot kinds, stack limits and the weight capacity hold. What
//! does not fit any more, or has no bag yet, stays on the entity as [`SavedItems`] and goes into
//! the next save, so a patch that changes items or bags never loses any.

use euc_ecs::{Component, Entity, World};
use serde::{Deserialize, Serialize};

use crate::{Inventory, InventoryError, ItemCatalog, SaveError};

/// An entity's items in a save. A load of any record empties the live bag before it fills it, also
/// one that holds only `unplaced` items, saved when the entity had no bag; a save with no record
/// ([`PawnSave::items`](crate::PawnSave::items) is `None`) leaves the bag alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemsSave {
    /// The [`InventoryLayout::name`](crate::InventoryLayout::name) of the bag when it was saved,
    /// for a game that spawns the entity itself. A load does not read it.
    pub layout: String,
    /// The filled slots, ascending.
    pub slots: Vec<SlotSave>,
    /// Items an earlier load could not place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unplaced: Vec<ItemCount>,
}

/// A filled slot in a save.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotSave {
    pub slot: u16,
    pub item: String,
    pub count: u32,
}

/// Some of one item, by its string id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemCount {
    pub item: String,
    pub count: u32,
}

/// What a load could not put in an entity's [`Inventory`]. It goes into the next save.
/// [`place_saved_items`] tries again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedItems {
    /// The whole record: the entity had no `Inventory`, or the world no [`ItemCatalog`]. Call
    /// [`place_saved_items`] in the tick the bag is given: a save taken before that keeps what the
    /// bag holds, such as a starting kit, beside these items.
    Waiting(ItemsSave),
    /// The rest was placed. An item is here because the catalog no longer has it, or because the
    /// bag has no room for it.
    Left(Vec<ItemCount>),
}

impl Component for SavedItems {}

impl SavedItems {
    /// Every item it holds, a slot at a time.
    pub fn items(&self) -> impl Iterator<Item = (&str, u32)> {
        let (slots, rest) = match self {
            SavedItems::Waiting(save) => (&save.slots[..], &save.unplaced),
            SavedItems::Left(rest) => (&[][..], rest),
        };
        slots
            .iter()
            .map(|s| (s.item.as_str(), s.count))
            .chain(rest.iter().map(|i| (i.item.as_str(), i.count)))
    }
}

/// Adds `count` of `item` to `list`, in one entry an item unless the count would not fit in it.
fn push(list: &mut Vec<ItemCount>, item: &str, count: u32) {
    if count == 0 {
        return;
    }
    for entry in list.iter_mut().filter(|e| e.item == item) {
        if let Some(sum) = entry.count.checked_add(count) {
            entry.count = sum;
            return;
        }
    }
    list.push(ItemCount {
        item: item.into(),
        count,
    });
}

/// Adds `items` where they fit and returns the rest.
fn add_all<'a>(
    inventory: &mut Inventory,
    catalog: &ItemCatalog,
    items: impl Iterator<Item = (&'a str, u32)>,
) -> Vec<ItemCount> {
    let mut left = Vec::new();
    for (name, count) in items {
        let placed = catalog
            .id(name)
            .map_or(0, |item| inventory.add(catalog, item, count));
        push(&mut left, name, count - placed);
    }
    left
}

/// Fills an empty bag from a save and returns what does not fit.
fn fill(inventory: &mut Inventory, catalog: &ItemCatalog, save: &ItemsSave) -> Vec<ItemCount> {
    // Every slot gets its own item back before anything spreads into empty slots.
    let rest: Vec<(&str, u32)> = save
        .slots
        .iter()
        .map(|s| {
            let placed = catalog.id(&s.item).map_or(0, |item| {
                inventory.fill_slot(catalog, s.slot, item, s.count)
            });
            (s.item.as_str(), s.count - placed)
        })
        .collect();
    let unplaced = save.unplaced.iter().map(|i| (i.item.as_str(), i.count));
    add_all(inventory, catalog, rest.into_iter().chain(unplaced))
}

/// An entity's items for a save; `None` when it has neither a bag nor items waiting for one.
pub(crate) fn capture(world: &World, entity: Entity) -> Result<Option<ItemsSave>, SaveError> {
    let kept = world.get::<SavedItems>(entity);
    let Some(inventory) = world.get::<Inventory>(entity) else {
        return Ok(kept.map(|kept| match kept {
            SavedItems::Waiting(save) => save.clone(),
            SavedItems::Left(rest) => ItemsSave {
                unplaced: rest.clone(),
                ..ItemsSave::default()
            },
        }));
    };
    let catalog = world.resource::<ItemCatalog>();
    let mut slots = Vec::new();
    for (slot, stack) in inventory.slots().iter().enumerate() {
        let Some(stack) = stack else { continue };
        let def = catalog.and_then(|c| c.def(stack.item)).ok_or_else(|| {
            SaveError::Items(format!(
                "{entity:?} holds {:?} in slot {slot}, which no item catalog names",
                stack.item
            ))
        })?;
        slots.push(SlotSave {
            // A layout has at most 1,024 slots.
            slot: slot as u16,
            item: def.id.clone(),
            count: stack.count,
        });
    }
    // A `Waiting` record beside a bag was never placed: its items are kept, not its slots.
    let mut unplaced = Vec::new();
    for (item, count) in kept.into_iter().flat_map(SavedItems::items) {
        push(&mut unplaced, item, count);
    }
    Ok(Some(ItemsSave {
        layout: inventory.layout().name.clone(),
        slots,
        unplaced,
    }))
}

/// Gives a loaded entity its saved items: into its bag, in place of what the bag held, or into a
/// [`SavedItems`] that waits for one.
pub(crate) fn restore(world: &mut World, entity: Entity, save: &ItemsSave) {
    let _ = world.insert(entity, SavedItems::Waiting(save.clone()));
    // With no bag or no catalog yet the record goes on waiting.
    let _ = place_saved_items(world, entity);
}

/// Puts an entity's [`SavedItems`] into its [`Inventory`]: call it after giving a spawned entity
/// its bag, or once there is room. Returns how many items are still not placed; the component goes
/// when there are none, and an entity without one returns 0.
///
/// A record that was [`SavedItems::Waiting`] replaces what the bag holds, as a load does, so a
/// starting kit does not add to the saved items. [`SavedItems::Left`] only adds. Sends no
/// [`ItemEquipped`](crate::ItemEquipped).
pub fn place_saved_items(world: &mut World, entity: Entity) -> Result<u64, InventoryError> {
    let Some(saved) = world.get::<SavedItems>(entity) else {
        return Ok(0);
    };
    let inventory = world
        .get::<Inventory>(entity)
        .ok_or(InventoryError::NoInventory)?;
    let catalog = world
        .resource::<ItemCatalog>()
        .ok_or(InventoryError::NoCatalog)?;
    let (inventory, left) = match saved {
        SavedItems::Waiting(save) => {
            let mut empty = inventory.emptied();
            let left = fill(&mut empty, catalog, save);
            (empty, left)
        }
        SavedItems::Left(_) => {
            let mut inventory = inventory.clone();
            let left = add_all(&mut inventory, catalog, saved.items());
            (inventory, left)
        }
    };
    let count = left.iter().map(|i| u64::from(i.count)).sum();
    let _ = world.insert(entity, inventory);
    if left.is_empty() {
        let _ = world.remove::<SavedItems>(entity);
    } else {
        let _ = world.insert(entity, SavedItems::Left(left));
    }
    Ok(count)
}
