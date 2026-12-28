# Items, inventory and loot

A game with things to pick up, carry, equip, use and find in chests needs item definitions,
somewhere to hold them, a safe way to change what is held, and random loot that replays the same.

## Two ways to hold items

- **`Carried`** (`euc_gameplay`): a count per item id with optional limits. For a game with no
  slots: keys, coins, ammo. Weapons draw ammo from it. A pickup fills it when the user has no
  `Inventory`.
- **`Inventory`** (`euc_gameplay`, GAME-17): slots over a layout, stacks, equipment slots and a
  weight capacity, changed only through transactions. A pickup fills it when the user has one.

## Items and layouts are data

```ron
// content/items/lamp.item.ron
(id: "lamp", name: 4821, max_stack: 1, weight_kg: 1.5, equip: Some("hand"))
// content/items/bolt.item.ron
(id: "bolt", name: 77, max_stack: 20, weight_kg: 0.05)
// content/pack.inventory.ron
(name: "pack", slots: [General, General, General, General, Equipment("hand")], max_weight_kg: Some(25.0))
```

Ids are `a-z 0-9 _ . : -`. `name` is a `LocKey`. Build the catalog once and insert it:

```rust
let catalog = ItemCatalog::new(item_defs)?;          // sorted, checked, no duplicates
world.insert_resource(catalog);
world.insert(player, Inventory::new(Arc::new(InventoryLayout::from_ron(&text)?)))?;
give(&mut world, player, "bolt", 30)?;               // authority code: grants, shops, loot
```

`ItemId` is an index into the catalog for this run only; save and send the string id.

## Changing an inventory

Every change is an `InventoryTxn`: its ops all happen or none do, so items are never duplicated
or lost.

```rust
let txn = InventoryTxn { txn_id: 7, ops: vec![
    InventoryOp::Equip { from: 0, to: 4 },              // into a matching equipment slot
    InventoryOp::Split { from: 1, to: 2, count: 5 },
    InventoryOp::Drop { slot: 2, count: 5 },            // a pickup at the owner's feet
]};
submit_txn(&mut world, player, txn);                    // applied in gameplay.interaction
// or apply_txn(&mut world, player, &txn) to apply it now and get the result.
```

`gameplay.interaction` applies queued transactions after its use requests, in `(owner, txn_id)`
order, and sends `InventoryTxnResult`. `Equip` sends `ItemEquipped`; it does not spawn a weapon.
`Consume` sends `ItemConsumed`: what consuming does is the game's to answer. `Use { slot }` is
for an item with a `use_ability` (GAME-18): it uses up one and activates that ability on the
owner, or refuses the whole transaction (no `use_ability`, or the ability is not granted, on
cooldown, unaffordable or blocked), so nothing is lost; it sends `ItemUsed` with the activation's
key. One `Use` per transaction. See [Abilities](abilities.md). `Pickup` needs the pickup in
reach, with the user's required tags, exactly as using it does.

```ron
// content/items/potion.item.ron
(id: "potion", name: 912, max_stack: 5, use_ability: Some("drink_potion"))
```

## Loot

```ron
// content/loot/chest.loot.ron
(id: "chest", rolls: (1, 3), entries: [
    (weight: 6, kind: Item(id: "bolt", min: 5, max: 10)),
    (weight: 3, kind: Table("rare")),
    (weight: 1, kind: Item(id: "lamp", min: 1, max: 1), rarity: 2, required_tags: ["Role.Scout"]),
    (weight: 4, kind: Nothing),
])
```

```rust
let tables = LootTables::new(loot_defs, &catalog)?;  // unknown items, cycles, depth > 8: errors
let mut rng = loot_rng(world_seed, chest_guid, roll_index);
let mut drops = Vec::new();
tables.roll(tables.table("chest").unwrap(), &LootCtx::default(), &mut rng, &mut drops);
```

Roll only on the authority. The stream is keyed by the world seed, the container's `EntityGuid`
and the roll's index, so a replay rolls the same loot. `gameplay_simulate_loot` (engine tools)
rolls a table many times and returns the counts; `gameplay_validate_assets` checks the files.

## Saving items

A `Persistent` entity's `Inventory` and `Carried` are in its save, slot by slot and by item id.
A load puts them back in place of what the live bag holds, so a starting kit does not add to them.
`Carried` keeps the limits the live game gives it. Equipment effects are the game's: a load sends
no `ItemEquipped`, so set them from the slots after one.

When a patch takes out an item or changes a bag, what no longer fits stays on the entity in a
`SavedItems` component and goes into the next save. Show it to the player, and once there is
room, try again:

```rust
if let Some(saved) = world.get::<SavedItems>(player) {
    for (item, count) in saved.items() { /* list it on the inventory screen */ }
}
let still_left = place_saved_items(&mut world, player)?;
```

An entity the load itself spawned has no bag, so its items wait. Give it one, then call
`place_saved_items` in the same tick: a save taken in between keeps a starting kit beside the saved
items. It returns 0 when everything fits.

```rust
world.insert(e, Inventory::new(layout))?;
place_saved_items(&mut world, e)?;
```

Renaming an item is a step of the game's own on older saves. The engine's schema stays as it is:

```rust
const RENAME_LAMP: Migration = Migration { from: 0, apply: |save| {
    for pawn in save["global"]["pawns"].as_array_mut().ok_or("no pawns")? {
        let slots = pawn.pointer_mut("/items/slots").and_then(|s| s.as_array_mut());
        for slot in slots.into_iter().flatten() {
            if slot["item"] == "lamp" { slot["item"] = "lantern".into(); }
        }
        // `/items/unplaced` has an `item` too, and `carried` is a map from item to count.
    }
    Ok(())
}};
saves.codec = SaveCodec::default().with_game(1, vec![RENAME_LAMP]);
```

An entity a streamed cell owns does not keep its `Inventory` when the cell unloads, and a dropped
pickup is not saved.

## Not built yet

Items of streamed entities and dropped items in saves (GAME-82), networked inventories (prediction and replication), grid layouts with item
footprints, containers that stream with world cells, predicted item use (GAME-65), and the
`gameplay.give_item` session command.
